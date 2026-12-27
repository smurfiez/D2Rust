//! Read-only projection adapters with transactional publication.
//!
//! A host adapter owns the authoritative controller and presents only a
//! read-only view implementing [`ReadOnlyProjectionView`]. The adapter maps
//! stable model entity keys to fresh monotonic presentation slots and produces
//! complete keyframes or canonical deltas. It never sees or exposes mutable
//! simulation state.
//!
//! Reconciliation is staged and committed only after the paired
//! [`FramePublisher`] accepts the publication. A rejected publication leaves
//! both the adapter baseline (including UI revision and slot allocation) and
//! the publisher history unchanged, so retrying the same view at a valid tick
//! publishes the same movement/UI/events. There is no public mutating
//! "reconcile only" step that could advance the baseline before acceptance.
//!
//! Reconciliation forwards each entity's typed [`crate::ClientAnimation`]
//! availability verbatim (`Known` semantic state, explicit `Unavailable`
//! reason, or exact source-timed `TimedAttack` metadata). It never substitutes
//! an idle or tick-rounded default for missing source animation facts, and
//! typed availability transitions are ordinary deterministic state changes in
//! keyframes/deltas with unchanged slot/generation identity.

use core::fmt;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::entity::{
    AnimError, Appearance, ClientAnimation, EntityUpdate, PresentationEntity, PresentationEvent,
};
use crate::frame::{Delta, Keyframe, ProtocolError, PublishedFrame, validate_ui_snapshot};
use crate::geometry::{Facing, Position};
use crate::ids::{EntityIdError, GenerationId, PresentationEntityId, SlotAllocator, Tick};
use crate::publisher::{FramePublisher, PublishError, PublisherCheckpoint};
use crate::ui::{UI_SCHEMA_VERSION, UiSchemaError, UiScreen, UiSnapshot};

/// Projection data for one authoritative entity, derived read-only from the
/// model/simulator view.
///
/// `animation` is the typed [`ClientAnimation`] availability contract: a known
/// semantic state, an explicit unavailable reason, or exact source-timed attack
/// metadata. Reconciliation forwards it verbatim and never substitutes an idle
/// or tick-rounded default for missing source animation facts.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ProjectedEntity {
    pub visual: crate::entity::VisualId,
    pub variant: u16,
    pub position: Position,
    pub facing: Facing,
    pub animation: ClientAnimation,
}

impl ProjectedEntity {
    pub fn appearance(self) -> Appearance {
        Appearance::new(self.visual, self.variant)
    }

    pub fn validate(self) -> Result<(), AnimError> {
        self.animation.validate()
    }
}

/// Read-only source view consumed by [`ProjectionAdapter`].
///
/// The source is visited read-only on each publication attempt. The adapter
/// sorts by `Key` for deterministic slot allocation and output order; duplicate
/// keys are rejected. Implementations are host-side wrappers over a read-only
/// model/simulator facade, never a mutable `Game` controller.
///
/// `Key` must be a stable authoritative entity identity: replacing an entity
/// must remove its old key (so the next spawn receives a fresh presentation
/// slot) rather than silently reusing a key for a different entity.
///
/// `visit_cosmetic_events` supplies source-ordered cosmetic events admitted
/// with this publication. It must be a read-only, repeatable view of the host's
/// pending events; the adapter does not drain or mutate the source. The host
/// clears its event source only after `reconcile_and_publish` /
/// `resync_and_publish` returns `Ok`, so a failed publication retries with the
/// same events and never discards them.
pub trait ReadOnlyProjectionView {
    type Key: Copy + Ord;

    fn visit_entities(&self, visit: &mut dyn FnMut(Self::Key, ProjectedEntity));
    fn ui_snapshot(&self) -> UiSnapshot;
    fn visit_cosmetic_events(&self, _visit: &mut dyn FnMut(PresentationEvent)) {}
}

/// Internal staged projection output. Publication returns the sealed frame;
/// no public reconcile-only step commits adapter baseline state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ProjectionOutput {
    Keyframe(Keyframe),
    Delta(Delta),
}

/// Projection adapter errors. The adapter never emits guessed mechanics.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProjectionError {
    DuplicateSourceKey,
    InvalidAnimation,
    UiSchema(UiSchemaError),
    /// Complete UI snapshot validation failed inside an embedded Normal offer
    /// screen (checked DTO frame invariants, identity UI revision agreement or
    /// identity generation). Boxed so projection errors stay compact.
    NormalOffer(Box<ProtocolError>),
    UiRevisionRegressed {
        previous: u64,
        incoming: u64,
    },
    UiRevisionNotIncreased {
        previous: u64,
        incoming: u64,
    },
    UiRevisionWithoutScreenChange {
        previous: u64,
        incoming: u64,
    },
    GenerationNotIncreasing {
        current: GenerationId,
        requested: GenerationId,
    },
    EntityId(EntityIdError),
    InvalidCheckpoint {
        reason: &'static str,
    },
}

impl fmt::Display for ProjectionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DuplicateSourceKey => write!(f, "duplicate authoritative entity key"),
            Self::InvalidAnimation => write!(f, "projected entity has invalid animation"),
            Self::UiSchema(error) => write!(f, "{error}"),
            Self::NormalOffer(error) => write!(f, "invalid embedded Normal offer UI: {error}"),
            Self::UiRevisionRegressed { previous, incoming } => {
                write!(f, "UI revision regressed from {previous} to {incoming}")
            }
            Self::UiRevisionNotIncreased { previous, incoming } => write!(
                f,
                "UI screen changed with revision {incoming} not greater than {previous}"
            ),
            Self::UiRevisionWithoutScreenChange { previous, incoming } => write!(
                f,
                "UI revision changed from {previous} to {incoming} without a screen change"
            ),
            Self::GenerationNotIncreasing { current, requested } => write!(
                f,
                "projection generation must increase from {} to {}",
                current.0, requested.0
            ),
            Self::EntityId(error) => write!(f, "{error}"),
            Self::InvalidCheckpoint { reason } => {
                write!(f, "invalid projection checkpoint: {reason}")
            }
        }
    }
}

impl std::error::Error for ProjectionError {}

/// Errors from a transactional projection publication. On any error the
/// adapter baseline and the publisher are unchanged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProjectionPublishError {
    Projection(ProjectionError),
    Publish(PublishError),
    /// Adapter and publisher must be reset to the same authoritative generation
    /// before publishing.
    GenerationMismatch {
        adapter: GenerationId,
        publisher: GenerationId,
    },
}

impl fmt::Display for ProjectionPublishError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Projection(error) => write!(f, "{error}"),
            Self::Publish(error) => write!(f, "{error}"),
            Self::GenerationMismatch { adapter, publisher } => write!(
                f,
                "projection adapter generation {} does not match publisher generation {}",
                adapter.0, publisher.0
            ),
        }
    }
}

impl std::error::Error for ProjectionPublishError {}

impl From<ProjectionError> for ProjectionPublishError {
    fn from(error: ProjectionError) -> Self {
        Self::Projection(error)
    }
}

impl From<PublishError> for ProjectionPublishError {
    fn from(error: PublishError) -> Self {
        Self::Publish(error)
    }
}

/// Persisted presentation mapping/allocator checkpoint for resumable loads.
///
/// The host stores this with its save alongside the publisher checkpoint. It
/// preserves stable live key-to-presentation-ID mappings, the slot allocator
/// high-water mark (so retired slots are never reallocated in the same
/// generation), current presentation entity values and the last UI snapshot so
/// resumed projection continues the existing generation without alias or UI
/// revision regression.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectionCheckpoint<K: Copy + Ord> {
    pub generation: GenerationId,
    pub initialized: bool,
    /// Next presentation slot high-water mark (must exceed every used slot).
    pub next_slot: u64,
    /// Stable live authoritative key mappings, sorted by key.
    pub live: Vec<(K, PresentationEntityId)>,
    /// Current presentation entity values for every live id, sorted by slot.
    pub presentation: Vec<PresentationEntity>,
    pub last_ui: Option<UiSnapshot>,
}

/// Normalized projection checkpoint after complete validation. Shared by
/// [`ProjectionAdapter::restore`], combined resume construction and cursor
/// resume validation.
#[derive(Clone, Debug)]
pub(crate) struct ValidatedProjectionCheckpoint<K: Copy + Ord> {
    pub(crate) generation: GenerationId,
    pub(crate) initialized: bool,
    pub(crate) next_slot: u64,
    pub(crate) live: BTreeMap<K, PresentationEntityId>,
    pub(crate) presentation: BTreeMap<u32, PresentationEntity>,
    pub(crate) last_ui: Option<UiSnapshot>,
}

impl<K: Copy + Ord> ProjectionCheckpoint<K> {
    /// Validate every mapping, slot, UI, animation and ordering invariant.
    /// Nothing is mutated; every restore/resume consumer shares this validator.
    pub fn validate(&self) -> Result<(), ProjectionError> {
        self.validated().map(|_| ())
    }

    pub(crate) fn validated(&self) -> Result<ValidatedProjectionCheckpoint<K>, ProjectionError> {
        const MAX_NEXT_SLOT: u64 = u32::MAX as u64 + 1;
        if self.next_slot > MAX_NEXT_SLOT {
            return Err(ProjectionError::InvalidCheckpoint {
                reason: "next_slot exceeds the addressable slot space",
            });
        }
        let mut live = BTreeMap::new();
        let mut previous_key: Option<K> = None;
        for (key, id) in &self.live {
            let key = *key;
            let id = *id;
            if let Some(previous) = previous_key {
                if key == previous {
                    return Err(ProjectionError::InvalidCheckpoint {
                        reason: "duplicate live authoritative key",
                    });
                }
                if key < previous {
                    return Err(ProjectionError::InvalidCheckpoint {
                        reason: "live mappings must be strictly sorted by authoritative key",
                    });
                }
            }
            previous_key = Some(key);
            if id.generation != self.generation {
                return Err(ProjectionError::InvalidCheckpoint {
                    reason: "live presentation id generation does not match checkpoint",
                });
            }
            if u64::from(id.slot) >= self.next_slot {
                return Err(ProjectionError::InvalidCheckpoint {
                    reason: "live slot is not below allocator high-water mark",
                });
            }
            live.insert(key, id);
        }

        let mut presentation = BTreeMap::new();
        let mut previous_slot: Option<u32> = None;
        for entity in &self.presentation {
            let slot = entity.id.slot;
            if let Some(previous) = previous_slot {
                if slot == previous {
                    return Err(ProjectionError::InvalidCheckpoint {
                        reason: "duplicate presentation entity slot",
                    });
                }
                if slot < previous {
                    return Err(ProjectionError::InvalidCheckpoint {
                        reason: "presentation entities must be strictly sorted by slot",
                    });
                }
            }
            previous_slot = Some(slot);
            if entity.id.generation != self.generation {
                return Err(ProjectionError::InvalidCheckpoint {
                    reason: "presentation entity generation does not match checkpoint",
                });
            }
            if u64::from(slot) >= self.next_slot {
                return Err(ProjectionError::InvalidCheckpoint {
                    reason: "presentation slot is not below allocator high-water mark",
                });
            }
            entity
                .validate()
                .map_err(|_| ProjectionError::InvalidAnimation)?;
            presentation.insert(slot, entity.clone());
        }

        let live_slots: BTreeSet<u32> = live.values().map(|id| id.slot).collect();
        if live_slots.len() != live.len() {
            return Err(ProjectionError::InvalidCheckpoint {
                reason: "two live keys map to the same presentation slot",
            });
        }
        if live_slots != presentation.keys().copied().collect::<BTreeSet<u32>>() {
            return Err(ProjectionError::InvalidCheckpoint {
                reason: "live mappings and presentation entities disagree",
            });
        }
        // The live id must name the exact presentation entity it maps to
        // (including its generation), not just a matching slot.
        for id in live.values() {
            match presentation.get(&id.slot) {
                Some(entity) if entity.id == *id => {}
                Some(_) => {
                    return Err(ProjectionError::InvalidCheckpoint {
                        reason: "live mapping id does not match presentation entity id",
                    });
                }
                None => {
                    return Err(ProjectionError::InvalidCheckpoint {
                        reason: "live mappings and presentation entities disagree",
                    });
                }
            }
        }

        if self.initialized {
            let Some(ui) = self.last_ui.clone() else {
                return Err(ProjectionError::InvalidCheckpoint {
                    reason: "initialized checkpoint requires last UI snapshot",
                });
            };
            validate_projection_ui_snapshot(&ui)?;
            if let UiScreen::NormalOffer(frame) = &ui.screen
                && frame.identity().generation() != self.generation
            {
                return Err(ProjectionError::InvalidCheckpoint {
                    reason: "normal offer identity generation does not match projection checkpoint generation",
                });
            }
            Ok(ValidatedProjectionCheckpoint {
                generation: self.generation,
                initialized: true,
                next_slot: self.next_slot,
                live,
                presentation,
                last_ui: Some(ui),
            })
        } else {
            if !live.is_empty() || !presentation.is_empty() || self.last_ui.is_some() {
                return Err(ProjectionError::InvalidCheckpoint {
                    reason: "uninitialized checkpoint must have no live state, UI or entities",
                });
            }
            Ok(ValidatedProjectionCheckpoint {
                generation: self.generation,
                initialized: false,
                next_slot: self.next_slot,
                live,
                presentation,
                last_ui: None,
            })
        }
    }
}

/// Validate a complete UI snapshot for projection checkpoint/reconciliation:
/// schema errors keep the existing [`ProjectionError::UiSchema`], while an
/// embedded Normal offer's checked DTO/identity failures surface typed as
/// [`ProjectionError::NormalOffer`].
fn validate_projection_ui_snapshot(ui: &UiSnapshot) -> Result<(), ProjectionError> {
    match validate_ui_snapshot(ui) {
        Ok(()) => Ok(()),
        Err(ProtocolError::UnsupportedUiSchema { found, expected }) => {
            Err(ProjectionError::UiSchema(UiSchemaError { found, expected }))
        }
        Err(error) => Err(ProjectionError::NormalOffer(Box::new(error))),
    }
}

/// Errors constructing or restoring a combined presentation resume checkpoint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PresentationResumeError {
    Publisher(PublishError),
    Projection(ProjectionError),
    /// Applying a validated combined checkpoint to a cursor failed before any
    /// cursor mutation.
    Cursor(crate::cursor::CursorError),
    /// Publisher and projection checkpoints do not describe the same last
    /// accepted presentation state; restore is explicitly refused.
    Mismatch {
        reason: &'static str,
    },
}

impl fmt::Display for PresentationResumeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Publisher(error) => write!(f, "{error}"),
            Self::Projection(error) => write!(f, "{error}"),
            Self::Cursor(error) => write!(f, "{error}"),
            Self::Mismatch { reason } => write!(f, "presentation checkpoints disagree: {reason}"),
        }
    }
}

impl std::error::Error for PresentationResumeError {}

impl From<PublishError> for PresentationResumeError {
    fn from(error: PublishError) -> Self {
        Self::Publisher(error)
    }
}

impl From<ProjectionError> for PresentationResumeError {
    fn from(error: ProjectionError) -> Self {
        Self::Projection(error)
    }
}

impl From<crate::cursor::CursorError> for PresentationResumeError {
    fn from(error: crate::cursor::CursorError) -> Self {
        Self::Cursor(error)
    }
}

/// Combined presentation resume checkpoint saved with an authoritative save
/// that preserves `SessionId` and `GenerationId`.
///
/// Construction cross-validates that the publisher and projection checkpoints
/// describe the same last accepted publication (same generation, matching UI
/// and live presentation entities, matching tombstone/high-water ledger). A
/// mismatched or tampered checkpoint is explicitly refused. Restoring yields a
/// paired [`FramePublisher`] and [`ProjectionAdapter`] that continue at
/// `publisher.snapshot.seq + 1` with a required complete keyframe and no slot
/// alias/reuse; a new [`crate::FrameCursor`] resumes from the same publisher
/// checkpoint via [`Self::resume_cursor`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresentationResumeCheckpoint<K: Copy + Ord> {
    pub publisher: PublisherCheckpoint,
    pub projection: ProjectionCheckpoint<K>,
}

impl<K: Copy + Ord> PresentationResumeCheckpoint<K> {
    /// Cross-validate and bundle checkpoints captured from a publisher and its
    /// paired projection adapter after the same successful publication.
    ///
    /// Both full validators run first (identity, non-zero sequence, keyframe
    /// shape, UI/animations, sorted live/entity/ledger fields, allocator high
    /// water, live-presentation agreement), then cross validation. Tampered or
    /// malformed checkpoints are rejected explicitly rather than partially
    /// applied. A legitimate empty initial keyframe (initialized projection with
    /// empty live/presentation maps, empty publisher entity/used ledgers and
    /// `next_slot == 0`) is valid.
    pub fn new(
        publisher: PublisherCheckpoint,
        projection: ProjectionCheckpoint<K>,
    ) -> Result<Self, PresentationResumeError> {
        let validated_publisher = publisher
            .validated()
            .map_err(PresentationResumeError::Publisher)?;
        let validated_projection = projection
            .validated()
            .map_err(PresentationResumeError::Projection)?;
        let baseline = &validated_publisher.baseline;

        if validated_projection.generation != baseline.generation {
            return Err(PresentationResumeError::Mismatch {
                reason: "generation differs between publisher and projection checkpoints",
            });
        }
        if !validated_projection.initialized {
            return Err(PresentationResumeError::Mismatch {
                reason: "resume checkpoint requires an initialized projection",
            });
        }
        if validated_projection.last_ui.as_ref() != Some(&baseline.ui) {
            return Err(PresentationResumeError::Mismatch {
                reason: "projection UI does not match publisher UI",
            });
        }
        let expected_next_slot = baseline.max_used_slot.map_or(0, |slot| u64::from(slot) + 1);
        if validated_projection.next_slot != expected_next_slot {
            return Err(PresentationResumeError::Mismatch {
                reason: "projection slot high-water mark does not match publisher tombstone ledger",
            });
        }
        if validated_projection.presentation != baseline.entities {
            return Err(PresentationResumeError::Mismatch {
                reason: "projection presentation entities do not match publisher entities",
            });
        }
        let live_slots: BTreeSet<u32> = validated_projection
            .live
            .values()
            .map(|id| id.slot)
            .collect();
        let publisher_live_slots: BTreeSet<u32> = baseline.entities.keys().copied().collect();
        if live_slots != publisher_live_slots {
            return Err(PresentationResumeError::Mismatch {
                reason: "projection live mappings do not match publisher live entities",
            });
        }
        Ok(Self {
            publisher,
            projection,
        })
    }

    /// Re-run the complete publisher, projection and cross validation on this
    /// checkpoint pair without mutating anything.
    pub fn validate(&self) -> Result<(), PresentationResumeError> {
        Self::new(self.publisher.clone(), self.projection.clone()).map(|_| ())
    }

    /// Resume a cursor from the saved publication boundary after re-running
    /// complete combined validation. Validation and cursor-boundary application
    /// errors propagate before any cursor state/session/baseline mutation.
    pub fn resume_cursor(
        &self,
        cursor: &mut crate::cursor::FrameCursor,
    ) -> Result<(), PresentationResumeError> {
        let validated = Self::new(self.publisher.clone(), self.projection.clone())?;
        let boundary = validated
            .publisher
            .resume_boundary()
            .map_err(PresentationResumeError::Publisher)?;
        cursor
            .resume_session(boundary)
            .map_err(PresentationResumeError::Cursor)
    }

    /// Restore the paired publisher and projection adapter at the saved
    /// boundary. Both restore validation and cross-validation are enforced.
    pub fn restore(
        self,
        capacity: usize,
    ) -> Result<(FramePublisher, ProjectionAdapter<K>), PresentationResumeError> {
        // Re-run complete validation in case public fields were changed after
        // construction.
        let check = Self::new(self.publisher.clone(), self.projection.clone())?;
        let publisher = FramePublisher::restore(check.publisher, capacity)?;
        let adapter = ProjectionAdapter::restore(check.projection)?;
        Ok((publisher, adapter))
    }
}

/// Stateful read-only projection adapter with monotonic slot allocation.
#[derive(Clone, Debug)]
pub struct ProjectionAdapter<K: Copy + Ord> {
    generation: GenerationId,
    allocator: SlotAllocator,
    live: BTreeMap<K, PresentationEntityId>,
    presentation: BTreeMap<u32, PresentationEntity>,
    last_ui: Option<UiSnapshot>,
    initialized: bool,
}

impl<K: Copy + Ord> ProjectionAdapter<K> {
    /// Fresh projection adapter starting its slot allocator at 0. For a resumed
    /// session preserving its generation and live mappings, use
    /// [`Self::restore`] with the saved [`ProjectionCheckpoint`] instead.
    pub fn new(generation: GenerationId) -> Self {
        Self {
            generation,
            allocator: SlotAllocator::new(generation),
            live: BTreeMap::new(),
            presentation: BTreeMap::new(),
            last_ui: None,
            initialized: false,
        }
    }

    pub fn generation(&self) -> GenerationId {
        self.generation
    }

    /// Reset to a strictly newer authoritative generation. The next successful
    /// publication must be a full keyframe; old presentation identities are
    /// never reused in the new generation's slot sequence. The host must also
    /// reset the paired [`FramePublisher`] to the same generation before
    /// publishing.
    pub fn reset_generation(
        &mut self,
        new_generation: GenerationId,
    ) -> Result<(), ProjectionError> {
        if new_generation <= self.generation {
            return Err(ProjectionError::GenerationNotIncreasing {
                current: self.generation,
                requested: new_generation,
            });
        }
        self.generation = new_generation;
        self.allocator = SlotAllocator::new(new_generation);
        self.live.clear();
        self.presentation.clear();
        self.last_ui = None;
        self.initialized = false;
        Ok(())
    }

    /// Persisted presentation checkpoint for a resumable save. The host stores
    /// it with the authoritative save; it is presentation data only.
    pub fn checkpoint(&self) -> ProjectionCheckpoint<K> {
        ProjectionCheckpoint {
            generation: self.generation,
            initialized: self.initialized,
            next_slot: self.allocator.next_slot(),
            live: self.live.iter().map(|(key, id)| (*key, *id)).collect(),
            presentation: self.presentation.values().cloned().collect(),
            last_ui: self.last_ui.clone(),
        }
    }

    /// Restore an adapter from a validated checkpoint, continuing the same
    /// generation and stable live mappings. Inconsistent checkpoints are
    /// refused explicitly by the shared full validator instead of guessing or
    /// resetting slots/UI.
    pub fn restore(checkpoint: ProjectionCheckpoint<K>) -> Result<Self, ProjectionError> {
        let validated = checkpoint.validated()?;
        if validated.initialized {
            let ui = validated
                .last_ui
                .expect("validated initialized checkpoint always carries UI");
            Ok(Self {
                generation: validated.generation,
                allocator: SlotAllocator::from_next_slot(validated.generation, validated.next_slot),
                live: validated.live,
                presentation: validated.presentation,
                last_ui: Some(ui),
                initialized: true,
            })
        } else {
            Ok(Self {
                generation: validated.generation,
                allocator: SlotAllocator::from_next_slot(validated.generation, validated.next_slot),
                live: validated.live,
                presentation: validated.presentation,
                last_ui: None,
                initialized: false,
            })
        }
    }

    /// Transactionally reconcile a read-only view and publish it at `tick`.
    ///
    /// The adapter stages reconciliation on a copy of its baseline, publishes
    /// through `publisher`, and commits the staged baseline only if the
    /// publisher accepted the frame. A projection error, publisher rejection
    /// (for example tick regression, protocol error, or generation mismatch),
    /// or sequence failure leaves the adapter baseline, UI revision, allocator,
    /// pending event source and publisher unchanged. Retrying the same view at
    /// a valid tick therefore publishes the same movement, UI change and events.
    ///
    /// The first successful call, the first after `reset_generation`, and the
    /// first after a restored publisher (`publisher.requires_keyframe()`)
    /// publish a complete keyframe. Later calls publish a delta or an
    /// automatically promoted keyframe; either way cosmetic events supplied by
    /// the view are carried by the resulting frame exactly once.
    pub fn reconcile_and_publish<V: ReadOnlyProjectionView<Key = K>>(
        &mut self,
        publisher: &mut FramePublisher,
        tick: Tick,
        view: &V,
    ) -> Result<Arc<PublishedFrame>, ProjectionPublishError> {
        self.reconcile_and_publish_inner(publisher, tick, view, false)
    }

    /// Full-resync path. Transactionally reconciles the read-only view and
    /// publishes a complete self-contained keyframe at the next sequence with
    /// the same session/generation, preserving existing live presentation IDs
    /// and never reusing retired slots in this generation. It does not bump the
    /// generation and does not require the publisher to change generation;
    /// use it to recover a latched cursor or resynchronize consumers without
    /// the fatal "bump generation to force a keyframe" workaround.
    ///
    /// As with [`Self::reconcile_and_publish`], nothing commits on failure and
    /// cosmetic events stay in the source for retry.
    pub fn resync_and_publish<V: ReadOnlyProjectionView<Key = K>>(
        &mut self,
        publisher: &mut FramePublisher,
        tick: Tick,
        view: &V,
    ) -> Result<Arc<PublishedFrame>, ProjectionPublishError> {
        self.reconcile_and_publish_inner(publisher, tick, view, true)
    }

    fn reconcile_and_publish_inner<V: ReadOnlyProjectionView<Key = K>>(
        &mut self,
        publisher: &mut FramePublisher,
        tick: Tick,
        view: &V,
        force_keyframe: bool,
    ) -> Result<Arc<PublishedFrame>, ProjectionPublishError> {
        if publisher.generation() != self.generation {
            return Err(ProjectionPublishError::GenerationMismatch {
                adapter: self.generation,
                publisher: publisher.generation(),
            });
        }

        let mut entities = Vec::new();
        view.visit_entities(&mut |key, entity| entities.push((key, entity)));
        let ui = view.ui_snapshot();
        let mut cosmetic_events = Vec::new();
        view.visit_cosmetic_events(&mut |event| cosmetic_events.push(event));

        // A restored publisher requires a complete keyframe before any delta;
        // automatically honor that so resumed projection uses the same
        // transactional path.
        let force_keyframe = force_keyframe || publisher.requires_keyframe();
        // Stage against a private copy. Nothing below mutates `self` or the
        // publisher's validated state until publication succeeds.
        let mut staged = self.clone();
        let output = staged.reconcile_staged(entities, ui, cosmetic_events, force_keyframe)?;

        let frame = match output {
            ProjectionOutput::Keyframe(keyframe) => publisher.publish_keyframe(tick, keyframe),
            ProjectionOutput::Delta(delta) => publisher.publish_delta(tick, delta),
        }?;

        *self = staged;
        Ok(frame)
    }

    fn reconcile_staged(
        &mut self,
        entities: Vec<(K, ProjectedEntity)>,
        ui: UiSnapshot,
        cosmetic_events: Vec<PresentationEvent>,
        force_keyframe: bool,
    ) -> Result<ProjectionOutput, ProjectionError> {
        validate_projection_ui_snapshot(&ui)?;

        let mut sorted = BTreeMap::new();
        for (key, entity) in entities {
            entity
                .validate()
                .map_err(|_| ProjectionError::InvalidAnimation)?;
            if sorted.insert(key, entity).is_some() {
                return Err(ProjectionError::DuplicateSourceKey);
            }
        }

        if !self.initialized {
            let mut allocator = self.allocator.clone();
            let mut live = BTreeMap::new();
            let mut presentation = BTreeMap::new();
            for (key, projected) in &sorted {
                let id = allocator
                    .allocate(self.generation)
                    .map_err(ProjectionError::EntityId)?;
                let entity = materialize(id, *projected);
                live.insert(*key, id);
                presentation.insert(id.slot, entity);
            }
            let keyframe = Keyframe {
                entities: presentation.values().cloned().collect(),
                ui: ui.clone(),
                cosmetic_events,
            };
            self.allocator = allocator;
            self.live = live;
            self.presentation = presentation;
            self.last_ui = Some(ui);
            self.initialized = true;
            return Ok(ProjectionOutput::Keyframe(keyframe));
        }

        let previous_ui = self
            .last_ui
            .as_ref()
            .expect("initialized adapter has a previous UI snapshot");
        // Revision continuity uses semantic screen equality (embedded Normal
        // offer same immutable hand vs strict equality for all other screens).
        // A Normal offer with the same hand and same revision whose child
        // publication identity was freshly rebound is not a visible screen
        // change: emit no UI delta and retain the exact previously accepted
        // complete `UiSnapshot` (no automatic post-seal identity rewrite).
        let semantic_same = ui.screen.semantic_eq(&previous_ui.screen);
        let ui_change = if semantic_same {
            if ui.revision == previous_ui.revision {
                None
            } else if ui.revision < previous_ui.revision {
                return Err(ProjectionError::UiRevisionRegressed {
                    previous: previous_ui.revision,
                    incoming: ui.revision,
                });
            } else {
                return Err(ProjectionError::UiRevisionWithoutScreenChange {
                    previous: previous_ui.revision,
                    incoming: ui.revision,
                });
            }
        } else {
            if ui.revision < previous_ui.revision {
                return Err(ProjectionError::UiRevisionRegressed {
                    previous: previous_ui.revision,
                    incoming: ui.revision,
                });
            }
            if ui.revision <= previous_ui.revision {
                return Err(ProjectionError::UiRevisionNotIncreased {
                    previous: previous_ui.revision,
                    incoming: ui.revision,
                });
            }
            Some(ui.clone())
        };

        let mut allocator = self.allocator.clone();
        let mut new_live = BTreeMap::new();
        let mut new_presentation = BTreeMap::new();
        let mut spawns = Vec::new();
        let mut updates = Vec::new();

        for (key, projected) in &sorted {
            if let Some(existing_id) = self.live.get(key) {
                let existing = self
                    .presentation
                    .get(&existing_id.slot)
                    .expect("live mappings always have presentation entities");
                let mut update = EntityUpdate::new(*existing_id);
                if existing.position != projected.position {
                    update.position = Some(projected.position);
                }
                if existing.facing != projected.facing {
                    update.facing = Some(projected.facing);
                }
                if existing.animation != projected.animation {
                    update.animation = Some(projected.animation);
                }
                let appearance = projected.appearance();
                if existing.appearance != appearance {
                    update.appearance = Some(appearance);
                }
                let updated = materialize(*existing_id, *projected);
                if update.has_facets() {
                    updates.push(update);
                }
                new_live.insert(*key, *existing_id);
                new_presentation.insert(existing_id.slot, updated);
            } else {
                let id = allocator
                    .allocate(self.generation)
                    .map_err(ProjectionError::EntityId)?;
                let entity = materialize(id, *projected);
                new_live.insert(*key, id);
                new_presentation.insert(id.slot, entity.clone());
                spawns.push(entity);
            }
        }

        let mut retired: Vec<PresentationEntityId> = self
            .live
            .iter()
            .filter(|(key, _)| !new_live.contains_key(key))
            .map(|(_, id)| *id)
            .collect();
        retired.sort_by_key(|id| id.slot);
        spawns.sort_by_key(|entity| entity.id.slot);
        updates.sort_by_key(|update| update.id.slot);

        self.allocator = allocator;
        self.live = new_live;
        self.presentation = new_presentation;

        if force_keyframe {
            // A forced keyframe carries the incoming complete UI (which the
            // publisher will validate as current-bound or exact inherited prior
            // accepted UI). The staged adapter baseline records exactly the UI
            // the accepted keyframe will carry, and only commits if publication
            // succeeds.
            self.last_ui = Some(ui.clone());
            return Ok(ProjectionOutput::Keyframe(Keyframe {
                entities: self.presentation.values().cloned().collect(),
                ui,
                cosmetic_events,
            }));
        }

        if let Some(new_ui) = &ui_change {
            self.last_ui = Some(new_ui.clone());
        }

        Ok(ProjectionOutput::Delta(Delta {
            spawns,
            updates,
            retired,
            cosmetic_events,
            ui: ui_change,
        }))
    }
}

fn materialize(id: PresentationEntityId, projected: ProjectedEntity) -> PresentationEntity {
    PresentationEntity {
        id,
        position: projected.position,
        facing: projected.facing,
        animation: projected.animation,
        appearance: Appearance::new(projected.visual, projected.variant),
    }
}

// Ensure UI_SCHEMA_VERSION stays documented through the adapter module.
#[allow(dead_code)]
const _: () = {
    let _ = UI_SCHEMA_VERSION;
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cursor::ApplyOutcome;
    use crate::cursor::FrameCursor;
    use crate::entity::{AnimSemantic, AnimState, AnimationUnavailable, VisualId};
    use crate::frame::FrameBody;
    use crate::geometry::FixedCoord;
    use crate::ids::SessionId;
    use crate::ui::UiScreen;

    #[derive(Default)]
    struct TestView {
        entities: Vec<(u64, ProjectedEntity)>,
        ui: Option<UiSnapshot>,
    }

    impl ReadOnlyProjectionView for TestView {
        type Key = u64;

        fn visit_entities(&self, visit: &mut dyn FnMut(Self::Key, ProjectedEntity)) {
            for (key, entity) in &self.entities {
                visit(*key, *entity);
            }
        }

        fn ui_snapshot(&self) -> UiSnapshot {
            self.ui.clone().unwrap_or_else(|| UiSnapshot::none(0))
        }
    }

    fn projected(x: i32) -> ProjectedEntity {
        ProjectedEntity {
            visual: VisualId(1),
            variant: 0,
            position: Position::from_raw(x, 0),
            facing: Facing::EAST,
            animation: ClientAnimation::known(AnimState::new(
                AnimSemantic::Idle,
                0,
                1,
                0,
                Some(10),
            )),
        }
    }

    fn delta_body(frame: &Arc<PublishedFrame>) -> &Delta {
        match frame.body() {
            FrameBody::Delta(delta) => delta,
            FrameBody::Keyframe(_) => panic!("expected delta"),
        }
    }

    fn keyframe_body(frame: &Arc<PublishedFrame>) -> &Keyframe {
        match frame.body() {
            FrameBody::Keyframe(keyframe) => keyframe,
            FrameBody::Delta(_) => panic!("expected keyframe"),
        }
    }

    #[test]
    fn first_reconcile_is_complete_keyframe_and_slots_are_stable() {
        let g = GenerationId(1);
        let mut adapter = ProjectionAdapter::<u64>::new(g);
        let mut publisher = FramePublisher::new(SessionId(1), g);
        let view = TestView {
            entities: vec![(20, projected(2)), (10, projected(1))],
            ui: None,
        };
        let frame = adapter
            .reconcile_and_publish(&mut publisher, Tick(0), &view)
            .unwrap();
        let keyframe = keyframe_body(&frame);
        assert_eq!(keyframe.ui.screen, UiScreen::None);
        assert_eq!(keyframe.entities.len(), 2);
        // Sorted source key 10 allocated slot 0, key 20 allocated slot 1.
        assert_eq!(keyframe.entities[0].id.slot, 0);
        assert_eq!(keyframe.entities[1].id.slot, 1);

        let unchanged = adapter
            .reconcile_and_publish(&mut publisher, Tick(1), &view)
            .unwrap();
        let delta = delta_body(&unchanged);
        assert!(delta.is_empty());
        assert_eq!(delta.ui, None);
    }

    #[test]
    fn update_facets_retire_respawn_and_ui_rules() {
        let g = GenerationId(1);
        let mut adapter = ProjectionAdapter::<u64>::new(g);
        let mut publisher = FramePublisher::new(SessionId(1), g);
        let mut view = TestView {
            entities: vec![(1, projected(0)), (2, projected(5))],
            ui: None,
        };
        let first = adapter
            .reconcile_and_publish(&mut publisher, Tick(0), &view)
            .unwrap();
        let retired_slot = keyframe_body(&first).entities[1].id.slot;

        // Move key 1 only, retire key 2.
        view.entities = vec![(1, projected(7))];
        let moved = adapter
            .reconcile_and_publish(&mut publisher, Tick(1), &view)
            .unwrap();
        let delta = delta_body(&moved);
        assert_eq!(delta.retired.len(), 1);
        assert_eq!(delta.retired[0].slot, retired_slot);
        assert_eq!(delta.updates.len(), 1);
        assert_eq!(delta.updates[0].position, Some(Position::from_raw(7, 0)));
        assert_eq!(delta.updates[0].facing, None);
        assert_eq!(delta.updates[0].animation, None);
        assert_eq!(delta.updates[0].appearance, None);

        // Return key 2: must get a fresh slot, never the retired slot.
        view.entities = vec![(1, projected(7)), (2, projected(5))];
        let respawn = adapter
            .reconcile_and_publish(&mut publisher, Tick(2), &view)
            .unwrap();
        let delta = delta_body(&respawn);
        assert_eq!(delta.spawns.len(), 1);
        assert_ne!(delta.spawns[0].id.slot, retired_slot);
        assert!(delta.spawns[0].id.slot > keyframe_body(&first).entities[1].id.slot);

        // UI change is a complete snapshot; unchanged is None.
        view.ui = Some(UiSnapshot::new(1, UiScreen::Pause));
        let frame = adapter
            .reconcile_and_publish(&mut publisher, Tick(3), &view)
            .unwrap();
        let delta = delta_body(&frame);
        assert_eq!(
            delta.ui.as_ref().map(|ui| &ui.screen),
            Some(&UiScreen::Pause)
        );
        let frame = adapter
            .reconcile_and_publish(&mut publisher, Tick(4), &view)
            .unwrap();
        assert_eq!(delta_body(&frame).ui, None);

        // Revision without a screen change is rejected and does not commit.
        view.ui = Some(UiSnapshot::new(2, UiScreen::Pause));
        let err = adapter
            .reconcile_and_publish(&mut publisher, Tick(5), &view)
            .unwrap_err();
        assert_eq!(
            err,
            ProjectionPublishError::Projection(ProjectionError::UiRevisionWithoutScreenChange {
                previous: 1,
                incoming: 2
            })
        );
        assert_eq!(publisher.latest().unwrap().snapshot().seq, 5);

        // Clearing to UiScreen::None is some(complete empty), distinct from unchanged.
        view.ui = Some(UiSnapshot::none(3));
        let frame = adapter
            .reconcile_and_publish(&mut publisher, Tick(6), &view)
            .unwrap();
        assert_eq!(delta_body(&frame).ui, Some(UiSnapshot::none(3)));
    }

    #[test]
    fn duplicate_source_keys_and_invalid_animation_leave_adapter_unchanged() {
        let g = GenerationId(1);
        let mut adapter = ProjectionAdapter::<u64>::new(g);
        let mut publisher = FramePublisher::new(SessionId(1), g);
        let bad = TestView {
            entities: vec![(1, projected(0)), (1, projected(1))],
            ui: None,
        };
        assert_eq!(
            adapter
                .reconcile_and_publish(&mut publisher, Tick(0), &bad)
                .unwrap_err(),
            ProjectionPublishError::Projection(ProjectionError::DuplicateSourceKey)
        );
        assert!(!adapter.initialized);
        assert!(publisher.current_snapshot().is_none());

        let mut invalid = projected(0);
        invalid.animation =
            ClientAnimation::known(AnimState::new(AnimSemantic::Idle, 0, 1, 0, Some(0)));
        let bad_anim = TestView {
            entities: vec![(1, invalid)],
            ui: None,
        };
        assert_eq!(
            adapter
                .reconcile_and_publish(&mut publisher, Tick(0), &bad_anim)
                .unwrap_err(),
            ProjectionPublishError::Projection(ProjectionError::InvalidAnimation)
        );
        assert!(!adapter.initialized);
    }

    #[test]
    fn generation_reset_requires_increasing_and_returns_fresh_keyframe() {
        let g1 = GenerationId(1);
        let mut adapter = ProjectionAdapter::<u64>::new(g1);
        let mut publisher = FramePublisher::new(SessionId(1), g1);
        let view = TestView {
            entities: vec![(1, projected(0))],
            ui: None,
        };
        assert!(
            adapter
                .reconcile_and_publish(&mut publisher, Tick(0), &view)
                .unwrap()
                .is_keyframe()
        );
        assert_eq!(
            adapter.reset_generation(GenerationId(1)),
            Err(ProjectionError::GenerationNotIncreasing {
                current: GenerationId(1),
                requested: GenerationId(1)
            })
        );
        let g2 = GenerationId(2);
        adapter.reset_generation(g2).unwrap();
        publisher.reset_generation(g2).unwrap();
        let frame = adapter
            .reconcile_and_publish(&mut publisher, Tick(1), &view)
            .unwrap();
        let keyframe = keyframe_body(&frame);
        assert_eq!(keyframe.entities[0].id.generation, g2);
        assert_eq!(frame.snapshot().generation, g2);
        assert_eq!(frame.snapshot().seq, 1);
        let _ = FixedCoord::ZERO;
    }

    #[test]
    fn transactional_failure_leaves_ui_revision_and_entity_baseline_uncommitted() {
        let g = GenerationId(1);
        let mut adapter = ProjectionAdapter::<u64>::new(g);
        let mut publisher = FramePublisher::new(SessionId(1), g);
        let mut cursor = FrameCursor::new();
        let mut view = TestView {
            entities: vec![(1, projected(0))],
            ui: Some(UiSnapshot::new(1, UiScreen::Pause)),
        };
        let initial = adapter
            .reconcile_and_publish(&mut publisher, Tick(10), &view)
            .unwrap();
        cursor.apply(initial).unwrap();

        // Publisher rejects tick 9 as regressed. The staged movement and UI
        // revision must not commit to the adapter.
        view.entities = vec![(1, projected(9))];
        view.ui = Some(UiSnapshot::new(2, UiScreen::Death));
        let err = adapter
            .reconcile_and_publish(&mut publisher, Tick(9), &view)
            .unwrap_err();
        assert!(matches!(err, ProjectionPublishError::Publish(_)));
        assert_eq!(publisher.latest().unwrap().snapshot().seq, 1);

        // Retrying the same view at tick 11 publishes the same movement and UI.
        let retry = adapter
            .reconcile_and_publish(&mut publisher, Tick(11), &view)
            .unwrap();
        assert_eq!(retry.snapshot().seq, 2);
        let delta = delta_body(&retry);
        assert_eq!(delta.updates.len(), 1);
        assert_eq!(delta.updates[0].position, Some(Position::from_raw(9, 0)));
        assert_eq!(delta.ui, Some(UiSnapshot::new(2, UiScreen::Death)));
        let receipt = cursor.apply(retry).unwrap();
        assert_eq!(receipt.outcome, ApplyOutcome::DeltaApplied);
        assert_eq!(cursor.entities().next().unwrap().position.x.raw(), 9);
        assert_eq!(cursor.ui().unwrap().revision, 2);
        assert!(matches!(cursor.ui().unwrap().screen, UiScreen::Death));
    }

    #[test]
    fn unavailable_animation_is_first_class_and_never_defaults_to_idle() {
        let unavailable = ClientAnimation::unavailable(
            AnimationUnavailable::ActorModeDoesNotDistinguishIdleWalkOrStand,
        );
        assert_eq!(unavailable.validate(), Ok(()));
        let projected_unavailable = ProjectedEntity {
            animation: unavailable,
            ..projected(0)
        };
        assert_eq!(projected_unavailable.validate(), Ok(()));
        assert_eq!(projected_unavailable.animation, unavailable);
        assert_ne!(
            projected_unavailable.animation,
            ClientAnimation::known(AnimState::new(AnimSemantic::Idle, 0, 1, 0, Some(10)))
        );
    }
}
