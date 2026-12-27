//! Producer-side frame publication with bounded immutable history.
//!
//! Every published frame is sealed in an immutable `Arc`. The producer retains
//! at most 256 frame-owner handles (default). Evicting a producer handle never
//! mutates or invalidates an allocation still held by a reader.

use core::fmt;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

use crate::digest::PayloadDigest;
use crate::entity::PresentationEntity;
use crate::frame::{
    Delta, FRAME_SCHEMA_VERSION, Frame, FrameBody, FrameHeader, Keyframe, ProtocolError,
    PublishedFrame, validate_header_shape, validate_keyframe_shape,
    validate_normal_offer_keyframe_lineage,
};
use crate::ids::{CANONICAL_TICK_DURATION, GenerationId, SessionId, SnapshotId, Tick};
use crate::state::{PresentationState, accept_keyframe, apply_validated_delta, validate_delta};
use crate::ui::UiSnapshot;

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
    /// A saved publication checkpoint failed structural or consistency
    /// validation; restore is explicitly refused rather than guessed.
    InvalidCheckpoint {
        reason: &'static str,
    },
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
            Self::InvalidCheckpoint { reason } => {
                write!(f, "invalid publication checkpoint: {reason}")
            }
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
    /// Current presentation state. After `reset_generation` or `restore` this
    /// may still hold the last validated generation/session baseline for
    /// stream-level tick/UI monotonicity checks while `requires_keyframe` is
    /// true and the next publication must be a complete keyframe.
    current: Option<PresentationState>,
    next_seq: u64,
    sequence_exhausted: bool,
    requires_keyframe: bool,
    routine_next_tick: Option<u64>,
}

/// Normalized publication baseline shared by publisher checkpoints, reader
/// resume boundaries and cursor resume validation. Every field has already
/// passed structural, identity, ordering, animation, UI-schema and
/// tombstone-ledger validation.
#[derive(Clone, Debug)]
pub(crate) struct ValidatedPublicationBaseline {
    pub(crate) session: SessionId,
    pub(crate) generation: GenerationId,
    pub(crate) snapshot: SnapshotId,
    pub(crate) tick: Tick,
    pub(crate) ui: UiSnapshot,
    pub(crate) entities: BTreeMap<u32, PresentationEntity>,
    pub(crate) used_slots: BTreeSet<u32>,
    pub(crate) max_used_slot: Option<u32>,
}

/// Validated publisher checkpoint including its routine cadence anchor.
#[derive(Clone, Debug)]
pub(crate) struct ValidatedPublisherCheckpoint {
    pub(crate) baseline: ValidatedPublicationBaseline,
    pub(crate) routine_next_tick: u64,
}

/// Input to the shared publication-baseline validator.
pub(crate) struct PublicationBaselineInput<'a> {
    pub(crate) session: SessionId,
    pub(crate) generation: GenerationId,
    pub(crate) snapshot: SnapshotId,
    pub(crate) tick: Tick,
    pub(crate) ui: UiSnapshot,
    pub(crate) entities: &'a [PresentationEntity],
    pub(crate) used_slots: &'a [u32],
    pub(crate) max_used_slot: Option<u32>,
}

/// Validate the complete publication baseline used by publisher restoration,
/// reader resume boundaries and cursor resume. Nothing here mutates state.
///
/// Live entities may be empty even when `used_slots` is non-empty (all entities
/// retired, leaving tombstones), and an empty initial keyframe with no used
/// slots is valid. Slot gaps are preserved as produced by the source; no
/// contiguity of `used_slots` below `max_used_slot` is required. What is
/// required is exact identity, non-zero sequence, sorted unique entity slots,
/// sorted unique tombstone ledger entries, `max_used_slot == last(used_slots)`,
/// every live entity slot present in the ledger, valid UI schema and valid
/// entity animation/generation values.
pub(crate) fn validate_publication_baseline(
    input: PublicationBaselineInput<'_>,
) -> Result<ValidatedPublicationBaseline, PublishError> {
    let PublicationBaselineInput {
        session,
        generation,
        snapshot,
        tick,
        ui,
        entities,
        used_slots,
        max_used_slot,
    } = input;
    if snapshot.session != session || snapshot.generation != generation {
        return Err(PublishError::InvalidCheckpoint {
            reason: "snapshot session/generation does not match checkpoint identity",
        });
    }
    if snapshot.seq == 0 {
        return Err(PublishError::InvalidCheckpoint {
            reason: "checkpoint snapshot sequence must be at least 1",
        });
    }

    let header = FrameHeader {
        schema: FRAME_SCHEMA_VERSION,
        snapshot,
        base: None,
        tick,
        tick_duration: CANONICAL_TICK_DURATION,
    };
    validate_header_shape(&header, true).map_err(PublishError::Protocol)?;
    let keyframe = Keyframe::new(entities.to_vec(), ui.clone());
    validate_keyframe_shape(&header, &keyframe).map_err(PublishError::Protocol)?;

    if !used_slots.windows(2).all(|pair| pair[0] < pair[1]) {
        return Err(PublishError::InvalidCheckpoint {
            reason: "used_slots must be strictly sorted and unique",
        });
    }
    let used: BTreeSet<u32> = used_slots.iter().copied().collect();
    let expected_max = used.last().copied();
    if max_used_slot != expected_max {
        return Err(PublishError::InvalidCheckpoint {
            reason: "max_used_slot must equal the greatest used slot",
        });
    }
    if used.is_empty() && !entities.is_empty() {
        return Err(PublishError::InvalidCheckpoint {
            reason: "entities exist without used-slot ledger entries",
        });
    }
    let mut entity_map = BTreeMap::new();
    for entity in entities {
        if !used.contains(&entity.id.slot) {
            return Err(PublishError::InvalidCheckpoint {
                reason: "live entity slot is missing from used-slot ledger",
            });
        }
        if entity_map.insert(entity.id.slot, entity.clone()).is_some() {
            return Err(PublishError::InvalidCheckpoint {
                reason: "duplicate live entity slot",
            });
        }
    }

    Ok(ValidatedPublicationBaseline {
        session,
        generation,
        snapshot,
        tick,
        ui,
        entities: entity_map,
        used_slots: used,
        max_used_slot,
    })
}

/// Validate a routine keyframe cadence anchor against the checkpoint tick.
///
/// A cadence anchor is mandatory (`None` is refused rather than silently
/// re-anchoring). Normally it must satisfy `tick < due <= tick + 300`. The
/// saturated endpoint `tick == due == Tick(u64::MAX)` is accepted explicitly as
/// the final mandatory checkpoint where adding the interval saturates; no
/// larger tick can be published, and sequence exhaustion remains a typed
/// error when no next frame exists.
fn validate_routine_cadence(tick: Tick, due: Option<Tick>) -> Result<u64, PublishError> {
    let due = due.ok_or(PublishError::InvalidCheckpoint {
        reason: "routine keyframe cadence anchor is required",
    })?;
    let max_due = tick.0.saturating_add(KEYFRAME_INTERVAL_TICKS);
    let normal = due.0 > tick.0 && due.0 <= max_due;
    let saturated_end = tick.0 == u64::MAX && due.0 == u64::MAX;
    if normal || saturated_end {
        Ok(due.0)
    } else {
        Err(PublishError::InvalidCheckpoint {
            reason: "routine keyframe cadence anchor must satisfy tick < due <= tick + 300 (or tick == due == u64::MAX saturation)",
        })
    }
}

/// Verifiable presentation publication checkpoint for resumable loads.
///
/// A resumable save preserves the authoritative `SessionId` and
/// `GenerationId`. To resume presentation in the same session/generation
/// without a sequence collision (`seq == 1` overwriting pre-save state) or
/// presentation-slot aliasing, the host persists this checkpoint together with
/// its save and restores it with [`FramePublisher::restore`]. It captures the
/// last published snapshot sequence, tick, complete UI revision/screen, live
/// presentation entities, the full used-slot/tombstone ledger and the routine
/// keyframe cadence anchor.
///
/// The checkpoint is never a mutable game state or controller: it is
/// presentation data only. Entities carry the typed
/// [`crate::ClientAnimation`] availability (`Known`, explicit `Unavailable` or
/// exact `TimedAttack` metadata) and restore preserves that exact state. A
/// restore refuses inconsistent checkpoints with a typed
/// [`PublishError::InvalidCheckpoint`] instead of silently resetting
/// sequence/slots or fabricating animation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublisherCheckpoint {
    pub session: SessionId,
    pub generation: GenerationId,
    pub snapshot: SnapshotId,
    pub tick: Tick,
    pub ui: UiSnapshot,
    pub entities: Vec<PresentationEntity>,
    /// Sorted, unique slots ever used in this generation (live + tombstones).
    pub used_slots: Vec<u32>,
    pub max_used_slot: Option<u32>,
    pub routine_next_keyframe_tick: Option<Tick>,
}

impl PublisherCheckpoint {
    /// Next snapshot sequence that a restored publisher will allocate for this
    /// generation. `None` means the saved snapshot already used `u64::MAX` and
    /// no further frame can be published without sequence overflow.
    pub fn next_sequence(&self) -> Option<u64> {
        self.snapshot.seq.checked_add(1)
    }

    /// Validate every checkpoint invariant without mutating anything. This is
    /// the same validator used by [`FramePublisher::restore`], cursor resume
    /// and combined presentation resume construction.
    pub fn validate(&self) -> Result<(), PublishError> {
        self.validated().map(|_| ())
    }

    pub(crate) fn validated(&self) -> Result<ValidatedPublisherCheckpoint, PublishError> {
        let baseline = validate_publication_baseline(PublicationBaselineInput {
            session: self.session,
            generation: self.generation,
            snapshot: self.snapshot,
            tick: self.tick,
            ui: self.ui.clone(),
            entities: &self.entities,
            used_slots: &self.used_slots,
            max_used_slot: self.max_used_slot,
        })?;
        let routine_next_tick =
            validate_routine_cadence(self.tick, self.routine_next_keyframe_tick)?;
        Ok(ValidatedPublisherCheckpoint {
            baseline,
            routine_next_tick,
        })
    }

    /// Reader resume boundary corresponding to this validated checkpoint. It
    /// carries the complete live entities, tombstone ledger and high-water
    /// mark, not just tick/UI, so the cursor enforces retired-slot and
    /// non-monotonic-allocation rejection before accepting a resumed keyframe.
    /// The checkpoint validator runs first and errors propagate to the caller.
    pub fn resume_boundary(&self) -> Result<crate::cursor::ResumeBoundary, PublishError> {
        let validated = self.validated()?;
        crate::cursor::ResumeBoundary::from_validated_baseline(validated.baseline)
    }
}

impl FramePublisher {
    /// New publisher with default capacity 256.
    ///
    /// This starts a fresh presentation stream at sequence 1 for a brand-new
    /// session/generation. For a resumed session that preserves its saved
    /// `SessionId`/`GenerationId`, do **not** call this (it would collide with
    /// saved sequence numbers/slots); use [`Self::restore`] with the saved
    /// [`PublisherCheckpoint`], or fail the load explicitly if no checkpoint
    /// exists.
    pub fn new(session: SessionId, generation: GenerationId) -> Self {
        Self::with_capacity(session, generation, MAX_RETAINED_FRAMES)
            .expect("256 is within the supported history capacity")
    }

    /// New publisher with an explicit capacity in `1..=MAX_RETAINED_FRAMES`.
    /// As with [`Self::new`], use [`Self::restore`] for a resumed stream.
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
            requires_keyframe: true,
            routine_next_tick: None,
        })
    }

    /// Restore a resumed publisher from a persisted
    /// [`PublisherCheckpoint`], preserving session/generation and continuing
    /// at `checkpoint.snapshot.seq + 1`. The restored publisher requires a
    /// complete fresh keyframe as its next publication (pre-save deltas or
    /// older frames can never collide with or overwrite restored state), while
    /// retaining the checkpoint's tick/UI/tombstone ledger so a resume cannot
    /// regress time/UI or reuse retired slots. Producer history starts empty
    /// because pre-load frame allocations are not part of the checkpoint; call
    /// [`Self::fresh_recovery_keyframe`] or resync once to republish state.
    pub fn restore(checkpoint: PublisherCheckpoint, capacity: usize) -> Result<Self, PublishError> {
        if capacity == 0 || capacity > MAX_RETAINED_FRAMES {
            return Err(PublishError::InvalidCapacity {
                requested: capacity,
                max: MAX_RETAINED_FRAMES,
            });
        }
        let validated = checkpoint.validated()?;
        let baseline = validated.baseline;
        let state = PresentationState {
            entities: baseline.entities,
            ui: baseline.ui,
            used_slots: baseline.used_slots,
            max_used_slot: baseline.max_used_slot,
            snapshot: baseline.snapshot,
            tick: baseline.tick,
            digest: PayloadDigest::from_bytes([0u8; 32]),
        };
        let (next_seq, sequence_exhausted) = if baseline.snapshot.seq == u64::MAX {
            (u64::MAX, true)
        } else {
            (baseline.snapshot.seq + 1, false)
        };
        Ok(Self {
            session: baseline.session,
            generation: baseline.generation,
            capacity,
            history: VecDeque::with_capacity(capacity),
            current: Some(state),
            next_seq,
            sequence_exhausted,
            requires_keyframe: true,
            routine_next_tick: Some(validated.routine_next_tick),
        })
    }

    /// Persistable presentation checkpoint for resumable saves. Returns `None`
    /// before the first keyframe in the current generation (nothing published
    /// to preserve). The host stores this with its save; it is presentation
    /// data, not authoritative game state.
    pub fn checkpoint(&self) -> Option<PublisherCheckpoint> {
        let current = self.current.as_ref()?;
        if current.snapshot.generation != self.generation
            || current.snapshot.session != self.session
        {
            return None;
        }
        Some(PublisherCheckpoint {
            session: self.session,
            generation: self.generation,
            snapshot: current.snapshot,
            tick: current.tick,
            ui: current.ui.clone(),
            entities: current.entities.values().cloned().collect(),
            used_slots: current.used_slots.iter().copied().collect(),
            max_used_slot: current.max_used_slot,
            routine_next_keyframe_tick: self.routine_next_tick.map(Tick::new),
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
    /// keyframe in retained history so a fresh cursor, or a reader that never
    /// accepted past this keyframe, can initialize or recover from it without
    /// waiting for the next routine checkpoint.
    ///
    /// Scope: this is not a universal recovery source. A cursor that already
    /// accepted a later snapshot/delta cannot rewind to an older retained
    /// keyframe; applying it is rejected as `StaleFrame` (safe, no rollback)
    /// and the cursor stays latched. For guaranteed forward recovery from any
    /// latched cursor in the current generation, call
    /// [`Self::fresh_recovery_keyframe`] (or have the host republish via
    /// [`crate::ProjectionAdapter::resync_and_publish`]).
    pub fn latest_keyframe(&self) -> Option<Arc<PublishedFrame>> {
        self.history
            .iter()
            .rev()
            .find(|frame| frame.is_keyframe())
            .cloned()
    }

    /// Force publication of a fresh complete keyframe from the publisher's
    /// current presentation state at the next snapshot sequence.
    ///
    /// This is the guaranteed forward-recovery path for a cursor that cannot
    /// use [`Self::latest_keyframe`] because it already accepted a later
    /// snapshot. The new keyframe has the same session/generation, `base: None`,
    /// complete entities and UI, and no cosmetic events: cosmetic events are
    /// droppable hints that were already delivered once when their original
    /// frame was admitted, and recovery must not duplicate them. The tick must
    /// not regress below the current published tick.
    pub fn fresh_recovery_keyframe(
        &mut self,
        tick: Tick,
    ) -> Result<Arc<PublishedFrame>, PublishError> {
        let current = self
            .current
            .as_ref()
            .filter(|state| state.snapshot.generation == self.generation)
            .ok_or(PublishError::KeyframeRequired)?;
        let keyframe = Keyframe {
            entities: current.entities.values().cloned().collect(),
            ui: current.ui.clone(),
            cosmetic_events: Vec::new(),
        };
        self.publish_keyframe(tick, keyframe)
    }

    pub fn current_snapshot(&self) -> Option<SnapshotId> {
        if self.requires_keyframe {
            return None;
        }
        self.current.as_ref().map(|state| state.snapshot)
    }

    pub fn current_ui(&self) -> Option<&crate::ui::UiSnapshot> {
        if self.requires_keyframe {
            return None;
        }
        self.current.as_ref().map(|state| &state.ui)
    }

    pub fn requires_keyframe(&self) -> bool {
        self.requires_keyframe
    }

    /// Exact snapshot sequence the next publication will receive in the
    /// current generation. After restore this is the saved checkpoint
    /// sequence + 1 (never 1 for a resumed generation), unless sequence space
    /// is exhausted. After `reset_generation` it is 1 for the new generation.
    pub fn next_sequence(&self) -> Result<u64, PublishError> {
        self.peek_sequence()
    }

    /// Reset to a strictly newer authoritative generation. Old history is
    /// discarded and the next publication must be a self-contained keyframe
    /// with sequence 1 for the new generation. Stream-level tick and UI
    /// revision monotonicity from the previous generation is retained and
    /// enforced, so generation reset cannot rewind time/UI to 0.
    pub fn reset_generation(&mut self, new_generation: GenerationId) -> Result<(), PublishError> {
        if new_generation <= self.generation {
            return Err(PublishError::GenerationNotIncreasing {
                current: self.generation,
                requested: new_generation,
            });
        }
        self.generation = new_generation;
        self.history.clear();
        self.next_seq = 1;
        self.sequence_exhausted = false;
        self.requires_keyframe = true;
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
    ///
    /// A promoted keyframe carries exactly the promoted delta's
    /// `cosmetic_events` in source order in `Keyframe::cosmetic_events`; it
    /// never silently discards them. Consumers deliver events once through
    /// `ApplyReceipt::cosmetic_events()`.
    pub fn publish_delta(
        &mut self,
        tick: Tick,
        delta: Delta,
    ) -> Result<Arc<PublishedFrame>, PublishError> {
        if self.requires_keyframe {
            return Err(PublishError::KeyframeRequired);
        }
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

        let prior_snapshot = current.snapshot;
        let prior_ui = current.ui.clone();
        let routine_due = self.routine_next_tick.is_some_and(|due| tick.0 >= due);
        let would_evict = usize::from(self.history.len() >= self.capacity);
        let old_retained_has_keyframe = self
            .history
            .iter()
            .skip(would_evict)
            .any(|frame| frame.is_keyframe());
        let promote = routine_due || !old_retained_has_keyframe;

        let published = if promote {
            // The delta passed full validation. Stage the post-state on a
            // private clone so a promoted-keyframe shape/lineage failure cannot
            // leave the publisher's accepted state partially mutated or split
            // from its retained UI/frame history.
            let mut staged = self.current.as_ref().expect("current checked").clone();
            let placeholder = PayloadDigest::from_bytes([0u8; 32]);
            apply_validated_delta(&mut staged, &header, placeholder, &delta);
            // Preserve the promoted delta's cosmetic events in the
            // self-contained keyframe so no admitted event is silently lost.
            let keyframe = Keyframe {
                entities: staged.entities.values().cloned().collect(),
                ui: staged.ui.clone(),
                cosmetic_events: delta.cosmetic_events,
            };
            let keyframe_header = FrameHeader {
                base: None,
                ..header
            };
            // A promoted keyframe must itself satisfy keyframe shape and the
            // Normal offer lineage rule: current-bound (delta.ui Some) or an
            // exact inherited copy of the previously accepted complete UI
            // (delta.ui None) in the same session/generation.
            validate_keyframe_shape(&keyframe_header, &keyframe).map_err(PublishError::Protocol)?;
            validate_normal_offer_keyframe_lineage(
                &keyframe_header,
                &keyframe.ui,
                Some((prior_snapshot, &prior_ui)),
            )
            .map_err(PublishError::Protocol)?;
            let frame = Frame {
                header: keyframe_header,
                body: FrameBody::Keyframe(keyframe),
            };
            let digest = frame.payload_digest();
            staged.digest = digest;
            *self.current.as_mut().expect("current checked") = staged;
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
        self.requires_keyframe = false;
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
                Keyframe::new(vec![], crate::ui::UiSnapshot::none(0)),
            )
            .unwrap();
        assert_eq!(last.snapshot().seq, u64::MAX);
        assert_eq!(
            publisher
                .publish_keyframe(
                    Tick(1),
                    Keyframe::new(vec![], crate::ui::UiSnapshot::none(0)),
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
