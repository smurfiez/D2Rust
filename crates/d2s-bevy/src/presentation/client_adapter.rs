//! Verified adapter between sealed `d2s-client-api` frames and the renderer.
//!
//! This module is the only place where `d2s-client-api` frame data enters the
//! Bevy presentation bridge. It never reads a `Game` controller, mutable
//! simulation state or legacy JavaScript replay data.
//!
//! # Host wiring
//!
//! The intended end-to-end host flow is:
//!
//! 1. The host owns the authoritative simulation/controller outside Bevy and
//!    exposes only a read-only [`d2s_client_api::ReadOnlyProjectionView`].
//! 2. Each authoritative tick the host runs
//!    [`d2s_client_api::ProjectionAdapter::reconcile_and_publish`] against a
//!    [`d2s_client_api::FramePublisher`], producing an immutable
//!    `Arc<PublishedFrame>` handle. A fresh recovery keyframe is produced with
//!    [`d2s_client_api::FramePublisher::fresh_recovery_keyframe`] or
//!    [`d2s_client_api::ProjectionAdapter::resync_and_publish`].
//! 3. The host passes only those sealed `Arc<PublishedFrame>` handles to the
//!    presentation side through a bounded [`SealedFrameSource`] (for simple
//!    push/pull wiring, [`BoundedSealedFrameQueue`]). On
//!    [`SealedFrameSource::request_keyframe`] a source that has access to the
//!    producer publisher should arrange one fresh self-contained keyframe and
//!    return [`KeyframeRecoveryAdvice::Scheduled`], or return
//!    [`KeyframeRecoveryAdvice::Unavailable`] if it cannot.
//! 4. The presentation app wraps that source in [`ClientFrameAdapter`] and
//!    inserts [`crate::presentation::PresentationFrameSource`] wrapping the
//!    adapter (via `new`) before running/updating the Bevy app built with [`crate::build_app`] or
//!    `ClassicPresentationPlugin`.
//! 5. On every pull, [`ClientFrameAdapter`] calls
//!    [`d2s_client_api::FrameCursor::apply`] first. Only frames the client
//!    cursor actually accepted are mapped to [`PresentationFrameView`]; the
//!    renderer view schema is the local
//!    [`crate::presentation::PRESENTATION_VIEW_SCHEMA_VERSION`], explicitly
//!    converted from the validated client wire schema. Rejected frames never
//!    produce a view, never mutate accepted state and never look like an
//!    idempotent replay.
//!
//! [`ClientFrameAdapter::shared`] returns a cloneable [`AdapterShared`]
//! diagnostics handle (counters, explicit typed errors, last mapped UI and
//! cosmetic payloads) that a host can read without touching simulation.
//!
//! # Explicit conversion rules
//!
//! - Client Q16.16 positions and facing vectors are converted through exact
//!   `f64` fixed-point values to finite display-space `f32` components
//!   (`1 world unit = 1 logical display unit`). Raw Q16.16 integers are never
//!   reinterpreted as pixels and converted values are presentation-only.
//! - Animation availability maps exhaustively: `ClientAnimation::Known` maps
//!   one-to-one for idle/move/attack/cast/hit/death/dead/spawn/interact,
//!   preserving variant, sequence, elapsed and optional duration ticks (zero
//!   duration is rejected explicitly); `ClientAnimation::Unavailable` maps its
//!   closed reason to the typed [`AnimationUnavailableView`] and is never
//!   converted into `Idle` or another fallback pose; frame protocol v4+
//!   `ClientAnimation::TimedAttack` maps losslessly to
//!   [`ClientAnimationView::TimedAttack`] with exact A1/A2 mode, reduced fps
//!   rational, 30,000-units/second source action clock, derived frame, frames
//!   per direction, event frame and event-fired flag; frame protocol v5
//!   `ClientAnimation::TimedProjectile` maps losslessly to
//!   [`ClientAnimationView::TimedProjectile`] with the closed opening skill,
//!   exact raw `Turn`, absolute source clock, initial lifetime and completed
//!   elapsed age (never rounded into `AnimStateView` ticks or coerced to a
//!   fallback). This is typed propagation of protocol/host presentation
//!   availability, not live Classic attack or projectile rendering acceptance.
//!   Optional update facets preserve `None` as "unchanged" for Known,
//!   Unavailable, TimedAttack and TimedProjectile.
//! - UI screens map through one canonical [`UiScreenClass`] table. Every
//!   present screen (`MainMenu`, `Hud`, `LevelUp`, `Pause`, `Death`) is distinct
//!   from `None`; HUD values and level-up card offers (including opaque
//!   title/description [`UiTextIdView`] IDs) are carried in the versioned
//!   semantic view so no screen content is dropped. Unknown screen ids/UI
//!   schemas are typed errors, never an empty-screen echo.
//! - Cosmetic events map in source order to deterministic kind tokens plus
//!   aligned typed payloads. Delivery uses [`ApplyReceipt::cosmetic_events`],
//!   which is empty on `IdempotentReplay`, so accepted replays can never
//!   duplicate sound/effect/text/shake events.
//! - Frame payload digests are the verified whole-structured SHA-256 produced
//!   by `d2s-client-api` (`PublishedFrame::digest`), wrapped only through
//!   [`VerifiedPayloadDigest::from_client_api_sha256`]. No local re-encoding or
//!   unverified digest substitution is performed.
//!
//! The adapter does not implement a parallel frame validator:
//! `d2s_client_api::FrameCursor::apply` remains the single full structural and
//! state validator. Mapping re-checks only conversion invariants (source wire
//! schema, canonical rational duration, finite display conversion, body/base
//! agreement, UI schema/text mapping) and is unreachable for cursor-rejected
//! frames.

use std::collections::VecDeque;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard};

use d2s_client_api::{
    AnimSemantic, AnimationUnavailable, Appearance, ApplyOutcome, ApplyReceipt,
    CANONICAL_TICK_DURATION, CardOfferUi, ClientAnimation, CursorError, EntityUpdate,
    FRAME_SCHEMA_VERSION, Facing, FacingError, FixedCoord, FrameBody, FrameCursor, FrameHeader,
    HudUi, Position, PresentationEntity, PresentationEntityId as ClientEntityId, PresentationEvent,
    PresentationResumeCheckpoint, PresentationResumeError, PublishedFrame, ResumeBoundary,
    SessionId as ClientSessionId, SnapshotId as ClientSnapshotId, Tick as ClientTick,
    TimedAttackError, TimedAttackMode, TimedProjectileError, TimedProjectileSkill,
    UI_SCHEMA_VERSION, UiScreen, UiSnapshot, UiTextId,
};

use super::plugin::PresentationFrameCursor;
use super::view::{
    AnimSemanticView, AnimStateView, AnimationUnavailableView, AppearanceView, CardOfferView,
    ClientAnimationView, CosmeticEventKind, CosmeticEventPayloadView, CosmeticEventView, DeltaView,
    EntityUpdateView, FacingView, FrameHeaderView, GenerationId, HudUiView, KeyframeView,
    NormalOfferView, PositionView, PresentationEntityId, PresentationEntityView,
    PresentationFrameView, PresentationPayloadView, ProjectileSkillView, SessionId, SnapshotId,
    Tick, TickDurationView, TimedAttackModeView, TimedAttackView, TimedProjectileView,
    UiScreenClass, UiScreenSemanticView, UiSnapshotView, UiTextIdView, UnknownUiScreenId,
    VerifiedPayloadDigest, VisualIdView,
};

/// Maximum number of sealed frame handles accepted by
/// [`BoundedSealedFrameQueue`].
pub const MAX_SEALED_QUEUE_CAPACITY: usize = 4096;

/// Default capacity for [`BoundedSealedFrameQueue`].
pub const DEFAULT_SEALED_QUEUE_CAPACITY: usize = 512;

/// Maximum palette entries used by the procedural placeholder appearance.
const PLACEHOLDER_PALETTE: [[f32; 3]; 8] = [
    [0.870, 0.306, 0.145],
    [0.133, 0.478, 0.859],
    [0.188, 0.702, 0.333],
    [0.851, 0.694, 0.125],
    [0.647, 0.267, 0.749],
    [0.157, 0.741, 0.722],
    [0.851, 0.294, 0.435],
    [0.565, 0.757, 0.251],
];

/// Procedural placeholder square edge length in logical display units.
const PLACEHOLDER_SQUARE_SIZE: [f32; 2] = [16.0, 16.0];

/// Typed error from converting an already-validated client frame to the
/// renderer-local view model.
///
/// These are explicit conversion failures, never guessed mechanics or silent
/// substitutes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClientMapError {
    /// The source frame wire schema is not the reviewed client schema.
    UnsupportedSourceFrameSchema {
        /// Schema found on the source frame.
        found: u16,
        /// Client wire schema supported by this adapter.
        expected: u16,
    },
    /// The source frame carried a structurally invalid tick duration.
    InvalidSourceTickDuration {
        /// Numerator carried by the source frame.
        numerator: u32,
        /// Denominator carried by the source frame.
        denominator: u32,
    },
    /// The source tick duration was not the canonical `1/30` rational.
    NonCanonicalSourceTickDuration {
        /// Numerator carried by the source frame.
        numerator: u32,
        /// Denominator carried by the source frame.
        denominator: u32,
    },
    /// A keyframe body carried a delta base.
    KeyframeCarriedBase,
    /// A delta body omitted its required base.
    DeltaMissingBase,
    /// A Q16.16 fixed coordinate did not convert to a finite value.
    NonFiniteCoordinate,
    /// A fixed coordinate exceeded the finite display `f32` range.
    CoordinateOutOfDisplayRange,
    /// A facing vector failed the client vector invariant.
    InvalidFacingVector(FacingError),
    /// An animation carried zero duration ticks.
    InvalidAnimationDuration {
        /// Presentation slot of the offending entity.
        slot: u32,
        /// Generation of the offending entity.
        generation: u32,
    },
    /// A source-timed attack state failed exact timing validation.
    InvalidTimedAttackAnimation {
        /// Presentation slot of the offending entity.
        slot: u32,
        /// Generation of the offending entity.
        generation: u32,
        /// Exact protocol validation error.
        error: TimedAttackError,
    },
    /// A source-timed projectile state failed exact timing validation.
    InvalidTimedProjectileAnimation {
        /// Presentation slot of the offending entity.
        slot: u32,
        /// Generation of the offending entity.
        generation: u32,
        /// Exact protocol validation error.
        error: TimedProjectileError,
    },
    /// An entity update carried no changed facet.
    EmptyEntityUpdate {
        /// Presentation slot of the offending entity.
        slot: u32,
        /// Generation of the offending entity.
        generation: u32,
    },
    /// A cosmetic event payload failed explicit conversion validation.
    InvalidCosmeticEvent {
        /// Static reason for rejection.
        reason: &'static str,
    },
    /// The source UI snapshot schema is not the reviewed client UI schema.
    UnsupportedUiSchema {
        /// Schema found on the source snapshot.
        found: u16,
        /// Client UI schema supported by this adapter.
        expected: u16,
    },
    /// A checked Normal offer embedded in a UI snapshot failed validation.
    InvalidNormalOfferUi(Box<d2s_client_api::ProtocolError>),
    /// An opaque view screen id does not decode to a canonical screen class.
    UnknownUiScreenId(UnknownUiScreenId),
}

impl fmt::Display for ClientMapError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedSourceFrameSchema { found, expected } => write!(
                f,
                "unsupported client frame schema {found}, expected {expected}"
            ),
            Self::InvalidSourceTickDuration {
                numerator,
                denominator,
            } => write!(f, "invalid source tick duration {numerator}/{denominator}"),
            Self::NonCanonicalSourceTickDuration {
                numerator,
                denominator,
            } => write!(
                f,
                "non-canonical source tick duration {numerator}/{denominator}, expected 1/30"
            ),
            Self::KeyframeCarriedBase => write!(f, "keyframe carried a delta base snapshot"),
            Self::DeltaMissingBase => write!(f, "delta omitted its base snapshot"),
            Self::NonFiniteCoordinate => write!(f, "fixed coordinate is not finite"),
            Self::CoordinateOutOfDisplayRange => {
                write!(f, "fixed coordinate is outside finite display range")
            }
            Self::InvalidFacingVector(error) => write!(f, "invalid facing vector: {error}"),
            Self::InvalidAnimationDuration { slot, generation } => write!(
                f,
                "animation for entity {generation}:{slot} has zero duration ticks"
            ),
            Self::InvalidTimedAttackAnimation {
                slot,
                generation,
                error,
            } => write!(
                f,
                "timed attack animation for entity {generation}:{slot} is invalid: {error}"
            ),
            Self::InvalidTimedProjectileAnimation {
                slot,
                generation,
                error,
            } => write!(
                f,
                "timed projectile animation for entity {generation}:{slot} is invalid: {error}"
            ),
            Self::EmptyEntityUpdate { slot, generation } => {
                write!(
                    f,
                    "entity update for {generation}:{slot} has no changed facets"
                )
            }
            Self::InvalidCosmeticEvent { reason } => {
                write!(f, "invalid cosmetic event: {reason}")
            }
            Self::UnsupportedUiSchema { found, expected } => {
                write!(
                    f,
                    "unsupported client UI schema {found}, expected {expected}"
                )
            }
            Self::InvalidNormalOfferUi(error) => {
                write!(f, "invalid Normal offer UI snapshot: {error}")
            }
            Self::UnknownUiScreenId(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for ClientMapError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::InvalidNormalOfferUi(error) => Some(error.as_ref()),
            Self::UnknownUiScreenId(error) => Some(error),
            _ => None,
        }
    }
}

impl From<UnknownUiScreenId> for ClientMapError {
    fn from(error: UnknownUiScreenId) -> Self {
        Self::UnknownUiScreenId(error)
    }
}

/// Outer (adapter-level) typed error record. A frame never reaches the bridge
/// when either stage fails.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClientAdapterError {
    /// The client-api cursor rejected the sealed frame and latched recovery.
    Cursor(CursorError),
    /// The client-api cursor accepted the frame but explicit view conversion
    /// failed; the adapter invalidates local cursor state and requires a fresh
    /// keyframe so the renderer never observes a partially mapped frame.
    Mapping(ClientMapError),
}

impl fmt::Display for ClientAdapterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cursor(error) => write!(f, "client cursor rejected frame: {error}"),
            Self::Mapping(error) => write!(f, "client frame view mapping failed: {error}"),
        }
    }
}

impl std::error::Error for ClientAdapterError {}

impl From<CursorError> for ClientAdapterError {
    fn from(error: CursorError) -> Self {
        Self::Cursor(error)
    }
}

impl From<ClientMapError> for ClientAdapterError {
    fn from(error: ClientMapError) -> Self {
        Self::Mapping(error)
    }
}

/// Source response to a non-authoritative keyframe recovery request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyframeRecoveryAdvice {
    /// The source has arranged a fresh self-contained keyframe to be returned by
    /// a later [`SealedFrameSource::next_sealed_frame`] call.
    Scheduled,
    /// The source cannot provide a fresh keyframe (for example a finite queue
    /// without publisher access). The adapter stays latched and does not loop
    /// requests to an old remembered snapshot.
    Unavailable,
}

impl fmt::Display for KeyframeRecoveryAdvice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Scheduled => write!(f, "fresh keyframe recovery scheduled"),
            Self::Unavailable => write!(f, "fresh keyframe recovery unavailable from source"),
        }
    }
}

/// Host-side source of sealed, immutable client-api frames.
///
/// Implementations must only expose `Arc<PublishedFrame>` handles created by
/// the producer side; they never expose a mutable `Game` or controller. The
/// adapter calls [`Self::request_keyframe`] at most once per outstanding latch
/// episode (subsequent requests are coalesced and counted), so an implementation
/// must not schedule an unbounded producer loop in response.
pub trait SealedFrameSource: Send + Sync {
    /// Returns the next sealed frame without blocking, or `None` when idle.
    ///
    /// Must be a bounded source; callers drain at most
    /// [`crate::presentation::MAX_FRAMES_PER_UPDATE`] views per Bevy `Update`
    /// and the adapter does not maintain an unbounded internal backlog.
    fn next_sealed_frame(&mut self) -> Option<Arc<PublishedFrame>>;

    /// Non-authoritative recovery hint: called once when the adapter needs a
    /// fresh self-contained keyframe after a rejected frame or missing base.
    ///
    /// A source with read-only access to the producer publisher should
    /// publish one fresh recovery keyframe (e.g.
    /// `FramePublisher::fresh_recovery_keyframe` or
    /// `ProjectionAdapter::resync_and_publish`) and return
    /// [`KeyframeRecoveryAdvice::Scheduled`]. Sources without recovery return
    /// [`KeyframeRecoveryAdvice::Unavailable`], which is the default.
    fn request_keyframe(&mut self) -> KeyframeRecoveryAdvice {
        KeyframeRecoveryAdvice::Unavailable
    }
}

/// Errors constructing or pushing into [`BoundedSealedFrameQueue`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SealedQueueError {
    /// Requested queue capacity is outside `1..=MAX_SEALED_QUEUE_CAPACITY`.
    InvalidCapacity {
        /// Requested capacity.
        requested: usize,
        /// Maximum supported capacity.
        max: usize,
    },
    /// The bounded queue is full; the producer must handle backpressure
    /// explicitly rather than the queue growing unbounded.
    Full {
        /// Configured queue capacity.
        capacity: usize,
    },
}

impl fmt::Display for SealedQueueError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidCapacity { requested, max } => {
                write!(
                    f,
                    "sealed frame queue capacity {requested} is outside 1..={max}"
                )
            }
            Self::Full { capacity } => {
                write!(
                    f,
                    "bounded sealed frame queue is full (capacity {capacity})"
                )
            }
        }
    }
}

impl std::error::Error for SealedQueueError {}

/// Bounded FIFO queue of sealed immutable `Arc<PublishedFrame>` handles.
///
/// This is a convenience host [`SealedFrameSource`] for push/pull wiring. It
/// stores only sealed frame owner handles and never copies mutable `Frame`
/// data. A full queue returns a typed error; it never grows without bound.
#[derive(Debug)]
pub struct BoundedSealedFrameQueue {
    capacity: usize,
    frames: VecDeque<Arc<PublishedFrame>>,
}

impl BoundedSealedFrameQueue {
    /// Creates a queue with the default bounded capacity.
    pub fn new_default() -> Self {
        Self::new(DEFAULT_SEALED_QUEUE_CAPACITY).expect("default capacity is supported")
    }

    /// Creates a queue with an explicit bounded capacity in
    /// `1..=MAX_SEALED_QUEUE_CAPACITY`.
    pub fn new(capacity: usize) -> Result<Self, SealedQueueError> {
        if capacity == 0 || capacity > MAX_SEALED_QUEUE_CAPACITY {
            return Err(SealedQueueError::InvalidCapacity {
                requested: capacity,
                max: MAX_SEALED_QUEUE_CAPACITY,
            });
        }
        Ok(Self {
            capacity,
            frames: VecDeque::with_capacity(capacity),
        })
    }

    /// Configured bounded capacity.
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Number of currently queued sealed frames.
    pub fn len(&self) -> usize {
        self.frames.len()
    }

    /// Whether the queue currently holds no frames.
    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    /// Pushes one sealed frame handle, or returns a typed full error.
    pub fn push(&mut self, frame: Arc<PublishedFrame>) -> Result<(), SealedQueueError> {
        if self.frames.len() >= self.capacity {
            return Err(SealedQueueError::Full {
                capacity: self.capacity,
            });
        }
        self.frames.push_back(frame);
        Ok(())
    }

    /// Pops the next sealed frame handle in FIFO order.
    pub fn pop(&mut self) -> Option<Arc<PublishedFrame>> {
        self.frames.pop_front()
    }

    /// Drops every queued handle; reader-owned allocations remain valid.
    pub fn clear(&mut self) {
        self.frames.clear();
    }
}

impl Default for BoundedSealedFrameQueue {
    fn default() -> Self {
        Self::new_default()
    }
}

impl SealedFrameSource for BoundedSealedFrameQueue {
    fn next_sealed_frame(&mut self) -> Option<Arc<PublishedFrame>> {
        self.pop()
    }
}

/// Cumulative adapter counters. All fields start at zero and saturate on
/// overflow; rejected frames and mapping errors are counted separately from
/// accepted/replayed frames and from coalesced keyframe requests.
///
/// Counters describe the client-cursor/validation boundary. The renderer
/// bridge keeps its own `accepted_frame_count`/`rejected_frame_count`; a view
/// the cursor accepted can still be rejected by the bridge with its own typed
/// rejection (for example a renderer-local latch).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AdapterStats {
    /// Sealed frames pulled from the source.
    pub frames_pulled: u64,
    /// Views returned to the renderer after full cursor validation + mapping.
    pub frames_delivered: u64,
    /// Client cursor `KeyframeApplied` outcomes.
    pub keyframes_applied: u64,
    /// Client cursor `DeltaApplied` outcomes.
    pub deltas_applied: u64,
    /// Client cursor `IdempotentReplay` outcomes (never forged rejections).
    pub idempotent_replays: u64,
    /// Frames rejected by the client cursor.
    pub cursor_rejections: u64,
    /// Cursor-accepted frames whose explicit view mapping failed.
    pub mapping_errors: u64,
    /// Recovery requests actually sent to the source.
    pub keyframe_requests_sent: u64,
    /// Recovery requests coalesced while one was already outstanding.
    pub keyframe_requests_coalesced: u64,
}

/// Read-only diagnostics snapshot shared with the host.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AdapterStatus {
    /// Whether the client cursor currently requires a keyframe.
    pub needs_keyframe: bool,
    /// Host-bound active session, if any.
    pub active_session: Option<SessionId>,
    /// Latest accepted cursor snapshot (state), or `None` when empty/invalidated.
    pub accepted_snapshot: Option<SnapshotId>,
    /// Monotonic snapshot fence retained across local invalidation.
    pub fence_snapshot: Option<SnapshotId>,
    /// Whether a recovery request is currently outstanding (also true after an
    /// unavailable advice so requests are not repeated in a loop).
    pub recovery_request_outstanding: bool,
    /// Advice returned for the outstanding/most recent recovery request.
    pub last_recovery_advice: Option<KeyframeRecoveryAdvice>,
    /// Most recent typed adapter error (preserved as history after recovery).
    pub last_error: Option<ClientAdapterError>,
    /// First error of the current latch episode; cleared by an accepted keyframe.
    pub latch_error: Option<ClientAdapterError>,
    /// Cumulative counters.
    pub stats: AdapterStats,
    /// Latest mapped complete UI snapshot, if any.
    pub last_ui: Option<UiSnapshotView>,
    /// Latest mapped cosmetic payloads in source order (empty on idempotent
    /// replay; never a duplicate of previously admitted events).
    pub last_cosmetic_events: Vec<CosmeticEventPayloadView>,
}

/// Cloneable diagnostics handle shared with the host.
#[derive(Clone, Debug)]
pub struct AdapterShared {
    inner: Arc<Mutex<AdapterStatus>>,
}

impl AdapterShared {
    fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(AdapterStatus::default())),
        }
    }

    fn lock_status(&self) -> MutexGuard<'_, AdapterStatus> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Returns a detached read-only snapshot of the current adapter status.
    pub fn snapshot(&self) -> AdapterStatus {
        self.lock_status().clone()
    }

    /// Whether the adapter/client cursor currently requires a fresh keyframe.
    pub fn needs_keyframe(&self) -> bool {
        self.lock_status().needs_keyframe
    }

    /// Current cumulative counters.
    pub fn stats(&self) -> AdapterStats {
        self.lock_status().stats
    }

    /// Most recent typed adapter error, if any.
    pub fn last_error(&self) -> Option<ClientAdapterError> {
        self.lock_status().last_error.clone()
    }

    /// Latest mapped complete UI snapshot, if any.
    pub fn last_ui(&self) -> Option<UiSnapshotView> {
        self.lock_status().last_ui.clone()
    }

    /// Latest mapped cosmetic payloads in source order.
    pub fn last_cosmetic_events(&self) -> Vec<CosmeticEventPayloadView> {
        self.lock_status().last_cosmetic_events.clone()
    }
}

/// Verified sealed-frame adapter implementing
/// [`PresentationFrameCursor`].
///
/// Every pulled `Arc<PublishedFrame>` is routed through
/// [`d2s_client_api::FrameCursor::apply`] before any mapping happens. Only an
/// accepted receipt (keyframe, delta, or idempotent replay of an accepted
/// frame) becomes a trusted [`PresentationFrameView`].
pub struct ClientFrameAdapter {
    client_cursor: FrameCursor,
    source: Box<dyn SealedFrameSource>,
    shared: AdapterShared,
    recovery_request_outstanding: bool,
    last_recovery_advice: Option<KeyframeRecoveryAdvice>,
    last_error: Option<ClientAdapterError>,
    latch_error: Option<ClientAdapterError>,
    last_ui: Option<UiSnapshotView>,
    last_cosmetic_events: Vec<CosmeticEventPayloadView>,
    stats: AdapterStats,
}

impl fmt::Debug for ClientFrameAdapter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClientFrameAdapter")
            .field("needs_keyframe", &self.client_cursor.needs_keyframe())
            .field("stats", &self.stats)
            .finish_non_exhaustive()
    }
}

impl ClientFrameAdapter {
    /// Creates an adapter over a fresh `FrameCursor` and host sealed-frame
    /// source.
    pub fn new(source: impl SealedFrameSource + 'static) -> Self {
        Self::with_cursor(source, FrameCursor::new())
    }

    /// Creates an adapter over a host-prepared cursor (for example one bound to
    /// a session or resumed from a validated checkpoint).
    pub fn with_cursor(source: impl SealedFrameSource + 'static, cursor: FrameCursor) -> Self {
        let mut adapter = Self {
            client_cursor: cursor,
            source: Box::new(source),
            shared: AdapterShared::new(),
            recovery_request_outstanding: false,
            last_recovery_advice: None,
            last_error: None,
            latch_error: None,
            last_ui: None,
            last_cosmetic_events: Vec::new(),
            stats: AdapterStats::default(),
        };
        adapter.sync_status();
        adapter
    }

    /// Cloneable diagnostics handle readable by the host while Bevy owns the
    /// adapter.
    pub fn shared(&self) -> AdapterShared {
        self.shared.clone()
    }

    /// Read-only view of the underlying validated client cursor.
    pub fn client_cursor(&self) -> &FrameCursor {
        &self.client_cursor
    }

    /// Host-driven explicit session switch delegated to the client cursor.
    pub fn reset_session(&mut self, session: ClientSessionId) {
        self.client_cursor.reset_session(session);
        self.clear_recovery_and_render_state();
        self.latch_error = None;
        self.last_error = None;
        self.sync_status();
    }

    /// Host-driven session binding delegated to the client cursor.
    pub fn bind_session(&mut self, session: ClientSessionId) -> Result<(), CursorError> {
        let result = self.client_cursor.bind_session(session);
        self.sync_status();
        result
    }

    /// Host-driven resumable session resume delegated to the client cursor.
    pub fn resume_session(&mut self, boundary: ResumeBoundary) -> Result<(), CursorError> {
        let result = self.client_cursor.resume_session(boundary);
        if result.is_ok() {
            self.clear_recovery_and_render_state();
            self.latch_error = None;
        }
        self.sync_status();
        result
    }

    /// Resumes a saved compatible session from a validated combined
    /// presentation checkpoint without mutating anything on failure.
    pub fn resume_from_checkpoint<K: Copy + Ord>(
        &mut self,
        checkpoint: &PresentationResumeCheckpoint<K>,
    ) -> Result<(), PresentationResumeError> {
        let result = checkpoint.resume_cursor(&mut self.client_cursor);
        if result.is_ok() {
            self.clear_recovery_and_render_state();
            self.latch_error = None;
        }
        self.sync_status();
        result
    }

    /// Renderer-local invalidation delegated to the client cursor. Keeps the
    /// bound session/generation/snapshot fence and requires a keyframe.
    /// Starts a new latch episode, so `latch_error` clears while `last_error`
    /// remains as diagnostic history.
    pub fn invalidate_local(&mut self) {
        self.client_cursor.invalidate_local();
        self.clear_recovery_and_render_state();
        self.latch_error = None;
        self.sync_status();
    }

    fn clear_recovery_and_render_state(&mut self) {
        self.recovery_request_outstanding = false;
        self.last_recovery_advice = None;
        self.last_ui = None;
        self.last_cosmetic_events.clear();
    }

    fn sync_status(&mut self) {
        let mut status = self.shared.lock_status();
        // The adapter is honest about both a cursor latch and an outstanding
        // renderer-requested recovery keyframe that has not arrived yet.
        status.needs_keyframe =
            self.client_cursor.needs_keyframe() || self.recovery_request_outstanding;
        status.active_session = self
            .client_cursor
            .active_session()
            .map(|session| SessionId(session.get()));
        status.accepted_snapshot = self.client_cursor.snapshot().map(map_snapshot_id);
        status.fence_snapshot = self.client_cursor.fence_snapshot().map(map_snapshot_id);
        status.recovery_request_outstanding = self.recovery_request_outstanding;
        status.last_recovery_advice = self.last_recovery_advice;
        status.last_error = self.last_error.clone();
        status.latch_error = self.latch_error.clone();
        status.stats = self.stats;
        status.last_ui = self.last_ui.clone();
        status.last_cosmetic_events = self.last_cosmetic_events.clone();
    }

    fn record_error(&mut self, error: ClientAdapterError) {
        if self.latch_error.is_none() {
            self.latch_error = Some(error.clone());
        }
        self.last_error = Some(error);
    }

    fn request_source_keyframe(&mut self) {
        if self.recovery_request_outstanding {
            self.stats.keyframe_requests_coalesced =
                self.stats.keyframe_requests_coalesced.saturating_add(1);
            return;
        }
        self.recovery_request_outstanding = true;
        self.stats.keyframe_requests_sent = self.stats.keyframe_requests_sent.saturating_add(1);
        self.last_recovery_advice = Some(self.source.request_keyframe());
    }
}

impl PresentationFrameCursor for ClientFrameAdapter {
    fn next_validated_frame(&mut self) -> Option<PresentationFrameView> {
        let frame = self.source.next_sealed_frame()?;
        self.stats.frames_pulled = self.stats.frames_pulled.saturating_add(1);

        let receipt = match self.client_cursor.apply(frame) {
            Ok(receipt) => receipt,
            Err(error) => {
                self.stats.cursor_rejections = self.stats.cursor_rejections.saturating_add(1);
                self.record_error(ClientAdapterError::Cursor(error));
                self.request_source_keyframe();
                self.sync_status();
                return None;
            }
        };

        let mapped = match map_applied_receipt(&receipt) {
            Ok(mapped) => mapped,
            Err(error) => {
                self.stats.mapping_errors = self.stats.mapping_errors.saturating_add(1);
                self.record_error(ClientAdapterError::Mapping(error));
                // The client cursor already committed the frame; invalidate local
                // state and require a complete keyframe so the renderer never
                // observes a partially mapped frame or trusts a drifted base.
                self.client_cursor.invalidate_local();
                self.request_source_keyframe();
                self.sync_status();
                return None;
            }
        };

        match receipt.outcome {
            ApplyOutcome::KeyframeApplied => {
                self.stats.keyframes_applied = self.stats.keyframes_applied.saturating_add(1);
            }
            ApplyOutcome::DeltaApplied => {
                self.stats.deltas_applied = self.stats.deltas_applied.saturating_add(1);
            }
            ApplyOutcome::IdempotentReplay => {
                self.stats.idempotent_replays = self.stats.idempotent_replays.saturating_add(1);
            }
        }
        self.stats.frames_delivered = self.stats.frames_delivered.saturating_add(1);

        if let Some(ui) = mapped.ui.clone() {
            self.last_ui = Some(ui);
        }
        self.last_cosmetic_events = mapped.cosmetic_payloads.clone();

        if receipt.frame.is_keyframe() {
            self.recovery_request_outstanding = false;
            self.last_recovery_advice = None;
            self.latch_error = None;
        }

        self.sync_status();
        Some(mapped.view)
    }

    fn request_keyframe(&mut self) {
        self.request_source_keyframe();
        self.sync_status();
    }
}

struct MappedFrame {
    view: PresentationFrameView,
    ui: Option<UiSnapshotView>,
    cosmetic_payloads: Vec<CosmeticEventPayloadView>,
}

fn map_applied_receipt(receipt: &ApplyReceipt) -> Result<MappedFrame, ClientMapError> {
    let source_frame = receipt.frame.as_ref();
    let is_keyframe = source_frame.is_keyframe();
    let header = map_frame_header(source_frame.header(), is_keyframe)?;
    let payload_digest =
        VerifiedPayloadDigest::from_client_api_sha256(*source_frame.digest().as_bytes());
    // Delivery goes through the receipt: empty on IdempotentReplay so an
    // accepted replay can never duplicate sound/effect/text/shake events.
    let delivered_events = receipt.cosmetic_events();

    match source_frame.body() {
        FrameBody::Keyframe(keyframe) => {
            let entities = keyframe
                .entities
                .iter()
                .map(map_entity)
                .collect::<Result<Vec<_>, _>>()?;
            let ui = map_ui_snapshot(&keyframe.ui)?;
            let (tokens, payloads) = map_cosmetic_events(delivered_events)?;
            let payload = PresentationPayloadView::Keyframe(KeyframeView::with_cosmetic_events(
                entities,
                ui.clone(),
                tokens,
                payloads.clone(),
            ));
            Ok(MappedFrame {
                view: PresentationFrameView {
                    header,
                    payload,
                    payload_digest,
                },
                ui: Some(ui),
                cosmetic_payloads: payloads,
            })
        }
        FrameBody::Delta(delta) => {
            let spawns = delta
                .spawns
                .iter()
                .map(map_entity)
                .collect::<Result<Vec<_>, _>>()?;
            let updates = delta
                .updates
                .iter()
                .map(map_entity_update)
                .collect::<Result<Vec<_>, _>>()?;
            let retired = delta
                .retired
                .iter()
                .map(|id| map_entity_id(*id))
                .collect::<Vec<_>>();
            let ui = match &delta.ui {
                Some(ui) => Some(map_ui_snapshot(ui)?),
                None => None,
            };
            let (tokens, payloads) = map_cosmetic_events(delivered_events)?;
            let payload = PresentationPayloadView::Delta(DeltaView {
                spawns,
                updates,
                retired,
                cosmetic_events: tokens,
                cosmetic_event_payloads: payloads.clone(),
                ui: ui.clone(),
            });
            Ok(MappedFrame {
                view: PresentationFrameView {
                    header,
                    payload,
                    payload_digest,
                },
                ui,
                cosmetic_payloads: payloads,
            })
        }
    }
}

fn map_snapshot_id(id: ClientSnapshotId) -> SnapshotId {
    SnapshotId::new(
        SessionId(id.session.get()),
        GenerationId(id.generation.get()),
        id.seq,
    )
}

fn map_entity_id(id: ClientEntityId) -> PresentationEntityId {
    PresentationEntityId {
        slot: id.slot,
        generation: GenerationId(id.generation.get()),
    }
}

/// Explicit intentional conversion from validated client wire schema to the
/// renderer-local view schema.
fn map_frame_header(
    header: &FrameHeader,
    is_keyframe: bool,
) -> Result<FrameHeaderView, ClientMapError> {
    if header.schema != FRAME_SCHEMA_VERSION {
        return Err(ClientMapError::UnsupportedSourceFrameSchema {
            found: header.schema,
            expected: FRAME_SCHEMA_VERSION,
        });
    }
    if !header.tick_duration.is_valid() {
        return Err(ClientMapError::InvalidSourceTickDuration {
            numerator: header.tick_duration.numerator,
            denominator: header.tick_duration.denominator,
        });
    }
    if header.tick_duration != CANONICAL_TICK_DURATION {
        return Err(ClientMapError::NonCanonicalSourceTickDuration {
            numerator: header.tick_duration.numerator,
            denominator: header.tick_duration.denominator,
        });
    }
    let tick_duration = TickDurationView::new(
        u64::from(header.tick_duration.numerator),
        u64::from(header.tick_duration.denominator),
    );
    if tick_duration != TickDurationView::CANONICAL_1_30 {
        return Err(ClientMapError::NonCanonicalSourceTickDuration {
            numerator: header.tick_duration.numerator,
            denominator: header.tick_duration.denominator,
        });
    }

    let snapshot = map_snapshot_id(header.snapshot);
    let tick = Tick(header.tick.get());
    match (is_keyframe, header.base) {
        (true, None) => Ok(FrameHeaderView::keyframe(snapshot, tick, tick_duration)),
        (false, Some(base)) => Ok(FrameHeaderView::delta(
            snapshot,
            map_snapshot_id(base),
            tick,
            tick_duration,
        )),
        (true, Some(_)) => Err(ClientMapError::KeyframeCarriedBase),
        (false, None) => Err(ClientMapError::DeltaMissingBase),
    }
}

fn fixed_coord_to_display(coord: FixedCoord) -> Result<f32, ClientMapError> {
    // Exact Q16.16 -> f64 division by 2^16, then one checked narrowing to the
    // display f32 type. The raw integer is never reinterpreted as pixels.
    let exact = coord.to_f64();
    if !exact.is_finite() {
        return Err(ClientMapError::NonFiniteCoordinate);
    }
    let display = exact as f32;
    if !display.is_finite() {
        return Err(ClientMapError::CoordinateOutOfDisplayRange);
    }
    Ok(display)
}

fn map_position(position: Position) -> Result<PositionView, ClientMapError> {
    Ok(PositionView::new(
        fixed_coord_to_display(position.x)?,
        fixed_coord_to_display(position.y)?,
    ))
}

fn map_facing(facing: Facing) -> Result<FacingView, ClientMapError> {
    // Re-check the client vector invariant without renormalizing or applying
    // float arithmetic; the display vector is the exact Q16.16 components
    // converted to display units.
    if facing.x().raw() == 0 && facing.y().raw() == 0 {
        return Err(ClientMapError::InvalidFacingVector(FacingError::ZeroVector));
    }
    Facing::from_fixed(facing.x(), facing.y()).map_err(ClientMapError::InvalidFacingVector)?;
    Ok(FacingView::new(
        fixed_coord_to_display(facing.x())?,
        fixed_coord_to_display(facing.y())?,
    ))
}

fn map_anim_semantic(semantic: AnimSemantic) -> AnimSemanticView {
    match semantic {
        AnimSemantic::Idle => AnimSemanticView::Idle,
        AnimSemantic::Move => AnimSemanticView::Move,
        AnimSemantic::Attack => AnimSemanticView::Attack,
        AnimSemantic::Cast => AnimSemanticView::Cast,
        AnimSemantic::Hit => AnimSemanticView::Hit,
        AnimSemantic::Death => AnimSemanticView::Death,
        AnimSemantic::Dead => AnimSemanticView::Dead,
        AnimSemantic::Spawn => AnimSemanticView::Spawn,
        AnimSemantic::Interact => AnimSemanticView::Interact,
    }
}

fn map_animation_unavailable(reason: AnimationUnavailable) -> AnimationUnavailableView {
    match reason {
        AnimationUnavailable::HeroAnimationNotModelled => {
            AnimationUnavailableView::HeroAnimationNotModelled
        }
        AnimationUnavailable::ActorModeDoesNotDistinguishIdleWalkOrStand => {
            AnimationUnavailableView::ActorModeDoesNotDistinguishIdleWalkOrStand
        }
    }
}

fn map_animation(
    animation: &ClientAnimation,
    entity: ClientEntityId,
) -> Result<ClientAnimationView, ClientMapError> {
    match animation {
        ClientAnimation::Known(state) => {
            if state.duration_ticks == Some(0) {
                return Err(ClientMapError::InvalidAnimationDuration {
                    slot: entity.slot,
                    generation: entity.generation.get(),
                });
            }
            Ok(ClientAnimationView::Known(AnimStateView {
                semantic: map_anim_semantic(state.semantic),
                variant: state.variant,
                sequence: state.sequence,
                elapsed_ticks: state.elapsed_ticks,
                duration_ticks: state.duration_ticks,
            }))
        }
        ClientAnimation::Unavailable(reason) => Ok(ClientAnimationView::Unavailable(
            map_animation_unavailable(*reason),
        )),
        ClientAnimation::TimedAttack(state) => {
            state
                .validate()
                .map_err(|error| ClientMapError::InvalidTimedAttackAnimation {
                    slot: entity.slot,
                    generation: entity.generation.get(),
                    error,
                })?;
            Ok(ClientAnimationView::TimedAttack(TimedAttackView {
                mode: match state.mode {
                    TimedAttackMode::A1 => TimedAttackModeView::A1,
                    TimedAttackMode::A2 => TimedAttackModeView::A2,
                },
                fps_numerator: state.frame_rate.numerator,
                fps_denominator: state.frame_rate.denominator,
                action_clock_units: state.action_clock_units,
                frame: state.frame,
                frames_per_direction: state.frames_per_direction,
                event_frame: state.event_frame,
                event_fired: state.event_fired,
            }))
        }
        ClientAnimation::TimedProjectile(state) => {
            state
                .validate()
                .map_err(|error| ClientMapError::InvalidTimedProjectileAnimation {
                    slot: entity.slot,
                    generation: entity.generation.get(),
                    error,
                })?;
            Ok(ClientAnimationView::TimedProjectile(TimedProjectileView {
                skill: match state.skill {
                    TimedProjectileSkill::FireBolt => ProjectileSkillView::FireBolt,
                    TimedProjectileSkill::ChargedBolt => ProjectileSkillView::ChargedBolt,
                    TimedProjectileSkill::IceBolt => ProjectileSkillView::IceBolt,
                },
                direction_turn: state.direction_turn,
                absolute_clock_units: state.absolute_clock_units,
                lifetime_units: state.lifetime_units,
                elapsed_units: state.elapsed_units,
            }))
        }
    }
}

fn map_appearance(appearance: Appearance) -> AppearanceView {
    let palette_index = (appearance.visual.get() as usize) % PLACEHOLDER_PALETTE.len();
    AppearanceView::placeholder_with_variant(
        appearance.visual.get(),
        appearance.variant,
        PLACEHOLDER_PALETTE[palette_index],
        PLACEHOLDER_SQUARE_SIZE,
    )
}

fn map_entity(entity: &PresentationEntity) -> Result<PresentationEntityView, ClientMapError> {
    Ok(PresentationEntityView {
        id: map_entity_id(entity.id),
        position: map_position(entity.position)?,
        facing: map_facing(entity.facing)?,
        animation: map_animation(&entity.animation, entity.id)?,
        appearance: map_appearance(entity.appearance),
    })
}

fn map_entity_update(update: &EntityUpdate) -> Result<EntityUpdateView, ClientMapError> {
    let id = map_entity_id(update.id);
    let position = match update.position {
        Some(position) => Some(map_position(position)?),
        None => None,
    };
    let facing = match update.facing {
        Some(facing) => Some(map_facing(facing)?),
        None => None,
    };
    let animation = match update.animation {
        Some(animation) => Some(map_animation(&animation, update.id)?),
        None => None,
    };
    let appearance = update.appearance.map(map_appearance);
    if position.is_none() && facing.is_none() && animation.is_none() && appearance.is_none() {
        return Err(ClientMapError::EmptyEntityUpdate {
            slot: update.id.slot,
            generation: update.id.generation.get(),
        });
    }
    Ok(EntityUpdateView {
        id,
        position,
        facing,
        animation,
        appearance,
    })
}

/// Canonicalizes a client semantic UI text ID unchanged as an opaque renderer
/// semantic ID.
pub fn canonical_ui_text_id(id: UiTextId) -> UiTextIdView {
    UiTextIdView(id.get())
}

fn map_hud(hud: &HudUi) -> HudUiView {
    HudUiView {
        life: hud.life,
        max_life: hud.max_life,
        mana: hud.mana,
        max_mana: hud.max_mana,
        level: hud.level,
        experience: hud.experience,
        experience_to_next: hud.experience_to_next,
        gold: hud.gold,
        kills: hud.kills,
        elapsed_ticks: hud.elapsed_ticks,
    }
}

fn map_card_offer(offer: &CardOfferUi) -> CardOfferView {
    CardOfferView {
        visual: VisualIdView(offer.visual.get()),
        variant: offer.variant,
        title: canonical_ui_text_id(offer.title),
        description: canonical_ui_text_id(offer.description),
    }
}

fn map_ui_snapshot(ui: &UiSnapshot) -> Result<UiSnapshotView, ClientMapError> {
    if ui.schema != UI_SCHEMA_VERSION {
        return Err(ClientMapError::UnsupportedUiSchema {
            found: ui.schema,
            expected: UI_SCHEMA_VERSION,
        });
    }
    ui.normal_offer()
        .map_err(|error| ClientMapError::InvalidNormalOfferUi(Box::new(error)))?;
    // Exhaustive by value: every current client-api screen is mapped
    // explicitly and can never collapse into `UiScreenView::None`.
    let semantic = match &ui.screen {
        UiScreen::None => UiScreenSemanticView::None,
        UiScreen::MainMenu => UiScreenSemanticView::MainMenu,
        UiScreen::Hud(hud) => UiScreenSemanticView::Hud(map_hud(hud)),
        UiScreen::LevelUp(level_up) => UiScreenSemanticView::LevelUp {
            offers: level_up.offers.iter().map(map_card_offer).collect(),
        },
        UiScreen::Pause => UiScreenSemanticView::Pause,
        UiScreen::Death => UiScreenSemanticView::Death,
        UiScreen::NormalOffer(frame) => {
            UiScreenSemanticView::NormalOffer(NormalOfferView::from_checked(frame.clone()))
        }
    };
    // The canonical class table assigns the deterministic opaque screen id;
    // no present screen is ever conflated with the explicit empty screen.
    Ok(UiSnapshotView::from_semantic(ui.revision, semantic))
}

fn map_cosmetic_events(
    events: &[PresentationEvent],
) -> Result<(Vec<CosmeticEventView>, Vec<CosmeticEventPayloadView>), ClientMapError> {
    let mut tokens = Vec::with_capacity(events.len());
    let mut payloads = Vec::with_capacity(events.len());
    for event in events {
        let (token, payload) = map_cosmetic_event(event)?;
        tokens.push(token);
        payloads.push(payload);
    }
    Ok((tokens, payloads))
}

fn map_cosmetic_event(
    event: &PresentationEvent,
) -> Result<(CosmeticEventView, CosmeticEventPayloadView), ClientMapError> {
    match event {
        PresentationEvent::Effect {
            visual,
            variant,
            position,
        } => Ok((
            CosmeticEventKind::Effect.token(),
            CosmeticEventPayloadView::Effect {
                visual: VisualIdView(visual.get()),
                variant: *variant,
                position: map_position(*position)?,
            },
        )),
        PresentationEvent::Sound {
            sound,
            variant,
            position,
        } => {
            let position = match position {
                Some(position) => Some(map_position(*position)?),
                None => None,
            };
            Ok((
                CosmeticEventKind::Sound.token(),
                CosmeticEventPayloadView::Sound {
                    sound: sound.get(),
                    variant: *variant,
                    position,
                },
            ))
        }
        PresentationEvent::FloatingText {
            text,
            value,
            position,
        } => Ok((
            CosmeticEventKind::FloatingText.token(),
            CosmeticEventPayloadView::FloatingText {
                text: text.get(),
                value: *value,
                position: map_position(*position)?,
            },
        )),
        PresentationEvent::ScreenShake {
            strength,
            duration_ticks,
        } => {
            if *duration_ticks == 0 {
                return Err(ClientMapError::InvalidCosmeticEvent {
                    reason: "screen shake duration_ticks must be non-zero",
                });
            }
            Ok((
                CosmeticEventKind::ScreenShake.token(),
                CosmeticEventPayloadView::ScreenShake {
                    strength: *strength,
                    duration_ticks: *duration_ticks,
                },
            ))
        }
    }
}

/// Maps one view UI screen id back to its canonical semantic class; unknown
/// ids are an explicit typed error rather than `None`.
pub fn decode_ui_screen_class(
    screen_view: &super::view::UiScreenView,
) -> Result<UiScreenClass, UnknownUiScreenId> {
    UiScreenClass::from_screen_view(screen_view)
}

/// Maps a client tick to the renderer-local tick wrapper.
pub const fn map_tick(tick: ClientTick) -> Tick {
    Tick(tick.get())
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::prelude::*;
    use bevy::time::TimeUpdateStrategy;
    use d2s_client_api::{
        AnimSemantic, AnimState, AnimationUnavailable, Appearance, CANONICAL_TICK_DURATION,
        CardOfferUi, ClientAnimation, ClientTimedAttackState, ClientTimedProjectileState, Delta,
        EntityUpdate, FRAME_SCHEMA_VERSION, Facing, FixedCoord, FloatingTextId, Frame, FrameBody,
        FrameHeader, FramePublisher, GenerationId as ClientGenerationId, HudUi, Keyframe,
        LevelUpUi, Position, PresentationEntity, PresentationEntityId as ClientEntityId,
        PresentationEvent, ProjectedEntity, ProjectionAdapter, ProtocolError,
        ReadOnlyProjectionView, SessionId as ClientSessionId, SnapshotId as ClientSnapshotId,
        SoundId, Tick as ClientTick, TickDuration as ClientTickDuration, TimedAttackFrameRate,
        TimedProjectileError, TimedProjectileSkill, UiScreen, UiSnapshot, UiTextId, VisualId,
    };

    use super::*;
    use crate::presentation::bridge::{FrameOutcome, PresentationBridge};
    use crate::presentation::plugin::{PresentationFrameSource, PresentationPlugin};
    use crate::presentation::view::{
        PRESENTATION_VIEW_SCHEMA_VERSION, ProjectileSkillView, TimedProjectileView,
        UI_SEMANTIC_VIEW_VERSION, UiScreenView,
    };

    fn assert_approx(actual: f32, expected: f32) {
        assert!(
            (actual - expected).abs() < 1e-4,
            "expected {expected}, got {actual}"
        );
    }

    fn client_snap(session: u64, generation: u32, seq: u64) -> ClientSnapshotId {
        ClientSnapshotId::new(
            ClientSessionId::new(session),
            ClientGenerationId::new(generation),
            seq,
        )
    }

    fn client_id(slot: u32, generation: u32) -> ClientEntityId {
        ClientEntityId::new(slot, ClientGenerationId::new(generation))
    }

    fn client_entity(slot: u32, generation: ClientGenerationId, raw_x: i32) -> PresentationEntity {
        PresentationEntity {
            id: ClientEntityId::new(slot, generation),
            position: Position::from_raw(raw_x, 0),
            facing: Facing::EAST,
            animation: ClientAnimation::Known(AnimState::new(
                AnimSemantic::Idle,
                0,
                1,
                0,
                Some(30),
            )),
            appearance: Appearance::new(VisualId::new(1), 0),
        }
    }

    fn client_header(
        session: u64,
        generation: u32,
        seq: u64,
        tick: u64,
        base: Option<ClientSnapshotId>,
    ) -> FrameHeader {
        FrameHeader {
            schema: FRAME_SCHEMA_VERSION,
            snapshot: client_snap(session, generation, seq),
            base,
            tick: ClientTick::new(tick),
            tick_duration: CANONICAL_TICK_DURATION,
        }
    }

    fn seal_keyframe(
        session: u64,
        generation: u32,
        seq: u64,
        tick: u64,
        keyframe: Keyframe,
    ) -> Arc<PublishedFrame> {
        Frame {
            header: client_header(session, generation, seq, tick, None),
            body: FrameBody::Keyframe(keyframe),
        }
        .seal()
    }

    fn seal_delta(
        session: u64,
        generation: u32,
        seq: u64,
        base_seq: u64,
        tick: u64,
        delta: Delta,
    ) -> Arc<PublishedFrame> {
        Frame {
            header: client_header(
                session,
                generation,
                seq,
                tick,
                Some(client_snap(session, generation, base_seq)),
            ),
            body: FrameBody::Delta(delta),
        }
        .seal()
    }

    fn sample_hud(life: u32) -> UiScreen {
        UiScreen::Hud(HudUi {
            life,
            max_life: 100,
            mana: 50,
            max_mana: 70,
            level: 4,
            experience: 123,
            experience_to_next: 200,
            gold: 999,
            kills: 37,
            elapsed_ticks: 456,
        })
    }

    fn sample_hud_view(life: u32) -> HudUiView {
        HudUiView {
            life,
            max_life: 100,
            mana: 50,
            max_mana: 70,
            level: 4,
            experience: 123,
            experience_to_next: 200,
            gold: 999,
            kills: 37,
            elapsed_ticks: 456,
        }
    }

    struct QueueState {
        frames: VecDeque<Arc<PublishedFrame>>,
        advice: KeyframeRecoveryAdvice,
        recovery: Option<Box<dyn FnMut() -> Option<Arc<PublishedFrame>> + Send + Sync>>,
        requests: usize,
    }

    struct QueueSource {
        state: Arc<Mutex<QueueState>>,
    }

    impl QueueSource {
        fn new(frames: Vec<Arc<PublishedFrame>>) -> (Self, Arc<Mutex<QueueState>>) {
            let state = Arc::new(Mutex::new(QueueState {
                frames: frames.into(),
                advice: KeyframeRecoveryAdvice::Unavailable,
                recovery: None,
                requests: 0,
            }));
            (
                Self {
                    state: state.clone(),
                },
                state,
            )
        }

        fn with_recovery(
            frames: Vec<Arc<PublishedFrame>>,
            advice: KeyframeRecoveryAdvice,
            recovery: impl FnMut() -> Option<Arc<PublishedFrame>> + Send + Sync + 'static,
        ) -> (Self, Arc<Mutex<QueueState>>) {
            let state = Arc::new(Mutex::new(QueueState {
                frames: frames.into(),
                advice,
                recovery: Some(Box::new(recovery)),
                requests: 0,
            }));
            (
                Self {
                    state: state.clone(),
                },
                state,
            )
        }
    }

    impl SealedFrameSource for QueueSource {
        fn next_sealed_frame(&mut self) -> Option<Arc<PublishedFrame>> {
            self.state.lock().unwrap().frames.pop_front()
        }

        fn request_keyframe(&mut self) -> KeyframeRecoveryAdvice {
            let mut state = self.state.lock().unwrap();
            state.requests += 1;
            let advice = state.advice;
            if advice == KeyframeRecoveryAdvice::Scheduled
                && let Some(mut recovery) = state.recovery.take()
            {
                if let Some(frame) = recovery() {
                    state.frames.push_back(frame);
                }
                state.recovery = Some(recovery);
            }
            advice
        }
    }

    struct AdapterHarness {
        app: bevy::app::App,
    }

    impl AdapterHarness {
        fn from_adapter(adapter: ClientFrameAdapter) -> Self {
            let mut app = bevy::app::App::new();
            app.add_plugins(MinimalPlugins);
            app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                10,
            )));
            app.add_plugins(PresentationPlugin);
            app.insert_resource(PresentationFrameSource::new(adapter));
            Self { app }
        }

        fn update(&mut self) {
            self.app.update();
        }

        fn bridge(&self) -> &PresentationBridge {
            self.app.world().resource::<PresentationBridge>()
        }
    }

    #[test]
    fn keyframe_maps_identity_geometry_animation_appearance_and_hud_semantics() {
        let generation = ClientGenerationId::new(2);
        let mut diagonal_entity = client_entity(0, generation, 3 * 65536 + 32768);
        diagonal_entity.position = Position::from_raw(3 * 65536 + 32768, -2 * 65536 - 16384);
        diagonal_entity.facing = Facing::from_fixed_vector(65536, 65536).unwrap();
        diagonal_entity.animation =
            ClientAnimation::Known(AnimState::new(AnimSemantic::Cast, 7, 42, 13, Some(30)));
        diagonal_entity.appearance = Appearance::new(VisualId::new(9), 2);
        let mut second_entity = client_entity(1, generation, -65536);
        second_entity.facing = Facing::from_cardinal(6).unwrap();
        second_entity.animation =
            ClientAnimation::Known(AnimState::new(AnimSemantic::Interact, 1, 3, 4, None));

        let source_frame = seal_keyframe(
            7,
            2,
            3,
            5,
            Keyframe::new(
                vec![diagonal_entity, second_entity],
                UiSnapshot::new(12, sample_hud(77)),
            ),
        );
        assert_eq!(source_frame.header().schema, FRAME_SCHEMA_VERSION);
        assert_eq!(FRAME_SCHEMA_VERSION, 6);
        assert_eq!(PRESENTATION_VIEW_SCHEMA_VERSION, 1);

        let (source, _state) = QueueSource::new(vec![source_frame.clone()]);
        let mut adapter = ClientFrameAdapter::new(source);
        let shared = adapter.shared();
        let view = adapter
            .next_validated_frame()
            .expect("validated keyframe maps");

        assert_eq!(view.header.schema, PRESENTATION_VIEW_SCHEMA_VERSION);
        assert_eq!(
            view.header.snapshot,
            SnapshotId::new(SessionId(7), GenerationId(2), 3)
        );
        assert_eq!(view.header.base, None);
        assert_eq!(view.header.tick, Tick(5));
        assert_eq!(view.header.tick_duration, TickDurationView::CANONICAL_1_30);
        assert_eq!(view.header.tick_duration.numerator, 1);
        assert_eq!(view.header.tick_duration.denominator, 30);
        assert_eq!(
            view.payload_digest.as_bytes(),
            source_frame.digest().as_bytes()
        );

        let PresentationPayloadView::Keyframe(keyframe) = view.payload else {
            panic!("expected keyframe payload");
        };
        assert_eq!(keyframe.entities.len(), 2);
        let first = &keyframe.entities[0];
        assert_eq!(
            first.id,
            PresentationEntityId {
                slot: 0,
                generation: GenerationId(2),
            }
        );
        assert_approx(first.position.x, 3.5);
        assert_approx(first.position.y, -2.25);
        let diagonal = 46_341.0 / 65_536.0;
        assert_approx(first.facing.x, diagonal);
        assert_approx(first.facing.y, diagonal);
        let ClientAnimationView::Known(first_animation) = first.animation else {
            panic!("known animation must map to Known, not Unavailable");
        };
        assert_eq!(first_animation.semantic, AnimSemanticView::Cast);
        assert_eq!(first_animation.variant, 7);
        assert_eq!(first_animation.sequence, 42);
        assert_eq!(first_animation.elapsed_ticks, 13);
        assert_eq!(first_animation.duration_ticks, Some(30));
        assert_eq!(first.appearance.visual, VisualIdView(9));
        assert_eq!(first.appearance.variant, 2);
        assert!(first.appearance.is_valid());

        let second = &keyframe.entities[1];
        assert_approx(second.position.x, -1.0);
        assert_approx(second.facing.x, 0.0);
        assert_approx(second.facing.y, -1.0);
        let ClientAnimationView::Known(second_animation) = second.animation else {
            panic!("known animation must map to Known, not Unavailable");
        };
        assert_eq!(second_animation.semantic, AnimSemanticView::Interact);
        assert_eq!(second_animation.duration_ticks, None);

        assert_eq!(keyframe.ui.revision, 12);
        assert_eq!(keyframe.ui.screen, UiScreenView::Present { screen_id: 2 });
        assert_eq!(
            keyframe.ui.semantic,
            Some(UiScreenSemanticView::Hud(sample_hud_view(77)))
        );
        assert_eq!(
            keyframe.ui.semantic.as_ref().unwrap().class(),
            UiScreenClass::Hud
        );
        assert!(keyframe.cosmetic_events.is_empty());
        assert!(keyframe.cosmetic_event_payloads.is_empty());

        let status = shared.snapshot();
        assert_eq!(status.stats.frames_pulled, 1);
        assert_eq!(status.stats.frames_delivered, 1);
        assert_eq!(status.stats.keyframes_applied, 1);
        assert_eq!(status.stats.deltas_applied, 0);
        assert_eq!(status.stats.idempotent_replays, 0);
        assert_eq!(status.stats.cursor_rejections, 0);
        assert_eq!(status.stats.mapping_errors, 0);
        assert!(!status.needs_keyframe);
        assert_eq!(status.active_session, Some(SessionId(7)));
        assert_eq!(
            status.accepted_snapshot,
            Some(SnapshotId::new(SessionId(7), GenerationId(2), 3))
        );
        assert_eq!(status.last_error, None);
        assert_eq!(status.latch_error, None);
        assert_eq!(status.last_ui, Some(keyframe.ui.clone()));
    }

    #[test]
    fn ui_screen_mapping_is_complete_versioned_and_unknown_ids_fail_typed() {
        let offers = vec![CardOfferUi {
            visual: VisualId::new(5),
            variant: 2,
            title: UiTextId::new(17),
            description: UiTextId::new(23),
        }];
        let cases = vec![
            (
                UiScreen::None,
                UiScreenClass::None,
                UiScreenView::None,
                UiScreenSemanticView::None,
            ),
            (
                UiScreen::MainMenu,
                UiScreenClass::MainMenu,
                UiScreenView::Present { screen_id: 1 },
                UiScreenSemanticView::MainMenu,
            ),
            (
                sample_hud(61),
                UiScreenClass::Hud,
                UiScreenView::Present { screen_id: 2 },
                UiScreenSemanticView::Hud(sample_hud_view(61)),
            ),
            (
                UiScreen::LevelUp(LevelUpUi {
                    offers: offers.clone(),
                }),
                UiScreenClass::LevelUp,
                UiScreenView::Present { screen_id: 3 },
                UiScreenSemanticView::LevelUp {
                    offers: vec![CardOfferView {
                        visual: VisualIdView(5),
                        variant: 2,
                        title: canonical_ui_text_id(UiTextId::new(17)),
                        description: canonical_ui_text_id(UiTextId::new(23)),
                    }],
                },
            ),
            (
                UiScreen::Pause,
                UiScreenClass::Pause,
                UiScreenView::Present { screen_id: 4 },
                UiScreenSemanticView::Pause,
            ),
            (
                UiScreen::Death,
                UiScreenClass::Death,
                UiScreenView::Present { screen_id: 5 },
                UiScreenSemanticView::Death,
            ),
        ];

        for (index, (screen, expected_class, expected_screen, expected_semantic)) in
            cases.into_iter().enumerate()
        {
            let snapshot = map_ui_snapshot(&UiSnapshot::new(index as u64 + 1, screen))
                .expect("all six supported UI screens map");
            assert_eq!(snapshot.screen, expected_screen);
            assert_eq!(snapshot.semantic, Some(expected_semantic));
            assert_eq!(
                decode_ui_screen_class(&snapshot.screen).unwrap(),
                expected_class
            );
            assert_eq!(expected_class.ordinal(), index as u32);
        }

        let level_up = map_ui_snapshot(&UiSnapshot::new(
            9,
            UiScreen::LevelUp(LevelUpUi {
                offers: offers.clone(),
            }),
        ))
        .unwrap();
        let Some(UiScreenSemanticView::LevelUp { offers: mapped }) = &level_up.semantic else {
            panic!("expected level-up semantic payload");
        };
        assert_eq!(mapped[0].title, UiTextIdView(17));
        assert_eq!(mapped[0].description, UiTextIdView(23));
        assert_eq!(canonical_ui_text_id(UiTextId::new(17)), UiTextIdView(17));

        let hud_a = map_ui_snapshot(&UiSnapshot::new(1, sample_hud(10))).unwrap();
        let hud_b = map_ui_snapshot(&UiSnapshot::new(2, sample_hud(11))).unwrap();
        assert_eq!(hud_a.screen, hud_b.screen);
        assert!(hud_b.screen_changed(&hud_a));
        let menu_a = map_ui_snapshot(&UiSnapshot::new(1, UiScreen::MainMenu)).unwrap();
        let menu_b = map_ui_snapshot(&UiSnapshot::new(2, UiScreen::MainMenu)).unwrap();
        assert!(!menu_b.screen_changed(&menu_a));

        assert_eq!(
            decode_ui_screen_class(&UiScreenView::Present { screen_id: 99 }),
            Err(UnknownUiScreenId { screen_id: 99 })
        );
        assert_eq!(
            decode_ui_screen_class(&UiScreenView::None),
            Ok(UiScreenClass::None)
        );
        assert_eq!(
            UiScreenClass::from_screen_id(99),
            Err(UnknownUiScreenId { screen_id: 99 })
        );

        let mut wrong_schema = UiSnapshot::new(1, UiScreen::Pause);
        wrong_schema.schema = UI_SCHEMA_VERSION + 1;
        assert_eq!(
            map_ui_snapshot(&wrong_schema),
            Err(ClientMapError::UnsupportedUiSchema {
                found: UI_SCHEMA_VERSION + 1,
                expected: UI_SCHEMA_VERSION,
            })
        );
        assert_eq!(UI_SEMANTIC_VIEW_VERSION, 2);
    }

    #[test]
    fn geometry_animation_and_header_conversions_are_exact_and_checked() {
        assert_eq!(
            fixed_coord_to_display(FixedCoord::from_raw(0)).unwrap(),
            0.0
        );
        assert_eq!(
            fixed_coord_to_display(FixedCoord::from_raw(65_536)).unwrap(),
            1.0
        );
        assert_eq!(
            fixed_coord_to_display(FixedCoord::from_raw(-32_768)).unwrap(),
            -0.5
        );
        assert_eq!(
            fixed_coord_to_display(FixedCoord::from_raw(1)).unwrap(),
            1.0 / 65_536.0
        );
        assert!(
            fixed_coord_to_display(FixedCoord::from_raw(i32::MAX))
                .unwrap()
                .is_finite()
        );
        assert!(
            fixed_coord_to_display(FixedCoord::from_raw(i32::MIN))
                .unwrap()
                .is_finite()
        );

        let east = map_facing(Facing::EAST).unwrap();
        assert_approx(east.x, 1.0);
        assert_approx(east.y, 0.0);
        let diagonal = map_facing(Facing::from_cardinal(1).unwrap()).unwrap();
        assert_approx(diagonal.x, 46_341.0 / 65_536.0);
        assert_approx(diagonal.y, 46_341.0 / 65_536.0);
        assert_eq!(
            Facing::from_fixed_vector(0, 0),
            Err(FacingError::ZeroVector)
        );
        assert_eq!(
            Facing::from_fixed(FixedCoord::from_raw(65_536), FixedCoord::from_raw(65_536)),
            Err(FacingError::NotUnitLength)
        );

        let semantics = [
            (AnimSemantic::Idle, AnimSemanticView::Idle),
            (AnimSemantic::Move, AnimSemanticView::Move),
            (AnimSemantic::Attack, AnimSemanticView::Attack),
            (AnimSemantic::Cast, AnimSemanticView::Cast),
            (AnimSemantic::Hit, AnimSemanticView::Hit),
            (AnimSemantic::Death, AnimSemanticView::Death),
            (AnimSemantic::Dead, AnimSemanticView::Dead),
            (AnimSemantic::Spawn, AnimSemanticView::Spawn),
            (AnimSemantic::Interact, AnimSemanticView::Interact),
        ];
        for (source, expected) in semantics {
            assert_eq!(map_anim_semantic(source), expected);
        }
        let zero_anim =
            ClientAnimation::Known(AnimState::new(AnimSemantic::Attack, 2, 3, 4, Some(0)));
        assert_eq!(
            map_animation(&zero_anim, client_id(4, 2)),
            Err(ClientMapError::InvalidAnimationDuration {
                slot: 4,
                generation: 2,
            })
        );
        assert_eq!(
            map_animation(
                &ClientAnimation::Unavailable(AnimationUnavailable::HeroAnimationNotModelled),
                client_id(4, 2)
            ),
            Ok(ClientAnimationView::Unavailable(
                AnimationUnavailableView::HeroAnimationNotModelled
            ))
        );
        assert_eq!(
            map_animation(
                &ClientAnimation::Unavailable(
                    AnimationUnavailable::ActorModeDoesNotDistinguishIdleWalkOrStand
                ),
                client_id(4, 2)
            ),
            Ok(ClientAnimationView::Unavailable(
                AnimationUnavailableView::ActorModeDoesNotDistinguishIdleWalkOrStand
            ))
        );
        let empty_update = EntityUpdate::new(client_id(4, 2));
        assert_eq!(
            map_entity_update(&empty_update),
            Err(ClientMapError::EmptyEntityUpdate {
                slot: 4,
                generation: 2,
            })
        );

        let header = client_header(1, 0, 1, 0, None);
        let mapped = map_frame_header(&header, true).unwrap();
        assert_eq!(mapped.schema, PRESENTATION_VIEW_SCHEMA_VERSION);
        assert_eq!(mapped.base, None);
        assert_eq!(mapped.tick_duration, TickDurationView::CANONICAL_1_30);
        assert_eq!(map_tick(ClientTick::new(9)), Tick(9));

        let mut wrong_schema = header;
        wrong_schema.schema = 1;
        assert_eq!(
            map_frame_header(&wrong_schema, true),
            Err(ClientMapError::UnsupportedSourceFrameSchema {
                found: 1,
                expected: FRAME_SCHEMA_VERSION,
            })
        );
        let mut wrong_duration = header;
        wrong_duration.tick_duration = ClientTickDuration::new(2, 30);
        assert_eq!(
            map_frame_header(&wrong_duration, true),
            Err(ClientMapError::NonCanonicalSourceTickDuration {
                numerator: 2,
                denominator: 30,
            })
        );
        let mut invalid_duration = header;
        invalid_duration.tick_duration = ClientTickDuration::new(1, 0);
        assert_eq!(
            map_frame_header(&invalid_duration, true),
            Err(ClientMapError::InvalidSourceTickDuration {
                numerator: 1,
                denominator: 0,
            })
        );
        let mut keyframe_with_base = header;
        keyframe_with_base.base = Some(client_snap(1, 0, 1));
        assert_eq!(
            map_frame_header(&keyframe_with_base, true),
            Err(ClientMapError::KeyframeCarriedBase)
        );
        assert_eq!(
            map_frame_header(&header, false),
            Err(ClientMapError::DeltaMissingBase)
        );

        assert_eq!(
            map_cosmetic_event(&PresentationEvent::ScreenShake {
                strength: 2,
                duration_ticks: 0,
            }),
            Err(ClientMapError::InvalidCosmeticEvent {
                reason: "screen shake duration_ticks must be non-zero",
            })
        );
    }

    #[test]
    fn delta_maps_canonical_nested_updates_ui_semantics_and_base_chain() {
        let generation = ClientGenerationId::new(1);
        let first = client_entity(0, generation, 0);
        let second = client_entity(1, generation, 65_536);
        let third = client_entity(2, generation, 2 * 65_536);
        let keyframe_frame = seal_keyframe(
            31,
            1,
            1,
            0,
            Keyframe::new(
                vec![first, second, third],
                UiSnapshot::new(1, sample_hud(80)),
            ),
        );

        let mut spawn_entity = client_entity(3, generation, 8 * 65_536);
        spawn_entity.animation =
            ClientAnimation::Known(AnimState::new(AnimSemantic::Spawn, 4, 10, 2, Some(15)));

        let mut update_position_facing = EntityUpdate::new(client_id(0, 1));
        update_position_facing.position = Some(Position::from_raw(5 * 65_536, 65_536));
        update_position_facing.facing = Some(Facing::from_fixed_vector(-65_536, 0).unwrap());
        let mut update_animation = EntityUpdate::new(client_id(1, 1));
        update_animation.animation = Some(ClientAnimation::Known(AnimState::new(
            AnimSemantic::Attack,
            3,
            9,
            2,
            Some(12),
        )));

        let events = vec![
            PresentationEvent::Effect {
                visual: VisualId::new(21),
                variant: 5,
                position: Position::from_raw(4 * 65_536, -65_536),
            },
            PresentationEvent::Sound {
                sound: SoundId::new(7),
                variant: 3,
                position: None,
            },
            PresentationEvent::FloatingText {
                text: FloatingTextId::new(11),
                value: -42,
                position: Position::from_raw(65_536, 0),
            },
            PresentationEvent::ScreenShake {
                strength: 4,
                duration_ticks: 8,
            },
        ];
        let delta_frame = seal_delta(
            31,
            1,
            2,
            1,
            1,
            Delta {
                spawns: vec![spawn_entity],
                updates: vec![update_position_facing, update_animation],
                retired: vec![client_id(2, 1)],
                cosmetic_events: events,
                ui: Some(UiSnapshot::new(2, sample_hud(99))),
            },
        );

        let (source, state) = QueueSource::new(vec![keyframe_frame.clone()]);
        let mut adapter = ClientFrameAdapter::new(source);
        let shared = adapter.shared();
        let mut bridge = PresentationBridge::new();
        let keyframe_view = adapter.next_validated_frame().unwrap();
        assert_eq!(
            bridge.apply_frame(keyframe_view).unwrap(),
            FrameOutcome::AppliedKeyframe {
                lifecycle_reset: true,
                entity_count: 3,
            }
        );

        state.lock().unwrap().frames.push_back(delta_frame.clone());
        let delta_view = adapter.next_validated_frame().expect("delta maps");
        assert_eq!(delta_view.header.schema, PRESENTATION_VIEW_SCHEMA_VERSION);
        assert_eq!(
            delta_view.header.snapshot,
            SnapshotId::new(SessionId(31), GenerationId(1), 2)
        );
        assert_eq!(
            delta_view.header.base,
            Some(SnapshotId::new(SessionId(31), GenerationId(1), 1))
        );
        assert_eq!(delta_view.header.tick, Tick(1));
        assert_eq!(
            delta_view.header.tick_duration,
            TickDurationView::CANONICAL_1_30
        );
        assert_eq!(
            delta_view.payload_digest.as_bytes(),
            delta_frame.digest().as_bytes()
        );

        let PresentationPayloadView::Delta(delta) = delta_view.payload.clone() else {
            panic!("expected delta payload");
        };
        assert_eq!(delta.updates.len(), 2);
        assert_eq!(
            delta.updates[0].id,
            PresentationEntityId {
                slot: 0,
                generation: GenerationId(1),
            }
        );
        let update0_pos = delta.updates[0].position.unwrap();
        assert_approx(update0_pos.x, 5.0);
        assert_approx(update0_pos.y, 1.0);
        let update0_facing = delta.updates[0].facing.unwrap();
        assert_approx(update0_facing.x, -1.0);
        assert_eq!(delta.updates[0].animation, None);
        assert_eq!(delta.updates[0].appearance, None);
        assert_eq!(
            delta.updates[1].id,
            PresentationEntityId {
                slot: 1,
                generation: GenerationId(1),
            }
        );
        assert_eq!(delta.updates[1].position, None);
        assert_eq!(delta.updates[1].facing, None);
        assert_eq!(
            delta.updates[1].animation,
            Some(ClientAnimationView::Known(AnimStateView {
                semantic: AnimSemanticView::Attack,
                variant: 3,
                sequence: 9,
                elapsed_ticks: 2,
                duration_ticks: Some(12),
            }))
        );
        assert_eq!(delta.updates[1].appearance, None);
        assert_eq!(
            delta.spawns[0].id,
            PresentationEntityId {
                slot: 3,
                generation: GenerationId(1),
            }
        );
        assert_eq!(
            delta.retired,
            vec![PresentationEntityId {
                slot: 2,
                generation: GenerationId(1),
            }]
        );

        assert_eq!(
            delta.cosmetic_events,
            vec![
                CosmeticEventKind::Effect.token(),
                CosmeticEventKind::Sound.token(),
                CosmeticEventKind::FloatingText.token(),
                CosmeticEventKind::ScreenShake.token(),
            ]
        );
        assert_eq!(
            delta.cosmetic_event_payloads[0],
            CosmeticEventPayloadView::Effect {
                visual: VisualIdView(21),
                variant: 5,
                position: PositionView::new(4.0, -1.0),
            }
        );
        assert_eq!(
            delta.cosmetic_event_payloads[1],
            CosmeticEventPayloadView::Sound {
                sound: 7,
                variant: 3,
                position: None,
            }
        );
        assert_eq!(
            delta.cosmetic_event_payloads[2],
            CosmeticEventPayloadView::FloatingText {
                text: 11,
                value: -42,
                position: PositionView::new(1.0, 0.0),
            }
        );
        assert_eq!(
            delta.cosmetic_event_payloads[3],
            CosmeticEventPayloadView::ScreenShake {
                strength: 4,
                duration_ticks: 8,
            }
        );

        let ui = delta.ui.clone().expect("delta UI change");
        assert_eq!(ui.revision, 2);
        assert_eq!(ui.screen, UiScreenView::Present { screen_id: 2 });
        assert_eq!(
            ui.semantic,
            Some(UiScreenSemanticView::Hud(sample_hud_view(99)))
        );
        assert_eq!(
            bridge.apply_frame(delta_view).unwrap(),
            FrameOutcome::AppliedDelta {
                spawned: 1,
                updated: 2,
                retired: 1,
            }
        );
        assert_eq!(
            bridge.accepted_snapshot(),
            Some(SnapshotId::new(SessionId(31), GenerationId(1), 2))
        );
        assert_eq!(bridge.ui(), &ui);
        assert_eq!(
            bridge.last_cosmetic_events(),
            &[
                CosmeticEventKind::Effect.token(),
                CosmeticEventKind::Sound.token(),
                CosmeticEventKind::FloatingText.token(),
                CosmeticEventKind::ScreenShake.token(),
            ]
        );
        assert_eq!(bridge.last_cosmetic_event_payloads().len(), 4);
        assert_eq!(bridge.accepted_frame_count(), 2);

        // Replaying the exact accepted delta is idempotent and delivers no
        // cosmetic events or second bridge apply.
        assert_idempotent_delta_replay(&mut adapter, &mut bridge, &delta_frame, &state);
        let status = shared.snapshot();
        assert_eq!(status.stats.frames_pulled, 3);
        assert_eq!(status.stats.frames_delivered, 3);
        assert_eq!(status.stats.keyframes_applied, 1);
        assert_eq!(status.stats.deltas_applied, 1);
        assert_eq!(status.stats.idempotent_replays, 1);
        assert_eq!(status.stats.cursor_rejections, 0);
        assert_eq!(status.last_error, None);
    }

    #[test]
    fn unavailable_animation_maps_typed_and_delta_none_preserves_known_and_unavailable() {
        let generation = ClientGenerationId::new(1);
        let mut known_entity = client_entity(0, generation, 0);
        known_entity.animation =
            ClientAnimation::Known(AnimState::new(AnimSemantic::Idle, 0, 7, 0, Some(30)));
        let mut unavailable_hero = client_entity(1, generation, 65_536);
        unavailable_hero.animation =
            ClientAnimation::Unavailable(AnimationUnavailable::HeroAnimationNotModelled);
        let mut unavailable_actor = client_entity(2, generation, 2 * 65_536);
        unavailable_actor.animation = ClientAnimation::Unavailable(
            AnimationUnavailable::ActorModeDoesNotDistinguishIdleWalkOrStand,
        );
        let source_keyframe = seal_keyframe(
            51,
            1,
            1,
            0,
            Keyframe::new(
                vec![known_entity, unavailable_hero, unavailable_actor],
                UiSnapshot::new(1, sample_hud(80)),
            ),
        );
        let mut update_known = EntityUpdate::new(client_id(0, 1));
        update_known.position = Some(Position::from_raw(65_536, 0));
        let mut update_unavailable = EntityUpdate::new(client_id(1, 1));
        update_unavailable.facing = Some(Facing::from_fixed_vector(-65_536, 0).unwrap());
        let mut update_reason = EntityUpdate::new(client_id(2, 1));
        update_reason.animation = Some(ClientAnimation::Unavailable(
            AnimationUnavailable::HeroAnimationNotModelled,
        ));
        let source_delta = seal_delta(
            51,
            1,
            2,
            1,
            1,
            Delta {
                spawns: Vec::new(),
                updates: vec![update_known, update_unavailable, update_reason],
                retired: Vec::new(),
                cosmetic_events: Vec::new(),
                ui: None,
            },
        );

        let (source, state) = QueueSource::new(vec![source_keyframe]);
        let mut adapter = ClientFrameAdapter::new(source);
        let mut bridge = PresentationBridge::new();
        let keyframe_view = adapter.next_validated_frame().unwrap();
        let PresentationPayloadView::Keyframe(keyframe) = &keyframe_view.payload else {
            panic!("expected keyframe payload");
        };
        let known_view = ClientAnimationView::Known(AnimStateView {
            semantic: AnimSemanticView::Idle,
            variant: 0,
            sequence: 7,
            elapsed_ticks: 0,
            duration_ticks: Some(30),
        });
        let hero_unavailable =
            ClientAnimationView::Unavailable(AnimationUnavailableView::HeroAnimationNotModelled);
        let actor_unavailable = ClientAnimationView::Unavailable(
            AnimationUnavailableView::ActorModeDoesNotDistinguishIdleWalkOrStand,
        );
        assert_eq!(keyframe.entities[0].animation, known_view);
        assert_eq!(keyframe.entities[1].animation, hero_unavailable);
        assert_eq!(keyframe.entities[2].animation, actor_unavailable);
        assert_eq!(
            bridge.apply_frame(keyframe_view).unwrap(),
            FrameOutcome::AppliedKeyframe {
                lifecycle_reset: true,
                entity_count: 3,
            }
        );

        state.lock().unwrap().frames.push_back(source_delta.clone());
        let delta_view = adapter.next_validated_frame().expect("delta maps");
        let PresentationPayloadView::Delta(delta) = &delta_view.payload else {
            panic!("expected delta payload");
        };
        // `animation: None` stays `None` for both Known and Unavailable entities;
        // explicit unavailable is a real typed facet, never omitted to mean idle.
        assert_eq!(delta.updates[0].position, Some(PositionView::new(1.0, 0.0)));
        assert_eq!(delta.updates[0].animation, None);
        assert_eq!(delta.updates[1].animation, None);
        assert_eq!(delta.updates[2].animation, Some(hero_unavailable));
        assert_eq!(
            bridge.apply_frame(delta_view).unwrap(),
            FrameOutcome::AppliedDelta {
                spawned: 0,
                updated: 3,
                retired: 0,
            }
        );
        // Existing Known animation maps unchanged and None preserves it.
        let id0 = PresentationEntityId {
            slot: 0,
            generation: GenerationId(1),
        };
        let id1 = PresentationEntityId {
            slot: 1,
            generation: GenerationId(1),
        };
        let id2 = PresentationEntityId {
            slot: 2,
            generation: GenerationId(1),
        };
        assert_eq!(bridge.entity(id0).unwrap().animation(), known_view);
        assert_approx(bridge.entity(id0).unwrap().position().x, 1.0);
        // Unavailable remains exact and is never rewritten as Known idle.
        assert_eq!(bridge.entity(id1).unwrap().animation(), hero_unavailable);
        assert_eq!(bridge.entity(id2).unwrap().animation(), hero_unavailable);
        assert_ne!(
            bridge.entity(id1).unwrap().animation(),
            ClientAnimationView::Known(AnimStateView::idle(1))
        );
        assert_eq!(bridge.accepted_frame_count(), 2);
    }

    #[test]
    fn timed_attack_animation_maps_exact_and_delta_none_preserves_timed_state() {
        let generation = ClientGenerationId::new(1);
        let a1_state = ClientTimedAttackState::new(
            TimedAttackMode::A1,
            TimedAttackFrameRate::new(25, 1).unwrap(),
            10,
            7,
            9_000,
        )
        .unwrap();
        let a2_state = ClientTimedAttackState::new(
            TimedAttackMode::A2,
            TimedAttackFrameRate::new(25, 1).unwrap(),
            15,
            8,
            10_000,
        )
        .unwrap();
        let next_a2_state = ClientTimedAttackState::new(
            TimedAttackMode::A2,
            TimedAttackFrameRate::new(25, 1).unwrap(),
            15,
            8,
            11_000,
        )
        .unwrap();
        let mut timed_a1 = client_entity(0, generation, 0);
        timed_a1.animation = ClientAnimation::timed_attack(a1_state);
        let mut timed_a2 = client_entity(1, generation, 65_536);
        timed_a2.animation = ClientAnimation::timed_attack(a2_state);
        let source_keyframe = seal_keyframe(
            61,
            1,
            1,
            0,
            Keyframe::new(vec![timed_a1, timed_a2], UiSnapshot::new(1, sample_hud(80))),
        );
        let mut update_position = EntityUpdate::new(client_id(0, 1));
        update_position.position = Some(Position::from_raw(65_536, 0));
        let mut update_timed = EntityUpdate::new(client_id(1, 1));
        update_timed.animation = Some(ClientAnimation::timed_attack(next_a2_state));
        let source_delta = seal_delta(
            61,
            1,
            2,
            1,
            1,
            Delta {
                spawns: Vec::new(),
                updates: vec![update_position, update_timed],
                retired: Vec::new(),
                cosmetic_events: Vec::new(),
                ui: None,
            },
        );

        let a1_view = ClientAnimationView::TimedAttack(TimedAttackView {
            mode: TimedAttackModeView::A1,
            fps_numerator: 25,
            fps_denominator: 1,
            action_clock_units: 9_000,
            frame: 7,
            frames_per_direction: 10,
            event_frame: 7,
            event_fired: true,
        });
        let a2_view = ClientAnimationView::TimedAttack(TimedAttackView {
            mode: TimedAttackModeView::A2,
            fps_numerator: 25,
            fps_denominator: 1,
            action_clock_units: 10_000,
            frame: 8,
            frames_per_direction: 15,
            event_frame: 8,
            event_fired: true,
        });
        let next_a2_view = ClientAnimationView::TimedAttack(TimedAttackView {
            mode: TimedAttackModeView::A2,
            fps_numerator: 25,
            fps_denominator: 1,
            action_clock_units: 11_000,
            frame: 9,
            frames_per_direction: 15,
            event_frame: 8,
            event_fired: true,
        });
        assert_eq!(
            a1_view.timed_attack_state(),
            Some(TimedAttackView {
                mode: TimedAttackModeView::A1,
                fps_numerator: 25,
                fps_denominator: 1,
                action_clock_units: 9_000,
                frame: 7,
                frames_per_direction: 10,
                event_frame: 7,
                event_fired: true,
            })
        );
        assert!(a1_view.is_valid());
        assert!(a2_view.is_valid());
        assert!(next_a2_view.is_valid());
        assert_eq!(a1_view.sequence(), None);
        assert_eq!(a1_view.known_state(), None);
        assert_eq!(a1_view.unavailable_reason(), None);

        let (source, state) = QueueSource::new(vec![source_keyframe]);
        let mut adapter = ClientFrameAdapter::new(source);
        let mut bridge = PresentationBridge::new();
        let keyframe_view = adapter.next_validated_frame().unwrap();
        let PresentationPayloadView::Keyframe(keyframe) = &keyframe_view.payload else {
            panic!("expected keyframe payload");
        };
        assert_eq!(keyframe.entities[0].animation, a1_view);
        assert_eq!(keyframe.entities[1].animation, a2_view);
        assert_eq!(
            bridge.apply_frame(keyframe_view).unwrap(),
            FrameOutcome::AppliedKeyframe {
                lifecycle_reset: true,
                entity_count: 2,
            }
        );

        state.lock().unwrap().frames.push_back(source_delta);
        let delta_view = adapter.next_validated_frame().expect("timed delta maps");
        let PresentationPayloadView::Delta(delta) = &delta_view.payload else {
            panic!("expected delta payload");
        };
        // Position-only update leaves `animation: None` so the exact timed
        // state is preserved; an explicit timed facet is a real typed change.
        assert_eq!(delta.updates[0].position, Some(PositionView::new(1.0, 0.0)));
        assert_eq!(delta.updates[0].animation, None);
        assert_eq!(delta.updates[1].animation, Some(next_a2_view));
        assert_eq!(
            bridge.apply_frame(delta_view).unwrap(),
            FrameOutcome::AppliedDelta {
                spawned: 0,
                updated: 2,
                retired: 0,
            }
        );
        let id0 = PresentationEntityId {
            slot: 0,
            generation: GenerationId(1),
        };
        let id1 = PresentationEntityId {
            slot: 1,
            generation: GenerationId(1),
        };
        assert_approx(bridge.entity(id0).unwrap().position().x, 1.0);
        assert_eq!(bridge.entity(id0).unwrap().animation(), a1_view);
        assert_eq!(bridge.entity(id1).unwrap().animation(), next_a2_view);

        // Adapter-side conversion still validates canonical timed state
        // explicitly and returns a typed error rather than a mapped view.
        let invalid_state = ClientTimedAttackState {
            frame: 6,
            ..a1_state
        };
        assert_eq!(
            map_animation(
                &ClientAnimation::timed_attack(invalid_state),
                client_id(7, 2),
            ),
            Err(ClientMapError::InvalidTimedAttackAnimation {
                slot: 7,
                generation: 2,
                error: TimedAttackError::FrameMismatch {
                    found: 6,
                    expected: 7,
                },
            })
        );
        let mut out_of_range = a1_state;
        out_of_range.action_clock_units = i64::MAX;
        assert!(matches!(
            map_animation(
                &ClientAnimation::timed_attack(out_of_range),
                client_id(7, 2),
            ),
            Err(ClientMapError::InvalidTimedAttackAnimation {
                slot: 7,
                generation: 2,
                error: TimedAttackError::ActionClockOutOfRange { units: i64::MAX },
            })
        ));
    }

    #[test]
    fn timed_projectile_animation_maps_exact_and_delta_none_preserves_timed_state() {
        let generation = ClientGenerationId::new(1);
        let state = ClientTimedProjectileState::new(
            TimedProjectileSkill::ChargedBolt,
            48_723,
            4_000,
            82_320,
            4_000,
        )
        .unwrap();
        let next_state = ClientTimedProjectileState::new(
            TimedProjectileSkill::ChargedBolt,
            50_001,
            5_000,
            82_320,
            5_000,
        )
        .unwrap();
        let mut projectile = client_entity(0, generation, 0);
        projectile.animation = ClientAnimation::timed_projectile(state);
        let mut timed_projectile = client_entity(1, generation, 0);
        timed_projectile.animation = ClientAnimation::timed_projectile(state);
        let source_keyframe = seal_keyframe(
            61,
            1,
            1,
            0,
            Keyframe::new(
                vec![projectile, timed_projectile],
                UiSnapshot::new(1, sample_hud(80)),
            ),
        );
        let mut update_position = EntityUpdate::new(client_id(0, 1));
        update_position.position = Some(Position::from_raw(65_536, 0));
        let mut update_timed = EntityUpdate::new(client_id(1, 1));
        update_timed.animation = Some(ClientAnimation::timed_projectile(next_state));
        let source_delta = seal_delta(
            61,
            1,
            2,
            1,
            1,
            Delta {
                spawns: Vec::new(),
                updates: vec![update_position, update_timed],
                retired: Vec::new(),
                cosmetic_events: Vec::new(),
                ui: None,
            },
        );
        let view = ClientAnimationView::TimedProjectile(TimedProjectileView {
            skill: ProjectileSkillView::ChargedBolt,
            direction_turn: 48_723,
            absolute_clock_units: 4_000,
            lifetime_units: 82_320,
            elapsed_units: 4_000,
        });
        let next_view = ClientAnimationView::TimedProjectile(TimedProjectileView {
            skill: ProjectileSkillView::ChargedBolt,
            direction_turn: 50_001,
            absolute_clock_units: 5_000,
            lifetime_units: 82_320,
            elapsed_units: 5_000,
        });
        assert!(view.is_valid());
        assert!(next_view.is_valid());
        assert_eq!(view.sequence(), None);
        assert_eq!(view.known_state(), None);
        assert_eq!(view.unavailable_reason(), None);
        assert_eq!(view.timed_attack_state(), None);
        assert_eq!(
            view.timed_projectile_state(),
            Some(TimedProjectileView {
                skill: ProjectileSkillView::ChargedBolt,
                direction_turn: 48_723,
                absolute_clock_units: 4_000,
                lifetime_units: 82_320,
                elapsed_units: 4_000,
            })
        );
        let (source, state_store) = QueueSource::new(vec![source_keyframe]);
        let mut adapter = ClientFrameAdapter::new(source);
        let mut bridge = PresentationBridge::new();
        let keyframe_view = adapter.next_validated_frame().unwrap();
        let PresentationPayloadView::Keyframe(keyframe) = &keyframe_view.payload else {
            panic!("expected keyframe payload");
        };
        assert_eq!(keyframe.entities[0].animation, view);
        assert_eq!(keyframe.entities[1].animation, view);
        assert_eq!(
            bridge.apply_frame(keyframe_view).unwrap(),
            FrameOutcome::AppliedKeyframe {
                lifecycle_reset: true,
                entity_count: 2,
            }
        );
        state_store
            .lock()
            .unwrap()
            .frames
            .push_back(source_delta.clone());
        let delta_view = adapter
            .next_validated_frame()
            .expect("projectile delta maps");
        let PresentationPayloadView::Delta(delta) = &delta_view.payload else {
            panic!("expected delta payload");
        };
        assert_eq!(delta.updates[0].position, Some(PositionView::new(1.0, 0.0)));
        assert_eq!(delta.updates[0].animation, None);
        assert_eq!(delta.updates[1].animation, Some(next_view));
        assert_eq!(
            bridge.apply_frame(delta_view).unwrap(),
            FrameOutcome::AppliedDelta {
                spawned: 0,
                updated: 2,
                retired: 0,
            }
        );
        let id0 = PresentationEntityId {
            slot: 0,
            generation: GenerationId(1),
        };
        let id1 = PresentationEntityId {
            slot: 1,
            generation: GenerationId(1),
        };
        assert_approx(bridge.entity(id0).unwrap().position().x, 1.0);
        assert_eq!(bridge.entity(id0).unwrap().animation(), view);
        assert_eq!(bridge.entity(id1).unwrap().animation(), next_view);

        // Every closed skill maps exactly, preserving all timing fields.
        for (skill, skill_view) in [
            (
                TimedProjectileSkill::FireBolt,
                ProjectileSkillView::FireBolt,
            ),
            (
                TimedProjectileSkill::ChargedBolt,
                ProjectileSkillView::ChargedBolt,
            ),
            (TimedProjectileSkill::IceBolt, ProjectileSkillView::IceBolt),
        ] {
            let mapped_state =
                ClientTimedProjectileState::new(skill, 65_535, 30_000, 150_000, 1_000).unwrap();
            assert_eq!(
                map_animation(
                    &ClientAnimation::timed_projectile(mapped_state),
                    client_id(3, 4),
                ),
                Ok(ClientAnimationView::TimedProjectile(TimedProjectileView {
                    skill: skill_view,
                    direction_turn: 65_535,
                    absolute_clock_units: 30_000,
                    lifetime_units: 150_000,
                    elapsed_units: 1_000,
                }))
            );
        }

        // Adapter-side conversion validates canonical projectile timing and
        // returns a typed error instead of a mapped view.
        let invalid_state = ClientTimedProjectileState {
            skill: TimedProjectileSkill::FireBolt,
            direction_turn: 0,
            absolute_clock_units: 1_000,
            lifetime_units: 1_000,
            elapsed_units: 1_000,
        };
        assert_eq!(
            map_animation(
                &ClientAnimation::timed_projectile(invalid_state),
                client_id(7, 2),
            ),
            Err(ClientMapError::InvalidTimedProjectileAnimation {
                slot: 7,
                generation: 2,
                error: TimedProjectileError::ElapsedNotBeforeLifetime {
                    elapsed: 1_000,
                    lifetime: 1_000,
                },
            })
        );
        let zero_age = ClientTimedProjectileState {
            skill: TimedProjectileSkill::IceBolt,
            direction_turn: 0,
            absolute_clock_units: 1_000,
            lifetime_units: 150_000,
            elapsed_units: 0,
        };
        assert_eq!(
            map_animation(
                &ClientAnimation::timed_projectile(zero_age),
                client_id(8, 2),
            ),
            Err(ClientMapError::InvalidTimedProjectileAnimation {
                slot: 8,
                generation: 2,
                error: TimedProjectileError::ZeroElapsed { units: 0 },
            })
        );
    }

    fn assert_idempotent_delta_replay(
        adapter: &mut ClientFrameAdapter,
        bridge: &mut PresentationBridge,
        frame: &Arc<PublishedFrame>,
        state: &Arc<Mutex<QueueState>>,
    ) {
        state.lock().unwrap().frames.push_back(frame.clone());
        let replay = adapter.next_validated_frame().expect("replay maps");
        assert_eq!(replay.header.snapshot.seq, 2);
        assert_eq!(replay.payload_digest.as_bytes(), frame.digest().as_bytes());
        let PresentationPayloadView::Delta(replay_delta) = &replay.payload else {
            panic!("expected delta replay payload");
        };
        assert!(replay_delta.cosmetic_events.is_empty());
        assert!(replay_delta.cosmetic_event_payloads.is_empty());
        assert_eq!(
            bridge.apply_frame(replay).unwrap(),
            FrameOutcome::IdempotentReplay
        );
        assert_eq!(bridge.accepted_frame_count(), 2);
    }

    #[test]
    fn forged_frames_are_rejected_without_views_and_diagnostics_preserve_root_cause() {
        let generation = ClientGenerationId::new(1);
        let valid_keyframe = seal_keyframe(
            41,
            1,
            1,
            0,
            Keyframe::new(
                vec![client_entity(0, generation, 0)],
                UiSnapshot::new(1, sample_hud(50)),
            ),
        );
        let conflicting = seal_keyframe(
            41,
            1,
            1,
            0,
            Keyframe::new(
                vec![client_entity(0, generation, 123_456)],
                UiSnapshot::new(1, sample_hud(50)),
            ),
        );
        let forged_cases: Vec<(Arc<PublishedFrame>, CursorError)> = vec![
            (
                seal_keyframe(
                    42,
                    1,
                    2,
                    1,
                    Keyframe::new(
                        vec![client_entity(0, generation, 0)],
                        UiSnapshot::new(1, sample_hud(50)),
                    ),
                ),
                CursorError::WrongSession {
                    snapshot: client_snap(42, 1, 2),
                    active_session: ClientSessionId::new(41),
                },
            ),
            (
                seal_delta(
                    41,
                    1,
                    3,
                    2,
                    2,
                    Delta {
                        updates: vec![EntityUpdate {
                            position: Some(Position::from_raw(65_536, 0)),
                            ..EntityUpdate::new(client_id(0, 1))
                        }],
                        ..Delta::empty()
                    },
                ),
                CursorError::Protocol(ProtocolError::BaseNotAccepted {
                    base: client_snap(41, 1, 2),
                    accepted: client_snap(41, 1, 1),
                }),
            ),
            (
                seal_keyframe(
                    41,
                    1,
                    0,
                    1,
                    Keyframe::new(
                        vec![client_entity(0, generation, 0)],
                        UiSnapshot::new(1, sample_hud(50)),
                    ),
                ),
                CursorError::Protocol(ProtocolError::ZeroSequence {
                    snapshot: client_snap(41, 1, 0),
                }),
            ),
            (
                conflicting.clone(),
                CursorError::ConflictingReplay {
                    snapshot: client_snap(41, 1, 1),
                    expected: valid_keyframe.digest(),
                    actual: conflicting.digest(),
                },
            ),
            (
                Frame {
                    header: FrameHeader {
                        schema: FRAME_SCHEMA_VERSION,
                        snapshot: client_snap(41, 1, 2),
                        base: Some(client_snap(41, 1, 1)),
                        tick: ClientTick::new(1),
                        tick_duration: CANONICAL_TICK_DURATION,
                    },
                    body: FrameBody::Keyframe(Keyframe::new(
                        vec![client_entity(0, generation, 0)],
                        UiSnapshot::new(1, sample_hud(50)),
                    )),
                }
                .seal(),
                CursorError::Protocol(ProtocolError::KeyframeWithBase {
                    base: client_snap(41, 1, 1),
                }),
            ),
            (
                seal_delta(
                    41,
                    0,
                    2,
                    1,
                    1,
                    Delta {
                        updates: vec![EntityUpdate {
                            position: Some(Position::from_raw(65_536, 0)),
                            ..EntityUpdate::new(client_id(0, 0))
                        }],
                        ..Delta::empty()
                    },
                ),
                CursorError::StaleGeneration {
                    snapshot: client_snap(41, 0, 2),
                    accepted_generation: ClientGenerationId::new(1),
                },
            ),
            (
                Frame {
                    header: FrameHeader {
                        schema: FRAME_SCHEMA_VERSION,
                        snapshot: client_snap(41, 1, 2),
                        base: None,
                        tick: ClientTick::new(1),
                        tick_duration: CANONICAL_TICK_DURATION,
                    },
                    body: FrameBody::Delta(Delta::empty()),
                }
                .seal(),
                CursorError::Protocol(ProtocolError::DeltaWithoutBase),
            ),
        ];

        for (forged, expected_error) in forged_cases {
            let (source, state) = QueueSource::new(vec![valid_keyframe.clone()]);
            let mut adapter = ClientFrameAdapter::new(source);
            let shared = adapter.shared();
            let mut bridge = PresentationBridge::new();
            let accepted = adapter.next_validated_frame().unwrap();
            assert_eq!(
                bridge.apply_frame(accepted).unwrap(),
                FrameOutcome::AppliedKeyframe {
                    lifecycle_reset: true,
                    entity_count: 1,
                }
            );
            let accepted_snapshot = bridge.accepted_snapshot();
            let accepted_ui = bridge.ui().clone();
            let accepted_entities: Vec<_> = bridge.entities().cloned().collect();

            state.lock().unwrap().frames.push_back(forged);
            let result = adapter.next_validated_frame();
            assert!(
                result.is_none(),
                "forged frame must never yield a trusted view"
            );
            let status = shared.snapshot();
            assert_eq!(status.stats.frames_pulled, 2);
            assert_eq!(status.stats.frames_delivered, 1);
            assert_eq!(status.stats.keyframes_applied, 1);
            assert_eq!(status.stats.deltas_applied, 0);
            assert_eq!(status.stats.idempotent_replays, 0);
            assert_eq!(status.stats.cursor_rejections, 1);
            assert!(status.needs_keyframe);
            assert_eq!(
                status.last_error,
                Some(ClientAdapterError::Cursor(expected_error.clone()))
            );
            assert_eq!(
                status.latch_error,
                Some(ClientAdapterError::Cursor(expected_error))
            );
            assert_eq!(status.active_session, Some(SessionId(41)));
            assert_eq!(status.accepted_snapshot, accepted_snapshot);
            assert_eq!(status.fence_snapshot, accepted_snapshot);
            assert_eq!(status.last_ui, Some(accepted_ui.clone()));
            assert_eq!(status.stats.keyframe_requests_sent, 1);
            assert_eq!(
                status.last_recovery_advice,
                Some(KeyframeRecoveryAdvice::Unavailable)
            );
            assert_eq!(state.lock().unwrap().requests, 1);
            assert_eq!(bridge.accepted_snapshot(), accepted_snapshot);
            assert_eq!(bridge.ui(), &accepted_ui);
            assert_eq!(
                bridge.entities().cloned().collect::<Vec<_>>(),
                accepted_entities
            );
        }
    }

    #[test]
    fn recovery_request_is_sent_once_and_fresh_keyframe_clears_latch() {
        let generation = ClientGenerationId::new(1);
        let valid_keyframe = seal_keyframe(
            43,
            1,
            1,
            0,
            Keyframe::new(
                vec![client_entity(0, generation, 0)],
                UiSnapshot::new(1, sample_hud(50)),
            ),
        );
        let recovery_keyframe = seal_keyframe(
            43,
            1,
            2,
            1,
            Keyframe::new(
                vec![client_entity(0, generation, 5 * 65_536)],
                UiSnapshot::new(2, sample_hud(51)),
            ),
        );
        let forged = seal_keyframe(
            44,
            1,
            2,
            1,
            Keyframe::new(
                vec![client_entity(0, generation, 0)],
                UiSnapshot::new(1, sample_hud(50)),
            ),
        );
        let recovered = recovery_keyframe.clone();
        let (source, state) = QueueSource::with_recovery(
            vec![valid_keyframe, forged],
            KeyframeRecoveryAdvice::Scheduled,
            move || Some(recovered.clone()),
        );
        let mut adapter = ClientFrameAdapter::new(source);
        let shared = adapter.shared();

        assert_eq!(
            adapter.next_validated_frame().unwrap().header.snapshot.seq,
            1
        );
        assert!(adapter.next_validated_frame().is_none());
        assert_eq!(state.lock().unwrap().requests, 1);
        let latched = shared.snapshot();
        assert!(latched.needs_keyframe);
        assert_eq!(
            latched.last_error,
            Some(ClientAdapterError::Cursor(CursorError::WrongSession {
                snapshot: client_snap(44, 1, 2),
                active_session: ClientSessionId::new(43),
            }))
        );
        assert_eq!(
            latched.last_recovery_advice,
            Some(KeyframeRecoveryAdvice::Scheduled)
        );
        assert_eq!(latched.stats.frames_pulled, 2);
        assert_eq!(latched.stats.frames_delivered, 1);
        assert_eq!(latched.stats.cursor_rejections, 1);
        assert_eq!(latched.stats.keyframe_requests_sent, 1);

        let recovered_view = adapter
            .next_validated_frame()
            .expect("scheduled recovery keyframe maps");
        assert_eq!(recovered_view.header.snapshot.seq, 2);
        assert_eq!(recovered_view.header.base, None);
        assert_eq!(
            recovered_view.header.schema,
            PRESENTATION_VIEW_SCHEMA_VERSION
        );
        let after = shared.snapshot();
        assert!(!after.needs_keyframe);
        assert_eq!(after.latch_error, None);
        assert_eq!(after.last_error, latched.last_error);
        assert!(!after.recovery_request_outstanding);
        assert_eq!(after.last_recovery_advice, None);
        assert_eq!(after.stats.keyframes_applied, 2);
        assert_eq!(after.stats.idempotent_replays, 0);
        assert_eq!(after.stats.frames_delivered, 2);

        assert!(adapter.next_validated_frame().is_none());
        let idle = shared.snapshot();
        assert_eq!(idle.last_error, after.last_error);
        assert_eq!(idle.stats.cursor_rejections, 1);
        assert_eq!(idle.stats.frames_pulled, 3);
        assert_eq!(state.lock().unwrap().requests, 1);
    }

    #[test]
    fn stale_recovery_keyframe_and_unavailable_advice_do_not_spin_requests() {
        let generation = ClientGenerationId::new(1);
        let initial = seal_keyframe(
            51,
            1,
            1,
            0,
            Keyframe::new(
                vec![client_entity(0, generation, 0)],
                UiSnapshot::new(1, sample_hud(50)),
            ),
        );
        let delta = seal_delta(
            51,
            1,
            2,
            1,
            1,
            Delta {
                updates: vec![EntityUpdate {
                    position: Some(Position::from_raw(65_536, 0)),
                    ..EntityUpdate::new(client_id(0, 1))
                }],
                ..Delta::empty()
            },
        );
        let forged_gap = seal_delta(
            51,
            1,
            4,
            3,
            3,
            Delta {
                updates: vec![EntityUpdate {
                    position: Some(Position::from_raw(2 * 65_536, 0)),
                    ..EntityUpdate::new(client_id(0, 1))
                }],
                ..Delta::empty()
            },
        );
        let stale = initial.clone();
        let (source, state) = QueueSource::with_recovery(
            vec![initial, delta, forged_gap],
            KeyframeRecoveryAdvice::Scheduled,
            move || Some(stale.clone()),
        );
        let mut adapter = ClientFrameAdapter::new(source);
        let shared = adapter.shared();
        assert_eq!(
            adapter.next_validated_frame().unwrap().header.snapshot.seq,
            1
        );
        assert_eq!(
            adapter.next_validated_frame().unwrap().header.snapshot.seq,
            2
        );
        // Gap delta is rejected; source serves the remembered old keyframe once.
        assert!(adapter.next_validated_frame().is_none());
        assert_eq!(state.lock().unwrap().requests, 1);
        let latched = shared.snapshot();
        assert!(latched.needs_keyframe);
        assert_eq!(latched.stats.cursor_rejections, 1);
        assert_eq!(latched.stats.keyframe_requests_sent, 1);
        assert_eq!(latched.stats.keyframe_requests_coalesced, 0);
        assert_eq!(
            latched.last_error,
            Some(ClientAdapterError::Cursor(CursorError::Protocol(
                ProtocolError::BaseNotAccepted {
                    base: client_snap(51, 1, 3),
                    accepted: client_snap(51, 1, 2),
                }
            )))
        );

        // The stale keyframe is rejected as StaleFrame and the request is
        // coalesced; the source is never asked again in a loop.
        assert!(adapter.next_validated_frame().is_none());
        assert_eq!(state.lock().unwrap().requests, 1);
        let stale_status = shared.snapshot();
        assert!(stale_status.needs_keyframe);
        assert_eq!(stale_status.stats.cursor_rejections, 2);
        assert_eq!(stale_status.stats.keyframe_requests_sent, 1);
        assert_eq!(stale_status.stats.keyframe_requests_coalesced, 1);
        assert_eq!(
            stale_status.last_error,
            Some(ClientAdapterError::Cursor(CursorError::StaleFrame {
                snapshot: client_snap(51, 1, 1),
                accepted: client_snap(51, 1, 2),
            }))
        );
        assert_eq!(
            stale_status.latch_error,
            Some(ClientAdapterError::Cursor(CursorError::Protocol(
                ProtocolError::BaseNotAccepted {
                    base: client_snap(51, 1, 3),
                    accepted: client_snap(51, 1, 2),
                }
            )))
        );
        for _ in 0..3 {
            assert!(adapter.next_validated_frame().is_none());
        }
        let idle = shared.snapshot();
        assert_eq!(idle.stats.frames_pulled, 4);
        assert_eq!(idle.stats.frames_delivered, 2);
        assert_eq!(idle.stats.cursor_rejections, 2);
        assert_eq!(idle.stats.keyframe_requests_sent, 1);
        assert_eq!(
            idle.last_recovery_advice,
            Some(KeyframeRecoveryAdvice::Scheduled)
        );
        assert_eq!(idle.last_error, stale_status.last_error);

        // Unavailable recovery is typed and coalesced rather than spinning.
        let initial2 = seal_keyframe(
            52,
            1,
            1,
            0,
            Keyframe::new(
                vec![client_entity(0, generation, 0)],
                UiSnapshot::new(1, sample_hud(50)),
            ),
        );
        let forged2 = seal_keyframe(
            53,
            1,
            2,
            1,
            Keyframe::new(
                vec![client_entity(0, generation, 0)],
                UiSnapshot::new(1, sample_hud(50)),
            ),
        );
        let (source2, state2) = QueueSource::new(vec![initial2, forged2]);
        let mut adapter2 = ClientFrameAdapter::new(source2);
        let shared2 = adapter2.shared();
        adapter2.next_validated_frame().unwrap();
        assert!(adapter2.next_validated_frame().is_none());
        adapter2.request_keyframe();
        adapter2.request_keyframe();
        assert_eq!(state2.lock().unwrap().requests, 1);
        let coalesced = shared2.snapshot();
        assert!(coalesced.needs_keyframe);
        assert_eq!(coalesced.stats.keyframe_requests_sent, 1);
        assert_eq!(coalesced.stats.keyframe_requests_coalesced, 2);
        assert_eq!(
            coalesced.last_recovery_advice,
            Some(KeyframeRecoveryAdvice::Unavailable)
        );
    }

    #[test]
    fn idempotent_replay_does_not_duplicate_cosmetic_events() {
        let generation = ClientGenerationId::new(1);
        let events = vec![
            PresentationEvent::Effect {
                visual: VisualId::new(3),
                variant: 1,
                position: Position::from_raw(65_536, 0),
            },
            PresentationEvent::Sound {
                sound: SoundId::new(9),
                variant: 2,
                position: None,
            },
            PresentationEvent::FloatingText {
                text: FloatingTextId::new(4),
                value: 12,
                position: Position::from_raw(0, 0),
            },
        ];
        let keyframe = seal_keyframe(
            61,
            1,
            1,
            0,
            Keyframe::with_cosmetic_events(
                vec![client_entity(0, generation, 0)],
                UiSnapshot::new(1, sample_hud(50)),
                events,
            ),
        );
        let (source, state) = QueueSource::new(vec![keyframe.clone(), keyframe.clone()]);
        let mut adapter = ClientFrameAdapter::new(source);
        let shared = adapter.shared();
        let mut bridge = PresentationBridge::new();

        let first = adapter.next_validated_frame().unwrap();
        assert_eq!(
            bridge.apply_frame(first).unwrap(),
            FrameOutcome::AppliedKeyframe {
                lifecycle_reset: true,
                entity_count: 1,
            }
        );
        assert_eq!(
            bridge.last_cosmetic_events(),
            &[
                CosmeticEventKind::Effect.token(),
                CosmeticEventKind::Sound.token(),
                CosmeticEventKind::FloatingText.token(),
            ]
        );
        assert_eq!(bridge.last_cosmetic_event_payloads().len(), 3);
        assert_eq!(shared.snapshot().last_cosmetic_events.len(), 3);

        let replay = adapter.next_validated_frame().unwrap();
        assert_eq!(replay.header.snapshot.seq, 1);
        assert_eq!(
            replay.payload_digest.as_bytes(),
            keyframe.digest().as_bytes()
        );
        let PresentationPayloadView::Keyframe(replay_keyframe) = &replay.payload else {
            panic!("expected keyframe replay view");
        };
        assert!(replay_keyframe.cosmetic_events.is_empty());
        assert!(replay_keyframe.cosmetic_event_payloads.is_empty());
        assert_eq!(
            bridge.apply_frame(replay).unwrap(),
            FrameOutcome::IdempotentReplay
        );
        assert_eq!(bridge.accepted_frame_count(), 1);
        assert_eq!(bridge.last_cosmetic_events().len(), 3);
        assert_eq!(shared.snapshot().stats.idempotent_replays, 1);
        assert_eq!(shared.snapshot().stats.keyframes_applied, 1);
        assert!(shared.snapshot().last_cosmetic_events.is_empty());

        // Renderer-local keyframe recovery replay also delivers no events.
        bridge.request_fresh_keyframe();
        assert!(bridge.needs_keyframe());
        state.lock().unwrap().frames.push_back(keyframe);
        let recovery_view = adapter.next_validated_frame().unwrap();
        assert_eq!(
            bridge.apply_frame(recovery_view).unwrap(),
            FrameOutcome::AppliedKeyframe {
                lifecycle_reset: true,
                entity_count: 1,
            }
        );
        assert!(bridge.last_cosmetic_events().is_empty());
        assert!(bridge.last_cosmetic_event_payloads().is_empty());
        assert_eq!(shared.snapshot().stats.idempotent_replays, 2);
    }

    #[test]
    fn idle_queue_is_distinct_from_rejection_error() {
        let (source, _state) = QueueSource::new(Vec::new());
        let mut adapter = ClientFrameAdapter::new(source);
        let shared = adapter.shared();
        assert!(adapter.next_validated_frame().is_none());
        let status = shared.snapshot();
        assert!(status.needs_keyframe);
        assert_eq!(status.last_error, None);
        assert_eq!(status.latch_error, None);
        assert_eq!(status.stats.frames_pulled, 0);
        assert_eq!(status.stats.cursor_rejections, 0);
        assert_eq!(status.stats.mapping_errors, 0);
        assert_eq!(status.stats.keyframe_requests_sent, 0);

        let generation = ClientGenerationId::new(1);
        let valid = seal_keyframe(
            91,
            1,
            1,
            0,
            Keyframe::new(
                vec![client_entity(0, generation, 0)],
                UiSnapshot::new(1, sample_hud(50)),
            ),
        );
        let (source, _state) = QueueSource::new(vec![valid]);
        let mut adapter = ClientFrameAdapter::new(source);
        let shared = adapter.shared();
        assert!(adapter.next_validated_frame().is_some());
        assert!(adapter.next_validated_frame().is_none());
        let idle = shared.snapshot();
        assert!(!idle.needs_keyframe);
        assert_eq!(idle.last_error, None);
        assert_eq!(idle.stats.frames_pulled, 1);
        assert_eq!(idle.stats.frames_delivered, 1);
    }

    #[test]
    fn bounded_pressure_over_256_drains_periodically_without_losing_frames() {
        let session = ClientSessionId::new(71);
        let generation = ClientGenerationId::new(1);
        let mut publisher = FramePublisher::with_capacity(session, generation, 8).unwrap();
        let initial = publisher
            .publish_keyframe(
                ClientTick::new(0),
                Keyframe::new(
                    vec![client_entity(0, generation, 0)],
                    UiSnapshot::new(1, UiScreen::Pause),
                ),
            )
            .unwrap();
        let mut frames = vec![initial];
        for tick in 1..=300u64 {
            let delta = Delta {
                updates: vec![EntityUpdate {
                    position: Some(Position::from_raw((tick as i32) * 65_536, 0)),
                    ..EntityUpdate::new(client_id(0, 1))
                }],
                ..Delta::empty()
            };
            frames.push(
                publisher
                    .publish_delta(ClientTick::new(tick), delta)
                    .unwrap(),
            );
        }
        assert_eq!(frames.len(), 301);
        let mut queue = BoundedSealedFrameQueue::new(512).unwrap();
        for frame in frames {
            queue.push(frame).unwrap();
        }
        let adapter = ClientFrameAdapter::new(queue);
        let shared = adapter.shared();
        let mut harness = AdapterHarness::from_adapter(adapter);

        harness.update();
        let after_first = shared.snapshot();
        assert_eq!(after_first.stats.frames_pulled, 256);
        assert_eq!(after_first.stats.frames_delivered, 256);
        assert_eq!(after_first.stats.cursor_rejections, 0);
        assert_eq!(after_first.stats.mapping_errors, 0);
        assert_eq!(after_first.stats.idempotent_replays, 0);
        assert_eq!(
            after_first.stats.keyframes_applied + after_first.stats.deltas_applied,
            256
        );
        assert_eq!(harness.bridge().accepted_snapshot().unwrap().seq, 256);

        harness.update();
        let after_second = shared.snapshot();
        assert_eq!(after_second.stats.frames_pulled, 301);
        assert_eq!(after_second.stats.frames_delivered, 301);
        assert_eq!(after_second.stats.cursor_rejections, 0);
        assert_eq!(after_second.stats.mapping_errors, 0);
        assert_eq!(
            after_second.stats.keyframes_applied + after_second.stats.deltas_applied,
            301
        );
        assert!(after_second.stats.keyframes_applied > 1);
        assert!(after_second.stats.deltas_applied > 0);
        assert!(!after_second.needs_keyframe);
        assert_eq!(harness.bridge().accepted_snapshot().unwrap().seq, 301);
        assert_eq!(harness.bridge().accepted_tick(), Some(Tick(300)));
        let entity = harness
            .bridge()
            .entity(PresentationEntityId {
                slot: 0,
                generation: GenerationId(1),
            })
            .unwrap();
        assert_approx(entity.position().x, 300.0);

        harness.update();
        let idle = shared.snapshot();
        assert_eq!(idle.stats, after_second.stats);
        assert_eq!(idle.last_error, None);
        assert_eq!(idle.stats.keyframe_requests_sent, 0);
    }

    struct PressureInner {
        queue: VecDeque<Arc<PublishedFrame>>,
        capacity: usize,
        dropped_oldest: usize,
        discarded_on_recovery: usize,
        requests: usize,
        publisher: FramePublisher,
        tick: ClientTick,
    }

    impl PressureInner {
        fn push_latest(&mut self, frame: Arc<PublishedFrame>) {
            if self.queue.len() >= self.capacity {
                self.queue.pop_front();
                self.dropped_oldest += 1;
            }
            self.queue.push_back(frame);
        }
    }

    struct PressureSource {
        inner: Arc<Mutex<PressureInner>>,
    }

    impl SealedFrameSource for PressureSource {
        fn next_sealed_frame(&mut self) -> Option<Arc<PublishedFrame>> {
            self.inner.lock().unwrap().queue.pop_front()
        }

        fn request_keyframe(&mut self) -> KeyframeRecoveryAdvice {
            let mut inner = self.inner.lock().unwrap();
            inner.requests += 1;
            let tick = inner.tick;
            match inner.publisher.fresh_recovery_keyframe(tick) {
                Ok(frame) => {
                    inner.discarded_on_recovery += inner.queue.len();
                    inner.queue.clear();
                    inner.queue.push_back(frame);
                    KeyframeRecoveryAdvice::Scheduled
                }
                Err(_) => KeyframeRecoveryAdvice::Unavailable,
            }
        }
    }

    #[test]
    fn bounded_pressure_lag_eviction_recovers_with_fresh_keyframe_and_retains_slot_history() {
        let session = ClientSessionId::new(72);
        let generation = ClientGenerationId::new(1);
        let mut publisher = FramePublisher::with_capacity(session, generation, 8).unwrap();
        let initial = publisher
            .publish_keyframe(
                ClientTick::new(0),
                Keyframe::new(
                    vec![client_entity(0, generation, 0)],
                    UiSnapshot::new(1, sample_hud(50)),
                ),
            )
            .unwrap();
        let inner = Arc::new(Mutex::new(PressureInner {
            queue: VecDeque::from(vec![initial]),
            capacity: 8,
            dropped_oldest: 0,
            discarded_on_recovery: 0,
            requests: 0,
            publisher,
            tick: ClientTick::new(0),
        }));
        let adapter = ClientFrameAdapter::new(PressureSource {
            inner: inner.clone(),
        });
        let shared = adapter.shared();
        let mut harness = AdapterHarness::from_adapter(adapter);

        harness.update();
        assert_eq!(harness.bridge().accepted_snapshot().unwrap().seq, 1);
        assert_eq!(harness.bridge().entity_count(), 1);
        assert_eq!(shared.snapshot().stats.keyframes_applied, 1);

        {
            let mut inner = inner.lock().unwrap();
            let frame1 = inner
                .publisher
                .publish_delta(
                    ClientTick::new(1),
                    Delta {
                        spawns: vec![client_entity(1, generation, 65_536)],
                        retired: vec![client_id(0, 1)],
                        cosmetic_events: vec![PresentationEvent::Sound {
                            sound: SoundId::new(3),
                            variant: 0,
                            position: None,
                        }],
                        ui: Some(UiSnapshot::new(2, sample_hud(49))),
                        ..Delta::empty()
                    },
                )
                .unwrap();
            inner.tick = ClientTick::new(1);
            inner.push_latest(frame1);
            for tick in 2..=300u64 {
                let frame = inner
                    .publisher
                    .publish_delta(
                        ClientTick::new(tick),
                        Delta {
                            updates: vec![EntityUpdate {
                                position: Some(Position::from_raw((tick as i32) * 65_536, 0)),
                                ..EntityUpdate::new(client_id(1, 1))
                            }],
                            ..Delta::empty()
                        },
                    )
                    .unwrap();
                inner.tick = ClientTick::new(tick);
                inner.push_latest(frame);
            }
            assert_eq!(inner.tick.get(), 300);
            assert_eq!(inner.dropped_oldest, 292);
            assert_eq!(inner.queue.len(), 8);
            assert!(inner.queue.front().unwrap().snapshot().seq > 1);
        }

        // Update 2 pulls the oldest retained frame (base expired), rejects it,
        // latches, and requests one fresh producer keyframe.
        harness.update();
        {
            let inner = inner.lock().unwrap();
            assert_eq!(inner.requests, 1);
            assert_eq!(inner.queue.len(), 1);
            assert_eq!(
                inner.discarded_on_recovery, 7,
                "one stale frame was pulled before the other seven were dropped on recovery"
            );
            assert!(inner.queue.front().unwrap().is_keyframe());
            assert_eq!(inner.queue.front().unwrap().snapshot().seq, 302);
        }
        let after_reject = shared.snapshot();
        assert!(after_reject.needs_keyframe);
        assert_eq!(after_reject.stats.frames_pulled, 2);
        assert_eq!(after_reject.stats.frames_delivered, 1);
        assert_eq!(after_reject.stats.cursor_rejections, 1);
        assert_eq!(after_reject.stats.keyframe_requests_sent, 1);
        assert_eq!(after_reject.stats.keyframe_requests_coalesced, 0);
        assert_eq!(
            after_reject.last_recovery_advice,
            Some(KeyframeRecoveryAdvice::Scheduled)
        );
        assert!(after_reject.last_error.is_some());
        assert_eq!(harness.bridge().accepted_snapshot().unwrap().seq, 1);

        // Update 3 accepts the fresh recovery keyframe at tick 300 with current
        // live slot 1, retired slot 0 and no replayed cosmetic events.
        harness.update();
        let recovered = shared.snapshot();
        assert!(!recovered.needs_keyframe);
        assert_eq!(recovered.latch_error, None);
        assert!(recovered.last_error.is_some());
        assert_eq!(recovered.stats.frames_pulled, 3);
        assert_eq!(recovered.stats.frames_delivered, 2);
        assert_eq!(recovered.stats.keyframes_applied, 2);
        assert_eq!(recovered.stats.deltas_applied, 0);
        assert_eq!(recovered.stats.idempotent_replays, 0);
        assert_eq!(recovered.stats.cursor_rejections, 1);
        assert_eq!(recovered.stats.keyframe_requests_sent, 1);
        assert!(!recovered.recovery_request_outstanding);
        assert_eq!(recovered.last_recovery_advice, None);
        assert!(!harness.bridge().needs_keyframe());
        assert_eq!(harness.bridge().accepted_snapshot().unwrap().seq, 302);
        assert_eq!(harness.bridge().accepted_tick(), Some(Tick(300)));
        assert_eq!(harness.bridge().entity_count(), 1);
        assert!(
            harness
                .bridge()
                .entity(PresentationEntityId {
                    slot: 1,
                    generation: GenerationId(1),
                })
                .is_some()
        );
        assert!(
            harness
                .bridge()
                .entity(PresentationEntityId {
                    slot: 0,
                    generation: GenerationId(1),
                })
                .is_none()
        );
        assert_eq!(
            harness.bridge().ui().semantic,
            Some(UiScreenSemanticView::Hud(sample_hud_view(49)))
        );
        assert!(harness.bridge().last_cosmetic_events().is_empty());

        harness.update();
        assert_eq!(shared.snapshot().stats, recovered.stats);
        assert_eq!(inner.lock().unwrap().requests, 1);

        // Retired slot history survived recovery: a forged keyframe resurrecting
        // retired slot 0 is rejected by the client cursor.
        let resurrect = Frame {
            header: client_header(72, 1, 303, 300, None),
            body: FrameBody::Keyframe(Keyframe::new(
                vec![client_entity(0, generation, 0)],
                UiSnapshot::new(2, sample_hud(49)),
            )),
        }
        .seal();
        inner.lock().unwrap().queue.push_back(resurrect);
        harness.update();
        let rejected = shared.snapshot();
        assert!(rejected.needs_keyframe);
        assert_eq!(
            rejected.last_error,
            Some(ClientAdapterError::Cursor(CursorError::Protocol(
                ProtocolError::RetiredSlotResurrected { slot: 0 }
            )))
        );
        assert_eq!(rejected.stats.cursor_rejections, 2);
        assert_eq!(rejected.stats.frames_delivered, 2);
        assert_eq!(inner.lock().unwrap().requests, 2);
        assert_eq!(harness.bridge().accepted_snapshot().unwrap().seq, 302);
    }

    #[test]
    fn bounded_sealed_queue_rejects_overflow_and_bad_capacity_without_growth() {
        assert_eq!(
            BoundedSealedFrameQueue::new(0).unwrap_err(),
            SealedQueueError::InvalidCapacity {
                requested: 0,
                max: MAX_SEALED_QUEUE_CAPACITY,
            }
        );
        assert_eq!(
            BoundedSealedFrameQueue::new(MAX_SEALED_QUEUE_CAPACITY + 1).unwrap_err(),
            SealedQueueError::InvalidCapacity {
                requested: MAX_SEALED_QUEUE_CAPACITY + 1,
                max: MAX_SEALED_QUEUE_CAPACITY,
            }
        );
        let generation = ClientGenerationId::new(1);
        let frame = seal_keyframe(
            100,
            1,
            1,
            0,
            Keyframe::new(
                vec![client_entity(0, generation, 0)],
                UiSnapshot::new(1, sample_hud(50)),
            ),
        );
        let mut queue = BoundedSealedFrameQueue::new(1).unwrap();
        assert!(queue.is_empty());
        queue.push(frame.clone()).unwrap();
        assert_eq!(queue.len(), 1);
        assert_eq!(
            queue.push(frame).unwrap_err(),
            SealedQueueError::Full { capacity: 1 }
        );
        assert_eq!(queue.len(), 1);
        assert!(queue.pop().is_some());
        assert!(queue.is_empty());
    }

    #[test]
    fn adapter_reset_and_resume_entrypoints_preserve_session_fences() {
        let generation = ClientGenerationId::new(1);
        let frame = seal_keyframe(
            111,
            1,
            1,
            0,
            Keyframe::new(
                vec![client_entity(0, generation, 0)],
                UiSnapshot::new(1, sample_hud(50)),
            ),
        );
        let (source, state) = QueueSource::new(vec![frame.clone()]);
        let mut adapter = ClientFrameAdapter::new(source);
        let shared = adapter.shared();
        assert_eq!(adapter.bind_session(ClientSessionId::new(111)), Ok(()));
        assert_eq!(
            adapter.bind_session(ClientSessionId::new(222)),
            Err(CursorError::SessionAlreadyBound {
                active: ClientSessionId::new(111),
                requested: ClientSessionId::new(222),
            })
        );
        assert_eq!(shared.snapshot().active_session, Some(SessionId(111)));
        assert!(adapter.next_validated_frame().is_some());
        // Trigger a rejection episode, then renderer-local invalidation starts
        // a fresh latch episode while keeping last_error history.
        state.lock().unwrap().frames.push_back(seal_keyframe(
            111,
            1,
            0,
            0,
            Keyframe::new(
                vec![client_entity(0, generation, 0)],
                UiSnapshot::new(1, sample_hud(50)),
            ),
        ));
        assert!(adapter.next_validated_frame().is_none());
        assert!(shared.snapshot().latch_error.is_some());
        adapter.invalidate_local();
        let invalidated = shared.snapshot();
        assert!(invalidated.needs_keyframe);
        assert_eq!(invalidated.latch_error, None);
        assert!(invalidated.last_error.is_some());
        assert_eq!(invalidated.accepted_snapshot, None);
        assert_eq!(
            invalidated.fence_snapshot,
            Some(SnapshotId::new(SessionId(111), GenerationId(1), 1))
        );
        adapter.reset_session(ClientSessionId::new(222));
        let reset = shared.snapshot();
        assert_eq!(reset.active_session, Some(SessionId(222)));
        assert_eq!(reset.accepted_snapshot, None);
        assert_eq!(reset.fence_snapshot, None);
        assert!(reset.needs_keyframe);
        assert_eq!(reset.last_error, None);
        // Frame from old session cannot apply after explicit reset.
        state.lock().unwrap().frames.push_back(frame);
        assert!(adapter.next_validated_frame().is_none());
        assert!(shared.snapshot().needs_keyframe);
        assert!(matches!(
            shared.snapshot().last_error,
            Some(ClientAdapterError::Cursor(CursorError::WrongSession { .. }))
        ));
    }

    #[test]
    fn public_wiring_types_are_reachable_and_checkpoint_helpers_compile() {
        let _: fn(&UiScreenView) -> Result<UiScreenClass, UnknownUiScreenId> =
            decode_ui_screen_class;
        let _: fn(UiTextId) -> UiTextIdView = canonical_ui_text_id;
        let _: fn(ClientTick) -> Tick = map_tick;
        let _checkpoint_type: Option<PresentationResumeCheckpoint<u64>> = None;
        let _projection_type: Option<ProjectedEntity> = None;
        fn _assert_view_trait_bound<T: PresentationFrameCursor + Send + Sync>() {}
        _assert_view_trait_bound::<ClientFrameAdapter>();
        fn _assert_source_bound<T: SealedFrameSource + Send + Sync>() {}
        _assert_source_bound::<BoundedSealedFrameQueue>();
        let _ = (
            UI_SEMANTIC_VIEW_VERSION,
            DEFAULT_SEALED_QUEUE_CAPACITY,
            MAX_SEALED_QUEUE_CAPACITY,
        );
    }

    impl AdapterHarness {
        fn request_fresh_keyframe(&mut self) {
            self.app
                .world_mut()
                .resource_mut::<PresentationBridge>()
                .request_fresh_keyframe();
        }
    }

    #[test]
    fn read_only_projection_pipeline_renders_through_adapter_and_plugin() {
        struct ReadOnlyView {
            entities: Vec<(u64, ProjectedEntity)>,
            ui: UiSnapshot,
            events: Vec<PresentationEvent>,
        }
        impl ReadOnlyProjectionView for ReadOnlyView {
            type Key = u64;
            fn visit_entities(&self, visit: &mut dyn FnMut(Self::Key, ProjectedEntity)) {
                for (key, entity) in &self.entities {
                    visit(*key, *entity);
                }
            }
            fn ui_snapshot(&self) -> UiSnapshot {
                self.ui.clone()
            }
            fn visit_cosmetic_events(&self, visit: &mut dyn FnMut(PresentationEvent)) {
                for event in &self.events {
                    visit(event.clone());
                }
            }
        }

        let session = ClientSessionId::new(110);
        let generation = ClientGenerationId::new(1);
        let mut projection = ProjectionAdapter::<u64>::new(generation);
        let mut publisher = FramePublisher::with_capacity(session, generation, 8).unwrap();
        let mut view = ReadOnlyView {
            entities: vec![(
                10,
                ProjectedEntity {
                    visual: VisualId::new(4),
                    variant: 1,
                    position: Position::from_raw(3 * 65_536, 4 * 65_536),
                    facing: Facing::from_cardinal(1).unwrap(),
                    animation: ClientAnimation::Known(AnimState::new(
                        AnimSemantic::Move,
                        2,
                        5,
                        1,
                        Some(20),
                    )),
                },
            )],
            ui: UiSnapshot::new(1, sample_hud(10)),
            events: Vec::new(),
        };
        let keyframe = projection
            .reconcile_and_publish(&mut publisher, ClientTick::new(0), &view)
            .unwrap();
        let (source, state) = QueueSource::new(vec![keyframe]);
        let adapter = ClientFrameAdapter::new(source);
        let shared = adapter.shared();
        let mut harness = AdapterHarness::from_adapter(adapter);

        harness.update();
        let entity_id = PresentationEntityId {
            slot: 0,
            generation: GenerationId(1),
        };
        let state_entity = harness.bridge().entity(entity_id).unwrap();
        assert_approx(state_entity.position().x, 3.0);
        assert_approx(state_entity.position().y, 4.0);
        assert_approx(state_entity.facing().x, 46_341.0 / 65_536.0);
        assert_eq!(
            state_entity
                .animation()
                .known_state()
                .expect("known Move animation")
                .semantic,
            AnimSemanticView::Move
        );
        assert_eq!(state_entity.appearance().visual, VisualIdView(4));
        assert_eq!(state_entity.appearance().variant, 1);
        assert_eq!(
            harness.bridge().ui().semantic,
            Some(UiScreenSemanticView::Hud(sample_hud_view(10)))
        );

        view.entities[0].1.position = Position::from_raw(5 * 65_536, 0);
        view.ui = UiSnapshot::new(2, sample_hud(9));
        view.events = vec![
            PresentationEvent::Sound {
                sound: SoundId::new(1),
                variant: 0,
                position: None,
            },
            PresentationEvent::Effect {
                visual: VisualId::new(8),
                variant: 3,
                position: Position::from_raw(5 * 65_536, 0),
            },
        ];
        let delta = projection
            .reconcile_and_publish(&mut publisher, ClientTick::new(1), &view)
            .unwrap();
        state.lock().unwrap().frames.push_back(delta);
        harness.update();
        let moved = harness.bridge().entity(entity_id).unwrap();
        assert_approx(moved.position().x, 5.0);
        assert_eq!(
            harness.bridge().ui().semantic,
            Some(UiScreenSemanticView::Hud(sample_hud_view(9)))
        );
        assert_eq!(
            harness.bridge().last_cosmetic_events(),
            &[
                CosmeticEventKind::Sound.token(),
                CosmeticEventKind::Effect.token(),
            ]
        );
        assert_eq!(
            harness.bridge().last_cosmetic_event_payloads(),
            &[
                CosmeticEventPayloadView::Sound {
                    sound: 1,
                    variant: 0,
                    position: None,
                },
                CosmeticEventPayloadView::Effect {
                    visual: VisualIdView(8),
                    variant: 3,
                    position: PositionView::new(5.0, 0.0),
                },
            ]
        );
        let status = shared.snapshot();
        assert_eq!(status.stats.keyframes_applied, 1);
        assert_eq!(status.stats.deltas_applied, 1);
        assert_eq!(status.stats.cursor_rejections, 0);
        assert_eq!(status.stats.mapping_errors, 0);
        assert_eq!(status.last_error, None);
    }

    #[test]
    fn renderer_keyframe_request_routes_once_and_clears_on_recovery() {
        let generation = ClientGenerationId::new(1);
        let initial = seal_keyframe(
            120,
            1,
            1,
            0,
            Keyframe::new(
                vec![client_entity(0, generation, 0)],
                UiSnapshot::new(1, sample_hud(50)),
            ),
        );
        let fresh = seal_keyframe(
            120,
            1,
            2,
            1,
            Keyframe::new(
                vec![client_entity(0, generation, 3 * 65_536)],
                UiSnapshot::new(1, sample_hud(50)),
            ),
        );
        let (source, state) = QueueSource::new(vec![initial]);
        let adapter = ClientFrameAdapter::new(source);
        let shared = adapter.shared();
        let mut harness = AdapterHarness::from_adapter(adapter);
        harness.update();
        assert_eq!(harness.bridge().accepted_snapshot().unwrap().seq, 1);

        harness.request_fresh_keyframe();
        assert!(harness.bridge().needs_keyframe());
        harness.update();
        let requested = shared.snapshot();
        assert!(requested.needs_keyframe);
        assert_eq!(requested.stats.keyframe_requests_sent, 1);
        assert_eq!(
            requested.last_recovery_advice,
            Some(KeyframeRecoveryAdvice::Unavailable)
        );
        assert_eq!(state.lock().unwrap().requests, 1);
        // Idle updates do not spin additional source requests.
        harness.update();
        harness.update();
        assert_eq!(state.lock().unwrap().requests, 1);
        assert_eq!(shared.snapshot().stats.keyframe_requests_coalesced, 0);

        state.lock().unwrap().frames.push_back(fresh);
        harness.update();
        assert!(!harness.bridge().needs_keyframe());
        let recovered = shared.snapshot();
        assert!(!recovered.needs_keyframe);
        assert_eq!(recovered.stats.keyframes_applied, 2);
        assert_eq!(recovered.stats.keyframe_requests_sent, 1);
        assert!(!recovered.recovery_request_outstanding);
        assert_eq!(recovered.last_recovery_advice, None);
        assert_eq!(harness.bridge().accepted_snapshot().unwrap().seq, 2);
        assert_eq!(state.lock().unwrap().requests, 1);
    }

    // Keep the imported projection contracts referenced without constructing a
    // second simulation path in this adapter crate.
    #[allow(dead_code)]
    fn _compile_only_read_only_projection_bound<V: ReadOnlyProjectionView>() {}
}
