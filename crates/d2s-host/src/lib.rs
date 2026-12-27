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
//!   explicit `ClientAnimation::Known`); publication is honest with typed
//!   unavailability and never forges `Idle`/`Move`/`Attack`/fps/frame values;
//! - bounded Normal staged fixtures expose genuine authoritative actor positions,
//!   identities and half-health through [`NormalActorBoundary::StagedFixture`];
//!   hero-only movement/opening-hand flow reports
//!   [`NormalActorBoundary::NoActiveWorld`]. Attack timing, projectiles and gems
//!   remain explicit projection boundaries rather than inferred visuals;
//! - a synthetic-mode controller is rejected with a typed wrong-mode error and
//!   is never silently converted through the Normal flow;
//! - resumable host saves are exported/loaded as a [`NormalSaveBundle`] pairing the
//!   unchanged direct `Game` save with its validated publication/projection
//!   checkpoint for hero-only movement/opening-hand flow. Staged-world save bytes
//!   exist in simulation, but host staged live-key checkpoints and the required
//!   encounter-manifest loader/resume path remain explicit unsupported work; a
//!   direct save/export success is not a staged-resume claim. Supported resumed
//!   same-session streams continue at the saved sequence plus one with a required
//!   fresh keyframe instead of resetting to a generic sequence-1 publisher.
//! - live logical input is bridged by a bounded, ordered
//!   [`NormalLiveInputReceiver`]. It translates typed movement/actual offered
//!   opening-card choices into canonical command envelopes admitted atomically
//!   by the controller, deriving stream identity, target tick, first sequence
//!   and the checked UI-revision guard at admission rather than mirroring state.
//!   Unsupported casts/offers fail explicitly; pause/resume requires an empty
//!   pending queue. OS/DOM event collection and Bevy scheduling remain host-app
//!   work, not guessed gameplay in this bridge.
//!
//! `d2s-sim` never imports `d2s-client-api` or Bevy; `d2s-host` imports both
//! `d2s-sim` and `d2s-client-api` (and `d2s-content` for the manifests the sim
//! constructor requires) and never imports Bevy.

#![forbid(unsafe_code)]

mod host;
mod normal_input;
mod normal_projection;

pub use crate::host::{NormalController, NormalHostError, NormalSaveBundle};
pub use crate::normal_input::{
    MAX_PENDING_NORMAL_INPUT_EVENTS, NormalCommandAction, NormalCommandInput, NormalHostTransition,
    NormalInputDrainFn, NormalInputError, NormalInputOutcome, NormalInputRejectReason,
    NormalInputTransitionFn, NormalLiveInputReceiver, NormalMoveInput, drain_pending_commands,
    pause_host_controller, resume_host_controller,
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

/// Crate schema version for the host projection contract.
pub const HOST_SCHEMA_VERSION: u32 = 1;
