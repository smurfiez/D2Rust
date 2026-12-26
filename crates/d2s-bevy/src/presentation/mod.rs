//! Renderer-facing presentation view, bridge state machine and Bevy plugin.
//!
//! The module is the stable display boundary for Classic 2D:
//!
//! - [`view`] defines the renderer-local frame view, independent of evolving
//!   cross-crate protocol constants.
//! - [`bridge`] validates and applies keyframes/deltas atomically.
//! - [`plugin`] consumes a validated cursor, maps accepted state to procedural
//!   Bevy sprites and advances presentation-only timing.
//!
//! No type here owns a `Game`, mutable simulation reference, command channel or
//! UI revision authority.

pub mod bridge;
pub mod plugin;
pub mod view;

pub use bridge::{
    EntitySection, FrameOutcome, FrameRejection, PresentationBridge, PresentationEntityState,
};
pub use plugin::{
    ClassicPresentationPlugin, MAX_FRAMES_PER_UPDATE, PresentationAnimation,
    PresentationAppearance, PresentationEntityRef, PresentationFacing, PresentationFrameCursor,
    PresentationFrameSource, PresentationPlugin, PresentationSystems,
};
pub use view::{
    AnimSemanticView, AnimStateView, AppearanceView, CosmeticEventView, DeltaView,
    EntityUpdateView, FacingView, FrameHeaderView, GenerationId, KeyframeView,
    PRESENTATION_VIEW_SCHEMA_VERSION, PositionView, PresentationEntityId, PresentationEntityView,
    PresentationFrameView, PresentationPayloadView, SessionId, SnapshotId, Tick, TickDurationView,
    UiScreenView, UiSnapshotView, VerifiedPayloadDigest, VisualIdView,
};
