//! Renderer-only presentation state machine for accepted keyframes and deltas.
//!
//! The bridge validates frame lifecycle and applies a frame atomically to its
//! own presentation projection. It never owns a `Game`, simulation state or a
//! mutable simulation reference, and it exposes no command/authoritative input
//! channel. A rejected frame changes no presentation entity, UI or accepted
//! base, but latches `needs_keyframe` so only a self-contained keyframe recovers.
//!
//! ## Recovery and presentation-only mutation
//!
//! When a frame is rejected the bridge latches `needs_keyframe` and keeps the
//! rejection that caused the latch until a valid keyframe clears it. While
//! latched, deltas are always rejected with [`FrameRejection::NeedsKeyframe`]
//! (including an otherwise idempotent replay of an accepted delta). Replaying
//! the identical accepted keyframe is the recovery path: it revalidates and
//! fully reapplies that keyframe, clears the latch/request/rejection and bumps
//! the renderer-local `render_epoch` so presentation objects/caches are rebuilt.
//! It never changes a controller/session `GenerationId`, command acceptance or
//! simulation state. [`PresentationBridge::request_fresh_keyframe`] marks the
//! same presentation-only recovery path for renderer-local cache/context loss.
//!
//! Slot history (`high_water` plus tombstones) persists across routine
//! keyframes within one session/generation, so historical IDs are never freed
//! by a checkpoint. Only a new authoritative session or generation resets it.

use std::collections::{BTreeMap, BTreeSet};

use bevy::prelude::Resource;

use super::view::{
    AppearanceView, ClientAnimationView, CosmeticEventPayloadView, CosmeticEventView, DeltaView,
    EntityUpdateView, FacingView, FrameHeaderView, GenerationId, KeyframeView,
    PRESENTATION_VIEW_SCHEMA_VERSION, PositionView, PresentationEntityId, PresentationEntityView,
    PresentationFrameView, PresentationPayloadView, SessionId, SnapshotId, Tick, TickDurationView,
    UiSnapshotView, VerifiedPayloadDigest,
};

/// Entity-list section named by [`FrameRejection::NonCanonicalOrder`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntitySection {
    /// `KeyframeView::entities`.
    Keyframe,
    /// `DeltaView::spawns`.
    Spawns,
    /// `DeltaView::updates`.
    Updates,
    /// `DeltaView::retired`.
    Retired,
}

/// Typed reason a candidate frame was rejected without changing render state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FrameRejection {
    /// Frame schema is not the local presentation view schema.
    UnsupportedSchema {
        /// Schema carried by the frame.
        got: u16,
        /// Schema supported by this bridge.
        expected: u16,
    },
    /// Snapshot sequence 0 is invalid; sequences start at 1.
    InvalidSequence {
        /// Invalid sequence carried by the frame.
        got: u64,
    },
    /// Tick duration is not the exact canonical `1/30` rational.
    UnsupportedTickDuration {
        /// Duration carried by the frame.
        got: TickDurationView,
    },
    /// Keyframe header carried a base snapshot.
    KeyframeHasBase,
    /// Delta header omitted its required base snapshot.
    DeltaWithoutBase,
    /// Delta arrived before any keyframe initialized the bridge.
    MissingAcceptedBase,
    /// Delta (including an accepted delta replay) arrived while latched.
    NeedsKeyframe,
    /// Delta base did not equal the accepted snapshot.
    WrongBase {
        /// Snapshot the bridge accepted.
        expected: SnapshotId,
        /// Base carried by the delta.
        got: SnapshotId,
    },
    /// Delta snapshot session does not match its base/session.
    WrongSession {
        /// Expected session.
        expected: SessionId,
        /// Got session.
        got: SessionId,
    },
    /// Delta snapshot generation does not match its base generation.
    WrongGeneration {
        /// Expected generation.
        expected: GenerationId,
        /// Got generation.
        got: GenerationId,
    },
    /// Delta is not exactly one sequence after its base.
    NonAdjacentSequence {
        /// Expected next sequence.
        expected: u64,
        /// Got sequence.
        got: u64,
    },
    /// Base sequence has no successor.
    SequenceOverflow {
        /// Base sequence that cannot be incremented.
        base: u64,
    },
    /// Post-step tick regressed while the snapshot sequence advanced.
    TickRegressed {
        /// Accepted tick boundary.
        accepted: Tick,
        /// Regressed tick carried by the frame.
        got: Tick,
    },
    /// Same accepted snapshot replay carried a different compatible header
    /// tick/duration despite an identical payload digest.
    ReplayHeaderMismatch {
        /// Conflicting snapshot identity.
        snapshot: SnapshotId,
    },
    /// An older snapshot for the accepted session/generation arrived.
    StaleSnapshot {
        /// Snapshot the bridge accepted.
        accepted: SnapshotId,
        /// Stale snapshot offered.
        got: SnapshotId,
    },
    /// An older generation for the accepted session arrived.
    StaleGeneration {
        /// Generation the bridge accepted.
        accepted: GenerationId,
        /// Stale generation offered.
        got: GenerationId,
    },
    /// Same snapshot identity arrived with a conflicting digest or frame kind.
    DigestMismatch {
        /// Conflicting snapshot identity.
        snapshot: SnapshotId,
    },
    /// Entity IDs in a section were not strictly increasing by slot.
    NonCanonicalOrder {
        /// Section with non-canonical order.
        section: EntitySection,
        /// Previous slot in the section.
        previous_slot: u32,
        /// Current slot that was not strictly greater.
        next_slot: u32,
    },
    /// An entity appeared more than once in a frame or across sections.
    DuplicateEntity {
        /// Duplicated identity.
        id: PresentationEntityId,
    },
    /// Entity generation does not match the frame generation.
    EntityGenerationMismatch {
        /// Offending entity identity.
        id: PresentationEntityId,
        /// Frame generation.
        frame_generation: GenerationId,
    },
    /// Update or retire referenced an entity absent from accepted state.
    MissingEntity {
        /// Unknown identity.
        id: PresentationEntityId,
    },
    /// Spawn referenced an entity already present in accepted state.
    AlreadyExists {
        /// Existing identity.
        id: PresentationEntityId,
    },
    /// New slot was not strictly greater than the generation high-water mark.
    SlotAlreadyUsed {
        /// Offending identity.
        id: PresentationEntityId,
        /// Highest slot ever allocated in the current generation.
        high_water: u32,
    },
    /// Retired or checkpoint-dropped slot was resurrected in the same generation.
    RetiredSlotResurrected {
        /// Tombstoned identity.
        id: PresentationEntityId,
    },
    /// `EntityUpdateView` carried no change at all.
    EmptyEntityUpdate {
        /// Offending identity.
        id: PresentationEntityId,
    },
    /// Position was non-finite.
    InvalidPosition,
    /// Facing was non-finite.
    InvalidFacing,
    /// Appearance channels or size were invalid.
    InvalidAppearance,
    /// Animation state was invalid (for example zero duration ticks or an
    /// inconsistent source-timed attack state).
    InvalidAnimation,
    /// Delta UI revision was not strictly greater than the accepted revision.
    UiRevisionNotIncreasing {
        /// Accepted UI revision.
        previous: u64,
        /// Revision carried by the delta.
        got: u64,
    },
    /// Keyframe UI revision regressed within one session/generation.
    UiRevisionRegressed {
        /// Accepted UI revision.
        previous: u64,
        /// Revision carried by the keyframe.
        got: u64,
    },
    /// Delta changed UI revision but repeated the same complete screen.
    UiNotChanged {
        /// Revision carried by the delta.
        revision: u64,
    },
}

/// Successful frame application outcome.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FrameOutcome {
    /// A keyframe was accepted and became the new accepted base.
    AppliedKeyframe {
        /// True when state was initialized, recovered after a latch, or reset by
        /// a session/generation transition; the renderer drops mapped objects and
        /// caches and snaps to the new state.
        lifecycle_reset: bool,
        /// Number of entities in the new keyframe.
        entity_count: usize,
    },
    /// A delta was accepted and applied atomically.
    AppliedDelta {
        /// Number of spawned entities.
        spawned: usize,
        /// Number of updated entities.
        updated: usize,
        /// Number of retired entities.
        retired: usize,
    },
    /// An identical previously accepted frame was replayed unchanged while
    /// the bridge was not latched.
    IdempotentReplay,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AcceptedKind {
    Keyframe,
    Delta,
}

impl AcceptedKind {
    fn from_payload(payload: &PresentationPayloadView) -> Self {
        match payload {
            PresentationPayloadView::Keyframe(_) => Self::Keyframe,
            PresentationPayloadView::Delta(_) => Self::Delta,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct AcceptedFrame {
    schema: u16,
    kind: AcceptedKind,
    snapshot: SnapshotId,
    /// Header base that was accepted with this frame: `None` for a keyframe,
    /// the accepted prior snapshot for a delta. Replay identity checks it
    /// exactly so a forged base cannot skip header validation.
    base: Option<SnapshotId>,
    tick: Tick,
    tick_duration: TickDurationView,
    payload_digest: VerifiedPayloadDigest,
}

/// Per-generation slot allocation history, presentation-only.
#[derive(Clone, Debug, Default)]
struct GenerationHistory {
    session: Option<SessionId>,
    generation: Option<GenerationId>,
    /// Highest slot allocated in this generation, if any slot was seen.
    high_water: Option<u32>,
    /// Slots freed/tombstoned in this generation; never reusable until a new
    /// authoritative session or generation resets the history.
    retired: BTreeSet<u32>,
}

impl GenerationHistory {
    fn new(session: SessionId, generation: GenerationId) -> Self {
        Self {
            session: Some(session),
            generation: Some(generation),
            high_water: None,
            retired: BTreeSet::new(),
        }
    }

    fn matches(&self, snapshot: SnapshotId) -> bool {
        self.session == Some(snapshot.session) && self.generation == Some(snapshot.generation)
    }
}

/// Accepted presentation entity state.
///
/// This is renderer projection state only: no simulation entity, command or
/// mutable gameplay reference is stored here.
#[derive(Clone, Debug, PartialEq)]
pub struct PresentationEntityState {
    id: PresentationEntityId,
    position: PositionView,
    facing: FacingView,
    animation: ClientAnimationView,
    appearance: AppearanceView,
    pub(crate) motion_serial: u64,
    pub(crate) reset_serial: u64,
}

impl PresentationEntityState {
    /// Stable presentation identity.
    pub fn id(&self) -> PresentationEntityId {
        self.id
    }

    /// Latest accepted target position.
    pub fn position(&self) -> PositionView {
        self.position
    }

    /// Latest accepted facing.
    pub fn facing(&self) -> FacingView {
        self.facing
    }

    /// Latest accepted typed animation availability (`Known` semantic state,
    /// explicit closed `Unavailable` reason, exact protocol v4+ source-timed
    /// `TimedAttack` metadata, or exact protocol v5 source-timed
    /// `TimedProjectile` metadata; never an inferred idle/tick-rounded
    /// fallback).
    pub fn animation(&self) -> ClientAnimationView {
        self.animation
    }

    /// Latest accepted appearance.
    pub fn appearance(&self) -> AppearanceView {
        self.appearance
    }
}

/// Presentation-only bridge state and frame validator.
///
/// The bridge consumes validated frame views from a cursor or host adapter and
/// holds no authoritative simulation or UI revision authority: accepted UI is
/// stored only as a read-only projection for the display layer and is never
/// interpolated. Presentation-side mutations that are safe to differ from
/// simulation are limited to procedural appearance resolution, cosmetic event
/// consumption, interpolation/playheads, renderer-local keyframe requests and
/// the renderer epoch; none of these change accepted authoritative identity,
/// generation, command acceptance or saves.
#[derive(Resource, Debug)]
pub struct PresentationBridge {
    accepted: Option<AcceptedFrame>,
    needs_keyframe: bool,
    keyframe_request_pending: bool,
    entities: BTreeMap<PresentationEntityId, PresentationEntityState>,
    ui: UiSnapshotView,
    last_cosmetic_events: Vec<CosmeticEventView>,
    last_cosmetic_event_payloads: Vec<CosmeticEventPayloadView>,
    last_rejection: Option<FrameRejection>,
    history: GenerationHistory,
    render_epoch: u64,
    next_serial: u64,
    accepted_frames: u64,
    rejected_frames: u64,
}

impl Default for PresentationBridge {
    fn default() -> Self {
        Self {
            accepted: None,
            needs_keyframe: false,
            keyframe_request_pending: false,
            entities: BTreeMap::new(),
            ui: UiSnapshotView::none(),
            last_cosmetic_events: Vec::new(),
            last_cosmetic_event_payloads: Vec::new(),
            last_rejection: None,
            history: GenerationHistory::default(),
            render_epoch: 0,
            next_serial: 1,
            accepted_frames: 0,
            rejected_frames: 0,
        }
    }
}

impl PresentationBridge {
    /// Creates an empty bridge awaiting its first self-contained keyframe.
    pub fn new() -> Self {
        Self::default()
    }

    /// Accepted snapshot base, if any frame has been accepted.
    pub fn accepted_snapshot(&self) -> Option<SnapshotId> {
        self.accepted.as_ref().map(|accepted| accepted.snapshot)
    }

    /// Accepted frame tick boundary, if any.
    pub fn accepted_tick(&self) -> Option<Tick> {
        self.accepted.as_ref().map(|accepted| accepted.tick)
    }

    /// Accepted exact rational tick duration, if any frame has been accepted.
    pub fn accepted_tick_duration(&self) -> Option<TickDurationView> {
        self.accepted
            .as_ref()
            .map(|accepted| accepted.tick_duration)
    }

    /// Latched recovery flag: true after any rejected frame or renderer-local
    /// keyframe request until a valid self-contained keyframe clears it.
    pub fn needs_keyframe(&self) -> bool {
        self.needs_keyframe
    }

    /// Renderer-local lifecycle epoch.
    ///
    /// Increments when state is initialized, recovered after a latch, or reset
    /// by a session/generation transition. The presentation system drops all
    /// mapped Bevy objects and caches when this changes. It is presentation
    /// state only and never a simulation `GenerationId`.
    pub fn render_epoch(&self) -> u64 {
        self.render_epoch
    }

    /// Latest accepted complete UI snapshot (never interpolated).
    pub fn ui(&self) -> &UiSnapshotView {
        &self.ui
    }

    /// Latest accepted frame's cosmetic hints in explicit source order.
    pub fn last_cosmetic_events(&self) -> &[CosmeticEventView] {
        &self.last_cosmetic_events
    }

    /// Latest accepted frame's cosmetic payloads aligned with
    /// [`Self::last_cosmetic_events`]. When the source frame supplied
    /// payloads, this vector has the same length and order and each token
    /// equals `payload.kind().token()`.
    pub fn last_cosmetic_event_payloads(&self) -> &[CosmeticEventPayloadView] {
        &self.last_cosmetic_event_payloads
    }

    /// Rejection that caused the current latch (or the first rejection after a
    /// renderer-local keyframe request). It remains available while latched and
    /// is cleared by the next accepted keyframe.
    pub fn last_rejection(&self) -> Option<&FrameRejection> {
        self.last_rejection.as_ref()
    }

    /// Count of accepted keyframes/deltas (idempotent replays excluded; a
    /// keyframe replay that performs latch recovery counts as applied).
    pub fn accepted_frame_count(&self) -> u64 {
        self.accepted_frames
    }

    /// Count of rejected frames.
    pub fn rejected_frame_count(&self) -> u64 {
        self.rejected_frames
    }

    /// Number of accepted presentation entities.
    pub fn entity_count(&self) -> usize {
        self.entities.len()
    }

    /// Accepted entity by stable presentation ID.
    pub fn entity(&self, id: PresentationEntityId) -> Option<&PresentationEntityState> {
        self.entities.get(&id)
    }

    /// Accepted entities in deterministic ID order.
    pub fn entities(&self) -> impl Iterator<Item = &PresentationEntityState> {
        self.entities.values()
    }

    /// Consumes one pending non-authoritative keyframe request.
    ///
    /// The plugin calls this when a rejection latches recovery; a host/cursor
    /// may also use it to arrange the next self-contained keyframe. The bridge
    /// itself never requests a generation change or alters command acceptance.
    pub fn take_keyframe_request(&mut self) -> bool {
        core::mem::take(&mut self.keyframe_request_pending)
    }

    /// Requests a fresh self-contained keyframe without changing accepted IDs,
    /// generation, entities, UI or any authoritative state.
    ///
    /// Intended for renderer-local cache/context loss. While latched, deltas are
    /// rejected; an identical replay of the latest accepted keyframe is a valid
    /// recovery that rebuilds renderer mapping and bumps `render_epoch`.
    pub fn request_fresh_keyframe(&mut self) {
        self.needs_keyframe = true;
        self.keyframe_request_pending = true;
    }

    /// Validates and applies one frame atomically.
    ///
    /// Validation covers the whole header and payload before any entity, UI or
    /// accepted-base mutation. On `Err`, accepted state is untouched and
    /// `needs_keyframe` is latched.
    pub fn apply_frame(
        &mut self,
        frame: PresentationFrameView,
    ) -> Result<FrameOutcome, FrameRejection> {
        let PresentationFrameView {
            header,
            payload,
            payload_digest,
        } = frame;
        let snapshot = header.snapshot;
        let kind = AcceptedKind::from_payload(&payload);

        if header.schema != PRESENTATION_VIEW_SCHEMA_VERSION {
            return Err(self.reject(FrameRejection::UnsupportedSchema {
                got: header.schema,
                expected: PRESENTATION_VIEW_SCHEMA_VERSION,
            }));
        }
        if snapshot.seq == 0 {
            return Err(self.reject(FrameRejection::InvalidSequence { got: snapshot.seq }));
        }
        if header.tick_duration != TickDurationView::CANONICAL_1_30 {
            return Err(self.reject(FrameRejection::UnsupportedTickDuration {
                got: header.tick_duration,
            }));
        }

        if let Some(accepted) = self.accepted.clone() {
            if accepted.snapshot == snapshot {
                if accepted.payload_digest != payload_digest || accepted.kind != kind {
                    return Err(self.reject(FrameRejection::DigestMismatch { snapshot }));
                }
                if accepted.tick != header.tick || accepted.tick_duration != header.tick_duration {
                    return Err(self.reject(FrameRejection::ReplayHeaderMismatch { snapshot }));
                }
                if let Err(rejection) = validate_replay_header_base(&accepted, &header) {
                    return Err(self.reject(rejection));
                }
                if self.needs_keyframe {
                    if accepted.kind == AcceptedKind::Delta {
                        return Err(self.reject(FrameRejection::NeedsKeyframe));
                    }
                    let PresentationPayloadView::Keyframe(keyframe) = payload else {
                        return Err(self.reject(FrameRejection::DigestMismatch { snapshot }));
                    };
                    let history = self.history.clone();
                    if let Err(rejection) = validate_keyframe(
                        &snapshot,
                        &keyframe,
                        &history,
                        &self.entities,
                        &self.ui,
                        true,
                    ) {
                        return Err(self.reject(rejection));
                    }
                    // Identical accepted keyframe replay while latched: recover
                    // by fully reapplying it and rebuilding renderer mapping.
                    return Ok(self.apply_keyframe(header, payload_digest, keyframe, false));
                }
                return Ok(FrameOutcome::IdempotentReplay);
            }

            if accepted.snapshot.session == snapshot.session
                && accepted.snapshot.generation == snapshot.generation
                && snapshot.seq < accepted.snapshot.seq
            {
                return Err(self.reject(FrameRejection::StaleSnapshot {
                    accepted: accepted.snapshot,
                    got: snapshot,
                }));
            }
            if accepted.snapshot.session == snapshot.session
                && snapshot.generation < accepted.snapshot.generation
            {
                return Err(self.reject(FrameRejection::StaleGeneration {
                    accepted: accepted.snapshot.generation,
                    got: snapshot.generation,
                }));
            }
            if accepted.snapshot.session == snapshot.session
                && accepted.snapshot.generation == snapshot.generation
                && header.tick < accepted.tick
            {
                return Err(self.reject(FrameRejection::TickRegressed {
                    accepted: accepted.tick,
                    got: header.tick,
                }));
            }
        }

        match payload {
            PresentationPayloadView::Keyframe(keyframe) => {
                if header.base.is_some() {
                    return Err(self.reject(FrameRejection::KeyframeHasBase));
                }
                let history_reset = !self.history.matches(snapshot);
                let history = if history_reset {
                    GenerationHistory::new(snapshot.session, snapshot.generation)
                } else {
                    self.history.clone()
                };
                if let Err(rejection) = validate_keyframe(
                    &snapshot,
                    &keyframe,
                    &history,
                    &self.entities,
                    &self.ui,
                    !history_reset,
                ) {
                    return Err(self.reject(rejection));
                }
                Ok(self.apply_keyframe(header, payload_digest, keyframe, history_reset))
            }
            PresentationPayloadView::Delta(delta) => {
                self.validate_delta_header(&header)?;
                self.validate_delta(&snapshot, &delta)?;
                Ok(self.apply_delta(header, payload_digest, delta))
            }
        }
    }

    fn reject(&mut self, rejection: FrameRejection) -> FrameRejection {
        if !self.needs_keyframe || self.last_rejection.is_none() {
            self.last_rejection = Some(rejection.clone());
        }
        self.needs_keyframe = true;
        self.keyframe_request_pending = true;
        self.rejected_frames = self.rejected_frames.saturating_add(1);
        rejection
    }

    fn validate_delta_header(&mut self, header: &FrameHeaderView) -> Result<(), FrameRejection> {
        let Some(base) = header.base else {
            return Err(self.reject(FrameRejection::DeltaWithoutBase));
        };
        if self.needs_keyframe {
            return Err(self.reject(FrameRejection::NeedsKeyframe));
        }
        let Some(accepted) = self.accepted.clone() else {
            return Err(self.reject(FrameRejection::MissingAcceptedBase));
        };
        if base != accepted.snapshot {
            return Err(self.reject(FrameRejection::WrongBase {
                expected: accepted.snapshot,
                got: base,
            }));
        }
        let snapshot = header.snapshot;
        if snapshot.session != base.session {
            return Err(self.reject(FrameRejection::WrongSession {
                expected: base.session,
                got: snapshot.session,
            }));
        }
        if snapshot.generation != base.generation {
            return Err(self.reject(FrameRejection::WrongGeneration {
                expected: base.generation,
                got: snapshot.generation,
            }));
        }
        let Some(expected_seq) = base.seq.checked_add(1) else {
            return Err(self.reject(FrameRejection::SequenceOverflow { base: base.seq }));
        };
        if snapshot.seq != expected_seq {
            return Err(self.reject(FrameRejection::NonAdjacentSequence {
                expected: expected_seq,
                got: snapshot.seq,
            }));
        }
        Ok(())
    }

    fn validate_delta(
        &mut self,
        snapshot: &SnapshotId,
        delta: &DeltaView,
    ) -> Result<(), FrameRejection> {
        let generation = snapshot.generation;
        let mut seen = BTreeSet::new();

        let mut previous: Option<u32> = None;
        for id in &delta.retired {
            ensure_entity_generation(*id, generation).map_err(|r| self.reject(r))?;
            if !seen.insert(*id) {
                return Err(self.reject(FrameRejection::DuplicateEntity { id: *id }));
            }
            check_order(&mut previous, EntitySection::Retired, *id).map_err(|r| self.reject(r))?;
            if !self.entities.contains_key(id) {
                return Err(self.reject(FrameRejection::MissingEntity { id: *id }));
            }
        }

        previous = None;
        for spawn in &delta.spawns {
            ensure_entity_generation(spawn.id, generation).map_err(|r| self.reject(r))?;
            if !seen.insert(spawn.id) {
                return Err(self.reject(FrameRejection::DuplicateEntity { id: spawn.id }));
            }
            check_order(&mut previous, EntitySection::Spawns, spawn.id)
                .map_err(|r| self.reject(r))?;
            validate_entity_values(spawn).map_err(|r| self.reject(r))?;
            if self.entities.contains_key(&spawn.id) {
                return Err(self.reject(FrameRejection::AlreadyExists { id: spawn.id }));
            }
            let slot = spawn.id.slot;
            if self.history.retired.contains(&slot) {
                return Err(self.reject(FrameRejection::RetiredSlotResurrected { id: spawn.id }));
            }
            if let Some(high_water) = self.history.high_water
                && slot <= high_water
            {
                return Err(self.reject(FrameRejection::SlotAlreadyUsed {
                    id: spawn.id,
                    high_water,
                }));
            }
        }

        previous = None;
        for update in &delta.updates {
            ensure_entity_generation(update.id, generation).map_err(|r| self.reject(r))?;
            if !seen.insert(update.id) {
                return Err(self.reject(FrameRejection::DuplicateEntity { id: update.id }));
            }
            check_order(&mut previous, EntitySection::Updates, update.id)
                .map_err(|r| self.reject(r))?;
            if !self.entities.contains_key(&update.id) {
                return Err(self.reject(FrameRejection::MissingEntity { id: update.id }));
            }
            validate_update_values(update).map_err(|r| self.reject(r))?;
        }

        if let Some(ui) = &delta.ui {
            if ui.revision <= self.ui.revision {
                return Err(self.reject(FrameRejection::UiRevisionNotIncreasing {
                    previous: self.ui.revision,
                    got: ui.revision,
                }));
            }
            if !ui.screen_changed(&self.ui) {
                return Err(self.reject(FrameRejection::UiNotChanged {
                    revision: ui.revision,
                }));
            }
        }
        Ok(())
    }

    fn apply_keyframe(
        &mut self,
        header: FrameHeaderView,
        payload_digest: VerifiedPayloadDigest,
        keyframe: KeyframeView,
        history_reset: bool,
    ) -> FrameOutcome {
        let snapshot = header.snapshot;
        let lifecycle_reset = self.needs_keyframe || history_reset;

        let old_entities = core::mem::take(&mut self.entities);
        if history_reset {
            self.history = GenerationHistory::new(snapshot.session, snapshot.generation);
            self.history.high_water = keyframe.entities.last().map(|entity| entity.id.slot);
        } else {
            let new_ids: BTreeSet<PresentationEntityId> =
                keyframe.entities.iter().map(|entity| entity.id).collect();
            for id in old_entities.keys() {
                if !new_ids.contains(id) {
                    self.history.retired.insert(id.slot);
                }
            }
            if let Some(last) = keyframe.entities.last() {
                self.history.high_water = Some(
                    self.history
                        .high_water
                        .map_or(last.id.slot, |high_water| high_water.max(last.id.slot)),
                );
            }
        }

        let mut next_serial = self.next_serial;
        for entity in keyframe.entities {
            let state = PresentationEntityState {
                id: entity.id,
                position: entity.position,
                facing: entity.facing,
                animation: entity.animation,
                appearance: entity.appearance,
                motion_serial: fresh_serial(&mut next_serial),
                reset_serial: fresh_serial(&mut next_serial),
            };
            self.entities.insert(state.id, state);
        }
        self.next_serial = next_serial;
        self.ui = keyframe.ui;
        self.last_cosmetic_events = keyframe.cosmetic_events;
        self.last_cosmetic_event_payloads = keyframe.cosmetic_event_payloads;
        self.accepted = Some(AcceptedFrame {
            schema: header.schema,
            kind: AcceptedKind::Keyframe,
            snapshot,
            base: header.base,
            tick: header.tick,
            tick_duration: header.tick_duration,
            payload_digest,
        });
        self.needs_keyframe = false;
        self.keyframe_request_pending = false;
        self.last_rejection = None;
        self.accepted_frames = self.accepted_frames.saturating_add(1);
        if lifecycle_reset {
            self.render_epoch = self.render_epoch.saturating_add(1);
        }
        FrameOutcome::AppliedKeyframe {
            lifecycle_reset,
            entity_count: self.entities.len(),
        }
    }

    fn apply_delta(
        &mut self,
        header: FrameHeaderView,
        payload_digest: VerifiedPayloadDigest,
        delta: DeltaView,
    ) -> FrameOutcome {
        let retired = delta.retired.len();
        let spawned = delta.spawns.len();
        let updated = delta.updates.len();
        let mut next_serial = self.next_serial;

        for id in delta.retired {
            self.entities.remove(&id);
            self.history.retired.insert(id.slot);
        }
        for spawn in delta.spawns {
            self.history.high_water = Some(
                self.history
                    .high_water
                    .map_or(spawn.id.slot, |high_water| high_water.max(spawn.id.slot)),
            );
            let state = PresentationEntityState {
                id: spawn.id,
                position: spawn.position,
                facing: spawn.facing,
                animation: spawn.animation,
                appearance: spawn.appearance,
                motion_serial: fresh_serial(&mut next_serial),
                reset_serial: fresh_serial(&mut next_serial),
            };
            self.entities.insert(state.id, state);
        }
        for update in delta.updates {
            let Some(state) = self.entities.get_mut(&update.id) else {
                continue;
            };
            if let Some(position) = update.position
                && state.position != position
            {
                state.position = position;
                state.motion_serial = fresh_serial(&mut next_serial);
            }
            if let Some(facing) = update.facing {
                state.facing = facing;
            }
            if let Some(animation) = update.animation {
                // `None` above preserves the previous exact availability. A
                // present facet compares typed sequence/availability so
                // Known<->Unavailable transitions reset presentation timing
                // without ever fabricating an idle sequence.
                let sequence_changed = state.animation.sequence() != animation.sequence();
                state.animation = animation;
                if sequence_changed {
                    state.reset_serial = fresh_serial(&mut next_serial);
                }
            }
            if let Some(appearance) = update.appearance {
                state.appearance = appearance;
            }
        }
        self.next_serial = next_serial;
        self.last_cosmetic_events = delta.cosmetic_events;
        self.last_cosmetic_event_payloads = delta.cosmetic_event_payloads;
        if let Some(ui) = delta.ui {
            self.ui = ui;
        }
        self.accepted = Some(AcceptedFrame {
            schema: header.schema,
            kind: AcceptedKind::Delta,
            snapshot: header.snapshot,
            base: header.base,
            tick: header.tick,
            tick_duration: header.tick_duration,
            payload_digest,
        });
        self.needs_keyframe = false;
        self.keyframe_request_pending = false;
        self.last_rejection = None;
        self.accepted_frames = self.accepted_frames.saturating_add(1);

        FrameOutcome::AppliedDelta {
            spawned,
            updated,
            retired,
        }
    }
}

/// Validates a same-snapshot replay's `header.base` against the accepted frame
/// kind/base before any idempotence or latched recovery decision.
///
/// Keyframes must carry no base (`KeyframeHasBase`). Delta replays must carry a
/// present base that is structurally adjacent to the same snapshot (session,
/// generation and `seq == base.seq + 1`) and exactly equals the accepted base
/// (`WrongBase` otherwise). A forged base therefore cannot bypass normal header
/// validators or the keyframe/delta latch rules.
fn validate_replay_header_base(
    accepted: &AcceptedFrame,
    header: &FrameHeaderView,
) -> Result<(), FrameRejection> {
    match accepted.kind {
        AcceptedKind::Keyframe => {
            if header.base.is_some() {
                Err(FrameRejection::KeyframeHasBase)
            } else {
                Ok(())
            }
        }
        AcceptedKind::Delta => {
            let Some(base) = header.base else {
                return Err(FrameRejection::DeltaWithoutBase);
            };
            let snapshot = header.snapshot;
            if snapshot.session != base.session {
                return Err(FrameRejection::WrongSession {
                    expected: base.session,
                    got: snapshot.session,
                });
            }
            if snapshot.generation != base.generation {
                return Err(FrameRejection::WrongGeneration {
                    expected: base.generation,
                    got: snapshot.generation,
                });
            }
            let Some(expected_next_seq) = base.seq.checked_add(1) else {
                return Err(FrameRejection::SequenceOverflow { base: base.seq });
            };
            if snapshot.seq != expected_next_seq {
                return Err(FrameRejection::NonAdjacentSequence {
                    expected: expected_next_seq,
                    got: snapshot.seq,
                });
            }
            let Some(expected_base) = accepted.base else {
                return Err(FrameRejection::ReplayHeaderMismatch { snapshot });
            };
            if base != expected_base {
                return Err(FrameRejection::WrongBase {
                    expected: expected_base,
                    got: base,
                });
            }
            Ok(())
        }
    }
}

fn fresh_serial(next_serial: &mut u64) -> u64 {
    let serial = *next_serial;
    *next_serial = next_serial.saturating_add(1);
    serial
}

fn check_order(
    previous: &mut Option<u32>,
    section: EntitySection,
    id: PresentationEntityId,
) -> Result<(), FrameRejection> {
    if let Some(previous_slot) = *previous
        && id.slot <= previous_slot
    {
        return Err(FrameRejection::NonCanonicalOrder {
            section,
            previous_slot,
            next_slot: id.slot,
        });
    }
    *previous = Some(id.slot);
    Ok(())
}

fn ensure_entity_generation(
    id: PresentationEntityId,
    frame_generation: GenerationId,
) -> Result<(), FrameRejection> {
    if id.generation != frame_generation {
        Err(FrameRejection::EntityGenerationMismatch {
            id,
            frame_generation,
        })
    } else {
        Ok(())
    }
}

fn validate_keyframe(
    snapshot: &SnapshotId,
    keyframe: &KeyframeView,
    history: &GenerationHistory,
    current: &BTreeMap<PresentationEntityId, PresentationEntityState>,
    current_ui: &UiSnapshotView,
    check_ui_history: bool,
) -> Result<(), FrameRejection> {
    let mut seen = BTreeSet::new();
    let mut previous: Option<u32> = None;
    for entity in &keyframe.entities {
        ensure_entity_generation(entity.id, snapshot.generation)?;
        if !seen.insert(entity.id) {
            return Err(FrameRejection::DuplicateEntity { id: entity.id });
        }
        check_order(&mut previous, EntitySection::Keyframe, entity.id)?;
        validate_entity_values(entity)?;
        let slot = entity.id.slot;
        if history.retired.contains(&slot) {
            return Err(FrameRejection::RetiredSlotResurrected { id: entity.id });
        }
        if let Some(high_water) = history.high_water
            && slot <= high_water
            && !current.contains_key(&entity.id)
        {
            return Err(FrameRejection::SlotAlreadyUsed {
                id: entity.id,
                high_water,
            });
        }
    }
    if check_ui_history {
        if keyframe.ui.revision < current_ui.revision {
            return Err(FrameRejection::UiRevisionRegressed {
                previous: current_ui.revision,
                got: keyframe.ui.revision,
            });
        }
        if keyframe.ui.screen_changed(current_ui) && keyframe.ui.revision <= current_ui.revision {
            return Err(FrameRejection::UiRevisionNotIncreasing {
                previous: current_ui.revision,
                got: keyframe.ui.revision,
            });
        }
    }
    Ok(())
}

fn validate_entity_values(entity: &PresentationEntityView) -> Result<(), FrameRejection> {
    if !entity.position.is_valid() {
        return Err(FrameRejection::InvalidPosition);
    }
    if !entity.facing.is_valid() {
        return Err(FrameRejection::InvalidFacing);
    }
    if !entity.appearance.is_valid() {
        return Err(FrameRejection::InvalidAppearance);
    }
    if !entity.animation.is_valid() {
        return Err(FrameRejection::InvalidAnimation);
    }
    Ok(())
}

fn validate_update_values(update: &EntityUpdateView) -> Result<(), FrameRejection> {
    if update.is_empty() {
        return Err(FrameRejection::EmptyEntityUpdate { id: update.id });
    }
    if let Some(position) = update.position
        && !position.is_valid()
    {
        return Err(FrameRejection::InvalidPosition);
    }
    if let Some(facing) = update.facing
        && !facing.is_valid()
    {
        return Err(FrameRejection::InvalidFacing);
    }
    if let Some(appearance) = update.appearance
        && !appearance.is_valid()
    {
        return Err(FrameRejection::InvalidAppearance);
    }
    if let Some(animation) = update.animation
        && !animation.is_valid()
    {
        return Err(FrameRejection::InvalidAnimation);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presentation::view::{
        AnimStateView, AnimationUnavailableView, KeyframeView, ProjectileSkillView, SnapshotId,
        TimedAttackModeView, TimedAttackView, TimedProjectileView,
    };

    fn snapshot(session: u64, generation: u32, seq: u64) -> SnapshotId {
        SnapshotId::new(SessionId(session), GenerationId(generation), seq)
    }

    fn entity(slot: u32, generation: u32, x: f32, y: f32) -> PresentationEntityView {
        PresentationEntityView::new(
            PresentationEntityId {
                slot,
                generation: GenerationId(generation),
            },
            PositionView::new(x, y),
            ClientAnimationView::Known(AnimStateView::idle(1)),
            AppearanceView::placeholder(1, [0.87, 0.31, 0.15], [10.0, 10.0]),
        )
    }

    fn digest(byte: u8) -> VerifiedPayloadDigest {
        VerifiedPayloadDigest::from_client_api_sha256([byte; 32])
    }

    fn keyframe_frame(
        snap: SnapshotId,
        digest_byte: u8,
        entities: Vec<PresentationEntityView>,
        ui: UiSnapshotView,
    ) -> PresentationFrameView {
        PresentationFrameView::keyframe(
            snap,
            Tick(snap.seq),
            TickDurationView::CANONICAL_1_30,
            digest(digest_byte),
            KeyframeView::new(entities, ui),
        )
    }

    fn delta_frame(
        snap: SnapshotId,
        base: SnapshotId,
        digest_byte: u8,
        delta: DeltaView,
    ) -> PresentationFrameView {
        PresentationFrameView::delta(
            snap,
            base,
            Tick(snap.seq),
            TickDurationView::CANONICAL_1_30,
            digest(digest_byte),
            delta,
        )
    }

    fn valid_keyframe() -> (PresentationBridge, SnapshotId) {
        let mut bridge = PresentationBridge::new();
        let snap = snapshot(1, 0, 1);
        let frame = keyframe_frame(
            snap,
            1,
            vec![entity(1, 0, 0.0, 0.0), entity(2, 0, 5.0, 5.0)],
            UiSnapshotView::screen(1, 10),
        );
        assert_eq!(
            bridge.apply_frame(frame).unwrap(),
            FrameOutcome::AppliedKeyframe {
                lifecycle_reset: true,
                entity_count: 2
            }
        );
        (bridge, snap)
    }

    #[test]
    fn keyframe_initializes_state_and_replays_idempotently() {
        let (bridge, snap) = valid_keyframe();
        assert_eq!(bridge.accepted_snapshot(), Some(snap));
        assert!(!bridge.needs_keyframe());
        assert_eq!(bridge.entity_count(), 2);
        assert_eq!(bridge.render_epoch(), 1);
        assert_eq!(bridge.ui(), &UiSnapshotView::screen(1, 10));
        assert_eq!(bridge.accepted_frame_count(), 1);
        assert_eq!(
            bridge.accepted_tick_duration(),
            Some(TickDurationView::CANONICAL_1_30)
        );

        let replay = keyframe_frame(
            snap,
            1,
            vec![entity(1, 0, 0.0, 0.0), entity(2, 0, 5.0, 5.0)],
            UiSnapshotView::screen(1, 10),
        );
        let mut bridge = bridge;
        assert_eq!(
            bridge.apply_frame(replay).unwrap(),
            FrameOutcome::IdempotentReplay
        );
        assert_eq!(bridge.accepted_snapshot(), Some(snap));
        assert_eq!(bridge.render_epoch(), 1);
        assert_eq!(bridge.entity_count(), 2);
        assert_eq!(bridge.accepted_frame_count(), 1);
    }

    #[test]
    fn conflicting_digest_stale_and_invalid_frames_do_not_mutate_state() {
        let (mut bridge, snap) = valid_keyframe();
        let before = (
            bridge.accepted_snapshot(),
            bridge.ui().clone(),
            bridge.entity_count(),
            bridge.render_epoch(),
            bridge
                .entity(PresentationEntityId {
                    slot: 1,
                    generation: GenerationId(0),
                })
                .cloned(),
        );

        let conflicting = keyframe_frame(
            snap,
            2,
            vec![entity(1, 0, 9.0, 9.0)],
            UiSnapshotView::none(),
        );
        assert_eq!(
            bridge.apply_frame(conflicting),
            Err(FrameRejection::DigestMismatch { snapshot: snap })
        );
        assert!(bridge.needs_keyframe());
        assert_eq!(
            bridge.last_rejection(),
            Some(&FrameRejection::DigestMismatch { snapshot: snap })
        );
        assert_eq!(bridge.rejected_frame_count(), 1);
        assert_eq!(
            (
                bridge.accepted_snapshot(),
                bridge.ui().clone(),
                bridge.entity_count(),
                bridge.render_epoch(),
                bridge
                    .entity(PresentationEntityId {
                        slot: 1,
                        generation: GenerationId(0),
                    })
                    .cloned()
            ),
            before
        );

        // While latched, even a structurally valid delta is refused.
        let delta = delta_frame(snapshot(1, 0, 2), snap, 3, DeltaView::empty());
        assert_eq!(
            bridge.apply_frame(delta),
            Err(FrameRejection::NeedsKeyframe)
        );
        assert!(bridge.needs_keyframe());
        assert_eq!(
            bridge.last_rejection(),
            Some(&FrameRejection::DigestMismatch { snapshot: snap }),
            "the rejection that caused the latch remains available while latched"
        );

        // A keyframe recovers the latch, clears the rejection, drops old state
        // and snaps via a new lifecycle epoch. Same generation UI/revision must
        // not regress; slot 3 is a fresh allocation beyond high-water 2.
        let recovery_snap = snapshot(1, 0, 2);
        let recovery = keyframe_frame(
            recovery_snap,
            4,
            vec![entity(3, 0, 7.0, 8.0)],
            UiSnapshotView::screen(2, 11),
        );
        assert_eq!(
            bridge.apply_frame(recovery).unwrap(),
            FrameOutcome::AppliedKeyframe {
                lifecycle_reset: true,
                entity_count: 1
            }
        );
        assert_eq!(bridge.accepted_snapshot(), Some(recovery_snap));
        assert!(!bridge.needs_keyframe());
        assert_eq!(bridge.last_rejection(), None);
        assert_eq!(bridge.entity_count(), 1);
        assert!(
            bridge
                .entity(PresentationEntityId {
                    slot: 1,
                    generation: GenerationId(0)
                })
                .is_none()
        );
        assert_eq!(bridge.render_epoch(), 2);
        assert_eq!(bridge.ui(), &UiSnapshotView::screen(2, 11));
    }

    #[test]
    fn delta_spawns_updates_retires_and_preserves_static_appearance() {
        let (mut bridge, snap) = valid_keyframe();
        let id1 = PresentationEntityId {
            slot: 1,
            generation: GenerationId(0),
        };
        let id2 = PresentationEntityId {
            slot: 2,
            generation: GenerationId(0),
        };
        let id3 = PresentationEntityId {
            slot: 3,
            generation: GenerationId(0),
        };
        let old_a = bridge.entity(id1).unwrap().clone();
        let blue = AppearanceView::placeholder(2, [0.1, 0.2, 0.9], [14.0, 14.0]);
        let green = AppearanceView::placeholder(3, [0.1, 0.8, 0.2], [8.0, 8.0]);
        let spawn = PresentationEntityView::new(
            id3,
            PositionView::new(1.0, 2.0),
            ClientAnimationView::Known(AnimStateView::idle(1)),
            green,
        );
        let mut delta = DeltaView {
            spawns: vec![spawn],
            updates: vec![EntityUpdateView::new(id1).with_position(PositionView::new(10.0, 0.0))],
            retired: vec![id2],
            cosmetic_events: vec![CosmeticEventView(7), CosmeticEventView(8)],
            cosmetic_event_payloads: Vec::new(),
            ui: Some(UiSnapshotView::screen(2, 11)),
        };
        let outcome = bridge
            .apply_frame(delta_frame(snapshot(1, 0, 2), snap, 2, delta.clone()))
            .unwrap();
        assert_eq!(
            outcome,
            FrameOutcome::AppliedDelta {
                spawned: 1,
                updated: 1,
                retired: 1
            }
        );
        assert!(!bridge.needs_keyframe());
        assert_eq!(bridge.entity_count(), 2);
        assert!(bridge.entity(id2).is_none());
        assert_eq!(bridge.ui(), &UiSnapshotView::screen(2, 11));
        assert_eq!(
            bridge.last_cosmetic_events(),
            &[CosmeticEventView(7), CosmeticEventView(8)]
        );
        let a = bridge.entity(id1).unwrap();
        assert_eq!(a.position(), PositionView::new(10.0, 0.0));
        assert_eq!(a.appearance(), old_a.appearance());
        assert_eq!(a.facing(), old_a.facing());
        assert_eq!(a.animation(), old_a.animation());
        assert_ne!(a.motion_serial, old_a.motion_serial);
        assert_eq!(a.reset_serial, old_a.reset_serial);
        assert_eq!(bridge.entity(id3).unwrap().appearance(), green);
        assert_eq!(bridge.render_epoch(), 1);

        // Appearance-only update changes appearance without restarting motion.
        let a_before = bridge.entity(id1).unwrap().clone();
        delta.spawns.clear();
        delta.retired.clear();
        delta.updates = vec![EntityUpdateView::new(id1).with_appearance(blue)];
        delta.cosmetic_events.clear();
        delta.ui = None;
        let outcome = bridge
            .apply_frame(delta_frame(snapshot(1, 0, 3), snapshot(1, 0, 2), 3, delta))
            .unwrap();
        assert_eq!(
            outcome,
            FrameOutcome::AppliedDelta {
                spawned: 0,
                updated: 1,
                retired: 0
            }
        );
        let a = bridge.entity(id1).unwrap();
        assert_eq!(a.appearance(), blue);
        assert_eq!(a.position(), a_before.position());
        assert_eq!(a.motion_serial, a_before.motion_serial);
        assert_eq!(a.reset_serial, a_before.reset_serial);
        assert_eq!(bridge.ui(), &UiSnapshotView::screen(2, 11));
        assert!(bridge.last_cosmetic_events().is_empty());
    }

    #[test]
    fn unavailable_animation_is_preserved_and_never_defaulted_to_idle() {
        let unavailable =
            ClientAnimationView::Unavailable(AnimationUnavailableView::HeroAnimationNotModelled);
        let actor_unavailable = ClientAnimationView::Unavailable(
            AnimationUnavailableView::ActorModeDoesNotDistinguishIdleWalkOrStand,
        );
        let mut bridge = PresentationBridge::new();
        let snap = snapshot(1, 0, 1);
        let id = PresentationEntityId {
            slot: 1,
            generation: GenerationId(0),
        };
        let entity = PresentationEntityView::new(
            id,
            PositionView::ORIGIN,
            unavailable,
            AppearanceView::placeholder(1, [0.5, 0.5, 0.5], [10.0, 10.0]),
        );
        bridge
            .apply_frame(keyframe_frame(
                snap,
                1,
                vec![entity],
                UiSnapshotView::none(),
            ))
            .unwrap();
        assert_eq!(bridge.entity(id).unwrap().animation(), unavailable);

        // Position-only update (`animation: None`) preserves the exact
        // unavailable state instead of inventing Known/Idle.
        let position_only = EntityUpdateView::new(id).with_position(PositionView::new(4.0, 0.0));
        bridge
            .apply_frame(delta_frame(
                snapshot(1, 0, 2),
                snap,
                2,
                DeltaView {
                    updates: vec![position_only],
                    ..DeltaView::empty()
                },
            ))
            .unwrap();
        let after_position = bridge.entity(id).unwrap().clone();
        assert_eq!(after_position.position(), PositionView::new(4.0, 0.0));
        assert_eq!(after_position.animation(), unavailable);

        // Explicit typed unavailable updates are real changes, distinct from
        // `None` and from any known idle state.
        bridge
            .apply_frame(delta_frame(
                snapshot(1, 0, 3),
                snapshot(1, 0, 2),
                3,
                DeltaView {
                    updates: vec![EntityUpdateView::new(id).with_animation(actor_unavailable)],
                    ..DeltaView::empty()
                },
            ))
            .unwrap();
        let after_reason = bridge.entity(id).unwrap().clone();
        assert_eq!(after_reason.animation(), actor_unavailable);
        assert_ne!(
            after_reason.animation(),
            ClientAnimationView::Known(AnimStateView::idle(1))
        );

        // Transitioning from unavailable to a known semantic state resets the
        // presentation reset serial just like a known sequence change.
        let known_idle = ClientAnimationView::Known(AnimStateView::idle(1));
        bridge
            .apply_frame(delta_frame(
                snapshot(1, 0, 4),
                snapshot(1, 0, 3),
                4,
                DeltaView {
                    updates: vec![EntityUpdateView::new(id).with_animation(known_idle)],
                    ..DeltaView::empty()
                },
            ))
            .unwrap();
        let after_known = bridge.entity(id).unwrap().clone();
        assert_eq!(after_known.animation(), known_idle);
        assert_ne!(after_known.reset_serial, after_reason.reset_serial);
    }

    #[test]
    fn delta_rejections_cover_structure_generation_and_values() {
        let (mut bridge, snap) = valid_keyframe();
        let id1 = PresentationEntityId {
            slot: 1,
            generation: GenerationId(0),
        };
        let id4 = PresentationEntityId {
            slot: 4,
            generation: GenerationId(0),
        };
        let id9 = PresentationEntityId {
            slot: 9,
            generation: GenerationId(0),
        };

        let cases: Vec<(PresentationFrameView, FrameRejection)> = vec![
            (
                delta_frame(snapshot(2, 0, 2), snapshot(2, 0, 1), 2, DeltaView::empty()),
                FrameRejection::WrongBase {
                    expected: snap,
                    got: snapshot(2, 0, 1),
                },
            ),
            (
                delta_frame(snapshot(2, 0, 2), snap, 2, DeltaView::empty()),
                FrameRejection::WrongSession {
                    expected: SessionId(1),
                    got: SessionId(2),
                },
            ),
            (
                delta_frame(snapshot(1, 1, 2), snap, 2, DeltaView::empty()),
                FrameRejection::WrongGeneration {
                    expected: GenerationId(0),
                    got: GenerationId(1),
                },
            ),
            (
                delta_frame(snapshot(1, 0, 3), snap, 2, DeltaView::empty()),
                FrameRejection::NonAdjacentSequence {
                    expected: 2,
                    got: 3,
                },
            ),
            (
                delta_frame(
                    snapshot(1, 0, 2),
                    snap,
                    2,
                    DeltaView {
                        spawns: vec![entity(1, 0, 0.0, 0.0)],
                        ..DeltaView::empty()
                    },
                ),
                FrameRejection::AlreadyExists { id: id1 },
            ),
            (
                delta_frame(
                    snapshot(1, 0, 2),
                    snap,
                    2,
                    DeltaView {
                        spawns: vec![entity(4, 0, 0.0, 0.0)],
                        updates: vec![
                            EntityUpdateView::new(id4).with_position(PositionView::ORIGIN),
                        ],
                        ..DeltaView::empty()
                    },
                ),
                FrameRejection::DuplicateEntity { id: id4 },
            ),
            (
                delta_frame(
                    snapshot(1, 0, 2),
                    snap,
                    2,
                    DeltaView {
                        updates: vec![
                            EntityUpdateView::new(id9).with_position(PositionView::ORIGIN),
                        ],
                        ..DeltaView::empty()
                    },
                ),
                FrameRejection::MissingEntity { id: id9 },
            ),
            (
                delta_frame(
                    snapshot(1, 0, 2),
                    snap,
                    2,
                    DeltaView {
                        retired: vec![id9],
                        ..DeltaView::empty()
                    },
                ),
                FrameRejection::MissingEntity { id: id9 },
            ),
            (
                delta_frame(
                    snapshot(1, 0, 2),
                    snap,
                    2,
                    DeltaView {
                        retired: vec![id1, id1],
                        ..DeltaView::empty()
                    },
                ),
                FrameRejection::DuplicateEntity { id: id1 },
            ),
            (
                delta_frame(
                    snapshot(1, 0, 2),
                    snap,
                    2,
                    DeltaView {
                        spawns: vec![PresentationEntityView::new(
                            PresentationEntityId {
                                slot: 5,
                                generation: GenerationId(1),
                            },
                            PositionView::ORIGIN,
                            ClientAnimationView::Known(AnimStateView::idle(1)),
                            AppearanceView::placeholder(1, [0.0, 0.0, 0.0], [1.0, 1.0]),
                        )],
                        ..DeltaView::empty()
                    },
                ),
                FrameRejection::EntityGenerationMismatch {
                    id: PresentationEntityId {
                        slot: 5,
                        generation: GenerationId(1),
                    },
                    frame_generation: GenerationId(0),
                },
            ),
            (
                delta_frame(
                    snapshot(1, 0, 2),
                    snap,
                    2,
                    DeltaView {
                        updates: vec![
                            EntityUpdateView::new(id1)
                                .with_position(PositionView::new(f32::NAN, 0.0)),
                        ],
                        ..DeltaView::empty()
                    },
                ),
                FrameRejection::InvalidPosition,
            ),
            (
                delta_frame(
                    snapshot(1, 0, 2),
                    snap,
                    2,
                    DeltaView {
                        updates: vec![EntityUpdateView::new(id1).with_appearance(
                            AppearanceView::placeholder(1, [1.2, 0.0, 0.0], [1.0, 1.0]),
                        )],
                        ..DeltaView::empty()
                    },
                ),
                FrameRejection::InvalidAppearance,
            ),
            (
                delta_frame(
                    snapshot(1, 0, 2),
                    snap,
                    2,
                    DeltaView {
                        updates: vec![EntityUpdateView::new(id1).with_animation(
                            ClientAnimationView::Known(AnimStateView {
                                duration_ticks: Some(0),
                                ..AnimStateView::idle(1)
                            }),
                        )],
                        ..DeltaView::empty()
                    },
                ),
                FrameRejection::InvalidAnimation,
            ),
            (
                delta_frame(
                    snapshot(1, 0, 2),
                    snap,
                    2,
                    DeltaView {
                        updates: vec![EntityUpdateView::new(id1)],
                        ..DeltaView::empty()
                    },
                ),
                FrameRejection::EmptyEntityUpdate { id: id1 },
            ),
            (
                delta_frame(
                    snapshot(1, 0, 2),
                    snap,
                    2,
                    DeltaView {
                        ui: Some(UiSnapshotView::screen(1, 11)),
                        ..DeltaView::empty()
                    },
                ),
                FrameRejection::UiRevisionNotIncreasing {
                    previous: 1,
                    got: 1,
                },
            ),
            (
                delta_frame(
                    snapshot(1, 0, 2),
                    snap,
                    2,
                    DeltaView {
                        ui: Some(UiSnapshotView::screen(2, 10)),
                        ..DeltaView::empty()
                    },
                ),
                FrameRejection::UiNotChanged { revision: 2 },
            ),
        ];

        let before_count = bridge.entity_count();
        let before_ui = bridge.ui().clone();
        let before_snapshot = bridge.accepted_snapshot();
        for (frame, expected) in cases {
            bridge.needs_keyframe = false;
            bridge.last_rejection = None;
            let result = bridge.apply_frame(frame);
            assert_eq!(result, Err(expected));
            assert!(bridge.needs_keyframe());
            assert_eq!(bridge.entity_count(), before_count);
            assert_eq!(bridge.ui(), &before_ui);
            assert_eq!(bridge.accepted_snapshot(), before_snapshot);
        }
    }

    #[test]
    fn session_and_generation_resets_drop_old_entities_ui_and_history() {
        let (mut bridge, _snap) = valid_keyframe();
        let old_id = PresentationEntityId {
            slot: 1,
            generation: GenerationId(0),
        };
        // A new session resets history even if the new generation starts at 0
        // and reuses low slots.
        let new_snap = snapshot(2, 0, 1);
        let new_entity = PresentationEntityView::new(
            PresentationEntityId {
                slot: 1,
                generation: GenerationId(0),
            },
            PositionView::new(3.0, 4.0),
            ClientAnimationView::Known(AnimStateView::idle(1)),
            AppearanceView::placeholder(4, [0.0, 0.5, 1.0], [6.0, 6.0]),
        );
        let outcome = bridge
            .apply_frame(keyframe_frame(
                new_snap,
                9,
                vec![new_entity],
                UiSnapshotView::none(),
            ))
            .unwrap();
        assert_eq!(
            outcome,
            FrameOutcome::AppliedKeyframe {
                lifecycle_reset: true,
                entity_count: 1
            }
        );
        assert_eq!(bridge.accepted_snapshot(), Some(new_snap));
        assert_eq!(bridge.render_epoch(), 2);
        let replacement = bridge
            .entity(old_id)
            .expect("new session may reuse the presentation slot with fresh state");
        assert_eq!(replacement.position(), PositionView::new(3.0, 4.0));
        assert_eq!(replacement.appearance().visual.0, 4);
        assert_eq!(bridge.entity_count(), 1);
        assert_eq!(bridge.ui(), &UiSnapshotView::none());
    }

    #[test]
    fn initial_delta_is_rejected_and_routine_keyframe_keeps_epoch() {
        let mut bridge = PresentationBridge::new();
        let base = snapshot(1, 0, 1);
        let delta = delta_frame(snapshot(1, 0, 2), base, 1, DeltaView::empty());
        assert_eq!(
            bridge.apply_frame(delta),
            Err(FrameRejection::MissingAcceptedBase)
        );
        assert!(bridge.needs_keyframe());

        let mut fresh = PresentationBridge::new();
        let k1 = keyframe_frame(
            snapshot(1, 0, 1),
            1,
            vec![entity(1, 0, 0.0, 0.0)],
            UiSnapshotView::none(),
        );
        fresh.apply_frame(k1).unwrap();
        assert_eq!(fresh.render_epoch(), 1);
        let checkpoint = keyframe_frame(
            snapshot(1, 0, 300),
            2,
            vec![entity(1, 0, 4.0, 5.0)],
            UiSnapshotView::none(),
        );
        assert_eq!(
            fresh.apply_frame(checkpoint).unwrap(),
            FrameOutcome::AppliedKeyframe {
                lifecycle_reset: false,
                entity_count: 1
            }
        );
        assert_eq!(fresh.render_epoch(), 1);
        assert_eq!(
            fresh
                .entity(PresentationEntityId {
                    slot: 1,
                    generation: GenerationId(0)
                })
                .unwrap()
                .position(),
            PositionView::new(4.0, 5.0)
        );
    }

    #[test]
    fn schema_header_mismatch_and_renderer_keyframe_request_are_explicit() {
        let mut bridge = PresentationBridge::new();
        let mut frame = keyframe_frame(
            snapshot(1, 0, 1),
            1,
            vec![entity(1, 0, 0.0, 0.0)],
            UiSnapshotView::none(),
        );
        frame.header.schema = 999;
        assert_eq!(
            bridge.apply_frame(frame),
            Err(FrameRejection::UnsupportedSchema {
                got: 999,
                expected: PRESENTATION_VIEW_SCHEMA_VERSION
            })
        );
        assert!(bridge.take_keyframe_request());
        assert!(!bridge.take_keyframe_request());

        let mut frame = keyframe_frame(
            snapshot(1, 0, 1),
            1,
            vec![entity(1, 0, 0.0, 0.0)],
            UiSnapshotView::none(),
        );
        frame.header.base = Some(snapshot(1, 0, 1));
        assert_eq!(
            bridge.apply_frame(frame),
            Err(FrameRejection::KeyframeHasBase)
        );

        let mut frame = keyframe_frame(
            snapshot(1, 0, 1),
            1,
            vec![entity(1, 0, 0.0, 0.0)],
            UiSnapshotView::none(),
        );
        frame.header.tick_duration = TickDurationView::new(1, 20);
        assert_eq!(
            bridge.apply_frame(frame),
            Err(FrameRejection::UnsupportedTickDuration {
                got: TickDurationView::new(1, 20)
            })
        );

        let mut frame = keyframe_frame(
            snapshot(1, 0, 1),
            1,
            vec![entity(1, 0, 0.0, 0.0)],
            UiSnapshotView::none(),
        );
        frame.header.tick_duration = TickDurationView::new(2, 60);
        assert_eq!(
            bridge.apply_frame(frame),
            Err(FrameRejection::UnsupportedTickDuration {
                got: TickDurationView::new(2, 60)
            }),
            "the exact canonical 1/30 rational is required, not merely an equivalent fraction"
        );

        let mut frame = delta_frame(snapshot(1, 0, 2), snapshot(1, 0, 1), 1, DeltaView::empty());
        frame.header.base = None;
        assert_eq!(
            bridge.apply_frame(frame),
            Err(FrameRejection::DeltaWithoutBase)
        );

        let mut bridge = PresentationBridge::new();
        let frame = keyframe_frame(
            snapshot(1, 0, 1),
            1,
            vec![entity(1, 0, 0.0, 0.0)],
            UiSnapshotView::none(),
        );
        bridge.apply_frame(frame).unwrap();
        let epoch_before = bridge.render_epoch();
        let accepted_before = bridge.accepted_snapshot();
        bridge.request_fresh_keyframe();
        assert!(bridge.needs_keyframe());
        assert!(bridge.take_keyframe_request());
        assert_eq!(bridge.accepted_snapshot(), accepted_before);
        assert_eq!(bridge.render_epoch(), epoch_before);
        let delta = delta_frame(snapshot(1, 0, 2), snapshot(1, 0, 1), 2, DeltaView::empty());
        assert_eq!(
            bridge.apply_frame(delta),
            Err(FrameRejection::NeedsKeyframe)
        );
        let recovery = keyframe_frame(
            snapshot(1, 0, 2),
            3,
            vec![entity(1, 0, 1.0, 1.0)],
            UiSnapshotView::none(),
        );
        assert_eq!(
            bridge.apply_frame(recovery).unwrap(),
            FrameOutcome::AppliedKeyframe {
                lifecycle_reset: true,
                entity_count: 1
            }
        );
        assert!(!bridge.needs_keyframe());
        assert!(!bridge.take_keyframe_request());
    }

    #[test]
    fn stale_keyframe_and_generation_are_rejected() {
        let (mut bridge, _snap) = valid_keyframe();
        // Advance accepted base to seq 2 with a delta.
        let delta = delta_frame(snapshot(1, 0, 2), snapshot(1, 0, 1), 2, DeltaView::empty());
        bridge.apply_frame(delta).unwrap();

        let stale = keyframe_frame(
            snapshot(1, 0, 1),
            1,
            vec![entity(1, 0, 0.0, 0.0)],
            UiSnapshotView::none(),
        );
        assert_eq!(
            bridge.apply_frame(stale),
            Err(FrameRejection::StaleSnapshot {
                accepted: snapshot(1, 0, 2),
                got: snapshot(1, 0, 1),
            })
        );

        let same_snapshot_new_digest = keyframe_frame(
            snapshot(1, 0, 2),
            9,
            vec![entity(1, 0, 0.0, 0.0)],
            UiSnapshotView::none(),
        );
        assert_eq!(
            bridge.apply_frame(same_snapshot_new_digest),
            Err(FrameRejection::DigestMismatch {
                snapshot: snapshot(1, 0, 2),
            })
        );

        // A new generation in the same session resets history; an older
        // generation is stale.
        let generation_one = keyframe_frame(
            snapshot(1, 1, 1),
            11,
            vec![entity(1, 1, 1.0, 1.0)],
            UiSnapshotView::none(),
        );
        bridge.apply_frame(generation_one).unwrap();
        let old_generation = keyframe_frame(
            snapshot(1, 0, 7),
            12,
            vec![entity(1, 0, 0.0, 0.0)],
            UiSnapshotView::none(),
        );
        assert_eq!(
            bridge.apply_frame(old_generation),
            Err(FrameRejection::StaleGeneration {
                accepted: GenerationId(1),
                got: GenerationId(0),
            })
        );
    }

    #[test]
    fn accepted_keyframe_replay_recovers_latched_bridge() {
        let (mut bridge, snap) = valid_keyframe();
        let epoch_before = bridge.render_epoch();
        let bad_delta = delta_frame(
            snapshot(1, 0, 2),
            snap,
            2,
            DeltaView {
                retired: vec![PresentationEntityId {
                    slot: 99,
                    generation: GenerationId(0),
                }],
                ..DeltaView::empty()
            },
        );
        assert_eq!(
            bridge.apply_frame(bad_delta),
            Err(FrameRejection::MissingEntity {
                id: PresentationEntityId {
                    slot: 99,
                    generation: GenerationId(0)
                }
            })
        );
        assert!(bridge.needs_keyframe());
        assert!(bridge.take_keyframe_request());
        assert!(bridge.last_rejection().is_some());

        // A delta based on accepted K1 while latched still requires a keyframe.
        let latched_delta = delta_frame(snapshot(1, 0, 2), snap, 5, DeltaView::empty());
        assert_eq!(
            bridge.apply_frame(latched_delta),
            Err(FrameRejection::NeedsKeyframe)
        );
        assert!(bridge.needs_keyframe());

        let k1_replay = keyframe_frame(
            snap,
            1,
            vec![entity(1, 0, 0.0, 0.0), entity(2, 0, 5.0, 5.0)],
            UiSnapshotView::screen(1, 10),
        );
        assert_eq!(
            bridge.apply_frame(k1_replay).unwrap(),
            FrameOutcome::AppliedKeyframe {
                lifecycle_reset: true,
                entity_count: 2
            }
        );
        assert!(!bridge.needs_keyframe());
        assert!(!bridge.take_keyframe_request());
        assert_eq!(bridge.last_rejection(), None);
        assert_eq!(bridge.render_epoch(), epoch_before + 1);
        assert_eq!(bridge.accepted_snapshot(), Some(snap));
        assert_eq!(bridge.entity_count(), 2);
        assert_eq!(bridge.ui(), &UiSnapshotView::screen(1, 10));

        // Normal framing resumes after recovery.
        let next_delta = delta_frame(
            snapshot(1, 0, 2),
            snap,
            3,
            DeltaView {
                updates: vec![
                    EntityUpdateView::new(PresentationEntityId {
                        slot: 1,
                        generation: GenerationId(0),
                    })
                    .with_position(PositionView::new(1.0, 1.0)),
                ],
                ..DeltaView::empty()
            },
        );
        assert!(bridge.apply_frame(next_delta).is_ok());
        assert!(!bridge.needs_keyframe());
    }

    #[test]
    fn accepted_delta_replay_and_deltas_remain_rejected_while_latched() {
        let (mut bridge, snap) = valid_keyframe();
        let delta = delta_frame(
            snapshot(1, 0, 2),
            snap,
            2,
            DeltaView {
                updates: vec![
                    EntityUpdateView::new(PresentationEntityId {
                        slot: 1,
                        generation: GenerationId(0),
                    })
                    .with_position(PositionView::new(1.0, 1.0)),
                ],
                ..DeltaView::empty()
            },
        );
        bridge.apply_frame(delta.clone()).unwrap();
        assert_eq!(bridge.accepted_snapshot(), Some(snapshot(1, 0, 2)));
        assert_eq!(
            bridge.apply_frame(delta.clone()).unwrap(),
            FrameOutcome::IdempotentReplay,
            "unlatched identical delta replay preserves true idempotence"
        );

        let bad_delta = delta_frame(
            snapshot(1, 0, 3),
            snapshot(1, 0, 2),
            3,
            DeltaView {
                retired: vec![PresentationEntityId {
                    slot: 88,
                    generation: GenerationId(0),
                }],
                ..DeltaView::empty()
            },
        );
        assert!(bridge.apply_frame(bad_delta).is_err());
        assert!(bridge.needs_keyframe());

        // Replaying the previously accepted delta returns OK before the fix;
        // it now must still require a keyframe and keep the latch.
        assert_eq!(
            bridge.apply_frame(delta),
            Err(FrameRejection::NeedsKeyframe)
        );
        assert!(bridge.needs_keyframe());
        assert_eq!(bridge.accepted_snapshot(), Some(snapshot(1, 0, 2)));

        // A fresh valid delta also remains rejected while latched.
        let valid_looking_delta =
            delta_frame(snapshot(1, 0, 3), snapshot(1, 0, 2), 4, DeltaView::empty());
        assert_eq!(
            bridge.apply_frame(valid_looking_delta),
            Err(FrameRejection::NeedsKeyframe)
        );
        assert!(bridge.needs_keyframe());
    }

    type BridgeStateFingerprint = (
        Option<SnapshotId>,
        Option<Tick>,
        Option<TickDurationView>,
        UiSnapshotView,
        Vec<PresentationEntityState>,
        Vec<CosmeticEventView>,
        u64,
        u64,
    );

    fn bridge_state_fingerprint(bridge: &PresentationBridge) -> BridgeStateFingerprint {
        (
            bridge.accepted_snapshot(),
            bridge.accepted_tick(),
            bridge.accepted_tick_duration(),
            bridge.ui().clone(),
            bridge.entities().cloned().collect(),
            bridge.last_cosmetic_events().to_vec(),
            bridge.render_epoch(),
            bridge.accepted_frame_count(),
        )
    }

    fn accepted_delta_bridge() -> (PresentationBridge, PresentationFrameView) {
        let (mut bridge, base) = valid_keyframe();
        let delta = delta_frame(
            snapshot(1, 0, 2),
            base,
            2,
            DeltaView {
                updates: vec![
                    EntityUpdateView::new(PresentationEntityId {
                        slot: 1,
                        generation: GenerationId(0),
                    })
                    .with_position(PositionView::new(1.0, 1.0)),
                ],
                ..DeltaView::empty()
            },
        );
        bridge.apply_frame(delta.clone()).unwrap();
        (bridge, delta)
    }

    #[test]
    fn keyframe_replay_with_forged_base_is_rejected_without_mutation() {
        let (mut bridge, snap) = valid_keyframe();
        let valid_replay = keyframe_frame(
            snap,
            1,
            vec![entity(1, 0, 0.0, 0.0), entity(2, 0, 5.0, 5.0)],
            UiSnapshotView::screen(1, 10),
        );
        // Non-vacuous control: the untouched replay is a true idempotent replay.
        assert_eq!(
            bridge.apply_frame(valid_replay.clone()).unwrap(),
            FrameOutcome::IdempotentReplay
        );
        assert!(!bridge.needs_keyframe());
        assert!(!bridge.take_keyframe_request());

        let mut forged = valid_replay.clone();
        forged.header.base = Some(snapshot(7, 5, 3));
        let before = bridge_state_fingerprint(&bridge);
        let before_rejected = bridge.rejected_frame_count();
        assert_eq!(
            bridge.apply_frame(forged),
            Err(FrameRejection::KeyframeHasBase)
        );
        assert!(bridge.needs_keyframe());
        assert_eq!(
            bridge.last_rejection(),
            Some(&FrameRejection::KeyframeHasBase)
        );
        assert!(bridge.take_keyframe_request());
        assert_eq!(bridge_state_fingerprint(&bridge), before);
        assert_eq!(bridge.rejected_frame_count(), before_rejected + 1);

        // The valid clone (base None) is still accepted while latched and
        // performs the expected recovery, proving forged input did not latch
        // corrupt accepted state into a permanent recovery failure.
        let epoch_before_recovery = bridge.render_epoch();
        assert_eq!(
            bridge.apply_frame(valid_replay).unwrap(),
            FrameOutcome::AppliedKeyframe {
                lifecycle_reset: true,
                entity_count: 2
            }
        );
        assert!(!bridge.needs_keyframe());
        assert_eq!(bridge.last_rejection(), None);
        assert_eq!(bridge.render_epoch(), epoch_before_recovery + 1);
    }

    #[test]
    fn delta_replay_with_forged_base_is_rejected_without_mutation() {
        // Non-vacuous control: the untouched delta replay is idempotent when
        // unlatched.
        let (mut bridge, delta) = accepted_delta_bridge();
        assert_eq!(
            bridge.apply_frame(delta.clone()).unwrap(),
            FrameOutcome::IdempotentReplay
        );
        assert!(!bridge.needs_keyframe());

        let cases = [
            (
                None,
                FrameRejection::DeltaWithoutBase,
                "missing base cannot skip validation",
            ),
            (
                Some(snapshot(2, 0, 1)),
                FrameRejection::WrongSession {
                    expected: SessionId(2),
                    got: SessionId(1),
                },
                "forged base with wrong session is rejected",
            ),
            (
                Some(snapshot(1, 1, 1)),
                FrameRejection::WrongGeneration {
                    expected: GenerationId(1),
                    got: GenerationId(0),
                },
                "forged base with wrong generation is rejected",
            ),
            (
                Some(snapshot(1, 0, 0)),
                FrameRejection::NonAdjacentSequence {
                    expected: 1,
                    got: 2,
                },
                "stale base sequence is rejected",
            ),
            (
                Some(snapshot(1, 0, 5)),
                FrameRejection::NonAdjacentSequence {
                    expected: 6,
                    got: 2,
                },
                "future base sequence is rejected",
            ),
        ];
        for (forged_base, expected, reason) in cases {
            let (mut bridge, delta) = accepted_delta_bridge();
            let mut forged = delta;
            forged.header.base = forged_base;
            let before = bridge_state_fingerprint(&bridge);
            let before_rejected = bridge.rejected_frame_count();
            assert_eq!(
                bridge.apply_frame(forged),
                Err(expected.clone()),
                "{reason}"
            );
            assert!(bridge.needs_keyframe(), "{reason}");
            assert_eq!(bridge.last_rejection(), Some(&expected), "{reason}");
            assert!(bridge.take_keyframe_request(), "{reason}");
            assert_eq!(bridge_state_fingerprint(&bridge), before, "{reason}");
            assert_eq!(
                bridge.rejected_frame_count(),
                before_rejected + 1,
                "{reason}"
            );
        }
    }

    #[test]
    fn latched_delta_replay_and_forged_bases_keep_original_rejection() {
        let (mut bridge, delta) = accepted_delta_bridge();
        let accepted_snapshot = snapshot(1, 0, 2);
        let bad = delta_frame(
            snapshot(1, 0, 3),
            accepted_snapshot,
            3,
            DeltaView {
                retired: vec![PresentationEntityId {
                    slot: 88,
                    generation: GenerationId(0),
                }],
                ..DeltaView::empty()
            },
        );
        let root_rejection = bridge.apply_frame(bad).unwrap_err();
        assert_eq!(
            root_rejection,
            FrameRejection::MissingEntity {
                id: PresentationEntityId {
                    slot: 88,
                    generation: GenerationId(0)
                }
            }
        );
        assert!(bridge.needs_keyframe());
        let before = bridge_state_fingerprint(&bridge);
        let before_rejected = bridge.rejected_frame_count();

        // True identical delta replay with unchanged base is rejected while
        // latched, with NeedsKeyframe (not idempotent success).
        assert_eq!(
            bridge.apply_frame(delta.clone()),
            Err(FrameRejection::NeedsKeyframe)
        );
        assert_eq!(bridge.last_rejection(), Some(&root_rejection));
        assert_eq!(bridge_state_fingerprint(&bridge), before);
        assert_eq!(bridge.rejected_frame_count(), before_rejected + 1);

        // Forged base is rejected by base validation before latch handling.
        let mut forged = delta;
        forged.header.base = Some(snapshot(2, 0, 1));
        assert_eq!(
            bridge.apply_frame(forged),
            Err(FrameRejection::WrongSession {
                expected: SessionId(2),
                got: SessionId(1)
            })
        );
        assert_eq!(bridge.last_rejection(), Some(&root_rejection));
        assert!(bridge.needs_keyframe());
        assert_eq!(bridge_state_fingerprint(&bridge), before);
    }

    #[test]
    fn latched_keyframe_replay_rejects_forged_base_but_valid_clone_recovers() {
        let (mut bridge, snap) = valid_keyframe();
        let bad_delta = delta_frame(
            snapshot(1, 0, 2),
            snap,
            2,
            DeltaView {
                retired: vec![PresentationEntityId {
                    slot: 99,
                    generation: GenerationId(0),
                }],
                ..DeltaView::empty()
            },
        );
        let root_rejection = bridge.apply_frame(bad_delta).unwrap_err();
        assert_eq!(
            root_rejection,
            FrameRejection::MissingEntity {
                id: PresentationEntityId {
                    slot: 99,
                    generation: GenerationId(0)
                }
            }
        );
        assert!(bridge.needs_keyframe());
        assert_eq!(bridge.last_rejection(), Some(&root_rejection));
        let epoch_before_recovery = bridge.render_epoch();
        let before = bridge_state_fingerprint(&bridge);

        let mut forged = keyframe_frame(
            snap,
            1,
            vec![entity(1, 0, 0.0, 0.0), entity(2, 0, 5.0, 5.0)],
            UiSnapshotView::screen(1, 10),
        );
        forged.header.base = Some(SnapshotId::new(SessionId(9), GenerationId(4), 99));
        assert_eq!(
            bridge.apply_frame(forged),
            Err(FrameRejection::KeyframeHasBase)
        );
        assert!(bridge.needs_keyframe());
        assert_eq!(
            bridge.last_rejection(),
            Some(&root_rejection),
            "forged input must not overwrite the root latch reason"
        );
        assert_eq!(bridge.render_epoch(), epoch_before_recovery);
        assert_eq!(bridge_state_fingerprint(&bridge), before);

        let mut valid_clone = keyframe_frame(
            snap,
            1,
            vec![entity(1, 0, 0.0, 0.0), entity(2, 0, 5.0, 5.0)],
            UiSnapshotView::screen(1, 10),
        );
        valid_clone.header.base = None;
        assert_eq!(
            bridge.apply_frame(valid_clone).unwrap(),
            FrameOutcome::AppliedKeyframe {
                lifecycle_reset: true,
                entity_count: 2
            }
        );
        assert!(!bridge.needs_keyframe());
        assert_eq!(bridge.last_rejection(), None);
        assert_eq!(bridge.render_epoch(), epoch_before_recovery + 1);
        assert_eq!(bridge.accepted_snapshot(), Some(snap));
    }

    #[test]
    fn fresh_keyframe_request_replaying_latest_accepted_keyframe_resets_epoch() {
        let (mut bridge, snap) = valid_keyframe();
        let epoch_before = bridge.render_epoch();
        bridge.request_fresh_keyframe();
        assert!(bridge.needs_keyframe());
        assert!(bridge.take_keyframe_request());

        let replay = keyframe_frame(
            snap,
            1,
            vec![entity(1, 0, 0.0, 0.0), entity(2, 0, 5.0, 5.0)],
            UiSnapshotView::screen(1, 10),
        );
        assert_eq!(
            bridge.apply_frame(replay).unwrap(),
            FrameOutcome::AppliedKeyframe {
                lifecycle_reset: true,
                entity_count: 2
            }
        );
        assert!(!bridge.needs_keyframe());
        assert!(!bridge.take_keyframe_request());
        assert_eq!(bridge.last_rejection(), None);
        assert_eq!(bridge.render_epoch(), epoch_before + 1);
        assert_eq!(bridge.accepted_snapshot(), Some(snap));
        assert_eq!(bridge.entity_count(), 2);
    }

    #[test]
    fn slot_lifecycle_rejects_reuse_nonmonotonic_and_resurrection() {
        let (mut bridge, snap) = valid_keyframe();
        let id1 = PresentationEntityId {
            slot: 1,
            generation: GenerationId(0),
        };
        let id3 = PresentationEntityId {
            slot: 3,
            generation: GenerationId(0),
        };

        // Retire slot 1, then attempt to spawn it again in a later delta.
        let retire = delta_frame(
            snapshot(1, 0, 2),
            snap,
            2,
            DeltaView {
                retired: vec![id1],
                ..DeltaView::empty()
            },
        );
        bridge.apply_frame(retire).unwrap();
        let resurrect = delta_frame(
            snapshot(1, 0, 3),
            snapshot(1, 0, 2),
            3,
            DeltaView {
                spawns: vec![entity(1, 0, 0.0, 0.0)],
                ..DeltaView::empty()
            },
        );
        assert_eq!(
            bridge.apply_frame(resurrect),
            Err(FrameRejection::RetiredSlotResurrected { id: id1 })
        );
        assert!(bridge.needs_keyframe());

        // First slot 10 then slot 3 in the same generation is invalid.
        let mut bridge = PresentationBridge::new();
        let high = keyframe_frame(
            snapshot(1, 0, 1),
            20,
            vec![entity(10, 0, 0.0, 0.0)],
            UiSnapshotView::none(),
        );
        bridge.apply_frame(high).unwrap();
        let low_spawn = delta_frame(
            snapshot(1, 0, 2),
            snapshot(1, 0, 1),
            21,
            DeltaView {
                spawns: vec![entity(3, 0, 0.0, 0.0)],
                ..DeltaView::empty()
            },
        );
        assert_eq!(
            bridge.apply_frame(low_spawn),
            Err(FrameRejection::SlotAlreadyUsed {
                id: PresentationEntityId {
                    slot: 3,
                    generation: GenerationId(0)
                },
                high_water: 10,
            })
        );
        bridge.needs_keyframe = false;
        bridge.last_rejection = None;
        let lower_keyframe = keyframe_frame(
            snapshot(1, 0, 2),
            22,
            vec![entity(3, 0, 0.0, 0.0)],
            UiSnapshotView::none(),
        );
        assert_eq!(
            bridge.apply_frame(lower_keyframe),
            Err(FrameRejection::SlotAlreadyUsed {
                id: PresentationEntityId {
                    slot: 3,
                    generation: GenerationId(0)
                },
                high_water: 10,
            })
        );

        // Initial keyframe with out-of-order slots is invalid.
        let mut bridge = PresentationBridge::new();
        let unordered = keyframe_frame(
            snapshot(1, 0, 1),
            30,
            vec![entity(10, 0, 0.0, 0.0), entity(3, 0, 0.0, 0.0)],
            UiSnapshotView::none(),
        );
        assert_eq!(
            bridge.apply_frame(unordered),
            Err(FrameRejection::NonCanonicalOrder {
                section: EntitySection::Keyframe,
                previous_slot: 10,
                next_slot: 3,
            })
        );

        // Routine keyframe omits slot 1 (checkpoint drop), then a later delta
        // reusing slot 1 or a later keyframe resurrecting it is rejected.
        let (mut bridge, _snap) = valid_keyframe();
        let checkpoint = keyframe_frame(
            snapshot(1, 0, 2),
            40,
            vec![entity(2, 0, 5.0, 5.0)],
            UiSnapshotView::screen(1, 10),
        );
        assert_eq!(
            bridge.apply_frame(checkpoint).unwrap(),
            FrameOutcome::AppliedKeyframe {
                lifecycle_reset: false,
                entity_count: 1
            }
        );
        let reuse_old_slot = delta_frame(
            snapshot(1, 0, 3),
            snapshot(1, 0, 2),
            41,
            DeltaView {
                spawns: vec![entity(1, 0, 0.0, 0.0)],
                ..DeltaView::empty()
            },
        );
        assert_eq!(
            bridge.apply_frame(reuse_old_slot),
            Err(FrameRejection::RetiredSlotResurrected { id: id1 })
        );
        let resurrect_keyframe = keyframe_frame(
            snapshot(1, 0, 3),
            42,
            vec![entity(1, 0, 0.0, 0.0), entity(2, 0, 5.0, 5.0)],
            UiSnapshotView::screen(1, 10),
        );
        // Reset latch to isolate validation of the resurrection keyframe.
        bridge.needs_keyframe = false;
        bridge.last_rejection = None;
        assert_eq!(
            bridge.apply_frame(resurrect_keyframe),
            Err(FrameRejection::RetiredSlotResurrected { id: id1 })
        );

        // Fresh slot replacement after retirement is valid.
        let mut bridge = PresentationBridge::new();
        let k1 = keyframe_frame(
            snapshot(1, 0, 1),
            50,
            vec![entity(1, 0, 0.0, 0.0)],
            UiSnapshotView::none(),
        );
        bridge.apply_frame(k1).unwrap();
        let replace = delta_frame(
            snapshot(1, 0, 2),
            snapshot(1, 0, 1),
            51,
            DeltaView {
                spawns: vec![entity(2, 0, 1.0, 1.0)],
                retired: vec![id1],
                ..DeltaView::empty()
            },
        );
        assert_eq!(
            bridge.apply_frame(replace).unwrap(),
            FrameOutcome::AppliedDelta {
                spawned: 1,
                updated: 0,
                retired: 1
            }
        );
        assert!(bridge.entity(id1).is_none());
        assert!(
            bridge
                .entity(PresentationEntityId {
                    slot: 2,
                    generation: GenerationId(0)
                })
                .is_some()
        );
        let _ = id3;
    }

    #[test]
    fn tick_tick_duration_order_duplicates_and_delta_ui_are_validated() {
        // Tick regression with advancing sequence.
        let (mut bridge, snap) = valid_keyframe(); // tick 1
        let mut delta = delta_frame(snapshot(1, 0, 2), snap, 2, DeltaView::empty());
        delta.header.tick = Tick(0);
        assert_eq!(
            bridge.apply_frame(delta),
            Err(FrameRejection::TickRegressed {
                accepted: Tick(1),
                got: Tick(0)
            })
        );

        // Non-canonical duration.
        let (mut bridge, snap) = valid_keyframe();
        let mut frame = delta_frame(snapshot(1, 0, 2), snap, 2, DeltaView::empty());
        frame.header.tick_duration = TickDurationView::new(1, 30 + 1);
        assert_eq!(
            bridge.apply_frame(frame),
            Err(FrameRejection::UnsupportedTickDuration {
                got: TickDurationView::new(1, 31)
            })
        );

        // Duplicate entity in keyframe.
        let mut bridge = PresentationBridge::new();
        let dup_keyframe = keyframe_frame(
            snapshot(1, 0, 1),
            3,
            vec![entity(1, 0, 0.0, 0.0), entity(1, 0, 1.0, 1.0)],
            UiSnapshotView::none(),
        );
        assert_eq!(
            bridge.apply_frame(dup_keyframe),
            Err(FrameRejection::DuplicateEntity {
                id: PresentationEntityId {
                    slot: 1,
                    generation: GenerationId(0)
                }
            })
        );

        // Unsorted delta spawns.
        let (mut bridge, snap) = valid_keyframe();
        let unsorted_spawns = delta_frame(
            snapshot(1, 0, 2),
            snap,
            4,
            DeltaView {
                spawns: vec![entity(4, 0, 0.0, 0.0), entity(3, 0, 0.0, 0.0)],
                ..DeltaView::empty()
            },
        );
        assert_eq!(
            bridge.apply_frame(unsorted_spawns),
            Err(FrameRejection::NonCanonicalOrder {
                section: EntitySection::Spawns,
                previous_slot: 4,
                next_slot: 3,
            })
        );

        // Unsorted delta updates and retired lists.
        let (mut bridge, snap) = valid_keyframe();
        bridge.needs_keyframe = false;
        let unsorted_updates = delta_frame(
            snapshot(1, 0, 2),
            snap,
            5,
            DeltaView {
                updates: vec![
                    EntityUpdateView::new(PresentationEntityId {
                        slot: 2,
                        generation: GenerationId(0),
                    })
                    .with_position(PositionView::new(1.0, 0.0)),
                    EntityUpdateView::new(PresentationEntityId {
                        slot: 1,
                        generation: GenerationId(0),
                    })
                    .with_position(PositionView::new(1.0, 0.0)),
                ],
                ..DeltaView::empty()
            },
        );
        assert_eq!(
            bridge.apply_frame(unsorted_updates),
            Err(FrameRejection::NonCanonicalOrder {
                section: EntitySection::Updates,
                previous_slot: 2,
                next_slot: 1,
            })
        );

        let (mut bridge, snap) = valid_keyframe();
        let retired = delta_frame(
            snapshot(1, 0, 2),
            snap,
            6,
            DeltaView {
                retired: vec![
                    PresentationEntityId {
                        slot: 2,
                        generation: GenerationId(0),
                    },
                    PresentationEntityId {
                        slot: 1,
                        generation: GenerationId(0),
                    },
                ],
                ..DeltaView::empty()
            },
        );
        assert_eq!(
            bridge.apply_frame(retired),
            Err(FrameRejection::NonCanonicalOrder {
                section: EntitySection::Retired,
                previous_slot: 2,
                next_slot: 1,
            })
        );

        // UI delta must change screen with strictly increasing revision.
        let (mut bridge, snap) = valid_keyframe();
        bridge.ui = UiSnapshotView::screen(1, 10);
        let unchanged_ui = delta_frame(
            snapshot(1, 0, 2),
            snap,
            7,
            DeltaView {
                ui: Some(UiSnapshotView::screen(2, 10)),
                ..DeltaView::empty()
            },
        );
        assert_eq!(
            bridge.apply_frame(unchanged_ui),
            Err(FrameRejection::UiNotChanged { revision: 2 })
        );
        bridge.needs_keyframe = false;
        bridge.last_rejection = None;
        let stale_revision = delta_frame(
            snapshot(1, 0, 2),
            snap,
            8,
            DeltaView {
                ui: Some(UiSnapshotView::screen(1, 11)),
                ..DeltaView::empty()
            },
        );
        assert_eq!(
            bridge.apply_frame(stale_revision),
            Err(FrameRejection::UiRevisionNotIncreasing {
                previous: 1,
                got: 1
            })
        );
        bridge.needs_keyframe = false;
        bridge.last_rejection = None;
        let valid_ui = delta_frame(
            snapshot(1, 0, 2),
            snap,
            9,
            DeltaView {
                ui: Some(UiSnapshotView::screen(2, 11)),
                ..DeltaView::empty()
            },
        );
        assert!(bridge.apply_frame(valid_ui).is_ok());

        // Routine keyframe UI revision must not regress within one generation.
        let (mut bridge, snap) = valid_keyframe();
        let regressed_ui = keyframe_frame(
            snapshot(1, 0, 2),
            10,
            vec![entity(1, 0, 0.0, 0.0), entity(2, 0, 5.0, 5.0)],
            UiSnapshotView::none(),
        );
        assert_eq!(
            bridge.apply_frame(regressed_ui),
            Err(FrameRejection::UiRevisionRegressed {
                previous: 1,
                got: 0
            })
        );
        bridge.needs_keyframe = false;
        bridge.last_rejection = None;
        let same_revision_new_screen = keyframe_frame(
            snapshot(1, 0, 2),
            11,
            vec![entity(1, 0, 0.0, 0.0), entity(2, 0, 5.0, 5.0)],
            UiSnapshotView::screen(1, 12),
        );
        assert_eq!(
            bridge.apply_frame(same_revision_new_screen),
            Err(FrameRejection::UiRevisionNotIncreasing {
                previous: 1,
                got: 1
            })
        );
        let _ = snap;
    }

    #[test]
    fn verified_digest_wrapper_exposes_adapter_verified_bytes() {
        let verified = VerifiedPayloadDigest::from_client_api_sha256([7; 32]);
        assert_eq!(verified.as_bytes(), &[7; 32]);
        assert_eq!(
            verified,
            VerifiedPayloadDigest::from_client_api_sha256([7; 32])
        );
        assert_ne!(
            verified,
            VerifiedPayloadDigest::from_client_api_sha256([8; 32])
        );
        assert_eq!(digest(3).as_bytes(), &[3; 32]);
    }
    fn a1_timed_view(clock: i64, frame: u32, event_fired: bool) -> TimedAttackView {
        TimedAttackView {
            mode: TimedAttackModeView::A1,
            fps_numerator: 25,
            fps_denominator: 1,
            action_clock_units: clock,
            frame,
            frames_per_direction: 10,
            event_frame: 7,
            event_fired,
        }
    }

    fn a2_timed_view(clock: i64, frame: u32, event_fired: bool) -> TimedAttackView {
        TimedAttackView {
            mode: TimedAttackModeView::A2,
            fps_numerator: 25,
            fps_denominator: 1,
            action_clock_units: clock,
            frame,
            frames_per_direction: 15,
            event_frame: 8,
            event_fired,
        }
    }

    fn timed_entity(slot: u32, x: f32, view: TimedAttackView) -> PresentationEntityView {
        let mut entity = entity(slot, 0, x, 0.0);
        entity.animation = ClientAnimationView::timed_attack(view);
        entity
    }

    fn projectile_view(
        skill: ProjectileSkillView,
        turn: u16,
        clock: i64,
        lifetime: i64,
        elapsed: i64,
    ) -> TimedProjectileView {
        TimedProjectileView {
            skill,
            direction_turn: turn,
            absolute_clock_units: clock,
            lifetime_units: lifetime,
            elapsed_units: elapsed,
        }
    }

    fn timed_projectile_entity(
        slot: u32,
        x: f32,
        view: TimedProjectileView,
    ) -> PresentationEntityView {
        let mut entity = entity(slot, 0, x, 0.0);
        entity.animation = ClientAnimationView::timed_projectile(view);
        entity
    }

    #[test]
    fn timed_projectile_view_validation_rejects_keyframe_and_multi_update_delta_atomically() {
        let valid = projectile_view(
            ProjectileSkillView::ChargedBolt,
            48_723,
            1_000,
            82_320,
            1_000,
        );
        let next = projectile_view(
            ProjectileSkillView::ChargedBolt,
            50_001,
            2_000,
            82_320,
            2_000,
        );
        // Positive sub-tick remaining lifetime (320 < 1,000) is valid at the
        // last live tick of the verified 82_320 Charged Bolt lifetime; no
        // whole-tick multiple is required by the protocol contract.
        for (elapsed, lifetime) in [(82_000, 82_320), (82_319, 82_320)] {
            let sub_tick_remaining = projectile_view(
                ProjectileSkillView::ChargedBolt,
                48_723,
                elapsed,
                lifetime,
                elapsed,
            );
            assert!(ClientAnimationView::timed_projectile(sub_tick_remaining).is_valid());
        }
        let invalid_views = [
            (
                "zero elapsed age",
                projectile_view(ProjectileSkillView::FireBolt, 0, 1_000, 150_000, 0),
            ),
            (
                "zero lifetime",
                projectile_view(ProjectileSkillView::FireBolt, 0, 1_000, 0, 1_000),
            ),
            (
                "elapsed at lifetime",
                projectile_view(ProjectileSkillView::FireBolt, 0, 2_000, 2_000, 2_000),
            ),
            (
                "clock before elapsed",
                projectile_view(ProjectileSkillView::FireBolt, 0, 500, 150_000, 1_000),
            ),
            (
                "negative clock",
                projectile_view(ProjectileSkillView::IceBolt, 0, -1, 150_000, 1_000),
            ),
            (
                "lifetime above safe domain",
                projectile_view(
                    ProjectileSkillView::IceBolt,
                    0,
                    1_000,
                    d2s_client_api::MAX_TIMED_PROJECTILE_CLOCK_UNITS + 1,
                    1_000,
                ),
            ),
        ];
        for (name, invalid) in invalid_views {
            let mut bridge = PresentationBridge::new();
            let snap = snapshot(1, 0, 1);
            let frame = keyframe_frame(
                snap,
                1,
                vec![timed_projectile_entity(1, 0.0, invalid)],
                UiSnapshotView::screen(1, 10),
            );
            assert_eq!(
                bridge.apply_frame(frame),
                Err(FrameRejection::InvalidAnimation),
                "invalid projectile keyframe case: {name}"
            );
            assert!(bridge.needs_keyframe(), "case: {name}");
            assert_eq!(bridge.accepted_snapshot(), None);
            assert_eq!(bridge.entity_count(), 0);
            assert_eq!(bridge.accepted_frame_count(), 0);
            assert_eq!(bridge.rejected_frame_count(), 1);
            assert_eq!(bridge.ui(), &UiSnapshotView::none());
        }

        // Valid keyframe accepts exact projectile facts; animation: None keeps
        // them intact, explicit update changes them, and a retired projectile
        // slot never resurrects.
        let mut bridge = PresentationBridge::new();
        let snap = snapshot(1, 0, 1);
        let id1 = PresentationEntityId {
            slot: 1,
            generation: GenerationId(0),
        };
        let id2 = PresentationEntityId {
            slot: 2,
            generation: GenerationId(0),
        };
        bridge
            .apply_frame(keyframe_frame(
                snap,
                1,
                vec![
                    timed_projectile_entity(1, 0.0, valid),
                    timed_projectile_entity(2, 5.0, next),
                ],
                UiSnapshotView::screen(1, 10),
            ))
            .unwrap();
        let valid_animation = ClientAnimationView::timed_projectile(valid);
        let next_animation = ClientAnimationView::timed_projectile(next);
        assert!(valid_animation.is_valid());
        assert_eq!(bridge.entity(id1).unwrap().animation(), valid_animation);
        assert_eq!(bridge.entity(id2).unwrap().animation(), next_animation);

        let position_only = delta_frame(
            snapshot(1, 0, 2),
            snap,
            2,
            DeltaView {
                updates: vec![
                    EntityUpdateView::new(id1).with_position(PositionView::new(4.0, 0.0)),
                ],
                ..DeltaView::empty()
            },
        );
        bridge.apply_frame(position_only).unwrap();
        assert_eq!(
            bridge.entity(id1).unwrap().position(),
            PositionView::new(4.0, 0.0)
        );
        assert_eq!(bridge.entity(id1).unwrap().animation(), valid_animation);
        assert_eq!(bridge.entity(id2).unwrap().animation(), next_animation);

        // Atomic multi-update rejection: a valid position update for slot 1 plus
        // an invalid TimedProjectile update for slot 2 and a UI change are all
        // rejected without any partial mutation.
        let before_id1 = bridge.entity(id1).unwrap().clone();
        let before_id2 = bridge.entity(id2).unwrap().clone();
        let before_ui = bridge.ui().clone();
        let before_snapshot = bridge.accepted_snapshot();
        let before_count = bridge.accepted_frame_count();
        let bad_delta = delta_frame(
            snapshot(1, 0, 3),
            snapshot(1, 0, 2),
            3,
            DeltaView {
                updates: vec![
                    EntityUpdateView::new(id1).with_position(PositionView::new(99.0, 99.0)),
                    EntityUpdateView::new(id2).with_animation(
                        ClientAnimationView::timed_projectile(projectile_view(
                            ProjectileSkillView::FireBolt,
                            0,
                            1_000,
                            1_000,
                            1_000,
                        )),
                    ),
                ],
                ui: Some(UiSnapshotView::screen(2, 11)),
                ..DeltaView::empty()
            },
        );
        assert_eq!(
            bridge.apply_frame(bad_delta),
            Err(FrameRejection::InvalidAnimation)
        );
        assert!(bridge.needs_keyframe());
        assert_eq!(bridge.entity(id1).unwrap(), &before_id1);
        assert_eq!(bridge.entity(id2).unwrap(), &before_id2);
        assert_eq!(bridge.ui(), &before_ui);
        assert_eq!(bridge.accepted_snapshot(), before_snapshot);
        assert_eq!(bridge.accepted_frame_count(), before_count);
        assert_eq!(
            bridge.entity(id1).unwrap().position(),
            PositionView::new(4.0, 0.0)
        );

        // Fresh keyframe clears the latch and restores exact projectile state.
        let recovery_snap = snapshot(1, 0, 4);
        let next_view = ClientAnimationView::timed_projectile(next);
        bridge
            .apply_frame(keyframe_frame(
                recovery_snap,
                4,
                vec![
                    timed_projectile_entity(1, 4.0, next),
                    timed_projectile_entity(2, 5.0, next),
                ],
                UiSnapshotView::screen(1, 10),
            ))
            .unwrap();
        assert!(!bridge.needs_keyframe());
        assert_eq!(bridge.entity(id1).unwrap().animation(), next_view);

        // Retiring the projectile slot and then attempting to resurrect it is
        // rejected; a fresh slot is accepted with its own exact timed state.
        let retire = delta_frame(
            snapshot(1, 0, 5),
            recovery_snap,
            5,
            DeltaView {
                retired: vec![id2],
                ..DeltaView::empty()
            },
        );
        bridge.apply_frame(retire).unwrap();
        assert!(bridge.entity(id2).is_none());
        let resurrect = keyframe_frame(
            snapshot(1, 0, 6),
            6,
            vec![timed_projectile_entity(2, 5.0, next)],
            UiSnapshotView::screen(1, 10),
        );
        assert_eq!(
            bridge.apply_frame(resurrect.clone()),
            Err(FrameRejection::RetiredSlotResurrected { id: id2 })
        );
        let _ = resurrect;
        let fresh_snap = snapshot(1, 0, 6);
        bridge
            .apply_frame(keyframe_frame(
                fresh_snap,
                7,
                vec![
                    timed_projectile_entity(1, 4.0, next),
                    timed_projectile_entity(3, 12.0, valid),
                ],
                UiSnapshotView::screen(1, 10),
            ))
            .unwrap();
        let id3 = PresentationEntityId {
            slot: 3,
            generation: GenerationId(0),
        };
        assert!(bridge.entity(id2).is_none());
        assert_eq!(bridge.entity(id3).unwrap().animation(), valid_animation);
    }

    #[test]
    fn timed_attack_view_validation_rejects_keyframe_and_delta_atomically() {
        let a1_mid = a1_timed_view(9_000, 7, true);
        let a2_mid = a2_timed_view(10_000, 8, true);
        let next_a1 = a1_timed_view(10_000, 8, true);
        let invalid_views = [
            (
                "frame mismatch before event",
                a1_timed_view(9_000, 6, false),
            ),
            ("frame mismatch after event", a1_timed_view(9_000, 8, true)),
            ("event flag mismatch", a1_timed_view(9_000, 7, false)),
            ("clock at completion", a1_timed_view(12_000, 9, true)),
            ("clock out of domain", a1_timed_view(i64::MAX, 9, true)),
            ("clock negative", a1_timed_view(-1, 0, false)),
            (
                "non-reduced frame rate",
                TimedAttackView {
                    fps_numerator: 50,
                    fps_denominator: 2,
                    ..a1_mid
                },
            ),
        ];

        // Invalid timed state in a fresh keyframe is rejected before any state
        // is accepted (no partial entity, UI or accepted snapshot).
        for (name, invalid) in invalid_views {
            let mut bridge = PresentationBridge::new();
            let snap = snapshot(1, 0, 1);
            let frame = keyframe_frame(
                snap,
                1,
                vec![timed_entity(1, 0.0, invalid)],
                UiSnapshotView::screen(1, 10),
            );
            assert_eq!(
                bridge.apply_frame(frame),
                Err(FrameRejection::InvalidAnimation),
                "keyframe case: {name}"
            );
            assert!(bridge.needs_keyframe(), "keyframe case: {name}");
            assert_eq!(
                bridge.last_rejection(),
                Some(&FrameRejection::InvalidAnimation),
                "keyframe case: {name}"
            );
            assert_eq!(bridge.accepted_snapshot(), None);
            assert_eq!(bridge.entity_count(), 0);
            assert_eq!(bridge.accepted_frame_count(), 0);
            assert_eq!(bridge.rejected_frame_count(), 1);
            assert_eq!(bridge.ui(), &UiSnapshotView::none());
        }

        // Valid timed keyframes are accepted and preserved exactly; a
        // position-only delta (`animation: None`) preserves the timed state and
        // an explicit valid timed update is an ordinary typed change.
        let mut bridge = PresentationBridge::new();
        let snap = snapshot(1, 0, 1);
        let id1 = PresentationEntityId {
            slot: 1,
            generation: GenerationId(0),
        };
        let id2 = PresentationEntityId {
            slot: 2,
            generation: GenerationId(0),
        };
        assert_eq!(
            bridge
                .apply_frame(keyframe_frame(
                    snap,
                    1,
                    vec![timed_entity(1, 0.0, a1_mid), timed_entity(2, 5.0, a2_mid),],
                    UiSnapshotView::screen(1, 10),
                ))
                .unwrap(),
            FrameOutcome::AppliedKeyframe {
                lifecycle_reset: true,
                entity_count: 2,
            }
        );
        let a1_animation = ClientAnimationView::timed_attack(a1_mid);
        let a2_animation = ClientAnimationView::timed_attack(a2_mid);
        assert_eq!(bridge.entity(id1).unwrap().animation(), a1_animation);
        assert_eq!(bridge.entity(id2).unwrap().animation(), a2_animation);

        let position_only = delta_frame(
            snapshot(1, 0, 2),
            snap,
            2,
            DeltaView {
                updates: vec![
                    EntityUpdateView::new(id1).with_position(PositionView::new(4.0, 0.0)),
                ],
                ..DeltaView::empty()
            },
        );
        assert_eq!(
            bridge.apply_frame(position_only).unwrap(),
            FrameOutcome::AppliedDelta {
                spawned: 0,
                updated: 1,
                retired: 0,
            }
        );
        assert_eq!(
            bridge.entity(id1).unwrap().position(),
            PositionView::new(4.0, 0.0)
        );
        assert_eq!(bridge.entity(id1).unwrap().animation(), a1_animation);
        assert_eq!(bridge.entity(id2).unwrap().animation(), a2_animation);

        let next_animation = ClientAnimationView::timed_attack(next_a1);
        let timed_update = delta_frame(
            snapshot(1, 0, 3),
            snapshot(1, 0, 2),
            3,
            DeltaView {
                updates: vec![EntityUpdateView::new(id1).with_animation(next_animation)],
                ..DeltaView::empty()
            },
        );
        assert!(bridge.apply_frame(timed_update).is_ok());
        assert_eq!(bridge.entity(id1).unwrap().animation(), next_animation);
        assert_eq!(bridge.entity(id2).unwrap().animation(), a2_animation);

        // Invalid timed state in a delta update is rejected atomically: a
        // valid position and UI facet in the same frame are NOT applied.
        for (name, invalid) in invalid_views {
            let mut bridge = PresentationBridge::new();
            let snap = snapshot(1, 0, 1);
            let id = PresentationEntityId {
                slot: 1,
                generation: GenerationId(0),
            };
            bridge
                .apply_frame(keyframe_frame(
                    snap,
                    1,
                    vec![timed_entity(1, 0.0, a1_mid)],
                    UiSnapshotView::screen(1, 10),
                ))
                .unwrap();
            let before_entity = bridge.entity(id).unwrap().clone();
            let before_snapshot = bridge.accepted_snapshot();
            let before_ui = bridge.ui().clone();
            let before_count = bridge.accepted_frame_count();
            let before_epoch = bridge.render_epoch();
            let bad_delta = delta_frame(
                snapshot(1, 0, 2),
                snap,
                2,
                DeltaView {
                    updates: vec![
                        EntityUpdateView::new(id)
                            .with_position(PositionView::new(99.0, 99.0))
                            .with_animation(ClientAnimationView::timed_attack(invalid)),
                    ],
                    ui: Some(UiSnapshotView::screen(2, 11)),
                    ..DeltaView::empty()
                },
            );
            assert_eq!(
                bridge.apply_frame(bad_delta),
                Err(FrameRejection::InvalidAnimation),
                "delta update case: {name}"
            );
            assert!(bridge.needs_keyframe(), "delta update case: {name}");
            assert_eq!(
                bridge.last_rejection(),
                Some(&FrameRejection::InvalidAnimation),
                "delta update case: {name}"
            );
            assert_eq!(bridge.accepted_snapshot(), before_snapshot);
            assert_eq!(bridge.ui(), &before_ui);
            assert_eq!(bridge.accepted_frame_count(), before_count);
            assert_eq!(bridge.render_epoch(), before_epoch);
            assert_eq!(bridge.entity_count(), 1);
            assert_eq!(bridge.entity(id).unwrap(), &before_entity);
            assert_eq!(
                bridge.entity(id).unwrap().animation(),
                a1_animation,
                "delta rejection must not partially apply the invalid timed state"
            );

            // A valid keyframe recovers the latch and preserves its exact timed
            // state; no fallback pose is invented.
            let recovery_entity = timed_entity(1, 3.0, a2_mid);
            let recovery = keyframe_frame(
                snapshot(1, 0, 2),
                3,
                vec![recovery_entity],
                UiSnapshotView::screen(1, 10),
            );
            assert!(bridge.apply_frame(recovery).is_ok());
            assert!(!bridge.needs_keyframe());
            assert_eq!(bridge.entity(id).unwrap().animation(), a2_animation);
        }

        // Invalid timed state in a delta spawn is likewise rejected atomically.
        let mut bridge = PresentationBridge::new();
        let snap = snapshot(1, 0, 1);
        let id = PresentationEntityId {
            slot: 1,
            generation: GenerationId(0),
        };
        bridge
            .apply_frame(keyframe_frame(
                snap,
                1,
                vec![timed_entity(1, 0.0, a1_mid)],
                UiSnapshotView::screen(1, 10),
            ))
            .unwrap();
        let before_snapshot = bridge.accepted_snapshot();
        let before_entity = bridge.entity(id).unwrap().clone();
        let bad_spawn = delta_frame(
            snapshot(1, 0, 2),
            snap,
            2,
            DeltaView {
                spawns: vec![timed_entity(2, 9.0, a1_timed_view(9_000, 6, false))],
                ..DeltaView::empty()
            },
        );
        assert_eq!(
            bridge.apply_frame(bad_spawn),
            Err(FrameRejection::InvalidAnimation)
        );
        assert!(bridge.needs_keyframe());
        assert_eq!(bridge.accepted_snapshot(), before_snapshot);
        assert_eq!(bridge.entity_count(), 1);
        assert_eq!(bridge.entity(id).unwrap(), &before_entity);
    }
}
