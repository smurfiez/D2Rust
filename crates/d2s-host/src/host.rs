//! Shared Normal-mode host controller wrapper.
//!
//! `NormalController` owns the authoritative `d2s_sim::Game` plus the paired
//! `d2s_client_api` publisher/projection adapter. Every command admission,
//! tick/step, host-frame advance, pause/resume and save/load call is a thin
//! delegation to `Game`; no simulation mechanic is duplicated or reimplemented.
//! Presentation transactions go through `ProjectionAdapter` and
//! `FramePublisher`, which commit only after validation, so a failed projection
//! (for example unavailable animation facts) leaves publisher history,
//! projection baseline and authoritative controller state untouched.

use std::fmt;
use std::sync::Arc;

use d2s_client_api::{FramePublisher, ProjectionAdapter, ProjectionPublishError, PublishedFrame};
use d2s_content::ContentManifest;
use d2s_sim::game::{GameModeKind, NormalGameInit};
use d2s_sim::movement::MovementModifier;
use d2s_sim::{
    BetweenTickOutcome, ClientCommand, CommandEnvelope, CommandId, CommandReceipt,
    CommandRejection, Game, GameInitError, GameView, HostFrameAccumulator, HostFrameOutcome,
    NumericError, SaveError, SaveState, SimError, SimSavePayload, StateTransition, TickOutcome,
};

use crate::normal_projection::{
    NormalActorBoundary, NormalAnimationFacts, NormalFrameMeta, NormalInspection,
    NormalProjectionError, NormalProjectionView, frame_meta as capture_frame_meta, inspect_view,
};

/// Typed host errors. No variant silently substitutes presentation defaults or
/// mutates authoritative state on failure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NormalHostError {
    Init(GameInitError),
    WrongMode { found: GameModeKind },
    Projection(NormalProjectionError),
    Publish(ProjectionPublishError),
    Save(SaveError),
    TickOverflow,
    Envelope(NumericError),
    MetaMismatch { reason: &'static str },
}

impl fmt::Display for NormalHostError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Init(error) => write!(f, "normal controller construction failed: {error}"),
            Self::WrongMode { found } => write!(
                f,
                "normal host controller requires Normal mode, found {} mode",
                found.name()
            ),
            Self::Projection(error) => write!(f, "{error}"),
            Self::Publish(error) => write!(f, "{error}"),
            Self::Save(error) => write!(f, "{error}"),
            Self::TickOverflow => f.write_str("authoritative next tick overflows"),
            Self::Envelope(error) => write!(f, "invalid command envelope: {error}"),
            Self::MetaMismatch { reason } => write!(f, "frame metadata mismatch: {reason}"),
        }
    }
}

impl std::error::Error for NormalHostError {}

impl From<NormalProjectionError> for NormalHostError {
    fn from(error: NormalProjectionError) -> Self {
        Self::Projection(error)
    }
}

impl From<ProjectionPublishError> for NormalHostError {
    fn from(error: ProjectionPublishError) -> Self {
        Self::Publish(error)
    }
}

/// Host controller owning the authoritative Normal-mode `Game` and its paired
/// presentation publisher/projection adapter.
///
/// The renderer never receives mutable controller access: it consumes only
/// sealed `Arc<PublishedFrame>` values and read-only inspection views. Host
/// presentation operations (`publish_*`, `request_keyframe`, `inspect`) never
/// mutate authoritative game state, RNG or UI revision, and never feed
/// interpolation back into the simulation.
#[derive(Debug)]
pub struct NormalController {
    game: Game,
    publisher: FramePublisher,
    adapter: ProjectionAdapter<d2s_sim::DomainEntityKey>,
    keyframe_requested: bool,
    presentation_epoch: u64,
}

impl NormalController {
    /// Construct the verified Normal controller from the two canonical content
    /// manifests and wrap it in a fresh presentation stream. `Game` remains the
    /// sole owner of validation and construction semantics.
    pub fn new(
        init: NormalGameInit,
        base_manifest: &ContentManifest,
        opening_manifest: &ContentManifest,
    ) -> Result<Self, NormalHostError> {
        let game = Game::new_normal(init, base_manifest, opening_manifest)
            .map_err(NormalHostError::Init)?;
        Self::from_game(game)
    }

    /// Adopt an already constructed controller after explicit mode/metadata
    /// validation. Only verified Normal mode is accepted; a synthetic-mode
    /// controller fails with [`NormalHostError::WrongMode`] rather than being
    /// silently converted through the Normal presentation flow.
    ///
    /// Presentation state starts as a fresh stream for the controller's
    /// session/generation (publisher history empty, sequence 1, fresh slot
    /// allocator).
    pub fn from_game(game: Game) -> Result<Self, NormalHostError> {
        let inspection = inspect_view(&game.view()).map_err(|error| match error {
            NormalProjectionError::WrongMode { found } => NormalHostError::WrongMode { found },
            other => NormalHostError::Projection(other),
        })?;
        let meta = inspection.meta;
        Ok(Self {
            game,
            publisher: FramePublisher::new(meta.session, meta.generation),
            adapter: ProjectionAdapter::new(meta.generation),
            keyframe_requested: false,
            presentation_epoch: 0,
        })
    }

    /// Load a verified Normal save through `Game::load_normal_save` and return
    /// a host with an explicitly fresh presentation history.
    ///
    /// The loaded authoritative session/generation/tick/UI revision and pending
    /// commands are preserved by `Game`, but all in-memory presentation state
    /// is reset: the previous publisher/adapter/sequence history and slot/live
    /// mappings are abandoned (publisher history length 0, next snapshot
    /// sequence 1, fresh projection slot allocator). The first publication is
    /// therefore a self-contained keyframe derived from the loaded controller,
    /// never a delta referencing stale pre-load entity slots. Consumers holding
    /// a pre-load cursor must explicitly reset/replace it (a same-session
    /// sequence-1 frame is rejected by an already-accepted cursor).
    pub fn load_normal_save(
        save: SaveState<SimSavePayload>,
        base_manifest: &ContentManifest,
        opening_manifest: &ContentManifest,
    ) -> Result<Self, NormalHostError> {
        let game = Game::load_normal_save(save, base_manifest, opening_manifest)
            .map_err(NormalHostError::Save)?;
        Self::from_game(game)
    }

    /// Read-only borrowed authoritative view. Never exposes mutable `Game`.
    pub fn view(&self) -> GameView<'_> {
        self.game.view()
    }

    /// Captured stream/frame metadata (session, generation, tick, canonical
    /// 1/30 rational tick duration) validated from the authoritative view.
    pub fn frame_meta(&self) -> Result<NormalFrameMeta, NormalHostError> {
        capture_frame_meta(&self.game.view()).map_err(NormalHostError::Projection)
    }

    /// Typed read-only inspection of the current Normal view. Available even
    /// when animation profile facts are absent: animation stays explicitly
    /// `Unavailable(AnimationStateNotModelled)` and other actors stay at the
    /// explicit `NoActorProjection` boundary.
    pub fn inspect(&self) -> Result<NormalInspection, NormalHostError> {
        inspect_view(&self.game.view()).map_err(NormalHostError::Projection)
    }

    /// Explicit boundary for additional Normal-world actor projections.
    /// Currently always `NoActorProjection` (or a typed projection error if a
    /// non-hero input were present); never fabricated foe ids/stats.
    pub fn actor_boundary(&self) -> Result<NormalActorBoundary, NormalHostError> {
        Ok(self.inspect()?.actors)
    }

    /// Read-only publisher access for inspection of retained validated frames.
    pub fn publisher(&self) -> &FramePublisher {
        &self.publisher
    }

    /// Latest sealed published frame, if any.
    pub fn latest_frame(&self) -> Option<Arc<PublishedFrame>> {
        self.publisher.latest()
    }

    /// Presentation-only recovery hint epoch; changes only when
    /// [`Self::request_keyframe`] is called. Never authoritative.
    pub fn presentation_epoch(&self) -> u64 {
        self.presentation_epoch
    }

    /// Whether a presentation keyframe has been requested and not yet satisfied
    /// by a successful publication.
    pub fn keyframe_requested(&self) -> bool {
        self.keyframe_requested
    }

    /// Presentation-recovery hint (for example graphics device/context loss).
    ///
    /// This does not touch the authoritative controller: game state, seed,
    /// time/tick, RNG, pending commands, health and UI revision are unchanged.
    /// It marks only the host projection cursor/recovery hint so the next
    /// successful publication is a complete self-contained keyframe at the
    /// next snapshot sequence in the same session/generation. A failed
    /// publication leaves the hint pending.
    pub fn request_keyframe(&mut self) {
        self.keyframe_requested = true;
        self.presentation_epoch = self.presentation_epoch.saturating_add(1);
    }

    /// Build a command envelope bound to the authoritative session, generation
    /// and next target tick. Admission semantics remain owned by `Game`.
    pub fn command_envelope(
        &self,
        id: CommandId,
        seq: u32,
        expected_ui_revision: Option<u64>,
        payload: ClientCommand,
    ) -> Result<CommandEnvelope, NormalHostError> {
        let view = self.game.view();
        let target_tick = view.next_tick().ok_or(NormalHostError::TickOverflow)?;
        CommandEnvelope::new(
            id,
            view.session_id(),
            view.generation_id(),
            target_tick,
            seq,
            expected_ui_revision,
            payload,
        )
        .map_err(NormalHostError::Envelope)
    }

    /// Admit a command batch through `Game::apply_commands` (all-or-nothing,
    /// typed session/generation/target/sequence/UI-revision validation remains
    /// controller-owned).
    pub fn apply_commands(
        &mut self,
        batch: Vec<CommandEnvelope>,
    ) -> Result<CommandReceipt, CommandRejection> {
        self.game.apply_commands(batch)
    }

    /// Resolve admitted modal between-tick commands (opening card pick) through
    /// `Game::apply_between_tick_commands`. Does not advance time or RNG.
    pub fn apply_between_tick_commands(&mut self) -> Result<BetweenTickOutcome, SimError> {
        self.game.apply_between_tick_commands()
    }

    pub fn pause(&mut self) -> Result<StateTransition, SimError> {
        self.game.pause()
    }

    pub fn resume(&mut self) -> Result<StateTransition, SimError> {
        self.game.resume()
    }

    /// Direct authoritative tick step through `Game::step_tick`. Outside
    /// `Playing` (including paused, opening level-up and dead Normal hero)
    /// returns the controller's typed `NoAdvance` as an accepted outcome.
    pub fn step_tick(&mut self) -> Result<TickOutcome, SimError> {
        self.game.step_tick()
    }

    pub fn step_tick_with_movement_modifiers(
        &mut self,
        modifiers: &[MovementModifier],
    ) -> Result<TickOutcome, SimError> {
        self.game.step_tick_with_movement_modifiers(modifiers)
    }

    /// Host frame advance through `Game::advance_host_frame`: complete 30 Hz
    /// ticks, max-frame cap and interpolation metadata are controller-owned;
    /// interpolation is never fed back into authoritative state or projection.
    pub fn advance_host_frame(
        &mut self,
        accumulator: &mut HostFrameAccumulator,
        frame_seconds: f64,
    ) -> Result<HostFrameOutcome, SimError> {
        self.game.advance_host_frame(accumulator, frame_seconds)
    }

    /// Export the exact canonical `Game` save. This is a direct delegation with
    /// no host tee path, runtime writer or extra presentation fields.
    pub fn export_save(&self) -> Result<SaveState<SimSavePayload>, SaveError> {
        self.game.export_save()
    }

    /// Transactionally publish the current authoritative view as the next
    /// sequence's keyframe or delta. A first publication, restored/loaded host
    /// or pending [`Self::request_keyframe`] hint produces a complete keyframe.
    ///
    /// Conversion/validation failures (for example missing animation facts) are
    /// returned typed with adapter baseline, publisher history and controller
    /// state unchanged, so retrying with valid facts publishes the same frame.
    pub fn publish_frame(
        &mut self,
        animation_facts: &NormalAnimationFacts,
    ) -> Result<Arc<PublishedFrame>, NormalHostError> {
        self.publish_inner(animation_facts, false)
    }

    /// Force a fresh complete keyframe through the client-api resync path at
    /// the current tick without changing session, generation, live presentation
    /// ids or authoritative controller state. Retired slots are never reused.
    pub fn publish_keyframe(
        &mut self,
        animation_facts: &NormalAnimationFacts,
    ) -> Result<Arc<PublishedFrame>, NormalHostError> {
        self.publish_inner(animation_facts, true)
    }

    fn publish_inner(
        &mut self,
        animation_facts: &NormalAnimationFacts,
        force_keyframe: bool,
    ) -> Result<Arc<PublishedFrame>, NormalHostError> {
        let requested = self.keyframe_requested;
        let view = self.game.view();
        let projection = NormalProjectionView::try_new(view, animation_facts)
            .map_err(NormalHostError::Projection)?;
        let meta = projection.meta();
        if meta.session != self.publisher.session()
            || meta.generation != self.publisher.generation()
        {
            return Err(NormalHostError::MetaMismatch {
                reason: "frame metadata does not match publisher session/generation",
            });
        }
        if meta.generation != self.adapter.generation() {
            return Err(NormalHostError::MetaMismatch {
                reason: "frame generation does not match projection adapter generation",
            });
        }
        let result = if force_keyframe || requested {
            self.adapter
                .resync_and_publish(&mut self.publisher, meta.tick, &projection)
        } else {
            self.adapter
                .reconcile_and_publish(&mut self.publisher, meta.tick, &projection)
        };
        match result {
            Ok(frame) => {
                self.keyframe_requested = false;
                Ok(frame)
            }
            Err(error) => Err(NormalHostError::Publish(error)),
        }
    }
}
