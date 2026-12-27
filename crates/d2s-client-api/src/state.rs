//! Internal presentation-state validation and application.
//!
//! Validation is side-effect free. Only after every structural and semantic
//! invariant passes do callers mutate their own presentation state.

use std::collections::{BTreeMap, BTreeSet};

use crate::digest::PayloadDigest;
use crate::frame::{
    Delta, FrameHeader, Keyframe, ProtocolError, validate_delta_shape, validate_header_shape,
    validate_keyframe_shape, validate_normal_offer_keyframe_lineage,
};
use crate::ids::{PresentationEntityId, SnapshotId, Tick};
use crate::ui::UiSnapshot;

#[derive(Clone, Debug)]
pub(crate) struct PresentationState {
    pub entities: BTreeMap<u32, crate::entity::PresentationEntity>,
    pub ui: UiSnapshot,
    pub used_slots: BTreeSet<u32>,
    pub max_used_slot: Option<u32>,
    pub snapshot: SnapshotId,
    pub tick: Tick,
    pub digest: PayloadDigest,
}

impl PresentationState {
    pub(crate) fn entity(
        &self,
        id: PresentationEntityId,
    ) -> Option<&crate::entity::PresentationEntity> {
        self.entities.get(&id.slot).filter(|entity| entity.id == id)
    }
}

/// Validate a keyframe against the previously accepted presentation state (if
/// any) and build the complete next state. Nothing is mutated on failure.
///
/// `previous` supplies both the monotonic tick/UI baseline and the prior
/// accepted complete UI snapshot for exact Normal-offer inheritance. With no
/// previous accepted state (fresh/reset) an embedded Normal offer must be
/// exactly current-bound to this keyframe header/UI revision.
pub(crate) fn accept_keyframe(
    previous: Option<&PresentationState>,
    header: &FrameHeader,
    digest: PayloadDigest,
    keyframe: &Keyframe,
) -> Result<PresentationState, ProtocolError> {
    let accepted_prior = previous.map(|state| (state.snapshot, &state.ui));
    accept_keyframe_with_lineage(previous, accepted_prior, header, digest, keyframe)
}

/// Keyframe acceptance with an explicit prior accepted complete UI snapshot for
/// Normal-offer inheritance. Fence-only cursor paths pass the retained fence UI
/// here while `previous` is `None`; the exact same lineage rule applies:
/// current-bound keyframe identity or an exact copy of the prior accepted
/// complete UI snapshot in the same session/generation. Nothing is mutated on
/// failure.
pub(crate) fn accept_keyframe_with_lineage(
    previous: Option<&PresentationState>,
    accepted_prior: Option<(SnapshotId, &UiSnapshot)>,
    header: &FrameHeader,
    digest: PayloadDigest,
    keyframe: &Keyframe,
) -> Result<PresentationState, ProtocolError> {
    validate_header_shape(header, true)?;
    validate_keyframe_shape(header, keyframe)?;
    validate_normal_offer_keyframe_lineage(header, &keyframe.ui, accepted_prior)?;

    // Stream-level monotonicity is per session, not per presentation
    // generation: an authoritative generation increase restarts snapshot
    // sequence numbering and slot allocation, but simulation tick and model UI
    // revision must not regress to 0 for an already-running session.
    let prior_same_session =
        previous.filter(|state| state.snapshot.session == header.snapshot.session);
    let prior_stream =
        prior_same_session.filter(|state| state.snapshot.generation == header.snapshot.generation);

    if let Some(prior) = prior_same_session {
        if header.tick.0 < prior.tick.0 {
            return Err(ProtocolError::TickRegression {
                previous: prior.tick.0,
                incoming: header.tick.0,
            });
        }
        if keyframe.ui.revision < prior.ui.revision {
            return Err(ProtocolError::UiRevisionRegressed {
                previous: prior.ui.revision,
                incoming: keyframe.ui.revision,
            });
        }
        // UI revision continuity uses semantic screen equality: a NormalOffer
        // with the same immutable hand (even when freshly rebound to a new
        // identity sequence/tick) is the same visible screen and must keep the
        // exact revision. Every other screen compares strictly.
        if !keyframe.ui.screen.semantic_eq(&prior.ui.screen) {
            if keyframe.ui.revision <= prior.ui.revision {
                return Err(ProtocolError::UiRevisionNotIncreased {
                    previous: prior.ui.revision,
                    incoming: keyframe.ui.revision,
                });
            }
        } else if keyframe.ui.revision != prior.ui.revision {
            return Err(ProtocolError::UiRevisionWithoutScreenChange {
                previous: prior.ui.revision,
                incoming: keyframe.ui.revision,
            });
        }
    }

    if let Some(prior) = prior_stream {
        let mut max_slot = prior.max_used_slot;
        for entity in &keyframe.entities {
            let slot = entity.id.slot;
            if prior.used_slots.contains(&slot) {
                if !prior.entities.contains_key(&slot) {
                    return Err(ProtocolError::RetiredSlotResurrected { slot });
                }
            } else {
                if let Some(max_seen) = max_slot
                    && slot <= max_seen
                {
                    return Err(ProtocolError::NonMonotonicSlotAllocation { slot, max_seen });
                }
                max_slot = Some(max_slot.map_or(slot, |current| current.max(slot)));
            }
        }
    }

    let mut entities = BTreeMap::new();
    let mut used_slots = BTreeSet::new();
    let mut max_used_slot = None;
    if let Some(prior) = prior_stream {
        used_slots = prior.used_slots.clone();
        max_used_slot = prior.max_used_slot;
    }
    for entity in &keyframe.entities {
        let slot = entity.id.slot;
        used_slots.insert(slot);
        max_used_slot = Some(max_used_slot.map_or(slot, |current| current.max(slot)));
        entities.insert(slot, entity.clone());
    }

    Ok(PresentationState {
        entities,
        ui: keyframe.ui.clone(),
        used_slots,
        max_used_slot,
        snapshot: header.snapshot,
        tick: header.tick,
        digest,
    })
}

/// Validate every invariant of a delta against the current presentation state.
/// This function never mutates `current`.
pub(crate) fn validate_delta(
    current: &PresentationState,
    header: &FrameHeader,
    delta: &Delta,
) -> Result<(), ProtocolError> {
    validate_header_shape(header, false)?;
    validate_delta_shape(header, delta)?;

    let base = header.base.ok_or(ProtocolError::DeltaWithoutBase)?;
    if base != current.snapshot {
        return Err(ProtocolError::BaseNotAccepted {
            base,
            accepted: current.snapshot,
        });
    }
    if header.tick.0 < current.tick.0 {
        return Err(ProtocolError::TickRegression {
            previous: current.tick.0,
            incoming: header.tick.0,
        });
    }

    if let Some(ui) = &delta.ui {
        if ui.revision <= current.ui.revision {
            return Err(ProtocolError::UiRevisionNotIncreased {
                previous: current.ui.revision,
                incoming: ui.revision,
            });
        }
        if ui.screen.semantic_eq(&current.ui.screen) {
            return Err(ProtocolError::UiUnchangedInDelta {
                revision: ui.revision,
            });
        }
    }

    let mut max_slot = current.max_used_slot;
    for spawn in &delta.spawns {
        let slot = spawn.id.slot;
        if current.entities.contains_key(&slot) {
            return Err(ProtocolError::EntityAlreadyExists { id: spawn.id });
        }
        if current.used_slots.contains(&slot) {
            return Err(ProtocolError::SlotReused { slot });
        }
        if let Some(max_seen) = max_slot
            && slot <= max_seen
        {
            return Err(ProtocolError::NonMonotonicSlotAllocation { slot, max_seen });
        }
        max_slot = Some(max_slot.map_or(slot, |current| current.max(slot)));
    }

    for update in &delta.updates {
        if !current.entities.contains_key(&update.id.slot) {
            return Err(ProtocolError::UnknownEntity { id: update.id });
        }
    }

    for retired in &delta.retired {
        if !current.entities.contains_key(&retired.slot) {
            return Err(ProtocolError::UnknownEntity { id: *retired });
        }
    }

    Ok(())
}

/// Apply an already-validated delta to `current`, in protocol order:
/// retire -> spawn -> updates -> UI. Cosmetic events remain in the frame for
/// presentation consumers and never enter authoritative/presentation state.
pub(crate) fn apply_validated_delta(
    current: &mut PresentationState,
    header: &FrameHeader,
    digest: PayloadDigest,
    delta: &Delta,
) {
    for retired in &delta.retired {
        current.entities.remove(&retired.slot);
    }
    for spawn in &delta.spawns {
        let slot = spawn.id.slot;
        current.used_slots.insert(slot);
        current.max_used_slot = Some(
            current
                .max_used_slot
                .map_or(slot, |previous| previous.max(slot)),
        );
        current.entities.insert(slot, spawn.clone());
    }
    for update in &delta.updates {
        if let Some(entity) = current.entities.get_mut(&update.id.slot) {
            if let Some(position) = update.position {
                entity.position = position;
            }
            if let Some(facing) = update.facing {
                entity.facing = facing;
            }
            if let Some(animation) = update.animation {
                // A missing facet leaves the prior exact Known/Unavailable/
                // TimedAttack state untouched; explicit Some(..) is real state.
                entity.animation = animation;
            }
            if let Some(appearance) = update.appearance {
                entity.appearance = appearance;
            }
        }
    }
    if let Some(ui) = &delta.ui {
        current.ui = ui.clone();
    }
    current.snapshot = header.snapshot;
    current.tick = header.tick;
    current.digest = digest;
}
