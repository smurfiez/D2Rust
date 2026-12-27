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
//!
//! Resumable saves use [`NormalSaveBundle`]: the unchanged direct `Game` save
//! paired with the validated [`PresentationResumeCheckpoint`] exported from
//! the publisher and adapter. [`NormalController::load_normal_save`] requires
//! that bundle, restores the publication boundary (saved sequence + 1 with a
//! required fresh keyframe, preserved tick/UI/live entities/tombstones/
//! high-water/cadence) and never resets a resumed stream to a generic
//! sequence-1 publisher. [`NormalController::from_game`] is only explicit
//! fresh-stream adoption for a brand-new controller.

use std::fmt;
use std::sync::Arc;

use d2s_client_api::{
    FrameCursor, FramePublisher, MAX_RETAINED_FRAMES, PresentationResumeCheckpoint,
    PresentationResumeError, ProjectionAdapter, ProjectionCheckpoint, ProjectionPublishError,
    PublishedFrame, PublisherCheckpoint,
};
use d2s_content::ContentManifest;
use d2s_sim::game::{GameModeKind, NormalGameInit};
use d2s_sim::movement::MovementModifier;
use d2s_sim::{
    BetweenTickOutcome, ClientCommand, CommandEnvelope, CommandId, CommandReceipt,
    CommandRejection, DomainEntityId, DomainEntityKey, Game, GameInitError, GameView,
    HostFrameAccumulator, HostFrameOutcome, NumericError, SaveError, SaveState, SimError,
    SimSavePayload, StateTransition, TickOutcome,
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
    WrongMode {
        found: GameModeKind,
    },
    Projection(NormalProjectionError),
    Publish(ProjectionPublishError),
    /// Paired presentation checkpoint validation, restore or cursor-resume
    /// failure. Nothing is adopted or mutated on this error.
    Resume(PresentationResumeError),
    /// The presentation checkpoint does not describe a compatible boundary of
    /// the saved authoritative stream (session/generation/tick/UI mismatch, or
    /// inconsistent publisher/projection live presentation identity).
    IncompatibleCheckpoint {
        reason: &'static str,
    },
    /// The bounded Normal slice exposes exactly one authoritative entity (the
    /// hero). The projection live map contains a single mapping that is not
    /// that authoritative hero key (wrong domain entity, e.g. a foe, or a
    /// different hero generation).
    LiveHeroKeyMismatch {
        expected: DomainEntityKey,
        found: DomainEntityKey,
    },
    /// The projection live map contains more than one mapping for the
    /// authoritative hero key.
    LiveHeroDuplicate {
        expected: DomainEntityKey,
    },
    /// The projection live map contains no mapping for the authoritative hero.
    LiveHeroMissing {
        expected: DomainEntityKey,
    },
    /// The projection live map contains the authoritative hero mapping plus an
    /// additional non-hero live key. Future Normal world actors require an
    /// explicit authoritative key list; the bounded slice allows only the hero.
    AdditionalLiveKey {
        expected: DomainEntityKey,
        found: DomainEntityKey,
    },
    /// No publication checkpoint exists yet; a resumable save bundle cannot be
    /// produced from a brand-new presentation stream before its first frame.
    PresentationNotPublished,
    /// `from_game` only adopts a brand-new controller; resuming a saved stream
    /// requires [`NormalController::load_normal_save`] with its paired
    /// presentation checkpoint.
    NotFreshController {
        tick: u64,
        ui_revision: u64,
    },
    Save(SaveError),
    TickOverflow,
    Envelope(NumericError),
    MetaMismatch {
        reason: &'static str,
    },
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
            Self::Resume(error) => write!(f, "presentation resume error: {error}"),
            Self::IncompatibleCheckpoint { reason } => {
                write!(f, "incompatible presentation checkpoint: {reason}")
            }
            Self::LiveHeroKeyMismatch { expected, found } => write!(
                f,
                "projection live key {found:?} does not match the authoritative Normal hero key {expected:?}"
            ),
            Self::LiveHeroDuplicate { expected } => write!(
                f,
                "projection live map duplicates the authoritative Normal hero key {expected:?}"
            ),
            Self::LiveHeroMissing { expected } => write!(
                f,
                "projection live map is missing the authoritative Normal hero key {expected:?}"
            ),
            Self::AdditionalLiveKey { expected, found } => write!(
                f,
                "projection live map contains additional non-hero key {found:?} beside authoritative hero key {expected:?}"
            ),
            Self::PresentationNotPublished => f.write_str(
                "no presentation publication checkpoint exists yet; publish a frame before exporting a resumable save bundle",
            ),
            Self::NotFreshController { tick, ui_revision } => write!(
                f,
                "from_game requires a brand-new controller at tick 0 with UI revision 1, found tick {tick} UI revision {ui_revision}; use load_normal_save with a paired presentation checkpoint to resume a saved stream"
            ),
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

impl From<PresentationResumeError> for NormalHostError {
    fn from(error: PresentationResumeError) -> Self {
        Self::Resume(error)
    }
}

/// Resumable Normal save bundle: the exact authoritative `Game` save paired
/// with the validated publication/projection checkpoint for the same stream.
///
/// The authoritative save value is stored unchanged (direct `Game::export_save`
/// bytes); the paired checkpoint preserves session/generation/sequence/tick/UI,
/// live presentation entities, the tombstone/high-water ledger, live
/// key-to-slot mappings and the routine keyframe cadence anchor. Both halves
/// must describe the same last accepted publication and a boundary compatible
/// with the authoritative save header; mismatches are typed errors.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NormalSaveBundle {
    save: SaveState<SimSavePayload>,
    presentation: PresentationResumeCheckpoint<DomainEntityKey>,
}

impl NormalSaveBundle {
    /// Pair an authoritative save with its publication/projection checkpoint.
    ///
    /// Construction validates the structural pairing: generic paired
    /// checkpoint validation (which cross-checks publisher and projection
    /// identities/entities/tombstones/UI) and save-header metadata
    /// compatibility (session, generation, tick, UI revision). The bounded
    /// Normal live hero domain-key binding is enforced by [`Self::validate`]
    /// and by every host load entry point before loading `Game` or mutating a
    /// consumer cursor; exact UI-screen compatibility at an equal revision is
    /// enforced when the bundle is loaded against the restored controller.
    pub fn new(
        save: SaveState<SimSavePayload>,
        presentation: PresentationResumeCheckpoint<DomainEntityKey>,
    ) -> Result<Self, NormalHostError> {
        validate_checkpoint_metadata(&save, &presentation.publisher)?;
        presentation.validate().map_err(NormalHostError::Resume)?;
        Ok(Self { save, presentation })
    }

    /// Re-run paired checkpoint validation, save-header compatibility and the
    /// bounded Normal live hero key binding without mutating anything.
    ///
    /// The generic client checkpoint pair validator proves structural slot,
    /// entity, UI and high-water consistency, but it cannot prove the domain
    /// entity identity of a sibling simulator. This bounded host therefore
    /// requires the projection live map to contain exactly one mapping, and
    /// that its key is the authoritative Normal hero key for the saved
    /// generation. Wrong domain keys (for example a foe), wrong hero
    /// generations, duplicate/missing hero mappings and additional live keys
    /// are rejected typed before any controller is loaded or cursor mutated.
    ///
    /// This method reads only the saved header/checkpoint data; both host load
    /// entry points additionally re-validate the binding against the decoded
    /// authoritative `Game::view()` hero key before returning a host.
    pub fn validate(&self) -> Result<(), NormalHostError> {
        validate_checkpoint_metadata(&self.save, &self.presentation.publisher)?;
        validate_live_hero_binding(
            &self.presentation.projection,
            &self.presentation.publisher,
            DomainEntityKey::new(self.save.generation(), DomainEntityId::Hero),
        )?;
        self.presentation
            .validate()
            .map_err(NormalHostError::Resume)
    }

    /// The unchanged direct authoritative `Game` save (serializes to the same
    /// canonical bytes as `Game::export_save`).
    pub fn save(&self) -> &SaveState<SimSavePayload> {
        &self.save
    }

    /// The paired publication/projection resume checkpoint.
    pub fn presentation(&self) -> &PresentationResumeCheckpoint<DomainEntityKey> {
        &self.presentation
    }

    pub fn into_parts(
        self,
    ) -> (
        SaveState<SimSavePayload>,
        PresentationResumeCheckpoint<DomainEntityKey>,
    ) {
        (self.save, self.presentation)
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

    /// Explicitly adopt a brand-new verified Normal controller, starting a
    /// fresh presentation stream for its session/generation (publisher history
    /// empty, sequence 1, fresh slot allocator).
    ///
    /// This is **not** a resume loader: only a controller at tick 0 with the
    /// initial UI revision is accepted, and any progressed controller fails
    /// with [`NormalHostError::NotFreshController`]. A saved stream must be
    /// resumed through [`Self::load_normal_save`] with its paired publication
    /// checkpoint. Synthetic-mode controllers fail with
    /// [`NormalHostError::WrongMode`] rather than being converted through the
    /// Normal flow.
    pub fn from_game(game: Game) -> Result<Self, NormalHostError> {
        let inspection = inspect_view(&game.view()).map_err(|error| match error {
            NormalProjectionError::WrongMode { found } => NormalHostError::WrongMode { found },
            other => NormalHostError::Projection(other),
        })?;
        let meta = inspection.meta;
        if meta.tick.get() != 0 || inspection.ui.revision != 1 {
            return Err(NormalHostError::NotFreshController {
                tick: meta.tick.get(),
                ui_revision: inspection.ui.revision,
            });
        }
        Ok(Self {
            game,
            publisher: FramePublisher::new(meta.session, meta.generation),
            adapter: ProjectionAdapter::new(meta.generation),
            keyframe_requested: false,
            presentation_epoch: 0,
        })
    }

    /// Resume a verified Normal save from its paired save bundle.
    ///
    /// Full paired checkpoint validation, save-header compatibility and paired
    /// publisher/adapter restore run before the authoritative save is adopted;
    /// any failure (missing/invalid checkpoint, cross-identity mismatch,
    /// session/generation/tick/UI incompatibility, corrupt save) returns a
    /// typed error without a host and without mutating any consumer cursor.
    ///
    /// The restored publisher preserves the saved sequence/tick/UI, live
    /// presentation entities, tombstone ledger, high-water mark and cadence
    /// anchor; it starts with empty producer history and requires a complete
    /// fresh keyframe at saved sequence + 1 on first publication. The restored
    /// adapter preserves live key-to-slot mappings and the slot allocator
    /// high-water mark, so retired slots cannot be reused. Authoritative
    /// generation, seed and the direct `Game` save are never modified.
    pub fn load_normal_save(
        bundle: NormalSaveBundle,
        base_manifest: &ContentManifest,
        opening_manifest: &ContentManifest,
    ) -> Result<Self, NormalHostError> {
        bundle.validate()?;
        let checkpoint_publisher = bundle.presentation.publisher.clone();
        let checkpoint_projection = bundle.presentation.projection.clone();
        let save_session = bundle.save.session();
        let save_generation = bundle.save.generation();
        let save_tick = bundle.save.tick();
        let save_ui_revision = bundle.save.ui_revision();
        let (save, presentation) = bundle.into_parts();
        // Restore the paired publication stream only after both checkpoint
        // halves and their bounded Normal hero key binding validate; this
        // cannot succeed with a missing/partial/forged live mapping.
        let (publisher, adapter) = presentation
            .restore(MAX_RETAINED_FRAMES)
            .map_err(NormalHostError::Resume)?;
        let game = Game::load_normal_save(save, base_manifest, opening_manifest)
            .map_err(NormalHostError::Save)?;
        let view = game.view();
        let actual_hero_key = authoritative_hero_key(&view);
        let inspection = inspect_view(&view).map_err(|error| match error {
            NormalProjectionError::WrongMode { found } => NormalHostError::WrongMode { found },
            other => NormalHostError::Projection(other),
        })?;
        if inspection.meta.session != checkpoint_publisher.session
            || inspection.meta.generation != checkpoint_publisher.generation
            || inspection.meta.tick.get() != save_tick.get()
            || inspection.ui.revision != save_ui_revision
            || inspection.meta.session.get() != save_session.get()
            || inspection.meta.generation.get() != save_generation.get()
        {
            return Err(NormalHostError::IncompatibleCheckpoint {
                reason: "loaded controller metadata does not match the saved header and presentation checkpoint",
            });
        }
        // Validate the binding again against the decoded authoritative Normal
        // view's actual hero DomainEntityKey and generation, using the restored
        // publisher/adapter state (never resetting or renumbering live ids).
        let restored_projection = adapter.checkpoint();
        let restored_publisher =
            publisher
                .checkpoint()
                .ok_or(NormalHostError::IncompatibleCheckpoint {
                    reason: "restored publisher has no saved publication baseline",
                })?;
        if restored_projection != checkpoint_projection
            || restored_publisher != checkpoint_publisher
        {
            return Err(NormalHostError::IncompatibleCheckpoint {
                reason: "restored presentation checkpoint changed the saved live mapping",
            });
        }
        if inspection.hero.key != actual_hero_key {
            return Err(NormalHostError::IncompatibleCheckpoint {
                reason: "decoded authoritative Normal hero key does not match its generation/hero identity",
            });
        }
        validate_live_hero_binding(&restored_projection, &restored_publisher, actual_hero_key)?;
        validate_checkpoint_inspection(&inspection, &restored_publisher)?;
        Ok(Self {
            game,
            publisher,
            adapter,
            keyframe_requested: false,
            presentation_epoch: 0,
        })
    }

    /// Atomically resume a saved Normal stream into a host and resume `cursor`
    /// at the same saved publication boundary. This is the supported public
    /// route for resuming a consumer cursor from a bundle; no bundle method
    /// mutates a cursor directly.
    ///
    /// Complete bundle/checkpoint validation (including the bounded live hero
    /// domain-key binding), paired restore, authoritative save load and
    /// decoded-view compatibility all run before the cursor is touched; only
    /// then does the client-api resume path install the saved fence and latch
    /// the cursor for the required fresh keyframe. On any error no host is
    /// returned and the cursor is unchanged.
    pub fn load_normal_save_resuming_cursor(
        bundle: NormalSaveBundle,
        cursor: &mut FrameCursor,
        base_manifest: &ContentManifest,
        opening_manifest: &ContentManifest,
    ) -> Result<Self, NormalHostError> {
        bundle.validate()?;
        let presentation = bundle.presentation.clone();
        let host = Self::load_normal_save(bundle, base_manifest, opening_manifest)?;
        presentation
            .resume_cursor(cursor)
            .map_err(NormalHostError::Resume)?;
        Ok(host)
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
    /// when animation profile facts are absent: hero animation stays explicitly
    /// `ClientAnimation::Unavailable(HeroAnimationNotModelled)`. Bounded staged
    /// actors retain exact positions/facings and source timing in the actor
    /// boundary; synthetic Foe input and unsupported timing fail explicitly.
    pub fn inspect(&self) -> Result<NormalInspection, NormalHostError> {
        inspect_view(&self.game.view()).map_err(NormalHostError::Projection)
    }

    /// Explicit boundary for additional Normal-world actor projections.
    /// Hero-only flow returns `NoActiveWorld`; a bounded staged fixture returns
    /// its authoritative actor/timing data with `StagedFixture`. Projectile and
    /// gem counts are exposed without claiming corresponding visual entities.
    /// No synthetic foe identity, animation or save/resume support is inferred.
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
    /// no host tee path, runtime writer or extra presentation fields; the
    /// returned bytes are unchanged by the presence of host presentation state.
    pub fn export_save(&self) -> Result<SaveState<SimSavePayload>, SaveError> {
        self.game.export_save()
    }

    /// Export the paired publication/projection checkpoint for the current
    /// stream boundary. Fails typed with
    /// [`NormalHostError::PresentationNotPublished`] before the first frame is
    /// published (no valid publication checkpoint exists yet).
    pub fn export_presentation_checkpoint(
        &self,
    ) -> Result<PresentationResumeCheckpoint<DomainEntityKey>, NormalHostError> {
        let publisher = self
            .publisher
            .checkpoint()
            .ok_or(NormalHostError::PresentationNotPublished)?;
        let projection = self.adapter.checkpoint();
        let pair = PresentationResumeCheckpoint::new(publisher, projection)
            .map_err(NormalHostError::Resume)?;
        let view = self.game.view();
        validate_live_hero_binding(
            &pair.projection,
            &pair.publisher,
            authoritative_hero_key(&view),
        )?;
        Ok(pair)
    }

    /// Export a resumable save bundle: the unchanged direct `Game` save paired
    /// with the validated publication/projection checkpoint for this stream.
    ///
    /// Requires a published presentation boundary; a brand-new host with no
    /// published frame fails typed with
    /// [`NormalHostError::PresentationNotPublished`] instead of inventing a
    /// checkpoint. Metadata compatibility (session/generation/tick/UI) is
    /// validated against the current authoritative view before returning.
    pub fn export_save_bundle(&self) -> Result<NormalSaveBundle, NormalHostError> {
        let view = self.game.view();
        let actual_hero_key = authoritative_hero_key(&view);
        let inspection = inspect_view(&view).map_err(|error| match error {
            NormalProjectionError::WrongMode { found } => NormalHostError::WrongMode { found },
            other => NormalHostError::Projection(other),
        })?;
        let save = self.game.export_save().map_err(NormalHostError::Save)?;
        let presentation = self.export_presentation_checkpoint()?;
        validate_checkpoint_metadata(&save, &presentation.publisher)?;
        validate_live_hero_binding(
            &presentation.projection,
            &presentation.publisher,
            actual_hero_key,
        )?;
        validate_checkpoint_inspection(&inspection, &presentation.publisher)?;
        NormalSaveBundle::new(save, presentation)
    }

    /// Transactionally publish the current authoritative view as the next
    /// sequence's keyframe or delta. A first publication, restored/loaded host
    /// or pending [`Self::request_keyframe`] hint produces a complete keyframe.
    ///
    /// Conversion/validation failures (for example invalid or unknown animation
    /// facts) are returned typed with adapter baseline, publisher history and
    /// controller state unchanged, so retrying with valid facts publishes the
    /// same frame. Missing facts are not a failure: the authoritative hero
    /// animation is published as explicit typed `ClientAnimation::Unavailable`.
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

fn validate_checkpoint_metadata(
    save: &SaveState<SimSavePayload>,
    publisher: &PublisherCheckpoint,
) -> Result<(), NormalHostError> {
    if publisher.session.get() != save.session().get() {
        return Err(NormalHostError::IncompatibleCheckpoint {
            reason: "presentation checkpoint session does not match save session",
        });
    }
    if publisher.generation.get() != save.generation().get() {
        return Err(NormalHostError::IncompatibleCheckpoint {
            reason: "presentation checkpoint generation does not match save generation",
        });
    }
    if publisher.tick.get() > save.tick().get() {
        return Err(NormalHostError::IncompatibleCheckpoint {
            reason: "presentation checkpoint tick is after the saved game tick",
        });
    }
    if publisher.ui.revision > save.ui_revision() {
        return Err(NormalHostError::IncompatibleCheckpoint {
            reason: "presentation checkpoint UI revision is newer than the saved game UI revision",
        });
    }
    Ok(())
}

fn validate_checkpoint_inspection(
    inspection: &NormalInspection,
    publisher: &PublisherCheckpoint,
) -> Result<(), NormalHostError> {
    if publisher.session != inspection.meta.session {
        return Err(NormalHostError::IncompatibleCheckpoint {
            reason: "presentation checkpoint session does not match authoritative view",
        });
    }
    if publisher.generation != inspection.meta.generation {
        return Err(NormalHostError::IncompatibleCheckpoint {
            reason: "presentation checkpoint generation does not match authoritative view",
        });
    }
    if publisher.tick > inspection.meta.tick {
        return Err(NormalHostError::IncompatibleCheckpoint {
            reason: "presentation checkpoint tick is after the authoritative game tick",
        });
    }
    if publisher.ui.revision > inspection.ui.revision {
        return Err(NormalHostError::IncompatibleCheckpoint {
            reason: "presentation checkpoint UI revision is newer than the authoritative UI revision",
        });
    }
    // The first resumed keyframe must be a valid presentation transition from
    // the saved baseline: same screen requires the same revision; a different
    // screen requires a strictly newer revision.
    if inspection.ui.screen == publisher.ui.screen {
        if inspection.ui.revision != publisher.ui.revision {
            return Err(NormalHostError::IncompatibleCheckpoint {
                reason: "authoritative UI revision changed without a screen change relative to the presentation checkpoint",
            });
        }
    } else if inspection.ui.revision <= publisher.ui.revision {
        return Err(NormalHostError::IncompatibleCheckpoint {
            reason: "authoritative UI screen changed without a newer revision relative to the presentation checkpoint",
        });
    }
    Ok(())
}

/// Authoritative Normal hero DomainEntityKey read from the actual Game view
/// generation, exactly `DomainEntityKey::new(view.generation_id(), Hero)`.
fn authoritative_hero_key(view: &GameView<'_>) -> DomainEntityKey {
    DomainEntityKey::new(view.generation_id(), DomainEntityId::Hero)
}

/// Require the bounded Normal live projection map to contain exactly one
/// mapping with the authoritative hero key, and require the publisher's live
/// presentation entity identity to match that mapping.
fn validate_live_hero_binding(
    projection: &ProjectionCheckpoint<DomainEntityKey>,
    publisher: &PublisherCheckpoint,
    expected_hero_key: DomainEntityKey,
) -> Result<(), NormalHostError> {
    if projection.generation != publisher.generation {
        return Err(NormalHostError::IncompatibleCheckpoint {
            reason: "presentation checkpoint projection generation does not match publisher generation",
        });
    }
    let mut hero_id = None;
    let mut other_key = None;
    for (key, id) in &projection.live {
        if *key == expected_hero_key {
            if hero_id.is_some() {
                return Err(NormalHostError::LiveHeroDuplicate {
                    expected: expected_hero_key,
                });
            }
            hero_id = Some(*id);
        } else if other_key.is_none() {
            other_key = Some(*key);
        }
    }
    let Some(hero_id) = hero_id else {
        if let Some(found) = other_key {
            return Err(NormalHostError::LiveHeroKeyMismatch {
                expected: expected_hero_key,
                found,
            });
        }
        return Err(NormalHostError::LiveHeroMissing {
            expected: expected_hero_key,
        });
    };
    if let Some(found) = other_key {
        return Err(NormalHostError::AdditionalLiveKey {
            expected: expected_hero_key,
            found,
        });
    }
    if !projection.initialized {
        return Err(NormalHostError::IncompatibleCheckpoint {
            reason: "presentation checkpoint projection is not initialized",
        });
    }
    if hero_id.generation.get() != expected_hero_key.generation().get() {
        return Err(NormalHostError::IncompatibleCheckpoint {
            reason: "live hero presentation identity generation does not match authoritative hero generation",
        });
    }
    if publisher.generation.get() != expected_hero_key.generation().get() {
        return Err(NormalHostError::IncompatibleCheckpoint {
            reason: "publisher live identity generation does not match authoritative hero generation",
        });
    }
    if publisher.entities.len() != 1 || projection.presentation.len() != 1 {
        return Err(NormalHostError::IncompatibleCheckpoint {
            reason: "bounded Normal presentation must contain exactly one live hero presentation entity",
        });
    }
    if publisher.entities[0].id != hero_id || projection.presentation[0].id != hero_id {
        return Err(NormalHostError::IncompatibleCheckpoint {
            reason: "publisher/projection live entity identity does not match the authoritative hero key mapping",
        });
    }
    Ok(())
}
