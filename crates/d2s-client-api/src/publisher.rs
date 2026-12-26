//! Producer-side frame publication with bounded immutable history.
//!
//! Every published frame is sealed in an immutable `Arc`. The producer retains
//! at most 256 frame-owner handles (default). Evicting a producer handle never
//! mutates or invalidates an allocation still held by a reader.

use core::fmt;
use std::collections::VecDeque;
use std::sync::Arc;

use crate::digest::PayloadDigest;
use crate::frame::{
    Delta, FRAME_SCHEMA_VERSION, Frame, FrameBody, FrameHeader, Keyframe, ProtocolError,
    PublishedFrame,
};
use crate::ids::{CANONICAL_TICK_DURATION, GenerationId, SessionId, SnapshotId, Tick};
use crate::state::{PresentationState, accept_keyframe, apply_validated_delta, validate_delta};

/// Routine keyframe cadence in presentation ticks.
pub const KEYFRAME_INTERVAL_TICKS: u64 = 300;

/// Maximum producer-retained frame-owner handles.
pub const MAX_RETAINED_FRAMES: usize = 256;

/// Publisher configuration/operation errors.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PublishError {
    Protocol(ProtocolError),
    /// A delta was published before the initial/reset keyframe.
    KeyframeRequired,
    /// Generation resets must strictly increase the generation.
    GenerationNotIncreasing {
        current: GenerationId,
        requested: GenerationId,
    },
    /// History capacity must be within `1..=MAX_RETAINED_FRAMES`.
    InvalidCapacity {
        requested: usize,
        max: usize,
    },
    /// All `u64` snapshot sequence values were consumed; sequence never wraps.
    SequenceExhausted,
}

impl fmt::Display for PublishError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Protocol(error) => write!(f, "{error}"),
            Self::KeyframeRequired => write!(f, "a keyframe must be published first"),
            Self::GenerationNotIncreasing { current, requested } => write!(
                f,
                "generation must increase from {} to {}",
                current.0, requested.0
            ),
            Self::InvalidCapacity { requested, max } => {
                write!(f, "history capacity {requested} is outside 1..={max}")
            }
            Self::SequenceExhausted => write!(f, "snapshot sequence exhausted"),
        }
    }
}

impl std::error::Error for PublishError {}

/// Bounded publication buffer. It maintains the current presentation
/// projection so it can synthesize a complete keyframe immediately when routine
/// cadence or history eviction requires one.
#[derive(Debug)]
pub struct FramePublisher {
    session: SessionId,
    generation: GenerationId,
    capacity: usize,
    history: VecDeque<Arc<PublishedFrame>>,
    current: Option<PresentationState>,
    next_seq: u64,
    sequence_exhausted: bool,
    routine_next_tick: Option<u64>,
}

impl FramePublisher {
    /// New publisher with default capacity 256.
    pub fn new(session: SessionId, generation: GenerationId) -> Self {
        Self::with_capacity(session, generation, MAX_RETAINED_FRAMES)
            .expect("256 is within the supported history capacity")
    }

    /// New publisher with an explicit capacity in `1..=MAX_RETAINED_FRAMES`.
    pub fn with_capacity(
        session: SessionId,
        generation: GenerationId,
        capacity: usize,
    ) -> Result<Self, PublishError> {
        if capacity == 0 || capacity > MAX_RETAINED_FRAMES {
            return Err(PublishError::InvalidCapacity {
                requested: capacity,
                max: MAX_RETAINED_FRAMES,
            });
        }
        Ok(Self {
            session,
            generation,
            capacity,
            history: VecDeque::with_capacity(capacity),
            current: None,
            next_seq: 1,
            sequence_exhausted: false,
            routine_next_tick: None,
        })
    }

    pub fn session(&self) -> SessionId {
        self.session
    }

    pub fn generation(&self) -> GenerationId {
        self.generation
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn history_len(&self) -> usize {
        self.history.len()
    }

    /// Retained producer history from oldest to newest. This never includes
    /// frames evicted from producer history; a reader holding one of those
    /// allocations still has a valid immutable frame.
    pub fn retained_frames(&self) -> impl ExactSizeIterator<Item = &Arc<PublishedFrame>> {
        self.history.iter()
    }

    pub fn latest(&self) -> Option<Arc<PublishedFrame>> {
        self.history.back().cloned()
    }

    /// Newest retained keyframe. The publication policy keeps at least one
    /// keyframe in retained history so a latched reader can recover
    /// immediately without waiting for the next routine checkpoint.
    pub fn latest_keyframe(&self) -> Option<Arc<PublishedFrame>> {
        self.history
            .iter()
            .rev()
            .find(|frame| frame.is_keyframe())
            .cloned()
    }

    pub fn current_snapshot(&self) -> Option<SnapshotId> {
        self.current.as_ref().map(|state| state.snapshot)
    }

    pub fn current_ui(&self) -> Option<&crate::ui::UiSnapshot> {
        self.current.as_ref().map(|state| &state.ui)
    }

    pub fn requires_keyframe(&self) -> bool {
        self.current.is_none()
    }

    /// Reset to a strictly newer authoritative generation. Old history is
    /// discarded and the next publication must be a self-contained keyframe
    /// with sequence 1 for the new generation.
    pub fn reset_generation(&mut self, new_generation: GenerationId) -> Result<(), PublishError> {
        if new_generation <= self.generation {
            return Err(PublishError::GenerationNotIncreasing {
                current: self.generation,
                requested: new_generation,
            });
        }
        self.generation = new_generation;
        self.history.clear();
        self.current = None;
        self.next_seq = 1;
        self.sequence_exhausted = false;
        self.routine_next_tick = None;
        Ok(())
    }

    /// Publish a self-contained keyframe. The publisher allocates the exact
    /// next snapshot sequence; the caller cannot inject a sequence number.
    pub fn publish_keyframe(
        &mut self,
        tick: Tick,
        keyframe: Keyframe,
    ) -> Result<Arc<PublishedFrame>, PublishError> {
        let seq = self.peek_sequence()?;
        let header = FrameHeader {
            schema: FRAME_SCHEMA_VERSION,
            snapshot: SnapshotId::new(self.session, self.generation, seq),
            base: None,
            tick,
            tick_duration: CANONICAL_TICK_DURATION,
        };
        let frame = Frame {
            header,
            body: FrameBody::Keyframe(keyframe),
        };
        let digest = frame.payload_digest();
        let FrameBody::Keyframe(keyframe_ref) = &frame.body else {
            unreachable!("keyframe body");
        };
        let next_state = accept_keyframe(self.current.as_ref(), &header, digest, keyframe_ref)
            .map_err(PublishError::Protocol)?;
        let published = frame.seal();
        self.routine_next_tick = Some(match self.routine_next_tick {
            Some(due) if tick.0 >= due => tick.0.saturating_add(KEYFRAME_INTERVAL_TICKS),
            Some(due) => due,
            None => tick.0.saturating_add(KEYFRAME_INTERVAL_TICKS),
        });
        self.record(published.clone(), next_state, seq);
        Ok(published)
    }

    /// Publish a delta. The publisher validates it against its own current
    /// projection and may promote it to a complete keyframe (same next
    /// sequence, `base: None`, full after-state) when routine cadence is due or
    /// history eviction would otherwise drop the last retained keyframe needed
    /// for immediate reader recovery.
    pub fn publish_delta(
        &mut self,
        tick: Tick,
        delta: Delta,
    ) -> Result<Arc<PublishedFrame>, PublishError> {
        let current = self
            .current
            .as_ref()
            .ok_or(PublishError::KeyframeRequired)?;
        let base = current.snapshot;
        let seq = self.peek_sequence()?;
        let header = FrameHeader {
            schema: FRAME_SCHEMA_VERSION,
            snapshot: SnapshotId::new(self.session, self.generation, seq),
            base: Some(base),
            tick,
            tick_duration: CANONICAL_TICK_DURATION,
        };
        validate_delta(current, &header, &delta).map_err(PublishError::Protocol)?;

        let routine_due = self.routine_next_tick.is_some_and(|due| tick.0 >= due);
        let would_evict = usize::from(self.history.len() >= self.capacity);
        let old_retained_has_keyframe = self
            .history
            .iter()
            .skip(would_evict)
            .any(|frame| frame.is_keyframe());
        let promote = routine_due || !old_retained_has_keyframe;

        let published = if promote {
            // The delta passed full validation, so applying it cannot fail.
            let state_mut = self.current.as_mut().expect("current checked");
            let placeholder = PayloadDigest::from_bytes([0u8; 32]);
            apply_validated_delta(state_mut, &header, placeholder, &delta);
            let keyframe = Keyframe {
                entities: state_mut.entities.values().cloned().collect(),
                ui: state_mut.ui.clone(),
            };
            let keyframe_header = FrameHeader {
                base: None,
                ..header
            };
            let frame = Frame {
                header: keyframe_header,
                body: FrameBody::Keyframe(keyframe),
            };
            let digest = frame.payload_digest();
            let state_mut = self.current.as_mut().expect("current checked");
            state_mut.digest = digest;
            frame.seal()
        } else {
            let frame = Frame {
                header,
                body: FrameBody::Delta(delta),
            };
            let digest = frame.payload_digest();
            let FrameBody::Delta(delta_ref) = &frame.body else {
                unreachable!("delta body");
            };
            let state_mut = self.current.as_mut().expect("current checked");
            apply_validated_delta(state_mut, &header, digest, delta_ref);
            frame.seal()
        };

        if routine_due {
            self.routine_next_tick = Some(tick.0.saturating_add(KEYFRAME_INTERVAL_TICKS));
        }
        let next_state = self
            .current
            .take()
            .expect("current state is present after publication");
        self.record(published.clone(), next_state, seq);
        Ok(published)
    }

    fn peek_sequence(&self) -> Result<u64, PublishError> {
        if self.sequence_exhausted {
            return Err(PublishError::SequenceExhausted);
        }
        Ok(self.next_seq)
    }

    fn record(&mut self, frame: Arc<PublishedFrame>, state: PresentationState, seq: u64) {
        if seq == u64::MAX {
            self.sequence_exhausted = true;
        } else {
            self.next_seq = seq + 1;
        }
        self.current = Some(state);
        self.history.push_back(frame);
        while self.history.len() > self.capacity {
            self.history.pop_front();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capacity_is_bounded_by_constant() {
        let err = FramePublisher::with_capacity(SessionId(1), GenerationId(0), 0).unwrap_err();
        assert_eq!(
            err,
            PublishError::InvalidCapacity {
                requested: 0,
                max: MAX_RETAINED_FRAMES
            }
        );
        let err = FramePublisher::with_capacity(SessionId(1), GenerationId(0), 257).unwrap_err();
        assert_eq!(
            err,
            PublishError::InvalidCapacity {
                requested: 257,
                max: MAX_RETAINED_FRAMES
            }
        );
        assert!(FramePublisher::with_capacity(SessionId(1), GenerationId(0), 256).is_ok());
    }

    #[test]
    fn snapshot_sequence_exhaustion_is_a_typed_error() {
        let mut publisher = FramePublisher::new(SessionId(1), GenerationId(0));
        publisher.next_seq = u64::MAX;
        let last = publisher
            .publish_keyframe(
                Tick(0),
                Keyframe {
                    entities: vec![],
                    ui: crate::ui::UiSnapshot::none(0),
                },
            )
            .unwrap();
        assert_eq!(last.snapshot().seq, u64::MAX);
        assert_eq!(
            publisher
                .publish_keyframe(
                    Tick(1),
                    Keyframe {
                        entities: vec![],
                        ui: crate::ui::UiSnapshot::none(0),
                    },
                )
                .unwrap_err(),
            PublishError::SequenceExhausted
        );
        assert_eq!(publisher.latest().unwrap().snapshot().seq, u64::MAX);
        assert_eq!(publisher.history_len(), 1);
    }

    #[test]
    fn generation_reset_must_increase() {
        let mut publisher = FramePublisher::new(SessionId(1), GenerationId(2));
        assert_eq!(
            publisher.reset_generation(GenerationId(2)),
            Err(PublishError::GenerationNotIncreasing {
                current: GenerationId(2),
                requested: GenerationId(2)
            })
        );
        publisher.reset_generation(GenerationId(3)).unwrap();
        assert_eq!(publisher.generation(), GenerationId(3));
    }
}
