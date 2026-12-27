//! Frame protocol data types, deterministic payload digest and structural
//! validation.

use core::fmt;
use std::sync::Arc;

use crate::digest::PayloadDigest;
use crate::entity::{EntityUpdate, PresentationEntity, PresentationEvent};
use crate::ids::{
    CANONICAL_TICK_DURATION, GenerationId, PresentationEntityId, SnapshotId, Tick, TickDuration,
};
use crate::ui::UiSnapshot;

/// Current frame protocol schema. Incompatible changes require a new version
/// and review; there is no implicit migration.
///
/// Version 5 extends the typed [`crate::ClientAnimation`] availability
/// contract with the strictly validated source-timed projectile variant
/// [`crate::ClientAnimation::TimedProjectile`] carrying the closed opening
/// skill, exact raw `Turn`, absolute source clock, initial lifetime and
/// completed elapsed age in the explicit 30,000-units/second clock domain.
/// Version 4's `Known`, `Unavailable` and `TimedAttack` tags and canonical
/// payloads are unchanged in v5. Version 4 and earlier frames are explicitly
/// unsupported by [`validate_header_shape`] and rejected by the
/// cursor/publisher; their payload meanings are never silently reinterpreted
/// or migrated.
pub const FRAME_SCHEMA_VERSION: u16 = 5;

/// The frame header shared by keyframes and deltas.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct FrameHeader {
    pub schema: u16,
    pub snapshot: SnapshotId,
    pub base: Option<SnapshotId>,
    pub tick: Tick,
    pub tick_duration: TickDuration,
}

/// Self-contained complete presentation state and the cosmetic events admitted
/// with this frame.
///
/// A keyframe produced by a host can include newly admitted source-ordered
/// cosmetic events. A keyframe synthesized by [`crate::FramePublisher`] when a
/// delta is promoted (routine cadence or history eviction) carries exactly the
/// promoted delta's events, in source order, so no admitted event is silently
/// discarded. A recovery keyframe that does not promote a new delta carries an
/// empty event list. Events are delivered once when the frame is admitted; an
/// idempotent replay delivers none (see [`crate::ApplyReceipt::cosmetic_events`]).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Keyframe {
    pub entities: Vec<PresentationEntity>,
    /// Always complete UI, including the explicitly empty `UiScreen::None`.
    pub ui: UiSnapshot,
    /// Source-ordered cosmetic-only events delivered with this keyframe.
    pub cosmetic_events: Vec<PresentationEvent>,
}

impl Keyframe {
    /// A complete keyframe with no cosmetic events.
    pub fn new(entities: Vec<PresentationEntity>, ui: UiSnapshot) -> Self {
        Self {
            entities,
            ui,
            cosmetic_events: Vec::new(),
        }
    }

    /// A complete keyframe carrying explicit cosmetic events.
    pub fn with_cosmetic_events(
        entities: Vec<PresentationEntity>,
        ui: UiSnapshot,
        cosmetic_events: Vec<PresentationEvent>,
    ) -> Self {
        Self {
            entities,
            ui,
            cosmetic_events,
        }
    }
}

/// Incremental frame relative to an exact base snapshot.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Delta {
    pub spawns: Vec<PresentationEntity>,
    /// One canonical projection per existing entity, with optional nested facets.
    pub updates: Vec<EntityUpdate>,
    pub retired: Vec<PresentationEntityId>,
    /// Source-ordered droppable cosmetic hints.
    pub cosmetic_events: Vec<PresentationEvent>,
    /// `None` means unchanged; `Some(UiSnapshot { screen: UiScreen::None, .. })`
    /// explicitly clears the complete UI.
    pub ui: Option<UiSnapshot>,
}

impl Delta {
    /// An empty delta (still advances `SnapshotId.seq` and `tick`).
    pub fn empty() -> Self {
        Self {
            spawns: Vec::new(),
            updates: Vec::new(),
            retired: Vec::new(),
            cosmetic_events: Vec::new(),
            ui: None,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.spawns.is_empty()
            && self.updates.is_empty()
            && self.retired.is_empty()
            && self.cosmetic_events.is_empty()
            && self.ui.is_none()
    }
}

impl Default for Delta {
    fn default() -> Self {
        Self::empty()
    }
}

/// Frame body. `FrameHeader::base.is_none()` iff this is a keyframe.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum FrameBody {
    Keyframe(Keyframe),
    Delta(Delta),
}

/// Complete frame value. This is data only; sealing it in an immutable
/// [`PublishedFrame`] is what a cursor accepts.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Frame {
    pub header: FrameHeader,
    pub body: FrameBody,
}

impl Frame {
    pub fn is_keyframe(&self) -> bool {
        matches!(self.body, FrameBody::Keyframe(_))
    }

    /// Deterministic SHA-256 payload digest covering the schema version and
    /// every structured header/body field. It is not merely a hash of
    /// `SnapshotId`.
    pub fn payload_digest(&self) -> PayloadDigest {
        PayloadDigest::of_frame(self)
    }

    pub fn seal(self) -> Arc<PublishedFrame> {
        PublishedFrame::seal(self)
    }

    /// Cosmetic events carried by this frame, in source order. For a delta
    /// these are `Delta::cosmetic_events`; for a keyframe these are
    /// `Keyframe::cosmetic_events` (including promoted delta events).
    pub fn cosmetic_events(&self) -> &[PresentationEvent] {
        match &self.body {
            FrameBody::Keyframe(keyframe) => &keyframe.cosmetic_events,
            FrameBody::Delta(delta) => &delta.cosmetic_events,
        }
    }
}

/// Immutable, sealed frame allocation. Clones share the same allocation; no
/// writer can mutate a published frame, and producer eviction does not alter it.
#[derive(Debug)]
pub struct PublishedFrame {
    frame: Frame,
    digest: PayloadDigest,
}

impl PublishedFrame {
    /// Seal a frame value with its deterministic digest. The cursor and
    /// publisher perform full validation; sealing itself does not claim the
    /// frame is semantically valid.
    pub fn seal(frame: Frame) -> Arc<Self> {
        let digest = frame.payload_digest();
        Arc::new(Self { frame, digest })
    }

    pub fn frame(&self) -> &Frame {
        &self.frame
    }

    pub fn header(&self) -> &FrameHeader {
        &self.frame.header
    }

    pub fn body(&self) -> &FrameBody {
        &self.frame.body
    }

    pub fn snapshot(&self) -> SnapshotId {
        self.frame.header.snapshot
    }

    pub fn digest(&self) -> PayloadDigest {
        self.digest
    }

    pub fn is_keyframe(&self) -> bool {
        self.frame.is_keyframe()
    }

    /// Cosmetic events carried by this immutable frame allocation. Delivery
    /// must go through [`crate::ApplyReceipt::cosmetic_events`] so an
    /// idempotent replay is not delivered twice.
    pub fn cosmetic_events(&self) -> &[PresentationEvent] {
        self.frame.cosmetic_events()
    }
}

/// Protocol-level validation errors. These are data-contract errors, never
/// guessed mechanics.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProtocolError {
    UnsupportedFrameSchema {
        found: u16,
        expected: u16,
    },
    UnsupportedUiSchema {
        found: u16,
        expected: u16,
    },
    InvalidTickDuration {
        numerator: u32,
        denominator: u32,
    },
    NonCanonicalTickDuration {
        found: TickDuration,
        expected: TickDuration,
    },
    ZeroSequence {
        snapshot: SnapshotId,
    },
    KeyframeWithBase {
        base: SnapshotId,
    },
    DeltaWithoutBase,
    BaseSessionMismatch {
        base: SnapshotId,
        snapshot: SnapshotId,
    },
    BaseGenerationMismatch {
        base: SnapshotId,
        snapshot: SnapshotId,
    },
    NonAdjacentSequence {
        base_seq: u64,
        snapshot_seq: u64,
    },
    BaseNotAccepted {
        base: SnapshotId,
        accepted: SnapshotId,
    },
    EntityGenerationMismatch {
        id: PresentationEntityId,
        frame_generation: GenerationId,
    },
    UnorderedEntities {
        list: &'static str,
    },
    DuplicateEntity {
        id: PresentationEntityId,
    },
    DuplicateSpawn {
        id: PresentationEntityId,
    },
    DuplicateUpdate {
        id: PresentationEntityId,
    },
    DuplicateRetire {
        id: PresentationEntityId,
    },
    SpawnUpdateConflict {
        id: PresentationEntityId,
    },
    SpawnRetireConflict {
        id: PresentationEntityId,
    },
    UpdateRetireConflict {
        id: PresentationEntityId,
    },
    EntityAlreadyExists {
        id: PresentationEntityId,
    },
    UnknownEntity {
        id: PresentationEntityId,
    },
    EmptyEntityUpdate {
        id: PresentationEntityId,
    },
    InvalidAnimation {
        id: PresentationEntityId,
        reason: &'static str,
    },
    InvalidCosmeticEvent {
        index: usize,
        reason: &'static str,
    },
    SlotReused {
        slot: u32,
    },
    RetiredSlotResurrected {
        slot: u32,
    },
    NonMonotonicSlotAllocation {
        slot: u32,
        max_seen: u32,
    },
    UiRevisionRegressed {
        previous: u64,
        incoming: u64,
    },
    UiRevisionNotIncreased {
        previous: u64,
        incoming: u64,
    },
    UiUnchangedInDelta {
        revision: u64,
    },
    UiRevisionWithoutScreenChange {
        previous: u64,
        incoming: u64,
    },
    TickRegression {
        previous: u64,
        incoming: u64,
    },
}

impl fmt::Display for ProtocolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedFrameSchema { found, expected } => {
                write!(f, "unsupported frame schema {found}, expected {expected}")
            }
            Self::UnsupportedUiSchema { found, expected } => {
                write!(f, "unsupported UI schema {found}, expected {expected}")
            }
            Self::InvalidTickDuration {
                numerator,
                denominator,
            } => write!(f, "invalid tick duration {numerator}/{denominator}"),
            Self::NonCanonicalTickDuration { found, expected } => write!(
                f,
                "non-canonical tick duration {}/{} (expected {}/{})",
                found.numerator, found.denominator, expected.numerator, expected.denominator
            ),
            Self::ZeroSequence { snapshot } => {
                write!(f, "snapshot sequence must start at 1: {snapshot}")
            }
            Self::KeyframeWithBase { base } => {
                write!(f, "keyframe must not carry a base snapshot: {base}")
            }
            Self::DeltaWithoutBase => write!(f, "delta requires an exact base snapshot"),
            Self::BaseSessionMismatch { base, snapshot } => write!(
                f,
                "base session {} does not match snapshot session {}",
                base.session.0, snapshot.session.0
            ),
            Self::BaseGenerationMismatch { base, snapshot } => write!(
                f,
                "base generation {} does not match snapshot generation {}",
                base.generation.0, snapshot.generation.0
            ),
            Self::NonAdjacentSequence {
                base_seq,
                snapshot_seq,
            } => write!(
                f,
                "snapshot sequence {snapshot_seq} is not base sequence {base_seq} + 1"
            ),
            Self::BaseNotAccepted { base, accepted } => {
                write!(f, "base {base} is not the accepted snapshot {accepted}")
            }
            Self::EntityGenerationMismatch {
                id,
                frame_generation,
            } => write!(
                f,
                "entity {id} generation does not match frame generation {}",
                frame_generation.0
            ),
            Self::UnorderedEntities { list } => {
                write!(
                    f,
                    "{list} must be strictly ordered by presentation entity id"
                )
            }
            Self::DuplicateEntity { id } => write!(f, "duplicate entity {id}"),
            Self::DuplicateSpawn { id } => write!(f, "duplicate spawn for {id}"),
            Self::DuplicateUpdate { id } => write!(f, "duplicate update for {id}"),
            Self::DuplicateRetire { id } => write!(f, "duplicate retire for {id}"),
            Self::SpawnUpdateConflict { id } => {
                write!(f, "entity {id} is both spawned and updated in one delta")
            }
            Self::SpawnRetireConflict { id } => {
                write!(f, "entity {id} is both spawned and retired in one delta")
            }
            Self::UpdateRetireConflict { id } => {
                write!(f, "entity {id} is both updated and retired in one delta")
            }
            Self::EntityAlreadyExists { id } => write!(f, "spawned entity {id} already exists"),
            Self::UnknownEntity { id } => write!(f, "unknown presentation entity {id}"),
            Self::EmptyEntityUpdate { id } => {
                write!(f, "entity update for {id} has no changed facets")
            }
            Self::InvalidAnimation { id, reason } => {
                write!(f, "invalid animation for {id}: {reason}")
            }
            Self::InvalidCosmeticEvent { index, reason } => {
                write!(f, "invalid cosmetic event {index}: {reason}")
            }
            Self::SlotReused { slot } => {
                write!(
                    f,
                    "presentation slot {slot} was already used in this generation"
                )
            }
            Self::RetiredSlotResurrected { slot } => {
                write!(
                    f,
                    "retired presentation slot {slot} resurrected in this generation"
                )
            }
            Self::NonMonotonicSlotAllocation { slot, max_seen } => write!(
                f,
                "new presentation slot {slot} is not greater than max seen slot {max_seen}"
            ),
            Self::UiRevisionRegressed { previous, incoming } => {
                write!(f, "UI revision regressed from {previous} to {incoming}")
            }
            Self::UiRevisionNotIncreased { previous, incoming } => write!(
                f,
                "changed UI revision {incoming} must be greater than previous revision {previous}"
            ),
            Self::UiUnchangedInDelta { revision } => write!(
                f,
                "delta carries UI revision {revision} without a changed complete screen"
            ),
            Self::UiRevisionWithoutScreenChange { previous, incoming } => write!(
                f,
                "UI revision changed from {previous} to {incoming} without a changed complete screen"
            ),
            Self::TickRegression { previous, incoming } => {
                write!(f, "tick regressed from {previous} to {incoming}")
            }
        }
    }
}

impl std::error::Error for ProtocolError {}

/// Validate schema, tick duration and base/snapshot shape independent of a
/// reader's current state. Only frame schema v5 is accepted; v4 and earlier
/// frames are explicitly rejected and never migrated into known/idle, timed
/// attack or timed projectile animation.
pub fn validate_header_shape(header: &FrameHeader, is_keyframe: bool) -> Result<(), ProtocolError> {
    if header.schema != FRAME_SCHEMA_VERSION {
        return Err(ProtocolError::UnsupportedFrameSchema {
            found: header.schema,
            expected: FRAME_SCHEMA_VERSION,
        });
    }
    if !header.tick_duration.is_valid() {
        return Err(ProtocolError::InvalidTickDuration {
            numerator: header.tick_duration.numerator,
            denominator: header.tick_duration.denominator,
        });
    }
    if header.tick_duration != CANONICAL_TICK_DURATION {
        return Err(ProtocolError::NonCanonicalTickDuration {
            found: header.tick_duration,
            expected: CANONICAL_TICK_DURATION,
        });
    }
    if header.snapshot.seq == 0 {
        return Err(ProtocolError::ZeroSequence {
            snapshot: header.snapshot,
        });
    }
    match (is_keyframe, header.base) {
        (true, Some(base)) => Err(ProtocolError::KeyframeWithBase { base }),
        (false, None) => Err(ProtocolError::DeltaWithoutBase),
        (true, None) => Ok(()),
        (false, Some(base)) => {
            if base.session != header.snapshot.session {
                return Err(ProtocolError::BaseSessionMismatch {
                    base,
                    snapshot: header.snapshot,
                });
            }
            if base.generation != header.snapshot.generation {
                return Err(ProtocolError::BaseGenerationMismatch {
                    base,
                    snapshot: header.snapshot,
                });
            }
            let expected = base
                .seq
                .checked_add(1)
                .ok_or(ProtocolError::NonAdjacentSequence {
                    base_seq: base.seq,
                    snapshot_seq: header.snapshot.seq,
                })?;
            if header.snapshot.seq != expected || base.seq == 0 {
                return Err(ProtocolError::NonAdjacentSequence {
                    base_seq: base.seq,
                    snapshot_seq: header.snapshot.seq,
                });
            }
            Ok(())
        }
    }
}

/// Validate a UI snapshot schema version.
pub fn validate_ui_snapshot(ui: &UiSnapshot) -> Result<(), ProtocolError> {
    ui.validate()
        .map_err(|error| ProtocolError::UnsupportedUiSchema {
            found: error.found,
            expected: error.expected,
        })
}

/// Validate one presentation entity's frame generation and animation.
pub fn validate_entity(
    entity: &PresentationEntity,
    frame_generation: GenerationId,
) -> Result<(), ProtocolError> {
    if entity.id.generation != frame_generation {
        return Err(ProtocolError::EntityGenerationMismatch {
            id: entity.id,
            frame_generation,
        });
    }
    entity
        .validate()
        .map_err(|error| ProtocolError::InvalidAnimation {
            id: entity.id,
            reason: error.reason(),
        })
}

/// Validate a keyframe body in isolation (ordering, ids, animation, UI schema).
/// State-dependent slot/UI monotonicity checks happen in the state validator.
pub fn validate_keyframe_shape(
    header: &FrameHeader,
    keyframe: &Keyframe,
) -> Result<(), ProtocolError> {
    validate_ui_snapshot(&keyframe.ui)?;
    let mut previous_slot: Option<u32> = None;
    for entity in &keyframe.entities {
        validate_entity(entity, header.snapshot.generation)?;
        match previous_slot {
            Some(previous) if entity.id.slot == previous => {
                return Err(ProtocolError::DuplicateEntity { id: entity.id });
            }
            Some(previous) if entity.id.slot < previous => {
                return Err(ProtocolError::UnorderedEntities {
                    list: "keyframe.entities",
                });
            }
            _ => {}
        }
        previous_slot = Some(entity.id.slot);
    }
    validate_cosmetic_events(&keyframe.cosmetic_events)
}

/// Validate source-ordered cosmetic-only event payloads.
pub fn validate_cosmetic_events(events: &[PresentationEvent]) -> Result<(), ProtocolError> {
    for (index, event) in events.iter().enumerate() {
        event
            .validate()
            .map_err(|_| ProtocolError::InvalidCosmeticEvent {
                index,
                reason: "duration_ticks must be non-zero",
            })?;
    }
    Ok(())
}

/// Validate delta list ordering, membership uniqueness, entity domains and UI
/// schema independent of current world state.
pub fn validate_delta_shape(header: &FrameHeader, delta: &Delta) -> Result<(), ProtocolError> {
    if let Some(ui) = &delta.ui {
        validate_ui_snapshot(ui)?;
    }

    validate_sorted_entities("delta.spawns", &delta.spawns, header.snapshot.generation)?;

    let mut previous_update: Option<u32> = None;
    for update in &delta.updates {
        if update.id.generation != header.snapshot.generation {
            return Err(ProtocolError::EntityGenerationMismatch {
                id: update.id,
                frame_generation: header.snapshot.generation,
            });
        }
        match previous_update {
            Some(previous) if update.id.slot == previous => {
                return Err(ProtocolError::DuplicateUpdate { id: update.id });
            }
            Some(previous) if update.id.slot < previous => {
                return Err(ProtocolError::UnorderedEntities {
                    list: "delta.updates",
                });
            }
            _ => {}
        }
        previous_update = Some(update.id.slot);
        update.validate().map_err(|error| match error {
            crate::entity::EntityUpdateError::NoFacets => {
                ProtocolError::EmptyEntityUpdate { id: update.id }
            }
            crate::entity::EntityUpdateError::InvalidAnimation(animation_error) => {
                ProtocolError::InvalidAnimation {
                    id: update.id,
                    reason: animation_error.reason(),
                }
            }
        })?;
    }

    let mut previous_retire: Option<u32> = None;
    for id in &delta.retired {
        if id.generation != header.snapshot.generation {
            return Err(ProtocolError::EntityGenerationMismatch {
                id: *id,
                frame_generation: header.snapshot.generation,
            });
        }
        match previous_retire {
            Some(previous) if id.slot == previous => {
                return Err(ProtocolError::DuplicateRetire { id: *id });
            }
            Some(previous) if id.slot < previous => {
                return Err(ProtocolError::UnorderedEntities {
                    list: "delta.retired",
                });
            }
            _ => {}
        }
        previous_retire = Some(id.slot);
    }

    // Spawns cannot coexist with any update or retire projection for that identity.
    for spawn in &delta.spawns {
        for update in &delta.updates {
            if update.id.slot == spawn.id.slot {
                return Err(ProtocolError::SpawnUpdateConflict { id: spawn.id });
            }
        }
        for retired in &delta.retired {
            if retired.slot == spawn.id.slot {
                return Err(ProtocolError::SpawnRetireConflict { id: spawn.id });
            }
        }
    }
    for update in &delta.updates {
        for retired in &delta.retired {
            if update.id.slot == retired.slot {
                return Err(ProtocolError::UpdateRetireConflict { id: update.id });
            }
        }
    }

    validate_cosmetic_events(&delta.cosmetic_events)
}

fn validate_sorted_entities(
    list: &'static str,
    entities: &[PresentationEntity],
    frame_generation: GenerationId,
) -> Result<(), ProtocolError> {
    let mut previous_slot: Option<u32> = None;
    for entity in entities {
        validate_entity(entity, frame_generation)?;
        match previous_slot {
            Some(previous) if entity.id.slot == previous => {
                return Err(ProtocolError::DuplicateSpawn { id: entity.id });
            }
            Some(previous) if entity.id.slot < previous => {
                return Err(ProtocolError::UnorderedEntities { list });
            }
            _ => {}
        }
        previous_slot = Some(entity.id.slot);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entity::{AnimSemantic, AnimState, Appearance, ClientAnimation, VisualId};
    use crate::geometry::{Facing, Position};
    use crate::ids::{GenerationId, SessionId};
    use crate::ui::UiScreen;

    fn generation() -> GenerationId {
        GenerationId(1)
    }

    fn entity(slot: u32) -> PresentationEntity {
        PresentationEntity {
            id: PresentationEntityId::new(slot, generation()),
            position: Position::ZERO,
            facing: Facing::EAST,
            animation: ClientAnimation::known(AnimState::new(AnimSemantic::Idle, 0, 0, 0, Some(1))),
            appearance: Appearance::new(VisualId(1), 0),
        }
    }

    fn header(seq: u64, base: Option<u64>) -> FrameHeader {
        FrameHeader {
            schema: FRAME_SCHEMA_VERSION,
            snapshot: SnapshotId::new(SessionId(1), generation(), seq),
            base: base.map(|seq| SnapshotId::new(SessionId(1), generation(), seq)),
            tick: Tick(0),
            tick_duration: CANONICAL_TICK_DURATION,
        }
    }

    #[test]
    fn header_shape_validates_base_and_sequence() {
        let key = header(1, None);
        assert_eq!(validate_header_shape(&key, true), Ok(()));
        assert_eq!(
            validate_header_shape(&key, false),
            Err(ProtocolError::DeltaWithoutBase)
        );

        let delta = header(2, Some(1));
        assert_eq!(validate_header_shape(&delta, false), Ok(()));
        assert_eq!(
            validate_header_shape(&delta, true),
            Err(ProtocolError::KeyframeWithBase {
                base: delta.base.unwrap()
            })
        );

        let gap = header(3, Some(1));
        assert!(matches!(
            validate_header_shape(&gap, false),
            Err(ProtocolError::NonAdjacentSequence { .. })
        ));
        let zero = header(0, None);
        assert!(matches!(
            validate_header_shape(&zero, true),
            Err(ProtocolError::ZeroSequence { .. })
        ));

        let mut v2 = header(1, None);
        v2.schema = 2;
        assert_eq!(
            validate_header_shape(&v2, true),
            Err(ProtocolError::UnsupportedFrameSchema {
                found: 2,
                expected: FRAME_SCHEMA_VERSION,
            })
        );

        let mut wrong = delta;
        wrong.tick_duration = TickDuration::new(1, 60);
        assert!(matches!(
            validate_header_shape(&wrong, false),
            Err(ProtocolError::NonCanonicalTickDuration { .. })
        ));
    }

    #[test]
    fn keyframe_shape_rejects_duplicate_unordered_and_bad_animation() {
        let h = header(1, None);
        let key = Keyframe::new(vec![entity(0), entity(0)], UiSnapshot::none(0));
        assert_eq!(
            validate_keyframe_shape(&h, &key),
            Err(ProtocolError::DuplicateEntity { id: entity(0).id })
        );

        let unordered = Keyframe::new(vec![entity(1), entity(0)], UiSnapshot::none(0));
        assert_eq!(
            validate_keyframe_shape(&h, &unordered),
            Err(ProtocolError::UnorderedEntities {
                list: "keyframe.entities"
            })
        );

        let mut bad = entity(0);
        bad.animation =
            ClientAnimation::known(AnimState::new(AnimSemantic::Idle, 0, 0, 0, Some(0)));
        let invalid = Keyframe::new(vec![bad], UiSnapshot::none(0));
        assert!(matches!(
            validate_keyframe_shape(&h, &invalid),
            Err(ProtocolError::InvalidAnimation { .. })
        ));
    }

    #[test]
    fn delta_shape_rejects_overlap_duplicates_and_invalid_update() {
        let h = header(2, Some(1));
        let mut delta = Delta::empty();
        delta.spawns.push(entity(0));
        let mut update = EntityUpdate::new(entity(0).id);
        update.position = Some(Position::from_raw(1, 2));
        delta.updates.push(update);
        assert_eq!(
            validate_delta_shape(&h, &delta),
            Err(ProtocolError::SpawnUpdateConflict { id: entity(0).id })
        );

        let mut duplicates = Delta::empty();
        duplicates.spawns = vec![entity(1), entity(1)];
        assert_eq!(
            validate_delta_shape(&h, &duplicates),
            Err(ProtocolError::DuplicateSpawn { id: entity(1).id })
        );

        let mut retired = Delta::empty();
        retired.retired = vec![entity(2).id, entity(2).id];
        assert_eq!(
            validate_delta_shape(&h, &retired),
            Err(ProtocolError::DuplicateRetire { id: entity(2).id })
        );

        let mut update = EntityUpdate::new(entity(0).id);
        let mut empty_update = Delta::empty();
        empty_update.updates.push(EntityUpdate::new(entity(0).id));
        assert_eq!(
            validate_delta_shape(&h, &empty_update),
            Err(ProtocolError::EmptyEntityUpdate { id: entity(0).id })
        );
        update.animation = Some(ClientAnimation::known(AnimState::new(
            AnimSemantic::Idle,
            0,
            0,
            0,
            Some(0),
        )));
        let mut bad_anim = Delta::empty();
        bad_anim.updates.push(update);
        assert!(matches!(
            validate_delta_shape(&h, &bad_anim),
            Err(ProtocolError::InvalidAnimation { .. })
        ));
    }

    #[test]
    fn digest_depends_on_whole_payload() {
        let frame_a = Frame {
            header: header(2, Some(1)),
            body: FrameBody::Delta(Delta::empty()),
        };
        let mut delta = Delta::empty();
        delta.cosmetic_events.push(PresentationEvent::Sound {
            sound: crate::entity::SoundId(1),
            variant: 0,
            position: None,
        });
        let frame_b = Frame {
            header: header(2, Some(1)),
            body: FrameBody::Delta(delta),
        };
        assert_eq!(frame_a.payload_digest(), frame_a.clone().payload_digest());
        assert_ne!(frame_a.payload_digest(), frame_b.payload_digest());

        let frame_c = Frame {
            header: header(2, Some(1)),
            body: FrameBody::Delta(Delta::empty()),
        };
        assert_eq!(frame_a.payload_digest(), frame_c.payload_digest());
        let mut other_header = header(2, Some(1));
        other_header.tick = Tick(1);
        let frame_d = Frame {
            header: other_header,
            body: FrameBody::Delta(Delta::empty()),
        };
        assert_ne!(frame_a.payload_digest(), frame_d.payload_digest());
    }

    #[test]
    fn ui_screen_variants_are_digest_distinct() {
        let base = Frame {
            header: header(1, None),
            body: FrameBody::Keyframe(Keyframe::new(Vec::new(), UiSnapshot::none(0))),
        };
        let mut hud = UiSnapshot::none(0);
        hud.screen = UiScreen::Pause;
        let other = Frame {
            header: header(1, None),
            body: FrameBody::Keyframe(Keyframe::new(Vec::new(), hud)),
        };
        assert_ne!(base.payload_digest(), other.payload_digest());
    }
}
