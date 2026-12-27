//! Reader cursor, host-driven session fence and `needs_keyframe` latch.
//!
//! Every candidate frame is fully validated before any presentation state is
//! changed. Any rejection latches `needs_keyframe`; only a self-contained valid
//! keyframe clears the latch. Identical replay of the accepted frame is
//! idempotent (and a replay of an accepted keyframe also clears a latch set
//! after that keyframe).
//!
//! Frame schema v6 (UI schema v2) is validated before any state change: v5 and
//! earlier frames, UI schema 1 and other unsupported schemas are rejected
//! explicitly as `UnsupportedFrameSchema`/`UnsupportedUiSchema` (no implicit
//! migration). Accepted entity animation is the typed
//! [`crate::ClientAnimation`] availability contract; a missing update facet
//! preserves the previous exact `Known`, `Unavailable`, `TimedAttack` or
//! `TimedProjectile` state. An embedded `UiScreen::NormalOffer` keyframe must
//! be exactly current-bound to the frame header/UI revision or an exact copy of
//! the prior accepted complete `UiSnapshot` in the same session/generation;
//! a fence-only path applies the same rule against the retained fence UI.
//!
//! Session switching is host-driven. A cursor is locked to the first session
//! it binds (explicitly through [`FrameCursor::bind_session`] or by accepting
//! its first keyframe). Every later frame from another session is rejected
//! without mutation, including older keyframes and deltas. A host that starts a
//! new game or explicitly re-enters a saved compatible session must call
//! [`FrameCursor::reset_session`] first. Opaque `SessionId` values are not
//! chronologically ordered, so no numeric comparison is used to permit a
//! switch. Renderer-local invalidation never changes the bound session or the
//! authoritative generation fence.

use core::fmt;
use std::sync::Arc;

use crate::digest::PayloadDigest;
use crate::entity::{PresentationEntity, PresentationEvent};
use crate::frame::{
    FrameBody, FrameHeader, Keyframe, ProtocolError, PublishedFrame, validate_header_shape,
    validate_keyframe_shape, validate_normal_offer_keyframe_lineage,
};
use crate::ids::{GenerationId, PresentationEntityId, SessionId, SnapshotId, Tick};
use crate::publisher::{
    PublicationBaselineInput, PublishError, ValidatedPublicationBaseline,
    validate_publication_baseline,
};
use crate::state::{
    PresentationState, accept_keyframe, accept_keyframe_with_lineage, apply_validated_delta,
    validate_delta,
};
use crate::ui::UiSnapshot;

/// Result of applying one sealed frame to a cursor.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ApplyOutcome {
    /// A self-contained keyframe initialized or replaced presentation state.
    /// Cosmetic events carried by the frame are delivered once for this
    /// admission.
    KeyframeApplied,
    /// A delta was applied to the exact accepted base. Cosmetic events carried
    /// by the delta are delivered once for this admission.
    DeltaApplied,
    /// Identical replay of the accepted frame; presentation state did not
    /// change and no cosmetic events are delivered.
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
/// copy of mutable simulation state.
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

    /// Cosmetic events to deliver for this admission, in source order.
    ///
    /// Delivery is exactly once per admitted frame: a [`ApplyOutcome::KeyframeApplied`]
    /// or [`ApplyOutcome::DeltaApplied`] delivers the events carried by its
    /// keyframe/delta once; a rejected frame delivers none; an
    /// [`ApplyOutcome::IdempotentReplay`] returns an empty slice so a consumer
    /// that was already given this frame cannot duplicate events. The raw
    /// immutable payload remains available through [`PublishedFrame::cosmetic_events`]
    /// for inspection.
    pub fn cosmetic_events(&self) -> &[PresentationEvent] {
        if self.outcome == ApplyOutcome::IdempotentReplay {
            &[]
        } else {
            self.frame.cosmetic_events()
        }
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
    /// A frame from a generation older than the cursor's generation fence.
    StaleGeneration {
        snapshot: SnapshotId,
        accepted_generation: GenerationId,
    },
    /// A frame from a session other than the host-bound active session.
    WrongSession {
        snapshot: SnapshotId,
        active_session: SessionId,
    },
    /// A delta cannot switch to a newer authoritative generation; a keyframe
    /// is required.
    WrongGeneration {
        snapshot: SnapshotId,
        accepted_generation: GenerationId,
    },
    /// `bind_session` cannot silently switch an already-bound cursor.
    SessionAlreadyBound {
        active: SessionId,
        requested: SessionId,
    },
    /// A resume boundary/checkpoint failed complete validation before any cursor
    /// mutation. This is explicit rather than silently resetting to a fresh
    /// sequence/slot ledger.
    UnsupportedBoundary(PublishError),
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
            Self::StaleGeneration {
                snapshot,
                accepted_generation,
            } => write!(
                f,
                "frame {snapshot} belongs to generation older than accepted generation {}",
                accepted_generation.0
            ),
            Self::WrongSession {
                snapshot,
                active_session,
            } => write!(
                f,
                "frame from session {} cannot apply to active session {}; host must reset_session explicitly",
                snapshot.session.0, active_session.0
            ),
            Self::WrongGeneration {
                snapshot,
                accepted_generation,
            } => write!(
                f,
                "delta from generation {} cannot switch accepted generation {}; keyframe required",
                snapshot.generation.0, accepted_generation.0
            ),
            Self::SessionAlreadyBound { active, requested } => write!(
                f,
                "cursor is already bound to session {}; host must reset_session explicitly instead of binding {}",
                active.0, requested.0
            ),
            Self::UnsupportedBoundary(error) => {
                write!(f, "unsupported resume boundary/checkpoint: {error}")
            }
        }
    }
}

impl std::error::Error for CursorError {}

/// Host-declared resume boundary for a saved compatible session.
///
/// A resumable load preserves `SessionId` and `GenerationId`; the presentation
/// sequence and repository UI revision continue from the saved checkpoint
/// rather than restarting at 1/0. Call [`FrameCursor::resume_session`] with this
/// boundary before consuming the resumed host's frames.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResumeBoundary {
    pub snapshot: SnapshotId,
    pub tick: Tick,
    pub ui: UiSnapshot,
    /// Live presentation entities at the saved state, sorted by slot.
    pub entities: Vec<PresentationEntity>,
    /// Sorted, unique slots ever used in this generation (live + tombstones).
    pub used_slots: Vec<u32>,
    /// Greatest used slot in this generation (`None` only when no slot was ever
    /// used, e.g. an empty initial keyframe).
    pub max_used_slot: Option<u32>,
}

impl ResumeBoundary {
    /// Construct a complete resume boundary. The full baseline (live entities,
    /// tombstone ledger and high-water mark, plus snapshot/tick/UI) is
    /// validated immediately; in particular a zero snapshot sequence, wrong
    /// generation/entity slots, unsorted ledger/entities, invalid UI or invalid
    /// animation is rejected with a typed error rather than accepted later.
    ///
    /// A host with no saved complete checkpoint must fail the load explicitly;
    /// do not fabricate an empty boundary for a resumed session. An empty
    /// baseline at sequence 1 is valid only when it genuinely represents a
    /// saved empty initial keyframe.
    pub fn new(
        snapshot: SnapshotId,
        tick: Tick,
        ui: UiSnapshot,
        entities: Vec<PresentationEntity>,
        used_slots: Vec<u32>,
        max_used_slot: Option<u32>,
    ) -> Result<Self, PublishError> {
        let boundary = Self {
            snapshot,
            tick,
            ui,
            entities,
            used_slots,
            max_used_slot,
        };
        boundary.validate()?;
        Ok(boundary)
    }

    /// Build a boundary from a complete publisher checkpoint, running the full
    /// checkpoint validator including cadence before returning.
    pub fn from_checkpoint(
        checkpoint: &crate::publisher::PublisherCheckpoint,
    ) -> Result<Self, PublishError> {
        checkpoint.resume_boundary()
    }

    pub(crate) fn from_validated_baseline(
        baseline: ValidatedPublicationBaseline,
    ) -> Result<Self, PublishError> {
        Ok(Self {
            snapshot: baseline.snapshot,
            tick: baseline.tick,
            ui: baseline.ui,
            entities: baseline.entities.into_values().collect(),
            used_slots: baseline.used_slots.into_iter().collect(),
            max_used_slot: baseline.max_used_slot,
        })
    }

    /// Validate the complete baseline without mutating any cursor.
    pub fn validate(&self) -> Result<(), PublishError> {
        self.validated().map(|_| ())
    }

    pub(crate) fn validated(&self) -> Result<ValidatedPublicationBaseline, PublishError> {
        validate_publication_baseline(PublicationBaselineInput {
            session: self.snapshot.session,
            generation: self.snapshot.generation,
            snapshot: self.snapshot,
            tick: self.tick,
            ui: self.ui.clone(),
            entities: &self.entities,
            used_slots: &self.used_slots,
            max_used_slot: self.max_used_slot,
        })
    }
}

fn resume_error(error: PublishError) -> CursorError {
    match error {
        PublishError::Protocol(protocol) => CursorError::Protocol(protocol),
        other => CursorError::UnsupportedBoundary(other),
    }
}

/// Last accepted snapshot fence (and, after local invalidation, the validation
/// baseline). It survives renderer-local invalidation so an old same-generation
/// keyframe cannot roll back sequence, tick, UI revision or generation after
/// local caches are discarded.
#[derive(Clone, Debug)]
struct AcceptedFence {
    snapshot: SnapshotId,
    digest: PayloadDigest,
    ui: UiSnapshot,
    tick: Tick,
    restored_boundary: bool,
}

/// Stateful frame reader for a renderer or host adapter.
///
/// It owns only the accepted presentation projection (stable entity data and
/// complete UI), the immutable `Arc` owner handle for the last accepted frame,
/// and an active-session/generation fence. It never holds mutable simulation
/// state or a controller.
pub struct FrameCursor {
    active_session: Option<SessionId>,
    fence: Option<AcceptedFence>,
    state: Option<PresentationState>,
    /// Validation baseline retained across renderer-local invalidation so a
    /// rejoin keyframe in the same generation cannot resurrect retired slots or
    /// skip slot-monotonic allocation. Cleared when the next keyframe commits.
    local_baseline: Option<PresentationState>,
    last_frame: Option<Arc<PublishedFrame>>,
    needs_keyframe: bool,
}

impl Default for FrameCursor {
    fn default() -> Self {
        Self::new()
    }
}

impl FrameCursor {
    /// Fresh unbound cursor: no active session and no accepted snapshot, so a
    /// keyframe is required. The first accepted keyframe binds the session
    /// unless the host binds one explicitly first.
    pub fn new() -> Self {
        Self {
            active_session: None,
            fence: None,
            state: None,
            local_baseline: None,
            last_frame: None,
            needs_keyframe: true,
        }
    }

    /// Host-driven active-session binding. While unbound, this chooses the
    /// session that the first frame must belong to; after a session is bound,
    /// binding a different session is rejected. Re-binding the same session is
    /// idempotent. Use [`Self::reset_session`] to deliberately switch sessions
    /// (new game or explicit re-entry of a saved compatible session).
    pub fn bind_session(&mut self, session: SessionId) -> Result<(), CursorError> {
        match self.active_session {
            Some(active) if active == session => Ok(()),
            Some(active) => Err(CursorError::SessionAlreadyBound {
                active,
                requested: session,
            }),
            None => {
                self.active_session = Some(session);
                Ok(())
            }
        }
    }

    /// Host-driven explicit session reset/switch. This is the only operation
    /// that replaces the active session: it clears accepted projection state,
    /// the snapshot/generation fence and the last owner handle, binds `session`,
    /// and requires a keyframe. It supports starting a new game and explicitly
    /// re-entering a saved compatible session (resumable saves preserve their
    /// saved session and generation). A renderer-local reset must not call this.
    pub fn reset_session(&mut self, session: SessionId) {
        self.active_session = Some(session);
        self.fence = None;
        self.state = None;
        self.local_baseline = None;
        self.last_frame = None;
        self.needs_keyframe = true;
    }

    /// Host-driven resumable-load resume for a saved compatible session.
    ///
    /// This is the explicit load/restore entry point. It preserves the saved
    /// session and generation and installs the saved maximum snapshot
    /// boundary, tick and UI baseline, so:
    /// - pre-save or older frames (including pre-load deltas) are rejected;
    /// - a fresh complete keyframe at the saved sequence + 1 (or at sequence 1
    ///   only after an authoritative generation increase) is required and
    ///   accepted, proving no sequence-1 collision;
    /// - tick and UI revision cannot regress below the saved model values.
    ///
    /// It deliberately replaces any active session/fence (host-explicit load),
    /// discards local projection caches and latches `needs_keyframe`. It never
    /// changes authoritative generation (the controller owns that). Invalid UI
    /// schema leaves the cursor unchanged.
    pub fn resume_session(&mut self, boundary: ResumeBoundary) -> Result<(), CursorError> {
        // Complete validation (identity, non-zero sequence, keyframe shape,
        // UI/animations, sorted entities/ledger, high-water, live membership)
        // happens before any cursor field is mutated.
        let baseline = boundary.validated().map_err(resume_error)?;
        let state = PresentationState {
            entities: baseline.entities,
            ui: baseline.ui.clone(),
            used_slots: baseline.used_slots,
            max_used_slot: baseline.max_used_slot,
            snapshot: baseline.snapshot,
            tick: baseline.tick,
            digest: PayloadDigest::from_bytes([0u8; 32]),
        };
        self.active_session = Some(baseline.snapshot.session);
        self.fence = Some(AcceptedFence {
            snapshot: baseline.snapshot,
            digest: PayloadDigest::from_bytes([0u8; 32]),
            ui: baseline.ui,
            tick: baseline.tick,
            restored_boundary: true,
        });
        self.state = None;
        // Seed the complete live/tombstone/high-water baseline so the first
        // resumed keyframe is validated against it rather than starting a
        // fresh slot ledger.
        self.local_baseline = Some(state);
        self.last_frame = None;
        self.needs_keyframe = true;
        Ok(())
    }

    /// Resume from a complete publisher checkpoint produced before saving. The
    /// checkpoint validator (including cadence) runs before any cursor
    /// mutation, and the full baseline is installed in the cursor.
    pub fn resume_from_checkpoint(
        &mut self,
        checkpoint: &crate::publisher::PublisherCheckpoint,
    ) -> Result<(), CursorError> {
        let boundary = checkpoint.resume_boundary().map_err(resume_error)?;
        self.resume_session(boundary)
    }

    /// Renderer-local reset/context loss. It discards local projection caches
    /// and requires a keyframe, but it cannot change the bound session, the
    /// snapshot/generation/tick/UI fence, or authoritative generation. The
    /// prior validation baseline is retained for slot/tombstone checks. A
    /// same-session stale generation/sequence/tick/UI keyframe is still
    /// rejected.
    pub fn invalidate_local(&mut self) {
        if let Some(state) = self.state.take() {
            self.local_baseline = Some(state);
        }
        self.last_frame = None;
        self.needs_keyframe = true;
    }

    pub fn active_session(&self) -> Option<SessionId> {
        self.active_session
    }

    /// Snapshot fence retained even after renderer-local invalidation.
    pub fn fence_snapshot(&self) -> Option<SnapshotId> {
        self.fence.as_ref().map(|fence| fence.snapshot)
    }

    pub fn needs_keyframe(&self) -> bool {
        self.needs_keyframe
    }

    /// Currently applied snapshot, or `None` when local state is empty or
    /// invalidated. See [`Self::fence_snapshot`] for the retained monotonic
    /// fence.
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
    /// immutable owner handle and the events to deliver; on failure no part of
    /// the frame is applied and `needs_keyframe` is latched. A frame from a
    /// session other than the active session is rejected even if it is a
    /// self-contained keyframe.
    pub fn apply(&mut self, frame: Arc<PublishedFrame>) -> Result<ApplyReceipt, CursorError> {
        match self.apply_inner(frame) {
            Ok(receipt) => Ok(receipt),
            Err(error) => {
                self.needs_keyframe = true;
                Err(error)
            }
        }
    }

    fn commit_keyframe(
        &mut self,
        frame: Arc<PublishedFrame>,
        state: PresentationState,
    ) -> ApplyReceipt {
        if self.active_session.is_none() {
            self.active_session = Some(state.snapshot.session);
        }
        self.fence = Some(AcceptedFence {
            snapshot: state.snapshot,
            digest: state.digest,
            ui: state.ui.clone(),
            tick: state.tick,
            restored_boundary: false,
        });
        self.state = Some(state);
        self.local_baseline = None;
        self.last_frame = Some(frame.clone());
        self.needs_keyframe = false;
        ApplyReceipt {
            outcome: ApplyOutcome::KeyframeApplied,
            frame,
        }
    }

    fn commit_delta(&mut self, frame: Arc<PublishedFrame>) {
        if let Some(state) = self.state.as_ref() {
            self.fence = Some(AcceptedFence {
                snapshot: state.snapshot,
                digest: state.digest,
                ui: state.ui.clone(),
                tick: state.tick,
                restored_boundary: false,
            });
        }
        self.local_baseline = None;
        self.last_frame = Some(frame);
    }

    fn apply_inner(&mut self, frame: Arc<PublishedFrame>) -> Result<ApplyReceipt, CursorError> {
        let header = *frame.header();
        let is_keyframe = frame.is_keyframe();
        let snapshot = header.snapshot;
        let digest = frame.digest();

        validate_header_shape(&header, is_keyframe).map_err(CursorError::Protocol)?;

        // Active-session fence. An unbound cursor may bind through its first
        // keyframe; once bound, only host reset_session/resume_session can
        // switch sessions. Renderer-local invalidation never clears this.
        if let Some(active) = self.active_session {
            if snapshot.session != active {
                return Err(CursorError::WrongSession {
                    snapshot,
                    active_session: active,
                });
            }
        } else if !is_keyframe {
            return Err(CursorError::NeedsKeyframe);
        }

        if let Some(fence) = self.fence.clone() {
            let fence_snapshot = fence.snapshot;

            if snapshot.generation < fence_snapshot.generation {
                return Err(CursorError::StaleGeneration {
                    snapshot,
                    accepted_generation: fence_snapshot.generation,
                });
            }

            if let Some(state) = self.state.as_ref() {
                if snapshot.generation > fence_snapshot.generation {
                    if !is_keyframe {
                        return Err(CursorError::WrongGeneration {
                            snapshot,
                            accepted_generation: fence_snapshot.generation,
                        });
                    }
                    let FrameBody::Keyframe(keyframe) = frame.body() else {
                        unreachable!("is_keyframe checked");
                    };
                    // Cross-generation keyframe: tick and UI revision
                    // monotonicity are enforced against the same-session
                    // previous state; slots restart for the new generation.
                    let next_state = accept_keyframe(Some(state), &header, digest, keyframe)
                        .map_err(CursorError::Protocol)?;
                    return Ok(self.commit_keyframe(frame, next_state));
                }

                if snapshot.seq < fence_snapshot.seq {
                    return Err(CursorError::StaleFrame {
                        snapshot,
                        accepted: fence_snapshot,
                    });
                }
                if snapshot.seq == fence_snapshot.seq {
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

                if is_keyframe {
                    let FrameBody::Keyframe(keyframe) = frame.body() else {
                        unreachable!("is_keyframe checked");
                    };
                    let next_state = accept_keyframe(Some(state), &header, digest, keyframe)
                        .map_err(CursorError::Protocol)?;
                    return Ok(self.commit_keyframe(frame, next_state));
                }

                if self.needs_keyframe {
                    return Err(CursorError::NeedsKeyframe);
                }
                let FrameBody::Delta(delta) = frame.body() else {
                    unreachable!("is_keyframe checked");
                };
                {
                    let state_ref = self.state.as_ref().expect("state checked");
                    validate_delta(state_ref, &header, delta).map_err(CursorError::Protocol)?;
                }
                let state_mut = self.state.as_mut().expect("state checked");
                apply_validated_delta(state_mut, &header, digest, delta);
                self.commit_delta(frame.clone());
                return Ok(ApplyReceipt {
                    outcome: ApplyOutcome::DeltaApplied,
                    frame,
                });
            }

            // No applied local state, but a fence exists. This is either a
            // renderer-local invalidation (validation baseline retained) or a
            // host resume boundary (baseline absent, tick/UI boundary checked).
            if snapshot.generation > fence_snapshot.generation {
                if !is_keyframe {
                    return Err(CursorError::WrongGeneration {
                        snapshot,
                        accepted_generation: fence_snapshot.generation,
                    });
                }
                let FrameBody::Keyframe(keyframe) = frame.body() else {
                    unreachable!("is_keyframe checked");
                };
                match self.local_baseline.as_ref() {
                    Some(baseline) => {
                        let next_state = accept_keyframe(Some(baseline), &header, digest, keyframe)
                            .map_err(CursorError::Protocol)?;
                        return Ok(self.commit_keyframe(frame, next_state));
                    }
                    None => {
                        validate_keyframe_against_fence(&fence, &header, keyframe)
                            .map_err(CursorError::Protocol)?;
                        let next_state = accept_keyframe_with_lineage(
                            None,
                            Some((fence.snapshot, &fence.ui)),
                            &header,
                            digest,
                            keyframe,
                        )
                        .map_err(CursorError::Protocol)?;
                        return Ok(self.commit_keyframe(frame, next_state));
                    }
                }
            }

            // Same generation as fence without applied local state.
            if fence.restored_boundary && snapshot.seq <= fence_snapshot.seq {
                // Pre-save frames, including deltas at the resume boundary, can
                // never restore or overwrite resumed presentation state.
                return Err(CursorError::StaleFrame {
                    snapshot,
                    accepted: fence_snapshot,
                });
            }
            if snapshot.seq < fence_snapshot.seq {
                return Err(CursorError::StaleFrame {
                    snapshot,
                    accepted: fence_snapshot,
                });
            }
            if snapshot.seq == fence_snapshot.seq {
                if digest != fence.digest {
                    return Err(CursorError::ConflictingReplay {
                        snapshot,
                        expected: fence.digest,
                        actual: digest,
                    });
                }
                if !is_keyframe {
                    return Err(CursorError::NeedsKeyframe);
                }
                // Exact replay of the accepted keyframe after renderer-local
                // invalidation: restore local state from the retained
                // validation baseline without re-delivering cosmetic events.
                // Digest equality proves this is the same whole payload as the
                // accepted frame (a delta accepted last has a different
                // body-tagged digest and cannot match this keyframe).
                if let Some(baseline) = self.local_baseline.take() {
                    self.state = Some(baseline);
                    self.last_frame = Some(frame.clone());
                    self.needs_keyframe = false;
                    return Ok(ApplyReceipt {
                        outcome: ApplyOutcome::IdempotentReplay,
                        frame,
                    });
                }
                return Err(CursorError::NeedsKeyframe);
            }

            // snapshot.seq > fence_snapshot.seq without local state.
            if !is_keyframe {
                return Err(CursorError::NeedsKeyframe);
            }
            let FrameBody::Keyframe(keyframe) = frame.body() else {
                unreachable!("is_keyframe checked");
            };
            match self.local_baseline.as_ref() {
                Some(baseline) => {
                    let next_state = accept_keyframe(Some(baseline), &header, digest, keyframe)
                        .map_err(CursorError::Protocol)?;
                    return Ok(self.commit_keyframe(frame, next_state));
                }
                None => {
                    validate_keyframe_against_fence(&fence, &header, keyframe)
                        .map_err(CursorError::Protocol)?;
                    let next_state = accept_keyframe_with_lineage(
                        None,
                        Some((fence.snapshot, &fence.ui)),
                        &header,
                        digest,
                        keyframe,
                    )
                    .map_err(CursorError::Protocol)?;
                    return Ok(self.commit_keyframe(frame, next_state));
                }
            }
        }

        // Unbound first frame or host reset_session/new session: require a
        // self-contained keyframe.
        if !is_keyframe {
            return Err(CursorError::NeedsKeyframe);
        }
        let FrameBody::Keyframe(keyframe) = frame.body() else {
            unreachable!("is_keyframe checked");
        };
        let next_state =
            accept_keyframe(None, &header, digest, keyframe).map_err(CursorError::Protocol)?;
        Ok(self.commit_keyframe(frame, next_state))
    }
}

fn validate_keyframe_against_fence(
    fence: &AcceptedFence,
    header: &FrameHeader,
    keyframe: &Keyframe,
) -> Result<(), ProtocolError> {
    // Structural keyframe validation (UI schema, Normal offer DTO/identity
    // revision, same session/generation and bounded inner seq/tick) runs before
    // the state-dependent fence checks; accept_keyframe(None/lineage) repeats
    // the same shape validation.
    validate_keyframe_shape(header, keyframe)?;
    // A fence-only recovery has no applied local state, but the retained fence
    // UI is the prior accepted complete snapshot: an embedded Normal offer must
    // be exactly current-bound to this keyframe or exactly equal to that prior
    // accepted UI in the same session/generation. No inherited alias from a
    // different generation, older hand, epoch or tampered payload can pass.
    validate_normal_offer_keyframe_lineage(
        header,
        &keyframe.ui,
        Some((fence.snapshot, &fence.ui)),
    )?;
    if header.tick.0 < fence.tick.0 {
        return Err(ProtocolError::TickRegression {
            previous: fence.tick.0,
            incoming: header.tick.0,
        });
    }
    if keyframe.ui.revision < fence.ui.revision {
        return Err(ProtocolError::UiRevisionRegressed {
            previous: fence.ui.revision,
            incoming: keyframe.ui.revision,
        });
    }
    // Semantic screen equality: same Normal offer hand (even rebound identity)
    // is not a visible change and must keep the exact revision; other screens
    // compare strictly.
    if !keyframe.ui.screen.semantic_eq(&fence.ui.screen) {
        if keyframe.ui.revision <= fence.ui.revision {
            return Err(ProtocolError::UiRevisionNotIncreased {
                previous: fence.ui.revision,
                incoming: keyframe.ui.revision,
            });
        }
    } else if keyframe.ui.revision != fence.ui.revision {
        return Err(ProtocolError::UiRevisionWithoutScreenChange {
            previous: fence.ui.revision,
            incoming: keyframe.ui.revision,
        });
    }
    Ok(())
}
