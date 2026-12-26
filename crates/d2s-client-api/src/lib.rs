//! Renderer-neutral presentation frame protocol for Gate 1.
//!
//! This crate is data-only. It owns versioned presentation views, keyframe and
//! delta validation, a reader cursor with an explicit `needs_keyframe` latch,
//! and a bounded producer publication history backed by immutable `Arc`
//! allocations. It does not own gameplay mutations, a controller, a renderer or
//! replay I/O, and it never exposes a mutable `Game`.
//!
//! Contract overview:
//! - [`SnapshotId`] is `{ session, generation, seq }`; `seq` starts at 1 for
//!   each generation and increments by exactly one for every published frame,
//!   including empty frames and keyframes.
//! - A keyframe is self-contained and always carries complete UI, even
//!   [`UiScreen::None`]. A delta has an exact base snapshot and `Option` UI
//!   where `None` means unchanged.
//! - Existing entities change through one canonical [`EntityUpdate`] with
//!   optional position/facing/animation/appearance facets. Retired slots are
//!   never reused within a generation.
//! - Reconstruction applies retire, spawn, updates, cosmetic events, and UI
//!   only after full validation. Any rejection latches `needs_keyframe`; a
//!   self-contained keyframe clears it.
//! - The producer retains at most [`MAX_RETAINED_FRAMES`] immutable owner
//!   handles. Evicting a producer handle never invalidates a reader's `Arc`.
//!
//! # Integration API
//!
//! Host/projection side:
//! 1. Implement [`ReadOnlyProjectionView`] as a read-only wrapper over the
//!    host's authoritative facade (never a mutable controller).
//! 2. Call [`ProjectionAdapter::reconcile_view`] each tick. Its
//!    [`ProjectionOutput`] is either a complete [`Keyframe`] (first frame,
//!    after [`ProjectionAdapter::reset_generation`]) or a [`Delta`].
//! 3. Pass the output to [`FramePublisher::publish_keyframe`] or
//!    [`FramePublisher::publish_delta`]. The publisher allocates the exact
//!    snapshot sequence, promotes deltas to keyframes on routine cadence or
//!    history eviction, and returns an immutable `Arc<PublishedFrame>`.
//! 4. On an authoritative generation transition call
//!    [`FramePublisher::reset_generation`] and
//!    [`ProjectionAdapter::reset_generation`], then publish the resulting
//!    keyframe with sequence 1.
//!
//! Bevy/presentation side:
//! 1. Hold a [`FrameCursor`].
//! 2. For each frame handle received from the host, call
//!    [`FrameCursor::apply`]. On success read the immutable accepted frame
//!    through [`ApplyReceipt::frame`] and the read-only current projection via
//!    [`FrameCursor::entities`] / [`FrameCursor::ui`].
//! 3. On rejection the cursor latches [`FrameCursor::needs_keyframe`] and
//!    applies nothing. Recover with a self-contained keyframe (for base
//!    expiry, [`FramePublisher::latest_keyframe`] or the frames retained from
//!    it); renderer-local context loss calls [`FrameCursor::invalidate_local`]
//!    and never increments generation.

#![forbid(unsafe_code)]

mod cursor;
mod digest;
mod entity;
mod frame;
mod geometry;
mod ids;
mod projection;
mod publisher;
mod sha256;
mod state;
mod ui;

pub use cursor::{ApplyOutcome, ApplyReceipt, CursorError, FrameCursor};
pub use digest::PayloadDigest;
pub use entity::{
    AnimError, AnimSemantic, AnimState, Appearance, CosmeticEventError, EntityUpdate,
    EntityUpdateError, FloatingTextId, PresentationEntity, PresentationEvent, SoundId, VisualId,
};
pub use frame::{
    Delta, FRAME_SCHEMA_VERSION, Frame, FrameBody, FrameHeader, Keyframe, ProtocolError,
    PublishedFrame, validate_delta_shape, validate_entity, validate_header_shape,
    validate_keyframe_shape, validate_ui_snapshot,
};
pub use geometry::{
    CoordinateError, FIXED_FRACTIONAL_BITS, FIXED_ONE_RAW, Facing, FacingError, FixedCoord,
    Position,
};
pub use ids::{
    CANONICAL_TICK_DURATION, EntityIdError, GenerationId, PresentationEntityId, SessionId,
    SlotAllocator, SnapshotId, SnapshotSequenceError, Tick, TickDuration,
};
pub use projection::{
    ProjectedEntity, ProjectionAdapter, ProjectionError, ProjectionOutput, ReadOnlyProjectionView,
};
pub use publisher::{FramePublisher, KEYFRAME_INTERVAL_TICKS, MAX_RETAINED_FRAMES, PublishError};
pub use ui::{
    CardOfferUi, HudUi, LevelUpUi, UI_SCHEMA_VERSION, UiSchemaError, UiScreen, UiSnapshot, UiTextId,
};

/// Crate-facing schema revision. Kept for registration checks; frame and UI
/// schema versions are independently exposed above.
pub const SCHEMA_VERSION: u32 = 1;
