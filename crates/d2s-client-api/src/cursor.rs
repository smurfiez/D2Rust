//! Reader cursor and `needs_keyframe` latch.
//!
//! Every candidate frame is fully validated before any presentation state is
//! changed. Any rejection latches `needs_keyframe`; only a self-contained valid
//! keyframe clears the latch. Identical replay of the accepted frame is
//! idempotent (and a replay of an accepted keyframe also clears a latch set
//! after that keyframe).

use core::fmt;
use std::sync::Arc;

use crate::digest::PayloadDigest;
use crate::entity::PresentationEntity;
use crate::frame::{FrameBody, ProtocolError, PublishedFrame, validate_header_shape};
use crate::ids::{PresentationEntityId, SnapshotId};
use crate::state::{PresentationState, accept_keyframe, apply_validated_delta, validate_delta};
use crate::ui::UiSnapshot;

/// Result of applying one sealed frame to a cursor.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ApplyOutcome {
    /// A self-contained keyframe initialized or replaced presentation state.
    KeyframeApplied,
    /// A delta was applied to the exact accepted base.
    DeltaApplied,
    /// Identical replay of the accepted frame; no state changed. Consumers
    /// must not re-apply cosmetic events from the returned accepted frame.
    IdempotentReplay,
}

impl ApplyOutcome {
    pub const fn is_idempotent(self) -> bool {
        matches!(self, Self::IdempotentReplay)
    }

    pub const fn is_keyframe(self) -> bool {
        matches!(self, Self::KeyframeApplied)
    }
}

/// Accepted frame receipt. The receipt holds the immutable owner handle, not a
/// copy of mutable simulation state. For [`ApplyOutcome::IdempotentReplay`] the
/// frame is the previously accepted allocation; do not re-emit its cosmetic
/// events.
#[derive(Clone, Debug)]
pub struct ApplyReceipt {
    pub outcome: ApplyOutcome,
    pub frame: Arc<PublishedFrame>,
}

impl ApplyReceipt {
    pub fn snapshot(&self) -> SnapshotId {
        self.frame.snapshot()
    }

    pub fn digest(&self) -> PayloadDigest {
        self.frame.digest()
    }
}

/// Rejection from applying a frame. Every rejection leaves `needs_keyframe`
/// latched and applies no part of the candidate frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CursorError {
    /// No accepted base exists, the cursor is latched, or a delta arrived while
    /// recovery requires a keyframe.
    NeedsKeyframe,
    /// Structural or state-dependent protocol violation.
    Protocol(ProtocolError),
    /// Same schema/session/generation/seq but a different whole payload digest.
    ConflictingReplay {
        snapshot: SnapshotId,
        expected: PayloadDigest,
        actual: PayloadDigest,
    },
    /// Out-of-order or old frame.
    StaleFrame {
        snapshot: SnapshotId,
        accepted: SnapshotId,
    },
    /// Delta or older keyframe from a stale generation.
    StaleGeneration {
        snapshot: SnapshotId,
        accepted: SnapshotId,
    },
    /// A delta cannot switch sessions; only a self-contained keyframe can.
    WrongSession {
        snapshot: SnapshotId,
        accepted: SnapshotId,
    },
    /// A delta cannot switch generations; only a keyframe can.
    WrongGeneration {
        snapshot: SnapshotId,
        accepted: SnapshotId,
    },
}

impl fmt::Display for CursorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NeedsKeyframe => write!(f, "a keyframe is required"),
            Self::Protocol(error) => write!(f, "{error}"),
            Self::ConflictingReplay {
                snapshot,
                expected,
                actual,
            } => write!(
                f,
                "conflicting payload for accepted snapshot {snapshot}: expected digest {expected}, got {actual}"
            ),
            Self::StaleFrame { snapshot, accepted } => {
                write!(f, "frame {snapshot} is older than accepted {accepted}")
            }
            Self::StaleGeneration { snapshot, accepted } => write!(
                f,
                "frame generation in {snapshot} is older than accepted {accepted}"
            ),
            Self::WrongSession { snapshot, accepted } => write!(
                f,
                "delta from session {} cannot apply to accepted session {}",
                snapshot.session.0, accepted.session.0
            ),
            Self::WrongGeneration { snapshot, accepted } => write!(
                f,
                "delta from generation {} cannot apply to accepted generation {}",
                snapshot.generation.0, accepted.generation.0
            ),
        }
    }
}

impl std::error::Error for CursorError {}

/// Stateful frame reader for a renderer or host adapter.
///
/// It owns only the accepted presentation projection (stable entity data and
/// complete UI) plus the immutable `Arc` owner handle for the last accepted
/// frame. It never holds mutable simulation state.
pub struct FrameCursor {
    state: Option<PresentationState>,
    last_frame: Option<Arc<PublishedFrame>>,
    needs_keyframe: bool,
}

impl Default for FrameCursor {
    fn default() -> Self {
        Self::new()
    }
}

impl FrameCursor {
    /// Fresh cursor: no accepted snapshot, so a keyframe is required.
    pub fn new() -> Self {
        Self {
            state: None,
            last_frame: None,
            needs_keyframe: true,
        }
    }

    /// Renderer-local reset/context loss discards local caches and requires a
    /// keyframe. It cannot increment authoritative generation.
    pub fn invalidate_local(&mut self) {
        self.state = None;
        self.last_frame = None;
        self.needs_keyframe = true;
    }

    pub fn needs_keyframe(&self) -> bool {
        self.needs_keyframe
    }

    pub fn snapshot(&self) -> Option<SnapshotId> {
        self.state.as_ref().map(|state| state.snapshot)
    }

    pub fn digest(&self) -> Option<PayloadDigest> {
        self.state.as_ref().map(|state| state.digest)
    }

    /// Immutable owner handle of the last accepted frame.
    pub fn accepted_frame(&self) -> Option<&Arc<PublishedFrame>> {
        self.last_frame.as_ref()
    }

    pub fn entity_count(&self) -> usize {
        self.state.as_ref().map_or(0, |state| state.entities.len())
    }

    pub fn is_entity_empty(&self) -> bool {
        self.entity_count() == 0
    }

    /// Presentation entities in stable slot order.
    pub fn entities(&self) -> impl DoubleEndedIterator<Item = &PresentationEntity> {
        self.state.iter().flat_map(|state| state.entities.values())
    }

    pub fn entity(&self, id: PresentationEntityId) -> Option<&PresentationEntity> {
        self.state.as_ref().and_then(|state| state.entity(id))
    }

    pub fn ui(&self) -> Option<&UiSnapshot> {
        self.state.as_ref().map(|state| &state.ui)
    }

    /// Apply a sealed frame. On success the returned receipt carries the
    /// immutable owner handle; on failure no part of the frame is applied and
    /// `needs_keyframe` is latched.
    pub fn apply(&mut self, frame: Arc<PublishedFrame>) -> Result<ApplyReceipt, CursorError> {
        match self.apply_inner(frame) {
            Ok(receipt) => Ok(receipt),
            Err(error) => {
                self.needs_keyframe = true;
                Err(error)
            }
        }
    }

    fn apply_inner(&mut self, frame: Arc<PublishedFrame>) -> Result<ApplyReceipt, CursorError> {
        let header = *frame.header();
        let is_keyframe = frame.is_keyframe();
        let snapshot = header.snapshot;
        let digest = frame.digest();

        validate_header_shape(&header, is_keyframe).map_err(CursorError::Protocol)?;

        let Some(state) = self.state.as_ref() else {
            if !is_keyframe {
                return Err(CursorError::NeedsKeyframe);
            }
            let FrameBody::Keyframe(keyframe) = frame.body() else {
                unreachable!("is_keyframe checked");
            };
            let next_state =
                accept_keyframe(None, &header, digest, keyframe).map_err(CursorError::Protocol)?;
            self.state = Some(next_state);
            self.last_frame = Some(frame.clone());
            self.needs_keyframe = false;
            return Ok(ApplyReceipt {
                outcome: ApplyOutcome::KeyframeApplied,
                frame,
            });
        };

        let accepted = state.snapshot;

        if snapshot.session == accepted.session && snapshot.generation == accepted.generation {
            if snapshot.seq == accepted.seq {
                if digest != state.digest {
                    return Err(CursorError::ConflictingReplay {
                        snapshot,
                        expected: state.digest,
                        actual: digest,
                    });
                }
                if self.needs_keyframe {
                    let accepted_is_keyframe = self
                        .last_frame
                        .as_ref()
                        .is_some_and(|accepted_frame| accepted_frame.is_keyframe());
                    if !is_keyframe || !accepted_is_keyframe {
                        return Err(CursorError::NeedsKeyframe);
                    }
                    self.needs_keyframe = false;
                }
                let accepted_frame = self
                    .last_frame
                    .clone()
                    .expect("accepted state always has an owner handle");
                return Ok(ApplyReceipt {
                    outcome: ApplyOutcome::IdempotentReplay,
                    frame: accepted_frame,
                });
            }

            if snapshot.seq < accepted.seq {
                return Err(CursorError::StaleFrame { snapshot, accepted });
            }

            if !is_keyframe {
                if self.needs_keyframe {
                    return Err(CursorError::NeedsKeyframe);
                }
                let FrameBody::Delta(delta) = frame.body() else {
                    unreachable!("is_keyframe checked");
                };
                // Validate against the untouched state, then apply in place.
                {
                    let state_ref = self.state.as_ref().expect("state checked");
                    validate_delta(state_ref, &header, delta).map_err(CursorError::Protocol)?;
                }
                let state_mut = self.state.as_mut().expect("state checked");
                apply_validated_delta(state_mut, &header, digest, delta);
                self.last_frame = Some(frame.clone());
                return Ok(ApplyReceipt {
                    outcome: ApplyOutcome::DeltaApplied,
                    frame,
                });
            }

            let FrameBody::Keyframe(keyframe) = frame.body() else {
                unreachable!("is_keyframe checked");
            };
            let next_state = accept_keyframe(Some(state), &header, digest, keyframe)
                .map_err(CursorError::Protocol)?;
            self.state = Some(next_state);
            self.last_frame = Some(frame.clone());
            self.needs_keyframe = false;
            Ok(ApplyReceipt {
                outcome: ApplyOutcome::KeyframeApplied,
                frame,
            })
        } else if snapshot.session != accepted.session {
            if !is_keyframe {
                return Err(CursorError::WrongSession { snapshot, accepted });
            }
            let FrameBody::Keyframe(keyframe) = frame.body() else {
                unreachable!("is_keyframe checked");
            };
            let next_state =
                accept_keyframe(None, &header, digest, keyframe).map_err(CursorError::Protocol)?;
            self.state = Some(next_state);
            self.last_frame = Some(frame.clone());
            self.needs_keyframe = false;
            Ok(ApplyReceipt {
                outcome: ApplyOutcome::KeyframeApplied,
                frame,
            })
        } else {
            // Same session, different generation.
            if snapshot.generation < accepted.generation {
                return Err(CursorError::StaleGeneration { snapshot, accepted });
            }
            if !is_keyframe {
                return Err(CursorError::WrongGeneration { snapshot, accepted });
            }
            let FrameBody::Keyframe(keyframe) = frame.body() else {
                unreachable!("is_keyframe checked");
            };
            let next_state =
                accept_keyframe(None, &header, digest, keyframe).map_err(CursorError::Protocol)?;
            self.state = Some(next_state);
            self.last_frame = Some(frame.clone());
            self.needs_keyframe = false;
            Ok(ApplyReceipt {
                outcome: ApplyOutcome::KeyframeApplied,
                frame,
            })
        }
    }
}
