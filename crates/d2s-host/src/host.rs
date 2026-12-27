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
//! the publisher and adapter. [`NormalController::load_normal_save`] resumes
//! movement-only Normal saves; [`NormalController::load_normal_staged_save`]
//! resumes staged-combat saves with the third verified encounter manifest and
//! rejects foreign content through `Game::load_normal_staged_save`. Both
//! restore the publication boundary (saved sequence + 1 with a required fresh
//! keyframe, preserved tick/UI/live entities/tombstones/high-water/cadence) and
//! never reset a resumed stream to a generic sequence-1 publisher.
//! [`NormalController::from_game`] is only explicit fresh-stream adoption for a
//! brand-new controller.
//!
//! The live presentation binding is derived from the actual decoded read-only
//! `Game` view and its [`NormalInspection`]: the authoritative hero plus every
//! authoritative LIVE bounded Normal actor (generation-scoped `Foe(FoeId)` key,
//! exact `MonsterKind` semantic appearance) and every authoritative LIVE Normal
//! projectile (generation-scoped `DomainEntityId::Projectile(ProjectileId)` key,
//! closed semantic projectile appearance and exact frame protocol v6
//! `TimedProjectile` position/facing/clock/lifetime/elapsed timing derived from
//! the verified skill rule and current view). A dead boundary actor may remain
//! in an earlier checkpoint's live map (historical death) without being
//! resurrected at resume; retired slots stay in the generic tombstone/high-water
//! ledger. Projectile ids are never reused after retraction, so an unknown or
//! already-retracted projectile key in a checkpoint is rejected typed rather
//! than treated as history; a missing live projectile mapping (for example an
//! old snapshot that omits projectiles) is rejected typed before any controller
//! or cursor mutation. A live projectile checkpoint is accepted only when its
//! publication tick equals the current authoritative game tick and its exact
//! raw position, checked facing and `TimedProjectile` timing equal the decoded
//! authoritative view/rule at that tick. A checkpoint published at an older
//! tick that carries live projectile state is explicitly unsupported and
//! rejected typed with [`NormalHostError::StaleLiveProjectileCheckpoint`]:
//! this format records no authenticated historical projectile position or
//! direction evidence (including intermediate Charged Bolt jitter) and no
//! inverse/replay trajectory reconstruction is invented. Callers export after
//! publishing at the current authoritative tick (publishing never steps the
//! Game, changes authority/UI revision, consumes RNG or changes save bytes).
//! Older hero/actor-only checkpoints and worlds without live projectiles remain
//! accepted; an old saved snapshot with active projectiles is never downgraded
//! to a hero/actor-only legacy save.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;

use d2s_client_api::normal_offer::normal_offer_hand_eq;
use d2s_client_api::{
    Appearance, FrameBody, FrameCursor, FramePublisher, MAX_RETAINED_FRAMES,
    PresentationResumeCheckpoint, PresentationResumeError, ProjectionAdapter, ProjectionCheckpoint,
    ProjectionPublishError, PublishedFrame, PublisherCheckpoint, UiScreen, UiSnapshot,
};
use d2s_content::ContentManifest;
use d2s_content::encounter::EncounterSliceManifest;
use d2s_sim::game::{GameModeKind, LevelUpOffer, NormalGameInit, PlayState};
use d2s_sim::movement::MovementModifier;
use d2s_sim::{
    BetweenTickOutcome, ClientCommand, CommandEnvelope, CommandId, CommandReceipt,
    CommandRejection, DomainEntityId, DomainEntityKey, FoeId, Game, GameInitError, GameView,
    HostFrameAccumulator, HostFrameOutcome, NumericError, SaveError, SaveState, SimError,
    SimSavePayload, StateTransition, TickOutcome,
};

use crate::normal_offer_presentation::{
    NormalOfferPresentation, SealedNormalOfferPresentation, bind_sealed_normal_offer,
};
use crate::normal_projection::{
    NormalActorBoundary, NormalAnimationFacts, NormalFrameMeta, NormalInspection,
    NormalProjectionError, NormalProjectionView, frame_meta as capture_frame_meta, hero_appearance,
    inspect_view, inspect_view_with_sequence, normal_actor_appearance, projectile_projected_entity,
};
use crate::projectile_projection::{NormalProjectileBoundary, project_normal_world_view};

/// Typed host errors. No variant silently substitutes presentation defaults or
/// mutates authoritative state on failure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NormalHostError {
    /// Boxed only as an in-memory error payload to keep the host error compact;
    /// diagnostics, equality and public meaning are unchanged.
    Init(Box<GameInitError>),
    WrongMode {
        found: GameModeKind,
    },
    Projection(NormalProjectionError),
    Publish(ProjectionPublishError),
    /// Paired presentation checkpoint validation, restore or cursor-resume
    /// failure. Nothing is adopted or mutated on this error. Boxed only as an
    /// in-memory payload for the same compactness reason; diagnostics are
    /// unchanged.
    Resume(Box<PresentationResumeError>),
    /// The presentation checkpoint does not describe a compatible boundary of
    /// the saved authoritative stream (session/generation/tick/UI mismatch, or
    /// inconsistent publisher/projection live presentation identity).
    IncompatibleCheckpoint {
        reason: &'static str,
    },
    /// The projection live map has no mapping for the authoritative hero key
    /// and contains at least one other live key (wrong domain entity, e.g. a
    /// foe or a staged actor, or a different hero generation).
    LiveHeroKeyMismatch {
        expected: DomainEntityKey,
        found: DomainEntityKey,
    },
    /// The projection live map contains more than one mapping for the
    /// authoritative hero key.
    LiveHeroDuplicate {
        expected: DomainEntityKey,
    },
    /// The projection live map contains no mapping at all for the authoritative
    /// hero.
    LiveHeroMissing {
        expected: DomainEntityKey,
    },
    /// The projection live map contains a non-hero key that is not an
    /// authoritative Normal actor key for the decoded game view (unknown Foe
    /// id, wrong generation, or any non-hero key in the hero-only flow).
    AdditionalLiveKey {
        expected: DomainEntityKey,
        found: DomainEntityKey,
    },
    /// An authoritative LIVE bounded Normal actor at the decoded game view has
    /// no live presentation mapping in the presentation checkpoint. Missing a
    /// currently-live actor is never treated as an earlier checkpoint.
    LiveActorMissing {
        expected: DomainEntityKey,
    },
    /// An authoritative LIVE Normal projectile at the decoded game view has no
    /// live presentation mapping in the checkpoint (for example an old snapshot
    /// that omits projectile mappings). Missing a currently-live projectile is
    /// never substituted or ignored.
    LiveProjectileMissing {
        expected: DomainEntityKey,
    },
    /// A live projection mapping names a `DomainEntityId::Projectile` key that
    /// is not an authoritative currently-live projectile in the decoded view
    /// (unknown/forged projectile id, wrong generation or already-retracted id).
    UnknownLiveProjectile {
        found: DomainEntityKey,
    },
    /// A live projectile presentation entity's exact position/facing/timing
    /// disagrees with the decoded authoritative projectile and its rules at the
    /// checkpoint/presentation tick. No stale or forged projectile time is
    /// accepted.
    LiveProjectileTimingMismatch {
        key: DomainEntityKey,
        reason: &'static str,
    },
    /// A presentation checkpoint containing live Normal projectile mappings was
    /// published at a tick strictly older than the authoritative game view.
    /// The checkpoint format records only the published tick's projectile
    /// transform/direction/timing and has no authenticated historical
    /// position/direction evidence, so an older live-projectile checkpoint
    /// cannot be validated without inventing trajectory reconstruction and is
    /// explicitly unsupported. Publish the presentation at the current
    /// authoritative tick (publishing never advances the Game, tick, RNG or
    /// save bytes) before exporting. Hero/actor-only older checkpoints and
    /// worlds without live projectiles are unaffected.
    StaleLiveProjectileCheckpoint {
        publisher_tick: u64,
        game_tick: u64,
    },
    /// A live presentation entity's semantic appearance does not match the
    /// exact authoritative identity (hero appearance or bounded actor
    /// `MonsterKind` appearance) of its generation-scoped domain key.
    LiveEntityIdentityMismatch {
        key: DomainEntityKey,
        expected: Appearance,
        found: Appearance,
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
    /// Boxed only as an in-memory error payload; diagnostics are unchanged.
    Save(Box<SaveError>),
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
                "projection live map contains additional non-hero key {found:?} beside authoritative hero key {expected:?} that is not an authoritative Normal actor key"
            ),
            Self::LiveActorMissing { expected } => write!(
                f,
                "projection live map is missing the authoritative live Normal actor key {expected:?}"
            ),
            Self::LiveProjectileMissing { expected } => write!(
                f,
                "projection live map is missing the authoritative live Normal projectile key {expected:?}"
            ),
            Self::UnknownLiveProjectile { found } => write!(
                f,
                "projection live map contains unknown or forged Normal projectile key {found:?} that is not live in the authoritative view"
            ),
            Self::LiveProjectileTimingMismatch { key, reason } => write!(
                f,
                "live projectile presentation entity for {key:?} does not match authoritative rules/time: {reason}"
            ),
            Self::StaleLiveProjectileCheckpoint {
                publisher_tick,
                game_tick,
            } => write!(
                f,
                "live projectile presentation checkpoint was published at tick {publisher_tick} before authoritative tick {game_tick}; older live-projectile checkpoints are unsupported because no authenticated historical projectile position/direction exists (publish presentation at the current authoritative tick before saving)"
            ),
            Self::LiveEntityIdentityMismatch {
                key,
                expected,
                found,
            } => write!(
                f,
                "live presentation entity for {key:?} has appearance {found:?}, expected authoritative Normal identity {expected:?}"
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
        Self::Resume(Box::new(error))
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
    /// Construction validates the early structural pairing: generic paired
    /// checkpoint validation (which cross-checks publisher and projection
    /// identities/entities/tombstones/UI) and save-header metadata
    /// compatibility (session, generation, tick, UI revision). It does not
    /// decode the authoritative save payload or authenticate actor identities;
    /// [`Self::validate`] adds structural hero/shape checks and every host load
    /// entry point enforces the full authoritative identity binding after
    /// decoding `Game` and before returning a host or mutating a consumer
    /// cursor. Exact UI-screen compatibility at an equal/later revision is
    /// enforced when the bundle is loaded against the restored controller.
    pub fn new(
        save: SaveState<SimSavePayload>,
        presentation: PresentationResumeCheckpoint<DomainEntityKey>,
    ) -> Result<Self, NormalHostError> {
        validate_checkpoint_metadata(&save, &presentation.publisher)?;
        presentation
            .validate()
            .map_err(|error| NormalHostError::Resume(Box::new(error)))?;
        Ok(Self { save, presentation })
    }

    /// Re-run paired checkpoint validation, save-header compatibility and the
    /// early structural live-shape check without decoding the save payload or
    /// mutating anything.
    ///
    /// The generic client checkpoint pair validator proves structural slot,
    /// entity, UI and high-water consistency, but it cannot prove the domain
    /// entity identity of a sibling simulator.
    ///
    /// - For a world-less Normal save (`normal_world`/`normal_payload_kind`
    ///   absent), this requires the projection live map to contain exactly one
    ///   mapping with the authoritative hero key for the saved generation;
    ///   wrong keys, duplicate/missing hero mappings and additional live keys
    ///   are rejected typed before any controller is loaded or cursor mutated.
    /// - For a save that declares an embedded staged world, this is explicitly
    ///   **structural-only**: hero presence/generation and the shape of
    ///   additional live keys (`Foe` or `Projectile` keys of the saved
    ///   generation) are checked, but actor/projectile existence, kind/skill
    ///   appearance and exact timing are NOT authenticated here because that
    ///   requires decoding the authoritative `Game` view with the verified
    ///   encounter manifest. Every host load entry point performs the full
    ///   hero + authoritative live-actor + live-projectile binding after decode
    ///   and before adopting a host or touching a consumer cursor.
    ///
    /// This method never reads the presentation payload as authority beyond the
    /// structural payload discriminant and the saved header/checkpoint data.
    pub fn validate(&self) -> Result<(), NormalHostError> {
        validate_checkpoint_metadata(&self.save, &self.presentation.publisher)?;
        validate_live_binding_structural(
            &self.presentation.projection,
            &self.presentation.publisher,
            DomainEntityKey::new(self.save.generation(), DomainEntityId::Hero),
            save_declares_staged_world(&self.save),
        )?;
        self.presentation
            .validate()
            .map_err(|error| NormalHostError::Resume(Box::new(error)))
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
            .map_err(|error| NormalHostError::Init(Box::new(error)))?;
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
    /// checkpoint, or [`Self::load_normal_staged_save`] with the verified
    /// encounter manifest for staged-combat saves. Synthetic-mode controllers fail with
    /// [`NormalHostError::WrongMode`] rather than being converted through the
    /// Normal flow.
    pub fn from_game(game: Game) -> Result<Self, NormalHostError> {
        let inspection = match inspect_view(&game.view()) {
            Ok(inspection) => inspection,
            // A progressed controller already at a bounded Normal level-2
            // offer cannot be inspected without a real publisher sequence; it
            // is still a non-fresh controller, never adopted as fresh.
            Err(NormalProjectionError::NormalOfferSnapshotSequenceUnavailable) => {
                let meta = capture_frame_meta(&game.view()).map_err(map_projection_error)?;
                return Err(NormalHostError::NotFreshController {
                    tick: meta.tick.get(),
                    ui_revision: game.view().ui_revision().get(),
                });
            }
            Err(error) => return Err(map_projection_error(error)),
        };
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
    ///
    /// Staged-combat saves (embedded `normal_world` payload) are rejected typed
    /// by `Game::load_normal_save`; resume them with
    /// [`Self::load_normal_staged_save`] and the verified encounter manifest.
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
        // halves and their structural binding validate; this cannot succeed
        // with a missing/partial/forged live mapping.
        let (publisher, adapter) = presentation
            .restore(MAX_RETAINED_FRAMES)
            .map_err(|error| NormalHostError::Resume(Box::new(error)))?;
        let game = Game::load_normal_save(save, base_manifest, opening_manifest)
            .map_err(|error| NormalHostError::Save(Box::new(error)))?;
        Self::adopt_loaded_game(
            game,
            publisher,
            adapter,
            &checkpoint_publisher,
            &checkpoint_projection,
            save_session,
            save_generation,
            save_tick,
            save_ui_revision,
        )
    }

    /// Resume a verified staged-combat (or genuine legacy movement-only) Normal
    /// save with the third verified encounter manifest.
    ///
    /// Content binding and validation remain owned by
    /// `Game::load_normal_staged_save` (foreign encounter/base/opening content,
    /// wrong embedded schema/shape, stripped world markers and corrupt payloads
    /// propagate as typed [`NormalHostError::Save`] before any cursor is
    /// touched). After the single authoritative decode, the presentation
    /// binding is verified against the actual decoded view and
    /// [`NormalInspection`]: the hero plus every authoritative LIVE bounded
    /// actor (generation-scoped `Foe(FoeId)` key and exact `MonsterKind`
    /// appearance) must have matching publisher/projection live identities; a
    /// dead boundary actor may remain as a historical earlier-checkpoint live
    /// mapping. All validation and paired restore run before a host is returned
    /// or a consumer cursor is mutated.
    pub fn load_normal_staged_save(
        bundle: NormalSaveBundle,
        base_manifest: &ContentManifest,
        opening_manifest: &ContentManifest,
        encounter_manifest: &EncounterSliceManifest,
    ) -> Result<Self, NormalHostError> {
        bundle.validate()?;
        let checkpoint_publisher = bundle.presentation.publisher.clone();
        let checkpoint_projection = bundle.presentation.projection.clone();
        let save_session = bundle.save.session();
        let save_generation = bundle.save.generation();
        let save_tick = bundle.save.tick();
        let save_ui_revision = bundle.save.ui_revision();
        let (save, presentation) = bundle.into_parts();
        let (publisher, adapter) = presentation
            .restore(MAX_RETAINED_FRAMES)
            .map_err(|error| NormalHostError::Resume(Box::new(error)))?;
        let game = Game::load_normal_staged_save(
            save,
            base_manifest,
            opening_manifest,
            encounter_manifest,
        )
        .map_err(|error| NormalHostError::Save(Box::new(error)))?;
        Self::adopt_loaded_game(
            game,
            publisher,
            adapter,
            &checkpoint_publisher,
            &checkpoint_projection,
            save_session,
            save_generation,
            save_tick,
            save_ui_revision,
        )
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
            .map_err(|error| NormalHostError::Resume(Box::new(error)))?;
        Ok(host)
    }

    /// Atomically resume a saved staged-combat (or genuine legacy
    /// movement-only) Normal stream into a host with the verified encounter
    /// manifest and resume `cursor` at the same saved publication boundary.
    ///
    /// Foreign encounter content, mismatched save shape, checkpoint/binding
    /// failures and decoded-view incompatibilities are typed errors that return
    /// no host and leave the cursor untouched; the cursor resume path only runs
    /// after the complete staged host has been constructed and validated.
    pub fn load_normal_staged_save_resuming_cursor(
        bundle: NormalSaveBundle,
        cursor: &mut FrameCursor,
        base_manifest: &ContentManifest,
        opening_manifest: &ContentManifest,
        encounter_manifest: &EncounterSliceManifest,
    ) -> Result<Self, NormalHostError> {
        bundle.validate()?;
        let presentation = bundle.presentation.clone();
        let host = Self::load_normal_staged_save(
            bundle,
            base_manifest,
            opening_manifest,
            encounter_manifest,
        )?;
        presentation
            .resume_cursor(cursor)
            .map_err(|error| NormalHostError::Resume(Box::new(error)))?;
        Ok(host)
    }

    #[allow(clippy::too_many_arguments)]
    fn adopt_loaded_game(
        game: Game,
        publisher: FramePublisher,
        adapter: ProjectionAdapter<DomainEntityKey>,
        checkpoint_publisher: &PublisherCheckpoint,
        checkpoint_projection: &ProjectionCheckpoint<DomainEntityKey>,
        save_session: d2s_sim::SessionId,
        save_generation: d2s_sim::GenerationId,
        save_tick: d2s_sim::Tick,
        save_ui_revision: u64,
    ) -> Result<Self, NormalHostError> {
        let view = game.view();
        let inspection = inspect_view_with_sequence(&view, publisher.next_sequence().ok())
            .map_err(map_projection_error)?;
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
        // Validate the binding against the decoded authoritative Normal view's
        // actual hero and live actor DomainEntityKeys and generation, using the
        // restored publisher/adapter state (never resetting or renumbering live
        // ids).
        let restored_projection = adapter.checkpoint();
        let restored_publisher =
            publisher
                .checkpoint()
                .ok_or(NormalHostError::IncompatibleCheckpoint {
                    reason: "restored publisher has no saved publication baseline",
                })?;
        if restored_projection != *checkpoint_projection
            || restored_publisher != *checkpoint_publisher
        {
            return Err(NormalHostError::IncompatibleCheckpoint {
                reason: "restored presentation checkpoint changed the saved live mapping",
            });
        }
        validate_live_binding(
            &view,
            &inspection,
            &restored_projection,
            &restored_publisher,
        )?;
        validate_checkpoint_inspection(&inspection, &restored_publisher)?;
        Ok(Self {
            game,
            publisher,
            adapter,
            keyframe_requested: false,
            presentation_epoch: 0,
        })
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
        let view = self.game.view();
        let next_sequence = self.publisher.next_sequence().ok();
        inspect_view_with_sequence(&view, next_sequence).map_err(NormalHostError::Projection)
    }

    /// Explicit boundary for additional Normal-world actor projections.
    /// Hero-only flow returns `NoActiveWorld`; a bounded staged fixture returns
    /// its authoritative actor/timing data and mapped live projectile datum
    /// entries with `StagedFixture`. Gems remain counted only without claiming
    /// corresponding visual entities.
    /// No synthetic foe identity or animation is inferred; staged save/resume is
    /// explicit through [`Self::load_normal_staged_save`] with the verified
    /// encounter manifest and never adds a default fixture.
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
    /// published (no valid publication checkpoint exists yet). The live
    /// binding is validated against the actual decoded view/inspection: hero
    /// plus every authoritative LIVE bounded actor (dead boundary actors may
    /// appear as historical mappings from an earlier checkpoint) and every
    /// currently-live Normal projectile. For live projectiles the publication
    /// tick must equal the current authoritative game tick; otherwise this
    /// fails typed with [`NormalHostError::StaleLiveProjectileCheckpoint`]
    /// because the checkpoint has no authenticated historical projectile
    /// position/direction evidence. Publish a frame at the current
    /// authoritative tick first (no Game step/RNG/authority change occurs).
    pub fn export_presentation_checkpoint(
        &self,
    ) -> Result<PresentationResumeCheckpoint<DomainEntityKey>, NormalHostError> {
        self.export_checkpoint_with_inspection()
            .map(|(pair, _)| pair)
    }

    /// Export a resumable save bundle: the unchanged direct `Game` save paired
    /// with the validated publication/projection checkpoint for this stream.
    ///
    /// Requires a published presentation boundary; a brand-new host with no
    /// published frame fails typed with
    /// [`NormalHostError::PresentationNotPublished`] instead of inventing a
    /// checkpoint. Metadata compatibility (session/generation/tick/UI) and the
    /// full authoritative live binding are validated against the decoded view
    /// before returning. Genuine projection incompatibilities (for example a
    /// source attack timing state that fails strict timed-attack validation)
    /// fail typed and produce no bundle or checkpoint. Staged worlds with live
    /// projectiles require a publication at the current authoritative tick
    /// (call [`Self::publish_frame`]/[`Self::publish_presentation_step`] before
    /// export; publishing does not advance the Game, tick, RNG or save bytes);
    /// an older live-projectile checkpoint is rejected typed with
    /// [`NormalHostError::StaleLiveProjectileCheckpoint`].
    pub fn export_save_bundle(&self) -> Result<NormalSaveBundle, NormalHostError> {
        let (presentation, inspection) = self.export_checkpoint_with_inspection()?;
        let save = self
            .game
            .export_save()
            .map_err(|error| NormalHostError::Save(Box::new(error)))?;
        validate_checkpoint_metadata(&save, &presentation.publisher)?;
        validate_checkpoint_inspection(&inspection, &presentation.publisher)?;
        NormalSaveBundle::new(save, presentation)
    }

    fn export_checkpoint_with_inspection(
        &self,
    ) -> Result<
        (
            PresentationResumeCheckpoint<DomainEntityKey>,
            NormalInspection,
        ),
        NormalHostError,
    > {
        let publisher = self
            .publisher
            .checkpoint()
            .ok_or(NormalHostError::PresentationNotPublished)?;
        let projection = self.adapter.checkpoint();
        let pair = PresentationResumeCheckpoint::new(publisher, projection)
            .map_err(|error| NormalHostError::Resume(Box::new(error)))?;
        let view = self.game.view();
        let inspection = inspect_view_with_sequence(&view, self.publisher.next_sequence().ok())
            .map_err(map_projection_error)?;
        validate_live_binding(&view, &inspection, &pair.projection, &pair.publisher)?;
        Ok((pair, inspection))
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
        self.publish_inner_with_capture(animation_facts, false, |_| Ok::<(), NormalHostError>(()))
            .map(|(frame, _, ())| frame)
    }

    /// Force a fresh complete keyframe through the client-api resync path at
    /// the current tick without changing session, generation, live presentation
    /// ids or authoritative controller state. Retired slots are never reused.
    pub fn publish_keyframe(
        &mut self,
        animation_facts: &NormalAnimationFacts,
    ) -> Result<Arc<PublishedFrame>, NormalHostError> {
        self.publish_inner_with_capture(animation_facts, true, |_| Ok::<(), NormalHostError>(()))
            .map(|(frame, _, ())| frame)
    }

    /// Publication helper for the paired Normal presentation factories: capture
    /// caller sidecar facts from the exact same immutable `GameView` borrow used
    /// to build the projection/publication UI (no duplicate authoritative
    /// capture), publish, and return the sealed frame plus the sealed
    /// current-bound Normal offer presentation when this frame embedded one.
    ///
    /// Errors are fully typed; any failure before publication leaves the
    /// publisher/adapter baseline and authoritative controller state unchanged
    /// (the publisher/adapter remain transactional).
    pub(crate) fn publish_presentation_frame<T, E>(
        &mut self,
        animation_facts: &NormalAnimationFacts,
        capture: impl FnOnce(&GameView<'_>) -> Result<T, E>,
    ) -> Result<
        (
            Arc<PublishedFrame>,
            Option<SealedNormalOfferPresentation>,
            T,
        ),
        E,
    >
    where
        E: From<NormalHostError>,
    {
        self.publish_inner_with_capture(animation_facts, false, capture)
    }

    fn publish_inner_with_capture<T, E>(
        &mut self,
        animation_facts: &NormalAnimationFacts,
        force_keyframe: bool,
        capture: impl FnOnce(&GameView<'_>) -> Result<T, E>,
    ) -> Result<
        (
            Arc<PublishedFrame>,
            Option<SealedNormalOfferPresentation>,
            T,
        ),
        E,
    >
    where
        E: From<NormalHostError>,
    {
        let requested = self.keyframe_requested;
        let view = self.game.view();
        let captured = capture(&view)?;
        // A bounded Normal level-2 offer needs the real publisher's exact next
        // sequence BEFORE publication to form its checked NormalOfferIdentity.
        // Non-offer states never peek or depend on it, preserving all existing
        // error ordering (for example projection/animation failures remain
        // reported before an exhausted-sequence publication error).
        let is_normal_offer = matches!(
            view.state(),
            PlayState::LevelUp(level) if level.offer == LevelUpOffer::NormalLevelUp
        );
        let projection = if is_normal_offer {
            let next_sequence = self.publisher.next_sequence().map_err(|error| {
                E::from(NormalHostError::Publish(ProjectionPublishError::Publish(
                    error,
                )))
            })?;
            NormalProjectionView::try_new_for_publication(view, animation_facts, next_sequence)
        } else {
            NormalProjectionView::try_new(view, animation_facts)
        }
        .map_err(|error| E::from(NormalHostError::Projection(error)))?;
        let meta = projection.meta();
        if meta.session != self.publisher.session()
            || meta.generation != self.publisher.generation()
        {
            return Err(E::from(NormalHostError::MetaMismatch {
                reason: "frame metadata does not match publisher session/generation",
            }));
        }
        if meta.generation != self.adapter.generation() {
            return Err(E::from(NormalHostError::MetaMismatch {
                reason: "frame generation does not match projection adapter generation",
            }));
        }
        // Clone the incoming complete UI only for a same-view Normal offer
        // projection; non-offer publications do not depend on it.
        let incoming_offer_ui = projection
            .normal_offer_presentation()
            .map(|_| projection.ui().clone());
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
                let sealed_normal_offer = match projection.into_normal_offer_presentation() {
                    Some(presentation) => {
                        let incoming_ui = incoming_offer_ui
                            .expect("normal offer presentation always captures incoming UI");
                        self.bind_or_verify_normal_offer(&frame, &incoming_ui, presentation)
                            .map_err(E::from)?
                    }
                    None => None,
                };
                Ok((frame, sealed_normal_offer, captured))
            }
            Err(error) => Err(E::from(NormalHostError::Publish(error))),
        }
    }

    /// Resolve the sealed Normal offer presentation for a just-published frame.
    ///
    /// - If this frame embeds the exact incoming current-bound `NormalOffer`
    ///   UI, `bind_sealed_normal_offer` must succeed (exact header identity and
    ///   exact embedded offer equality).
    /// - A legal `delta.ui: None` or exact inherited accepted-UI keyframe
    ///   (same hand and UI revision) carries no new current-bound offer
    ///   identity: verify the accepted publisher UI is the same semantic hand
    ///   at the same revision and return `None` rather than fabricating an
    ///   identity or bumping revision/epoch.
    /// - Any other mismatch is a typed error; no screen is fabricated.
    fn bind_or_verify_normal_offer(
        &self,
        frame: &Arc<PublishedFrame>,
        incoming_ui: &UiSnapshot,
        presentation: NormalOfferPresentation,
    ) -> Result<Option<SealedNormalOfferPresentation>, NormalHostError> {
        let embedded_ui = published_frame_ui(frame);
        if embedded_ui == Some(incoming_ui) {
            return bind_sealed_normal_offer(frame.clone(), presentation)
                .map(Some)
                .map_err(|error| {
                    NormalHostError::Projection(NormalProjectionError::NormalOffer(Box::new(error)))
                });
        }
        // Inherited/no-UI publication: only legal when the adapter preserved the
        // exact prior accepted semantic hand and revision without embedding a
        // new current-bound identity.
        let legal_inherited_shape = match (frame.body(), embedded_ui) {
            (FrameBody::Delta(delta), None) => delta.ui.is_none(),
            (FrameBody::Keyframe(_), Some(_)) => true,
            _ => false,
        };
        let accepted_ui = self.publisher.current_ui();
        let inherited_ok = legal_inherited_shape
            && matches!(
                (accepted_ui, embedded_ui),
                (Some(accepted), Some(embedded)) if accepted == embedded
            )
            || matches!(
                (frame.body(), accepted_ui, embedded_ui),
                (FrameBody::Delta(delta), Some(_), None) if delta.ui.is_none()
            );
        if inherited_ok {
            if let (Some(accepted), Some(incoming), Some(presentation)) =
                (accepted_ui, Some(incoming_ui), Some(&presentation))
            {
                let (UiScreen::NormalOffer(accepted_offer), UiScreen::NormalOffer(incoming_offer)) =
                    (&accepted.screen, &incoming.screen)
                else {
                    return Err(NormalHostError::MetaMismatch {
                        reason: "inherited Normal offer UI is not a NormalOffer screen",
                    });
                };
                if accepted.revision != incoming.revision
                    || !normal_offer_hand_eq(accepted_offer.as_ref(), incoming_offer.as_ref())
                    || presentation.frame() != incoming_offer.as_ref()
                {
                    return Err(NormalHostError::MetaMismatch {
                        reason: "inherited Normal offer UI is not the exact same hand and UI revision",
                    });
                }
            } else {
                return Err(NormalHostError::MetaMismatch {
                    reason: "inherited Normal offer publication has no accepted NormalOffer UI",
                });
            }
            return Ok(None);
        }
        // Not a legal inherited shape: let the checked binder report the exact
        // typed negative error (never fabricate a sealed offer).
        bind_sealed_normal_offer(frame.clone(), presentation)
            .map(Some)
            .map_err(|error| {
                NormalHostError::Projection(NormalProjectionError::NormalOffer(Box::new(error)))
            })
    }
}

fn published_frame_ui(frame: &Arc<PublishedFrame>) -> Option<&UiSnapshot> {
    match frame.body() {
        FrameBody::Keyframe(keyframe) => Some(&keyframe.ui),
        FrameBody::Delta(delta) => delta.ui.as_ref(),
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
    // the saved baseline: the same semantic screen requires the same revision;
    // a different screen requires a strictly newer revision. UI-revision
    // continuity uses semantic screen equality (for a NormalOffer, the same
    // immutable hand regardless of a publisher's next-sequence inspection
    // identity; strict equality for every other screen).
    if inspection.ui.screen.semantic_eq(&publisher.ui.screen) {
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

fn map_projection_error(error: NormalProjectionError) -> NormalHostError {
    match error {
        NormalProjectionError::WrongMode { found } => NormalHostError::WrongMode { found },
        other => NormalHostError::Projection(other),
    }
}

/// Whether the saved payload declares an embedded Normal world (structural
/// payload discriminant only; never used as actor identity authority).
fn save_declares_staged_world(save: &SaveState<SimSavePayload>) -> bool {
    save.state().normal_world.is_some() || save.state().normal_payload_kind.is_some()
}

/// Structural live-binding check that does not decode the authoritative save.
///
/// For a world-less Normal save (`allow_authoritative_actor_keys == false`),
/// the projection live map must contain exactly the authoritative hero mapping
/// with one matching publisher/projection presentation entity. For a payload
/// that declares an embedded staged world, the hero is still required and
/// checked, while additional live keys are only shape-checked as `Foe` keys of
/// the saved generation; actor existence and `MonsterKind` identity are
/// authenticated later against the decoded `Game` view by
/// [`validate_live_binding`].
fn validate_live_binding_structural(
    projection: &ProjectionCheckpoint<DomainEntityKey>,
    publisher: &PublisherCheckpoint,
    expected_hero_key: DomainEntityKey,
    allow_authoritative_actor_keys: bool,
) -> Result<(), NormalHostError> {
    if projection.generation != publisher.generation {
        return Err(NormalHostError::IncompatibleCheckpoint {
            reason: "presentation checkpoint projection generation does not match publisher generation",
        });
    }
    let mut hero_id = None;
    let mut other_key = None;
    let mut other_keys = Vec::new();
    for (key, id) in &projection.live {
        if *key == expected_hero_key {
            if hero_id.is_some() {
                return Err(NormalHostError::LiveHeroDuplicate {
                    expected: expected_hero_key,
                });
            }
            hero_id = Some(*id);
        } else {
            if other_key.is_none() {
                other_key = Some(*key);
            }
            other_keys.push(*key);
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
    if !allow_authoritative_actor_keys && let Some(found) = other_key {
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
    if allow_authoritative_actor_keys {
        // Structural shape only: actor/projectile existence, kind/skill and
        // timing need the decoded authoritative view.
        for key in &other_keys {
            let same_generation_world_key = matches!(
                key.domain(),
                DomainEntityId::Foe(_) | DomainEntityId::Projectile(_)
            ) && key.generation().get()
                == expected_hero_key.generation().get();
            if !same_generation_world_key {
                return Err(NormalHostError::AdditionalLiveKey {
                    expected: expected_hero_key,
                    found: *key,
                });
            }
        }
        if !projection
            .presentation
            .iter()
            .any(|entity| entity.id == hero_id)
        {
            return Err(NormalHostError::IncompatibleCheckpoint {
                reason: "projection presentation has no entity for the authoritative hero key mapping",
            });
        }
        if !publisher.entities.iter().any(|entity| entity.id == hero_id) {
            return Err(NormalHostError::IncompatibleCheckpoint {
                reason: "publisher entities do not match the authoritative hero key mapping",
            });
        }
    } else {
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
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct AuthoritativeActorBinding {
    appearance: Appearance,
    alive: bool,
}

#[derive(Clone)]
struct AuthoritativeProjectileBinding {
    appearance: Appearance,
    expected: d2s_client_api::ProjectedEntity,
}

fn validate_projectile_entity_against_binding(
    key: DomainEntityKey,
    entity: &d2s_client_api::PresentationEntity,
    binding: &AuthoritativeProjectileBinding,
) -> Result<(), NormalHostError> {
    let fail = |reason: &'static str| NormalHostError::LiveProjectileTimingMismatch { key, reason };
    // Exact equality at the same authoritative tick is the only live
    // projectile presentation state this checkpoint contract can authenticate:
    // position, checked facing from the authoritative raw Turn, and exact
    // closed-skill/clock/lifetime/elapsed timing are all compared against the
    // decoded view. No reconstructed/historical trajectory is ever accepted.
    if entity.position != binding.expected.position {
        return Err(fail(
            "live projectile position does not match the authoritative view at the publication tick",
        ));
    }
    if entity.facing != binding.expected.facing {
        return Err(fail(
            "live projectile facing does not match the authoritative raw direction turn at the publication tick",
        ));
    }
    if entity.animation != binding.expected.animation {
        return Err(fail(
            "live projectile timing does not match the authoritative clock, lifetime and elapsed age at the publication tick",
        ));
    }
    Ok(())
}

/// Validate the complete presentation live binding against the actual decoded
/// read-only `Game` view and its [`NormalInspection`].
///
/// Expected identities are derived only from authoritative state:
/// - the hero key is `DomainEntityKey::new(view.generation_id(), Hero)` with
///   the bounded semantic hero appearance;
/// - each authoritative bounded Normal actor contributes its generation-scoped
///   `Foe(FoeId(raw MonsterId))` key, exact `MonsterKind` semantic appearance
///   and liveness from the decoded boundary;
/// - each authoritative live Normal projectile contributes its exact
///   generation-scoped `Projectile(ProjectileId)` key (`GameView::projectile_key`),
///   closed projectile skill appearance and exact frame protocol v6
///   `TimedProjectile` timing derived from the verified skill rule and current
///   view at the authoritative tick.
///
/// Every authoritative LIVE actor, every currently-live projectile and the hero
/// must have a live mapping in the checkpoint. A dead boundary actor is allowed
/// to be absent (retired) or to remain as a historical mapping from an earlier
/// checkpoint tick, but if it is present its key, generation and monster-type
/// appearance must still match exactly. A projectile id is never reused after
/// retraction, so a projectile key that is not currently live is a typed
/// unknown/forged rejection. A live projectile mapping is accepted only when
/// the checkpoint's publication tick equals the authoritative game tick and
/// the entity's exact appearance, raw position, checked facing and
/// `TimedProjectile` timing equal the decoded view/rule at that tick. A
/// checkpoint published at an older tick that carries any live projectile
/// mapping (or would need one for a currently-live projectile) is rejected
/// typed with [`NormalHostError::StaleLiveProjectileCheckpoint`]: this format
/// has no authenticated historical projectile position/direction evidence and
/// no trajectory reconstruction is invented. Hero/actor-only older checkpoints
/// remain accepted. Any other live key (unknown Foe id, wrong generation,
/// non-hero/non-foe/non-projectile) is a typed rejection. Publisher and
/// projection live identities must agree, and presentation slots/ids must be
/// unique (never reused/aliased).
fn validate_live_binding(
    view: &GameView<'_>,
    inspection: &NormalInspection,
    projection: &ProjectionCheckpoint<DomainEntityKey>,
    publisher: &PublisherCheckpoint,
) -> Result<(), NormalHostError> {
    let view_generation = view.generation_id();
    if inspection.meta.session.get() != view.session_id().get() {
        return Err(NormalHostError::IncompatibleCheckpoint {
            reason: "decoded authoritative Normal session does not match the inspection session",
        });
    }
    if inspection.meta.generation.get() != view_generation.get() {
        return Err(NormalHostError::IncompatibleCheckpoint {
            reason: "decoded authoritative Normal generation does not match the inspection generation",
        });
    }
    let expected_hero_key = authoritative_hero_key(view);
    if inspection.hero.key != expected_hero_key {
        return Err(NormalHostError::IncompatibleCheckpoint {
            reason: "decoded authoritative Normal hero key does not match its generation/hero identity",
        });
    }

    // Derive the authoritative actor identity table from the decoded view.
    let mut actors: BTreeMap<DomainEntityKey, AuthoritativeActorBinding> = BTreeMap::new();
    if let NormalActorBoundary::StagedFixture(staged) = &inspection.actors {
        for actor in &staged.actors {
            let expected_key = view.monster_key(actor.id);
            if actor.key != expected_key
                || actor.key.generation() != view_generation
                || actor.key.domain() != DomainEntityId::Foe(FoeId::new(actor.id.get()))
            {
                return Err(NormalHostError::IncompatibleCheckpoint {
                    reason: "decoded authoritative Normal actor key does not match its MonsterId mapping",
                });
            }
            let Some(expected_appearance) = normal_actor_appearance(actor.kind) else {
                return Err(NormalHostError::IncompatibleCheckpoint {
                    reason: "decoded authoritative Normal actor MonsterKind has no bounded identity",
                });
            };
            if actor.appearance != expected_appearance {
                return Err(NormalHostError::IncompatibleCheckpoint {
                    reason: "decoded authoritative Normal actor appearance does not match its MonsterKind identity",
                });
            }
            if actors
                .insert(
                    actor.key,
                    AuthoritativeActorBinding {
                        appearance: expected_appearance,
                        alive: actor.alive,
                    },
                )
                .is_some()
            {
                return Err(NormalHostError::IncompatibleCheckpoint {
                    reason: "decoded authoritative Normal actor keys are not unique",
                });
            }
        }
    }

    // Derive the authoritative live projectile identity/appearance/timing table
    // from the exact decoded `NormalCombatWorld::view()` through the shared
    // read-only datum boundary (never from counts alone).
    let mut projectiles: BTreeMap<DomainEntityKey, AuthoritativeProjectileBinding> =
        BTreeMap::new();
    let authoritative_projectiles = match view.normal_world() {
        Some(world) => {
            let boundary =
                project_normal_world_view(view_generation, world.rules(), &world.view()).map_err(
                    |_| NormalHostError::IncompatibleCheckpoint {
                        reason: "decoded authoritative Normal projectiles failed the bounded datum projection",
                    },
                )?;
            match boundary {
                NormalProjectileBoundary::Active(active) => active.projectiles,
                NormalProjectileBoundary::NoActiveWorld => Vec::new(),
            }
        }
        None => Vec::new(),
    };
    match &inspection.actors {
        NormalActorBoundary::StagedFixture(staged) => {
            if staged.projectiles != authoritative_projectiles {
                return Err(NormalHostError::IncompatibleCheckpoint {
                    reason: "decoded inspection projectile boundary disagrees with the authoritative world view",
                });
            }
        }
        NormalActorBoundary::NoActiveWorld => {
            if !authoritative_projectiles.is_empty() {
                return Err(NormalHostError::IncompatibleCheckpoint {
                    reason: "decoded authoritative projectiles exist without an active staged world boundary",
                });
            }
        }
    }
    // Older live-projectile checkpoints are explicitly unsupported. The
    // checkpoint records only the published tick's projectile transform,
    // direction and timing; there is no authenticated historical position or
    // direction evidence (including intermediate Charged Bolt jitter) and no
    // sound reconstruction from later positions/speed/lifetime/collision
    // history, so a forged or merely different older picture cannot be
    // distinguished from genuine authority. Only exact equality at the
    // current authoritative tick is accepted. Hero/actor-only older
    // checkpoints and worlds without live projectiles remain valid.
    let publisher_tick = publisher.tick.get();
    let game_tick = view.tick().get();
    if publisher_tick > game_tick {
        return Err(NormalHostError::IncompatibleCheckpoint {
            reason: "presentation checkpoint tick is after the authoritative game tick",
        });
    }
    let checkpoint_has_live_projectile = projection
        .live
        .iter()
        .any(|(key, _)| matches!(key.domain(), DomainEntityId::Projectile(_)));
    if publisher_tick < game_tick
        && (!authoritative_projectiles.is_empty() || checkpoint_has_live_projectile)
    {
        return Err(NormalHostError::StaleLiveProjectileCheckpoint {
            publisher_tick,
            game_tick,
        });
    }
    for item in authoritative_projectiles {
        let expected_key =
            view.projectile_key(item.id)
                .map_err(|_| NormalHostError::IncompatibleCheckpoint {
                    reason: "decoded authoritative Normal projectile id failed bounded identity validation",
                })?;
        if item.key != expected_key
            || item.key.generation() != view_generation
            || item.key.domain() != DomainEntityId::Projectile(item.id)
        {
            return Err(NormalHostError::IncompatibleCheckpoint {
                reason: "decoded authoritative Normal projectile key does not match its ProjectileId mapping",
            });
        }
        let expected = projectile_projected_entity(&item, view.tick()).map_err(|_| {
            NormalHostError::IncompatibleCheckpoint {
                reason: "decoded authoritative Normal projectile timing is not representable",
            }
        })?;
        let appearance = item.appearance.appearance();
        if expected.visual != appearance.visual || expected.variant != appearance.variant {
            return Err(NormalHostError::IncompatibleCheckpoint {
                reason: "decoded authoritative Normal projectile appearance disagrees with its closed skill mapping",
            });
        }
        if projectiles
            .insert(
                item.key,
                AuthoritativeProjectileBinding {
                    appearance,
                    expected,
                },
            )
            .is_some()
        {
            return Err(NormalHostError::IncompatibleCheckpoint {
                reason: "decoded authoritative Normal projectile keys are not unique",
            });
        }
    }

    if projection.generation != publisher.generation {
        return Err(NormalHostError::IncompatibleCheckpoint {
            reason: "presentation checkpoint projection generation does not match publisher generation",
        });
    }
    if projection.generation.get() != view_generation.get() {
        return Err(NormalHostError::IncompatibleCheckpoint {
            reason: "presentation checkpoint projection generation does not match authoritative game generation",
        });
    }
    if publisher.generation.get() != view_generation.get() {
        return Err(NormalHostError::IncompatibleCheckpoint {
            reason: "publisher live identity generation does not match authoritative game generation",
        });
    }
    if !projection.initialized {
        return Err(NormalHostError::IncompatibleCheckpoint {
            reason: "presentation checkpoint projection is not initialized",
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
    if hero_id.generation.get() != view_generation.get() {
        return Err(NormalHostError::IncompatibleCheckpoint {
            reason: "live hero presentation identity generation does not match authoritative hero generation",
        });
    }

    let mut live_keys: BTreeSet<DomainEntityKey> = BTreeSet::new();
    let mut live_slots: BTreeSet<u32> = BTreeSet::new();
    let mut live_ids: BTreeSet<d2s_client_api::PresentationEntityId> = BTreeSet::new();
    for (key, id) in &projection.live {
        if !live_keys.insert(*key) {
            return Err(NormalHostError::IncompatibleCheckpoint {
                reason: "duplicate live authoritative key in presentation checkpoint",
            });
        }
        if !live_slots.insert(id.slot) || !live_ids.insert(*id) {
            return Err(NormalHostError::IncompatibleCheckpoint {
                reason: "two presentation checkpoint live mappings alias one presentation identity",
            });
        }
        if id.generation.get() != view_generation.get() {
            return Err(NormalHostError::IncompatibleCheckpoint {
                reason: "live presentation identity generation does not match authoritative game generation",
            });
        }
        let (expected_appearance, projectile_binding) = if *key == expected_hero_key {
            (hero_appearance(), None)
        } else if let Some(actor) = actors.get(key) {
            (actor.appearance, None)
        } else if let Some(projectile) = projectiles.get(key) {
            (projectile.appearance, Some(projectile))
        } else if matches!(key.domain(), DomainEntityId::Projectile(_)) {
            return Err(NormalHostError::UnknownLiveProjectile { found: *key });
        } else {
            return Err(NormalHostError::AdditionalLiveKey {
                expected: expected_hero_key,
                found: *key,
            });
        };
        let projection_entity = projection
            .presentation
            .iter()
            .find(|entity| entity.id == *id)
            .ok_or(NormalHostError::IncompatibleCheckpoint {
                reason: "projection presentation has no entity for the checkpoint live mapping",
            })?;
        let publisher_entity = publisher
            .entities
            .iter()
            .find(|entity| entity.id == *id)
            .ok_or(NormalHostError::IncompatibleCheckpoint {
                reason: "publisher entities do not match the checkpoint live mapping",
            })?;
        if projection_entity.appearance != expected_appearance {
            return Err(NormalHostError::LiveEntityIdentityMismatch {
                key: *key,
                expected: expected_appearance,
                found: projection_entity.appearance,
            });
        }
        if publisher_entity.appearance != expected_appearance {
            return Err(NormalHostError::LiveEntityIdentityMismatch {
                key: *key,
                expected: expected_appearance,
                found: publisher_entity.appearance,
            });
        }
        if let Some(binding) = projectile_binding {
            validate_projectile_entity_against_binding(*key, projection_entity, binding)?;
            validate_projectile_entity_against_binding(*key, publisher_entity, binding)?;
        }
    }
    for (key, actor) in &actors {
        if actor.alive && !live_keys.contains(key) {
            return Err(NormalHostError::LiveActorMissing { expected: *key });
        }
    }
    for key in projectiles.keys() {
        if !live_keys.contains(key) {
            return Err(NormalHostError::LiveProjectileMissing { expected: *key });
        }
    }
    if projection.presentation.len() != projection.live.len()
        || publisher.entities.len() != projection.live.len()
    {
        return Err(NormalHostError::IncompatibleCheckpoint {
            reason: "presentation checkpoint has presentation entities without live authoritative keys",
        });
    }
    Ok(())
}
