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
//! - the Normal slice provides no other actor projections yet, surfaced as the
//!   explicit [`NormalActorBoundary::NoActorProjection`] boundary (never
//!   fabricated `FoeState` ids or synthetic distances);
//! - a synthetic-mode controller is rejected with a typed wrong-mode error and
//!   is never silently converted through the Normal flow;
//! - resumable saves are exported/loaded as a [`NormalSaveBundle`] pairing the
//!   unchanged direct `Game` save with its validated publication/projection
//!   checkpoint, so a resumed same-session stream continues at the saved
//!   sequence plus one with a required fresh keyframe instead of resetting to
//!   a generic sequence-1 publisher.
//!
//! `d2s-sim` never imports `d2s-client-api` or Bevy; `d2s-host` imports both
//! `d2s-sim` and `d2s-client-api` (and `d2s-content` for the manifests the sim
//! constructor requires) and never imports Bevy.

#![forbid(unsafe_code)]

mod host;
mod normal_projection;

pub use crate::host::{NormalController, NormalHostError, NormalSaveBundle};
pub use crate::normal_projection::{
    HERO_VARIANT, HERO_VISUAL_ID, NORMAL_SLICE_SCOPE, NormalActorBoundary, NormalAnimationFacts,
    NormalEntityView, NormalFrameMeta, NormalInspection, NormalProjectionError,
    NormalProjectionView, frame_meta, hero_appearance, inspect_view,
    opening_skill_description_text_id, opening_skill_title_text_id, opening_skill_visual_id,
};

/// Crate schema version for the host projection contract.
pub const HOST_SCHEMA_VERSION: u32 = 1;
