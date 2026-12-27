//! Shared host bridge for the bounded, verified Normal-mode controller slice.
//!
//! This crate owns the authoritative [`d2s_sim::Game`] controller for the
//! Normal slice and exposes only read-only presentation inputs and validated,
//! sealed [`d2s_client_api::PublishedFrame`] output. It contains no gameplay
//! mechanics, no duplicate tick pipeline and no renderer dependency: every
//! command, step, host-frame advance and save/load call delegates directly to
//! `Game`.
//!
//! Honest scope:
//! - this is the bounded Normal Sorceress Act I **movement + opening hand**
//!   slice, not a complete Act I or full game;
//! - authoritative animation/profile facts are not modelled by the current
//!   controller, so the hero projection carries explicit typed
//!   [`d2s_client_api::ClientAnimation::Unavailable`] with
//!   [`d2s_client_api::AnimationUnavailable::HeroAnimationNotModelled`] unless
//!   the caller supplies validated typed semantic clip facts (which become
//!   explicit `ClientAnimation::Known`); hero publication is honest with typed
//!   unavailability and never forges `Idle`/`Move`/`Attack`/fps/frame values;
//! - bounded Normal staged fixtures expose genuine authoritative actor positions,
//!   identities and half-health through [`NormalActorBoundary::StagedFixture`];
//!   hero-only movement/opening-hand flow reports
//!   [`NormalActorBoundary::NoActiveWorld`]. Verified actor `Attack` timing is
//!   carried as exact frame protocol v6 `ClientAnimation::TimedAttack` source
//!   metadata (presentation protocol/host availability only, not live Classic
//!   attack rendering acceptance). Live authoritative Normal projectiles from
//!   exact `NormalCombatWorld::view()` objects are projected as generation-scoped
//!   `DomainEntityId::Projectile` presentation entities carrying frame protocol
//!   v6 `ClientAnimation::TimedProjectile` (closed opening skill, exact raw
//!   `Turn`, absolute source clock, initial rule lifetime and completed elapsed
//!   age), closed semantic projectile appearance and exact raw position/facing;
//!   host-side speed/damage/radius/hits/chill/timer/residuals remain read-only
//!   observations on the staged boundary, never renderer control. Gems remain
//!   counted only; Classic live projectile flight/impact rendering and Charged
//!   Bolt loop/secondary effects stay explicitly unsupported;
//! - bounded Normal level-2 offers publish as frame protocol v6 / UI schema v2
//!   `UiScreen::NormalOffer(Arc<NormalOfferFrame>)` built from the same immutable
//!   authoritative view and the real publisher's next sequence; the paired
//!   presentation factories expose the sealed current-bound offer presentation
//!   (`sealed_normal_offer()` / `normal_offer()`) with same-view validated status.
//!   Opening first-pick, legacy unsupported non-opening, HUD, pause and dead
//!   states keep their existing typed screens and are never coerced into a
//!   normal offer; unchanged-hand republication preserves `delta.ui: None` or
//!   exact inherited accepted UI without fabricating revision/epoch;
//! - a synthetic-mode controller is rejected with a typed wrong-mode error and
//!   is never silently converted through the Normal flow;
//! - resumable host saves are exported/loaded as a [`NormalSaveBundle`] pairing the
//!   unchanged direct `Game` save with its validated publication/projection
//!   checkpoint. Legacy movement/opening-only saves keep the original loader;
//!   bounded staged-combat saves require the verified encounter manifest through
//!   [`NormalController::load_normal_staged_save`] or its resuming-cursor variant.
//!   Bare bundle validation is structural; full live-key/appearance/timing
//!   binding is checked against the decoded authoritative view before returning
//!   a host or mutating a cursor. This validates the hero, currently-live bounded
//!   actors and currently-live authoritative Normal projectiles (including exact
//!   skill appearance and pinned `TimedProjectile` position/facing/clock/
//!   lifetime/elapsed age against the verified rule and authoritative tick).
//!   Historical dead-actor mappings are presentation history, not authentication
//!   that those actors were live at the checkpoint tick or that the mapping is
//!   untampered. Resuming installs the saved snapshot/tick/UI and entity/slot
//!   ledger only as the cursor's rejection fence and validation baseline; no
//!   checkpoint snapshot, UI or entity is exposed as accepted cursor state until
//!   a fresh authoritative keyframe is accepted, and dead actors do not resurrect.
//!   Missing currently-live actors/projectiles, unknown/forged/retracted
//!   projectile keys, wrong-kind, wrong-generation and inconsistent projectile
//!   timing identities fail typed before any controller or cursor mutation. An
//!   old snapshot that omits a currently-live projectile mapping is rejected
//!   rather than silently substituted. A reinserted dead-actor mapping is
//!   indistinguishable from history, but projectile ids are never reused after
//!   retraction so a non-live projectile key is always rejected. Live projectile
//!   presentation checkpoints are accepted only at the exact current
//!   authoritative tick (exact raw position, checked facing and
//!   `TimedProjectile` timing); an older live-projectile checkpoint is
//!   explicitly unsupported typed as
//!   [`NormalHostError::StaleLiveProjectileCheckpoint`] because no
//!   authenticated historical position/direction evidence exists and no
//!   trajectory reconstruction is invented. Export callers publish at the
//!   current authoritative tick (no Game step/RNG/authority change) before
//!   exporting; older hero/actor-only checkpoints and worlds without live
//!   projectiles remain accepted, and an old snapshot with active projectiles
//!   is never downgraded to a hero/actor-only legacy save. Attack/projectile
//!   frame protocol/host metadata (exact timed attack and timed projectile state)
//!   is preserved across save/checkpoint resume; live Classic attack/projectile
//!   rendering remains separate unsupported work. Resumed streams continue at
//!   saved sequence plus one with a required fresh keyframe, not a generic
//!   sequence-1 publisher.
//! - live logical input is bridged by a bounded, ordered
//!   [`NormalLiveInputReceiver`]. It translates typed movement/actual offered
//!   opening-card choices into canonical command envelopes admitted atomically
//!   by the controller, deriving stream identity, target tick, first sequence
//!   and the checked UI-revision guard at admission rather than mirroring state.
//!   Unsupported casts/offers fail explicitly; pause/resume requires an empty
//!   pending queue. OS/DOM event collection and Bevy scheduling remain host-app
//!   work, not guessed gameplay in this bridge.
//! - live presentation can be consumed as one paired
//!   [`NormalPresentationStep`] from [`publish_normal_presentation`] (or
//!   [`NormalController::publish_presentation_step`]): one sealed
//!   `Arc<PublishedFrame>` plus typed presentation-only sidecar facts (exact
//!   session/generation/sequence/tick identity, authoritative hero `MotionStage`,
//!   actual staged-fixture marker and explicit `NormalOpeningOfferFacts`
//!   distinguishing no offer displayed, an actual displayed `OpeningFirstPick`
//!   hand and the explicit unsupported non-opening level-up offer) captured
//!   from the same authoritative view in one factory call. Callers never poll a
//!   separate read-only view for these facts; the factory mutates no
//!   authoritative state/RNG and propagates publication failures (including
//!   genuine typed actor-attack timing incompatibilities) unchanged and
//!   atomically. Its post-publish metadata checks are defensive only and do not
//!   claim to undo an already-published frame.
//! - a Bevy-free bounded [`NormalSession`] application facade drives one
//!   coherent window chain (typed input admission -> between-tick opening pick
//!   -> canonical `advance_host_frame` accumulator -> paired publication when
//!   the tick/UI revision/keyframe hint changed). It owns no second scheduler,
//!   no wall clock and no mutable-controller escape hatch.
//!
//! `d2s-sim` never imports `d2s-client-api` or Bevy; `d2s-host` imports both
//! `d2s-sim` and `d2s-client-api` (and `d2s-content` for the manifests the sim
//! constructor requires) and never imports Bevy.

#![forbid(unsafe_code)]

mod host;
mod normal_input;
pub mod normal_offer_presentation;
mod normal_presentation;
mod normal_projection;
mod normal_session;
mod normal_status;
mod projectile_projection;

pub use crate::host::{NormalController, NormalHostError, NormalSaveBundle};
pub use crate::normal_input::{
    MAX_PENDING_NORMAL_INPUT_EVENTS, NormalCommandAction, NormalCommandInput, NormalHostTransition,
    NormalInputDrainFn, NormalInputError, NormalInputOutcome, NormalInputRejectReason,
    NormalInputTransitionFn, NormalLiveInputReceiver, NormalMoveInput, drain_pending_commands,
    pause_host_controller, resume_host_controller,
};
pub use crate::normal_presentation::{
    NormalCombatPresentationError, NormalCombatPresentationStep, NormalHeroMotionFacts,
    NormalLevelUpCardFacts, NormalLevelUpOfferFacts, NormalOpeningChoice, NormalOpeningChoiceFacts,
    NormalOpeningOfferFacts, NormalPresentationStep, NormalStagedFixtureFacts,
    capture_normal_level_up_offer, publish_normal_presentation,
    publish_normal_presentation_with_combat_status,
};
pub use crate::normal_projection::{
    FALLEN1_ACTOR_VISUAL_ID, HERO_VARIANT, HERO_VISUAL_ID, NORMAL_ACTOR_VARIANT,
    NORMAL_ACTOR_VISUAL_BASE, NORMAL_ACTOR_VISUAL_MAPPING_VERSION, NORMAL_SLICE_SCOPE,
    NormalActorAttackBoundary, NormalActorBoundary, NormalActorBoundaryActor, NormalAnimationFacts,
    NormalEntityView, NormalFrameMeta, NormalInspection, NormalProjectionError,
    NormalProjectionView, NormalStagedActorBoundary, ZOMBIE1_ACTOR_VISUAL_ID, frame_meta,
    hero_appearance, inspect_view, normal_actor_appearance, opening_skill_description_text_id,
    opening_skill_title_text_id, opening_skill_visual_id,
};

pub use crate::normal_session::{
    NormalSession, NormalSessionAction, NormalSessionActionOutcome, NormalSessionAdvance,
    NormalSessionCombatAdvance, NormalSessionError,
};
pub use crate::normal_status::{
    NORMAL_MANA_GLOBE_INFO_LABEL, NORMAL_STATUS_TIME_UNITS_PER_SECOND, NormalCombatStatus,
    NormalCooldownStatus, NormalKnownSkillStatus, NormalLifeStatus, NormalManaGlobeMeaning,
    NormalManaStatus, NormalProgressStatus, NormalSkillStatus, NormalStatusError,
    normal_combat_status,
};
pub use crate::projectile_projection::{
    CHARGED_BOLT_PROJECTILE_VISUAL_ID, FIRE_BOLT_PROJECTILE_VISUAL_ID,
    ICE_BOLT_PROJECTILE_VISUAL_ID, NORMAL_PROJECTILE_VARIANT, NORMAL_PROJECTILE_VISUAL_BASE,
    NORMAL_PROJECTILE_VISUAL_MAPPING_VERSION, NormalActiveProjectileBoundary,
    NormalProjectileAnimation, NormalProjectileAnimationUnavailable, NormalProjectileAppearance,
    NormalProjectileBoundary, NormalProjectileBoundaryItem, NormalProjectileJitterBoundary,
    NormalProjectileProjectionError, project_normal_combat_world, project_normal_game_view,
    project_normal_world_projectiles, project_normal_world_view, timed_projectile_skill,
    timed_projectile_state,
};

/// Crate schema version for the host projection contract.
pub const HOST_SCHEMA_VERSION: u32 = 1;
