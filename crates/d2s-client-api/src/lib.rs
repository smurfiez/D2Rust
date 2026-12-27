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
//!   optional position/facing/animation/appearance facets. `animation: None`
//!   preserves the previous exact animation availability; retired slots are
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
//!    host's authoritative facade (never a mutable controller). Entity keys
//!    must be stable authoritative identities. `visit_cosmetic_events` exposes
//!    pending source-ordered events read-only and repeatably; the host clears
//!    its event source only after a successful publication, so a rejected
//!    attempt retries with the same events and nothing is drained/lost.
//! 2. Call [`ProjectionAdapter::reconcile_and_publish`] (or
//!    [`ProjectionAdapter::resync_and_publish`] to force a complete keyframe
//!    for recovery without changing generation). These are transactional: a
//!    projection error or publisher rejection leaves the adapter baseline,
//!    UI revision, slot allocator, event source and publisher unchanged, so
//!    retrying the same view at a valid tick publishes the same
//!    movement/UI/events. There is no public reconcile-only step that commits
//!    before acceptance. The first publication after restore/reset is
//!    automatically a complete keyframe.
//! 3. The publisher allocates the exact snapshot sequence, seals an immutable
//!    `Arc<PublishedFrame>`, promotes deltas to keyframes on routine cadence or
//!    history eviction, and carries promoted `Delta::cosmetic_events` into
//!    `Keyframe::cosmetic_events` in source order. Nothing is silently dropped.
//!    Keyframes carry `cosmetic_events` explicitly and the payload digest covers
//!    them. Deliver events once through [`ApplyReceipt::cosmetic_events`]: it
//!    returns the frame/delta events on `KeyframeApplied`/`DeltaApplied` and an
//!    empty slice on `IdempotentReplay`; rejected frames deliver none.
//! 4. On an authoritative generation transition call
//!    [`ProjectionAdapter::reset_generation`] and
//!    [`FramePublisher::reset_generation`] (both strictly increasing) and then
//!    publish the resulting keyframe with sequence 1. Same-session tick and UI
//!    revision remain monotonic across the generation reset (they cannot
//!    rewind to 0). Renderer-local resets never do this.
//! 5. Resumable load preserving saved `SessionId`/`GenerationId`: save
//!    [`FramePublisher::checkpoint`] and [`ProjectionAdapter::checkpoint`]
//!    bundled through [`PresentationResumeCheckpoint::new`], which runs the
//!    complete shared `PublisherCheckpoint` and `ProjectionCheckpoint`
//!    validators plus cross validation (mismatches/malformed fields, including
//!    zero sequence or missing/duplicate mappings, are explicit errors). On
//!    load [`PresentationResumeCheckpoint::restore`] returns paired publisher
//!    and adapter continuing at saved sequence + 1, requiring a fresh keyframe
//!    before deltas, with the saved tick/UI revision, routine cadence anchor,
//!    live mappings and tombstone/high-water ledger intact (no sequence-1
//!    collision, no slot reuse). If no complete valid checkpoint is available,
//!    fail explicitly rather than constructing a generic fresh publisher for a
//!    resumed session.
//!
//! Bevy/presentation side:
//! 1. Hold a [`FrameCursor`]. Bind the host-chosen active session explicitly
//!    with [`FrameCursor::bind_session`] (or let the first accepted keyframe
//!    bind it once; a cursor is then locked to that session). For a new game
//!    or other deliberate replacement, the host calls
//!    [`FrameCursor::reset_session`]. For a saved compatible resume, call
//!    [`FrameCursor::resume_session`] with the validated complete
//!    [`ResumeBoundary`] (or [`FrameCursor::resume_from_checkpoint`], or
//!    [`PresentationResumeCheckpoint::resume_cursor`]). The boundary carries
//!    live entities, tombstone ledger and high-water mark in addition to
//!    tick/UI; full identity/shape/ledger validation runs before any cursor
//!    mutation, and an incomplete/invalid checkpoint is refused explicitly
//!    ([`CursorError::UnsupportedBoundary`]) rather than resetting to a fresh
//!    ledger. Pre-save/older frames are rejected, resumed keyframes cannot
//!    resurrect retired slots or allocate below high-water marks, and the next
//!    complete keyframe must be at saved sequence + 1 (or after an authoritative
//!    generation increase). Every frame from another session, including older
//!    keyframes/deltas or a later foreign session, is rejected without
//!    mutation; opaque session IDs are never compared for ordering.
//! 2. For each frame handle received from the host, call
//!    [`FrameCursor::apply`]. On success read the immutable accepted frame
//!    through [`ApplyReceipt::frame`], the read-only current projection via
//!    [`FrameCursor::entities`] / [`FrameCursor::ui`], and deliver
//!    [`ApplyReceipt::cosmetic_events`] once.
//! 3. On rejection the cursor latches [`FrameCursor::needs_keyframe`] and
//!    applies nothing. A self-contained keyframe clears the latch.
//!    [`FramePublisher::latest_keyframe`] is appropriate only for a fresh
//!    cursor or one whose accepted snapshot is at or before that keyframe; a
//!    cursor that accepted a later snapshot cannot rewind (StaleFrame is safe).
//!    For guaranteed forward recovery use
//!    [`FramePublisher::fresh_recovery_keyframe`] or
//!    [`ProjectionAdapter::resync_and_publish`]. Renderer-local context loss
//!    calls [`FrameCursor::invalidate_local`], which keeps the active session,
//!    snapshot/generation/tick/UI fence and slot validation baseline and
//!    cannot change authoritative generation; a stale generation/session
//!    keyframe cannot restore through that path.
//!
//! # Animation availability (frame protocol v5)
//!
//! Every authoritative animation facet (`PresentationEntity::animation`,
//! `ProjectedEntity::animation` and the optional `EntityUpdate::animation`
//! facet) uses [`ClientAnimation`]: [`ClientAnimation::Known`] with a complete
//! semantic [`AnimState`], [`ClientAnimation::Unavailable`] with an explicit
//! typed [`AnimationUnavailable`] reason, [`ClientAnimation::TimedAttack`]
//! with exact source-timed attack metadata ([`ClientTimedAttackState`]) or
//! [`ClientAnimation::TimedProjectile`] with exact source-timed projectile
//! metadata ([`ClientTimedProjectileState`]): closed opening skill
//! (`FireBolt`/`ChargedBolt`/`IceBolt`), exact raw authoritative `Turn`, exact
//! absolute source clock, initial lifetime and completed elapsed age in the
//! explicit 30,000-units-per-second clock domain. Unavailability is
//! first-class stable data, never an incidental UI error and never a fabricated
//! idle pose/frame/sequence. Optional update facets use `None` only to mean
//! "unchanged", preserving the exact prior `Known`, `Unavailable`,
//! `TimedAttack` or `TimedProjectile` state. This is presentation metadata only
//! (not damage, trajectory or hit logic) and protocol availability, not live
//! Classic attack or projectile rendering acceptance.
//!
//! [`FRAME_SCHEMA_VERSION`] is `6` and [`UI_SCHEMA_VERSION`] is `2`. Version 6
//! embeds [`UiScreen::NormalOffer`] carrying the immutable checked
//! [`normal_offer::NormalOfferFrame`] complete hand inside the ordinary
//! complete [`UiSnapshot`]; its distinct UI digest tag is `6` and covers the
//! complete child canonical payload (identity, ordered cards/ranks/application/
//! support/visuals/controls and all source text/locale/source keys/detail).
//! Opening first-pick `LevelUp`, `Hud`, `MainMenu`, `Pause`, `Death` and `None`
//! screens keep their existing tags `0..5`, semantics and validation. Version 5
//! and earlier frames, and UI schema 1 snapshots, are explicitly rejected as
//! unsupported (no implicit migration or payload reinterpretation). There is
//! no legacy frame serializer in this crate: a sealed frame is produced only by
//! the real [`FramePublisher`] at its allocated next sequence, and a
//! `NormalOffer` binding must be exactly current-bound to the frame header/UI
//! revision for new keyframes/deltas or an exact inherited copy of the prior
//! accepted complete UI for keyframe promotion/recovery within one
//! session/generation. Strict canonical decoding of animation
//! ([`ClientAnimation::decode_canonical`]) and the embedded offer payload
//! rejects unknown tags, invalid values, truncation and trailing bytes rather
//! than defaulting. This is a new client protocol, not a legacy replay
//! compatibility claim.
//!
//! # Geometry/digest portability
//!
//! Payload digests cover canonical raw Q16.16 integers. For cross-platform
//! identical facing values use [`Facing::from_fixed_vector`] (exact integer
//! normalization) or [`Facing::from_cardinal`] (constant table).
//! [`Facing::from_f64`] and [`Position::from_f64`] are host-side conveniences
//! using platform float math and are not claimed to produce identical values
//! at native/WASM round boundaries.

#![forbid(unsafe_code)]

mod cursor;
mod digest;
mod entity;
mod frame;
mod geometry;
mod ids;
pub mod normal_offer;
mod projection;
mod publisher;
mod sha256;
mod state;
mod ui;

pub use cursor::{ApplyOutcome, ApplyReceipt, CursorError, FrameCursor, ResumeBoundary};
pub use digest::PayloadDigest;
pub use entity::{
    AnimError, AnimSemantic, AnimState, AnimationCodecError, AnimationUnavailable, Appearance,
    ClientAnimation, ClientTimedAttackState, ClientTimedProjectileState, CosmeticEventError,
    EntityUpdate, EntityUpdateError, FloatingTextId, MAX_TIMED_ATTACK_CLOCK_UNITS,
    MAX_TIMED_PROJECTILE_CLOCK_UNITS, PresentationEntity, PresentationEvent, SoundId,
    TIMED_ATTACK_CLOCK_UNITS_PER_SECOND, TIMED_PROJECTILE_CLOCK_UNITS_PER_SECOND, TimedAttackError,
    TimedAttackFrameRate, TimedAttackMode, TimedProjectileError, TimedProjectileSkill, VisualId,
};
pub use frame::{
    Delta, FRAME_SCHEMA_VERSION, Frame, FrameBody, FrameHeader, Keyframe, ProtocolError,
    PublishedFrame, validate_cosmetic_events, validate_delta_shape, validate_entity,
    validate_header_shape, validate_keyframe_shape, validate_ui_snapshot,
};
pub use geometry::{
    CoordinateError, FIXED_FRACTIONAL_BITS, FIXED_ONE_RAW, Facing, FacingError, FixedCoord,
    Position,
};
pub use ids::{
    CANONICAL_TICK_DURATION, EntityIdError, GenerationId, PresentationEntityId, SessionId,
    SlotAllocator, SnapshotId, SnapshotSequenceError, Tick, TickDuration,
};
pub use normal_offer::normal_offer_hand_eq;
pub use projection::{
    PresentationResumeCheckpoint, PresentationResumeError, ProjectedEntity, ProjectionAdapter,
    ProjectionCheckpoint, ProjectionError, ProjectionPublishError, ReadOnlyProjectionView,
};
pub use publisher::{
    FramePublisher, KEYFRAME_INTERVAL_TICKS, MAX_RETAINED_FRAMES, PublishError, PublisherCheckpoint,
};
pub use ui::{
    CardOfferUi, HudUi, LevelUpUi, UI_SCHEMA_VERSION, UiSchemaError, UiScreen, UiSnapshot,
    UiTextId, ui_screen_semantic_eq,
};

/// Crate-facing schema revision. Kept for registration checks; frame and UI
/// schema versions are independently exposed above.
pub const SCHEMA_VERSION: u32 = 1;
