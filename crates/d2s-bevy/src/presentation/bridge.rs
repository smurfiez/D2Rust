//! Renderer-only presentation state machine for accepted keyframes and deltas.
//!
//! The bridge validates frame lifecycle and applies a frame atomically to its
//! own presentation projection. It never owns a `Game`, simulation state or a
//! mutable simulation reference, and it exposes no command/authoritative input
//! channel. A rejected frame changes no presentation entity, UI or accepted
//! base, but latches `needs_keyframe` so only a self-contained keyframe recovers.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use bevy::prelude::Resource;

use super::view::{
    AnimStateView, AppearanceView, CosmeticEventView, DeltaView, EntityUpdateView, FacingView,
    FrameHeaderView, KeyframeView, PRESENTATION_VIEW_SCHEMA_VERSION, PositionView,
    PresentationEntityId, PresentationEntityView, PresentationFrameView, PresentationPayloadView,
    SnapshotId, Tick, UiSnapshotView,
};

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
    /// A zero tick duration cannot drive interpolation.
    InvalidTickDuration,
    /// Keyframe header carried a base snapshot.
    KeyframeHasBase,
    /// Delta header omitted its required base snapshot.
    DeltaWithoutBase,
    /// Delta arrived before any keyframe initialized the bridge.
    MissingAcceptedBase,
    /// Delta arrived while the bridge is latched awaiting a keyframe.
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
        expected: super::view::SessionId,
        /// Got session.
        got: super::view::SessionId,
    },
    /// Delta snapshot generation does not match its base generation.
    WrongGeneration {
        /// Expected generation.
        expected: super::view::GenerationId,
        /// Got generation.
        got: super::view::GenerationId,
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
        accepted: super::view::GenerationId,
        /// Stale generation offered.
        got: super::view::GenerationId,
    },
    /// Same snapshot identity arrived with a conflicting payload digest.
    DigestMismatch {
        /// Conflicting snapshot identity.
        snapshot: SnapshotId,
    },
    /// An entity appeared more than once across a keyframe/delta sections.
    DuplicateEntity {
        /// Duplicated identity.
        id: PresentationEntityId,
    },
    /// Entity generation does not match the frame generation.
    EntityGenerationMismatch {
        /// Offending entity identity.
        id: PresentationEntityId,
        /// Frame generation.
        frame_generation: super::view::GenerationId,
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
    /// Position was non-finite.
    InvalidPosition,
    /// Facing was non-finite.
    InvalidFacing,
    /// Appearance channels or size were invalid.
    InvalidAppearance,
    /// Animation state was invalid (for example zero duration ticks).
    InvalidAnimation,
}

/// Successful frame application outcome.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FrameOutcome {
    /// A keyframe was accepted and became the new accepted base.
    AppliedKeyframe {
        /// True when state was initialized or recovered/reset since the prior
        /// accepted frame; the renderer drops mapped objects/caches and snaps.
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
    /// An identical previously accepted frame was replayed unchanged.
    IdempotentReplay,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct AcceptedFrame {
    schema: u16,
    snapshot: SnapshotId,
    tick: Tick,
    tick_duration: Duration,
    payload_digest: [u8; 32],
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
    animation: AnimStateView,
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

    /// Latest accepted animation state.
    pub fn animation(&self) -> AnimStateView {
        self.animation
    }

    /// Latest accepted appearance.
    pub fn appearance(&self) -> AppearanceView {
        self.appearance
    }
}

/// Presentation-only bridge state and frame validator.
///
/// The bridge consumes validated frame views from a cursor or host helper. It
/// holds no authoritative simulation or UI revision authority: accepted UI is
/// stored only as a read-only projection for the display layer and is never
/// interpolated.
#[derive(Resource, Debug)]
pub struct PresentationBridge {
    accepted: Option<AcceptedFrame>,
    needs_keyframe: bool,
    keyframe_request_pending: bool,
    entities: BTreeMap<PresentationEntityId, PresentationEntityState>,
    ui: UiSnapshotView,
    last_cosmetic_events: Vec<CosmeticEventView>,
    last_rejection: Option<FrameRejection>,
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
            last_rejection: None,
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

    /// Accepted tick duration used only for presentation interpolation.
    pub fn accepted_tick_duration(&self) -> Option<Duration> {
        self.accepted
            .as_ref()
            .map(|accepted| accepted.tick_duration)
    }

    /// Latched recovery flag: true after any rejected frame until a valid
    /// self-contained keyframe clears it.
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

    /// Latest accepted delta's cosmetic hints in explicit source order.
    pub fn last_cosmetic_events(&self) -> &[CosmeticEventView] {
        &self.last_cosmetic_events
    }

    /// Most recent rejection, cleared by the next accepted keyframe.
    pub fn last_rejection(&self) -> Option<&FrameRejection> {
        self.last_rejection.as_ref()
    }

    /// Count of accepted keyframes/deltas (idempotent replays excluded).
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
    /// Intended for renderer-local cache/context loss. Deltas are rejected
    /// until a keyframe clears the latch.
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

        if header.schema != PRESENTATION_VIEW_SCHEMA_VERSION {
            return Err(self.reject(FrameRejection::UnsupportedSchema {
                got: header.schema,
                expected: PRESENTATION_VIEW_SCHEMA_VERSION,
            }));
        }
        if snapshot.seq == 0 {
            return Err(self.reject(FrameRejection::InvalidSequence { got: snapshot.seq }));
        }
        if header.tick_duration.is_zero() {
            return Err(self.reject(FrameRejection::InvalidTickDuration));
        }

        if let Some(accepted) = &self.accepted {
            if accepted.snapshot == snapshot {
                if accepted.payload_digest == payload_digest {
                    return Ok(FrameOutcome::IdempotentReplay);
                }
                return Err(self.reject(FrameRejection::DigestMismatch { snapshot }));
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
        }

        match payload {
            PresentationPayloadView::Keyframe(keyframe) => {
                if header.base.is_some() {
                    return Err(self.reject(FrameRejection::KeyframeHasBase));
                }
                if let Err(rejection) = self.validate_keyframe(&snapshot, &keyframe) {
                    return Err(self.reject(rejection));
                }
                Ok(self.apply_keyframe(header, payload_digest, keyframe))
            }
            PresentationPayloadView::Delta(delta) => {
                self.validate_delta_header(&header)?;
                self.validate_delta(&snapshot, &delta)?;
                Ok(self.apply_delta(header, payload_digest, delta))
            }
        }
    }

    fn reject(&mut self, rejection: FrameRejection) -> FrameRejection {
        self.last_rejection = Some(rejection.clone());
        self.needs_keyframe = true;
        self.keyframe_request_pending = true;
        self.rejected_frames = self.rejected_frames.saturating_add(1);
        rejection
    }

    fn validate_keyframe(
        &self,
        snapshot: &SnapshotId,
        keyframe: &KeyframeView,
    ) -> Result<(), FrameRejection> {
        let mut seen = BTreeSet::new();
        for entity in &keyframe.entities {
            validate_entity(snapshot.generation, entity, &mut seen, None)?;
        }
        Ok(())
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
        for id in &delta.retired {
            ensure_entity_generation(*id, generation).map_err(|r| self.reject(r))?;
            if !seen.insert(*id) {
                return Err(self.reject(FrameRejection::DuplicateEntity { id: *id }));
            }
            if !self.entities.contains_key(id) {
                return Err(self.reject(FrameRejection::MissingEntity { id: *id }));
            }
        }
        for spawn in &delta.spawns {
            validate_entity(generation, spawn, &mut seen, Some(&self.entities))
                .map_err(|r| self.reject(r))?;
        }
        for update in &delta.updates {
            validate_update(generation, update, &mut seen, &self.entities)
                .map_err(|r| self.reject(r))?;
        }
        Ok(())
    }

    fn apply_keyframe(
        &mut self,
        header: FrameHeaderView,
        payload_digest: [u8; 32],
        keyframe: KeyframeView,
    ) -> FrameOutcome {
        let snapshot = header.snapshot;
        let lifecycle_reset = self.needs_keyframe
            || self.accepted.as_ref().is_none_or(|accepted| {
                accepted.snapshot.session != snapshot.session
                    || accepted.snapshot.generation != snapshot.generation
            });

        self.entities.clear();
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
        self.last_cosmetic_events.clear();
        self.accepted = Some(AcceptedFrame {
            schema: header.schema,
            snapshot,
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
        payload_digest: [u8; 32],
        delta: DeltaView,
    ) -> FrameOutcome {
        let retired = delta.retired.len();
        let spawned = delta.spawns.len();
        let updated = delta.updates.len();
        let mut next_serial = self.next_serial;

        for id in delta.retired {
            self.entities.remove(&id);
        }
        for spawn in delta.spawns {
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
                let sequence_changed = state.animation.sequence != animation.sequence;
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
        if let Some(ui) = delta.ui {
            self.ui = ui;
        }
        self.accepted = Some(AcceptedFrame {
            schema: header.schema,
            snapshot: header.snapshot,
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

fn fresh_serial(next_serial: &mut u64) -> u64 {
    let serial = *next_serial;
    *next_serial = next_serial.saturating_add(1);
    serial
}

fn ensure_entity_generation(
    id: PresentationEntityId,
    frame_generation: super::view::GenerationId,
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

fn validate_entity(
    generation: super::view::GenerationId,
    entity: &PresentationEntityView,
    seen: &mut BTreeSet<PresentationEntityId>,
    existing: Option<&BTreeMap<PresentationEntityId, PresentationEntityState>>,
) -> Result<(), FrameRejection> {
    ensure_entity_generation(entity.id, generation)?;
    if !seen.insert(entity.id) {
        return Err(FrameRejection::DuplicateEntity { id: entity.id });
    }
    if existing.is_some_and(|entities| entities.contains_key(&entity.id)) {
        return Err(FrameRejection::AlreadyExists { id: entity.id });
    }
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

fn validate_update(
    generation: super::view::GenerationId,
    update: &EntityUpdateView,
    seen: &mut BTreeSet<PresentationEntityId>,
    entities: &BTreeMap<PresentationEntityId, PresentationEntityState>,
) -> Result<(), FrameRejection> {
    ensure_entity_generation(update.id, generation)?;
    if !seen.insert(update.id) {
        return Err(FrameRejection::DuplicateEntity { id: update.id });
    }
    if !entities.contains_key(&update.id) {
        return Err(FrameRejection::MissingEntity { id: update.id });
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
    use crate::presentation::view::{GenerationId, KeyframeView, SessionId};

    const TICK_DURATION: Duration = Duration::from_millis(20);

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
            AnimStateView::idle(1),
            AppearanceView::placeholder(1, [0.87, 0.31, 0.15], [10.0, 10.0]),
        )
    }

    fn keyframe_frame(
        snap: SnapshotId,
        digest: u8,
        entities: Vec<PresentationEntityView>,
        ui: UiSnapshotView,
    ) -> PresentationFrameView {
        PresentationFrameView::keyframe(
            snap,
            Tick(snap.seq),
            TICK_DURATION,
            [digest; 32],
            KeyframeView::new(entities, ui),
        )
    }

    fn delta_frame(
        snap: SnapshotId,
        base: SnapshotId,
        digest: u8,
        delta: DeltaView,
    ) -> PresentationFrameView {
        PresentationFrameView::delta(
            snap,
            base,
            Tick(snap.seq),
            TICK_DURATION,
            [digest; 32],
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

        // A keyframe recovers the latch, clears the rejection, drops old state
        // and snaps via a new lifecycle epoch.
        let recovery_snap = snapshot(1, 0, 2);
        let recovery = keyframe_frame(
            recovery_snap,
            4,
            vec![entity(3, 0, 7.0, 8.0)],
            UiSnapshotView::none(),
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
        assert_eq!(bridge.ui(), &UiSnapshotView::none());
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
            AnimStateView::idle(1),
            green,
        );
        let mut delta = DeltaView {
            spawns: vec![spawn],
            updates: vec![EntityUpdateView::new(id1).with_position(PositionView::new(10.0, 0.0))],
            retired: vec![id2],
            cosmetic_events: vec![CosmeticEventView(7), CosmeticEventView(8)],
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
                        updates: vec![EntityUpdateView::new(id4)],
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
                        updates: vec![EntityUpdateView::new(id9)],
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
                            AnimStateView::idle(1),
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
                        updates: vec![EntityUpdateView::new(id1).with_animation(AnimStateView {
                            duration_ticks: Some(0),
                            ..AnimStateView::idle(1)
                        })],
                        ..DeltaView::empty()
                    },
                ),
                FrameRejection::InvalidAnimation,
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
    fn session_and_generation_resets_drop_old_entities_and_ui() {
        let (mut bridge, snap) = valid_keyframe();
        let old_id = PresentationEntityId {
            slot: 1,
            generation: GenerationId(0),
        };
        let new_snap = snapshot(2, 1, 1);
        let new_entity = PresentationEntityView::new(
            PresentationEntityId {
                slot: 1,
                generation: GenerationId(1),
            },
            PositionView::new(3.0, 4.0),
            AnimStateView::idle(1),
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
        assert!(bridge.entity(old_id).is_none());
        assert_eq!(bridge.entity_count(), 1);
        assert_eq!(bridge.ui(), &UiSnapshotView::none());
        let _ = snap;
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
        frame.header.tick_duration = Duration::ZERO;
        assert_eq!(
            bridge.apply_frame(frame),
            Err(FrameRejection::InvalidTickDuration)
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

        // A new generation in the same session resets; an older generation is stale.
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
}
