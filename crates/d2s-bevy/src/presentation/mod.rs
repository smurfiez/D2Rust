//! Renderer-facing presentation view, bridge state machine and Bevy plugin.
//!
//! The module is the stable display boundary for Classic 2D:
//!
//! - [`view`] defines the renderer-local frame view, independent of evolving
//!   cross-crate protocol constants.
//! - [`bridge`] validates and applies keyframes/deltas atomically.
//! - [`client_adapter`] is the verified sealed-frame adapter from
//!   `d2s-client-api` validation to the renderer-local view (host wiring is
//!   documented in that module).
//! - [`plugin`] consumes a validated cursor, maps accepted state to procedural
//!   Bevy sprites and advances presentation-only timing.
//!
//! No type here owns a `Game`, mutable simulation reference, command channel or
//! UI revision authority.

pub mod bridge;
pub mod client_adapter;
pub mod plugin;
pub mod view;

pub use bridge::{
    EntitySection, FrameOutcome, FrameRejection, PresentationBridge, PresentationEntityState,
};
pub use client_adapter::{
    AdapterShared, AdapterStats, AdapterStatus, BoundedSealedFrameQueue, ClientAdapterError,
    ClientFrameAdapter, ClientMapError, DEFAULT_SEALED_QUEUE_CAPACITY, KeyframeRecoveryAdvice,
    MAX_SEALED_QUEUE_CAPACITY, SealedFrameSource, SealedQueueError, canonical_ui_text_id,
    decode_ui_screen_class, map_tick,
};
pub use plugin::{
    ClassicPresentationPlugin, MAX_FRAMES_PER_UPDATE, PresentationAnimation,
    PresentationAppearance, PresentationEntityRef, PresentationFacing, PresentationFrameCursor,
    PresentationFrameSource, PresentationPlugin, PresentationSystems,
};
pub use view::{
    AnimSemanticView, AnimStateView, AnimationUnavailableView, AppearanceView, CardOfferView,
    ClientAnimationView, CosmeticEventKind, CosmeticEventPayloadView, CosmeticEventView, DeltaView,
    EntityUpdateView, FacingView, FrameHeaderView, GenerationId, HudUiView, KeyframeView,
    NormalOfferView, PRESENTATION_VIEW_SCHEMA_VERSION, PositionView, PresentationEntityId,
    PresentationEntityView, PresentationFrameView, PresentationPayloadView, ProjectileSkillView,
    SessionId, SnapshotId, Tick, TickDurationView, TimedAttackModeView, TimedAttackView,
    TimedProjectileView, UI_SEMANTIC_VIEW_VERSION, UiScreenClass, UiScreenSemanticView,
    UiScreenView, UiSnapshotView, UiTextIdView, UnknownUiScreenId, VerifiedPayloadDigest,
    VisualIdView,
};
