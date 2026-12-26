//! Stable renderer-facing view of accepted client-api presentation frames.
//!
//! `d2s-client-api` owns validation of the authoritative wire protocol. Until
//! its per-tick validated cursor is available to this crate, the display bridge
//! consumes this small, renderer-local view through [`super::PresentationFrameCursor`].
//! The view deliberately defines its own schema constant and semantic types so
//! no cross-crate constant has to move when the client-api protocol evolves:
//! an adapter in the host/client-api layer maps an already-validated,
//! self-contained keyframe or delta into these values (including the verified
//! whole-payload SHA-256 digest).
//!
//! There is no command, authoritative input or simulation reference in this
//! module. Renderer state is presentation-only and never written back.

/// Version checked by [`super::PresentationBridge`] for this stable view.
///
/// This is intentionally local to `d2s-bevy`; it is not the `d2s-client-api`
/// wire schema constant. A host adapter translates validated client-api frames
/// into this view.
pub const PRESENTATION_VIEW_SCHEMA_VERSION: u16 = 1;

/// Session identity used by the presentation lifecycle.
///
/// A fresh game/load changes this. It is lifecycle metadata only, never a
/// command identity or renderer handle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SessionId(pub u64);

/// Presentation generation identity.
///
/// Authoritative generation transitions are controller-owned. The renderer
/// only observes them, plus its own local recovery epoch, and never increments
/// a generation or changes command acceptance.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GenerationId(pub u32);

/// Stable presentation entity identity (slot + generation).
///
/// Slots are never converted into Bevy handles or pointer addresses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PresentationEntityId {
    /// Monotonic presentation slot within a generation.
    pub slot: u32,
    /// Generation that owns this slot.
    pub generation: GenerationId,
}

/// Snapshot identity including its strict per-generation sequence number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SnapshotId {
    /// Session of the snapshot.
    pub session: SessionId,
    /// Presentation generation of the snapshot.
    pub generation: GenerationId,
    /// Sequence number starting at 1 for each generation.
    pub seq: u64,
}

impl SnapshotId {
    /// Constructs a snapshot identity.
    pub const fn new(session: SessionId, generation: GenerationId, seq: u64) -> Self {
        Self {
            session,
            generation,
            seq,
        }
    }
}

/// Post-step simulation tick boundary carried by a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Tick(pub u64);

/// Exact rational authoritative tick duration in seconds.
///
/// The protocol pins `TICK = 1/30` (30 Hz). This view keeps the exact rational
/// (`numerator / denominator`) instead of converting it to a lossy
/// [`std::time::Duration`] or floating-point constant. Presentation
/// interpolation converts the rational to `f64` only when computing its
/// display alpha; accepted state preserves the exact canonical value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TickDurationView {
    /// Rational numerator in seconds.
    pub numerator: u64,
    /// Rational denominator; never zero for a valid duration.
    pub denominator: u64,
}

impl TickDurationView {
    /// Canonical authoritative tick duration: exactly `1/30` second.
    pub const CANONICAL_1_30: Self = Self {
        numerator: 1,
        denominator: 30,
    };

    /// Constructs an exact rational tick duration.
    pub const fn new(numerator: u64, denominator: u64) -> Self {
        Self {
            numerator,
            denominator,
        }
    }

    /// Whether the fraction is mathematically well-formed and positive.
    pub const fn is_well_formed(self) -> bool {
        self.numerator > 0 && self.denominator > 0
    }

    /// Converts the exact rational to seconds without a lossy `Duration` step.
    pub fn as_seconds_f64(self) -> f64 {
        self.numerator as f64 / self.denominator as f64
    }
}

/// Whole-payload SHA-256 digest verified by the `d2s-client-api` adapter.
///
/// The bridge does **not** hash the renderer view or accept arbitrary caller
/// bytes as a fingerprint. The only constructor is the explicit client-api
/// adapter boundary: the caller MUST pass the already-verified whole-structured
/// SHA-256 digest computed by `d2s-client-api` over the canonical schema
/// version plus the structured snapshot fields (keyframe entities/UI or delta
/// spawns/updates/retired/cosmetic events/UI). The bridge only compares this
/// verified digest for idempotent replay and conflicting duplicate identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct VerifiedPayloadDigest([u8; 32]);

impl VerifiedPayloadDigest {
    /// Wraps a digest verified by the `d2s-client-api` validated frame adapter.
    ///
    /// Do not pass arbitrary bytes or a bare snapshot ID. See the type-level
    /// contract above for the exact SHA-256 input.
    pub const fn from_client_api_sha256(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    /// Returns the verified digest bytes for diagnostics and equality checks.
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

/// Renderer-side 2D position already converted from the protocol transport.
///
/// Fixed-point transport decoding belongs to the client-api adapter; this view
/// carries finite `f32` render coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct PositionView {
    /// Horizontal render coordinate.
    pub x: f32,
    /// Vertical render coordinate.
    pub y: f32,
}

impl PositionView {
    /// Origin position.
    pub const ORIGIN: Self = Self { x: 0.0, y: 0.0 };

    /// Creates a position from components.
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    pub(crate) fn is_valid(self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }
}

/// Renderer-side facing value carried opaquely until classic asset mapping.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct FacingView {
    /// Horizontal facing component.
    pub x: f32,
    /// Vertical facing component.
    pub y: f32,
}

impl FacingView {
    /// Creates a facing value from components.
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    pub(crate) fn is_valid(self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }
}

/// Stable semantic visual ID supplied by the client-api projection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct VisualIdView(pub u32);

/// Procedural appearance placeholder until classic asset adapters resolve real media.
///
/// The current Classic 2D presentation has no external assets; each appearance
/// is drawn as a colored square. A later `d2s-classic-assets` adapter replaces
/// this resolution while keeping spawn/static appearance update semantics.
/// This type and its rendering are presentation-only: changing the placeholder
/// resolution cannot affect simulation state, commands or saves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AppearanceView {
    /// Stable semantic visual ID.
    pub visual: VisualIdView,
    /// Fill color in sRGB channels (0.0..=1.0).
    pub color_srgb: [f32; 3],
    /// Square edge length in logical pixels (both components > 0).
    pub size: [f32; 2],
}

impl AppearanceView {
    /// Creates a procedural placeholder appearance.
    pub const fn placeholder(visual: u32, color_srgb: [f32; 3], size: [f32; 2]) -> Self {
        Self {
            visual: VisualIdView(visual),
            color_srgb,
            size,
        }
    }

    pub(crate) fn is_valid(self) -> bool {
        self.color_srgb
            .iter()
            .all(|c| c.is_finite() && (0.0..=1.0).contains(c))
            && self.size.iter().all(|edge| edge.is_finite() && *edge > 0.0)
    }
}

/// Versioned core animation semantics mirrored from the presentation contract.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AnimSemanticView {
    /// Idle loop.
    Idle,
    /// Movement loop.
    Move,
    /// Attack action.
    Attack,
    /// Cast action.
    Cast,
    /// Hit reaction.
    Hit,
    /// Death start.
    Death,
    /// Dead pose.
    Dead,
    /// Spawn action.
    Spawn,
    /// Interact action.
    Interact,
}

/// Semantic animation state with presentation-only timing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct AnimStateView {
    /// Semantic animation.
    pub semantic: AnimSemanticView,
    /// Versioned visual variant.
    pub variant: u16,
    /// Sequence number; a change resets reader interpolation.
    pub sequence: u32,
    /// Elapsed ticks supplied by the projection.
    pub elapsed_ticks: u32,
    /// Optional duration ticks; zero is rejected as invalid.
    pub duration_ticks: Option<u32>,
}

impl AnimStateView {
    /// Creates an idle animation state with zero elapsed ticks.
    pub const fn idle(sequence: u32) -> Self {
        Self {
            semantic: AnimSemanticView::Idle,
            variant: 0,
            sequence,
            elapsed_ticks: 0,
            duration_ticks: None,
        }
    }

    pub(crate) fn is_valid(self) -> bool {
        self.duration_ticks != Some(0)
    }
}

/// Complete presentation entity carried by a keyframe or delta spawn.
#[derive(Clone, Debug, PartialEq)]
pub struct PresentationEntityView {
    /// Stable presentation identity.
    pub id: PresentationEntityId,
    /// Current accepted position.
    pub position: PositionView,
    /// Current facing.
    pub facing: FacingView,
    /// Current semantic animation state.
    pub animation: AnimStateView,
    /// Current appearance.
    pub appearance: AppearanceView,
}

impl PresentationEntityView {
    /// Creates an entity with default zero facing.
    pub const fn new(
        id: PresentationEntityId,
        position: PositionView,
        animation: AnimStateView,
        appearance: AppearanceView,
    ) -> Self {
        Self {
            id,
            position,
            facing: FacingView { x: 0.0, y: 0.0 },
            animation,
            appearance,
        }
    }

    /// Sets facing on this view entity.
    pub const fn with_facing(mut self, facing: FacingView) -> Self {
        self.facing = facing;
        self
    }
}

/// One canonical nested update for an existing entity.
///
/// Exactly one `EntityUpdateView` may appear per entity in a delta. Optional
/// facets replace only that facet; absent facets keep the last accepted value.
#[derive(Clone, Debug, PartialEq)]
pub struct EntityUpdateView {
    /// Existing entity to update.
    pub id: PresentationEntityId,
    /// Optional replacement position.
    pub position: Option<PositionView>,
    /// Optional replacement facing.
    pub facing: Option<FacingView>,
    /// Optional replacement animation; sequence changes reset interpolation.
    pub animation: Option<AnimStateView>,
    /// Optional replacement appearance.
    pub appearance: Option<AppearanceView>,
}

impl EntityUpdateView {
    /// Creates an empty update for an existing entity.
    pub const fn new(id: PresentationEntityId) -> Self {
        Self {
            id,
            position: None,
            facing: None,
            animation: None,
            appearance: None,
        }
    }

    /// Sets the position facet.
    pub const fn with_position(mut self, position: PositionView) -> Self {
        self.position = Some(position);
        self
    }

    /// Sets the facing facet.
    pub const fn with_facing(mut self, facing: FacingView) -> Self {
        self.facing = Some(facing);
        self
    }

    /// Sets the animation facet.
    pub const fn with_animation(mut self, animation: AnimStateView) -> Self {
        self.animation = Some(animation);
        self
    }

    /// Sets the appearance facet.
    pub const fn with_appearance(mut self, appearance: AppearanceView) -> Self {
        self.appearance = Some(appearance);
        self
    }

    /// True when no facet is present; such an update is invalid on the wire/view.
    pub const fn is_empty(&self) -> bool {
        self.position.is_none()
            && self.facing.is_none()
            && self.animation.is_none()
            && self.appearance.is_none()
    }
}

/// Opaque cosmetic presentation event token.
///
/// Cosmetic events are droppable ordering hints, never game state. Their source
/// order is preserved in [`DeltaView::cosmetic_events`]. Presentation-side
/// cosmetic handling is intentionally allowed to differ or skip work without
/// affecting simulation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CosmeticEventView(pub u32);

/// Complete current UI screen carried by a keyframe or full UI revision.
///
/// The bridge stores the latest screen directly and never interpolates UI.
/// `UiScreenView::None` is the explicit empty screen, distinct from a delta's
/// `ui: None` meaning "no UI change". This is a presentation-only projection of
/// the controller-owned UI revision; the renderer never authors revisions or
/// mutates authoritative UI state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UiSnapshotView {
    /// Controller-owned UI revision projected read-only into this snapshot.
    pub revision: u64,
    /// Complete screen; `None` models the empty `UiScreen::None` screen.
    pub screen: UiScreenView,
}

impl UiSnapshotView {
    /// The explicit empty UI screen.
    pub const fn none() -> Self {
        Self {
            revision: 0,
            screen: UiScreenView::None,
        }
    }

    /// A complete opaque UI screen with a projected revision.
    pub const fn screen(revision: u64, screen_id: u32) -> Self {
        Self {
            revision,
            screen: UiScreenView::Present { screen_id },
        }
    }
}

impl Default for UiSnapshotView {
    fn default() -> Self {
        Self::none()
    }
}

/// Renderer-side opaque UI screen placeholder.
///
/// UI widgets are not implemented while Bevy UI is intentionally disabled; the
/// bridge only tracks complete contiguous UI replacements without interpolation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UiScreenView {
    /// Explicitly empty screen.
    None,
    /// A present screen identified by the projection.
    Present {
        /// Opaque screen identifier from client-api projection.
        screen_id: u32,
    },
}

/// Self-contained keyframe payload.
#[derive(Clone, Debug, PartialEq)]
pub struct KeyframeView {
    /// Complete set of presentation entities for this snapshot.
    pub entities: Vec<PresentationEntityView>,
    /// Complete current UI, including the explicit empty screen.
    pub ui: UiSnapshotView,
}

impl KeyframeView {
    /// Creates a keyframe payload.
    pub const fn new(entities: Vec<PresentationEntityView>, ui: UiSnapshotView) -> Self {
        Self { entities, ui }
    }
}

/// Incremental delta payload.
#[derive(Clone, Debug, PartialEq)]
pub struct DeltaView {
    /// Newly allocated presentation entities.
    pub spawns: Vec<PresentationEntityView>,
    /// Exactly one canonical update per existing entity.
    pub updates: Vec<EntityUpdateView>,
    /// Retired entity IDs (removed before spawns/updates are applied).
    pub retired: Vec<PresentationEntityId>,
    /// Ordered, droppable cosmetic hints.
    pub cosmetic_events: Vec<CosmeticEventView>,
    /// `Some` replaces the complete UI; `None` keeps the last keyframe/update UI.
    pub ui: Option<UiSnapshotView>,
}

impl DeltaView {
    /// Creates an empty delta with no UI change.
    pub const fn empty() -> Self {
        Self {
            spawns: Vec::new(),
            updates: Vec::new(),
            retired: Vec::new(),
            cosmetic_events: Vec::new(),
            ui: None,
        }
    }
}

/// Header of a presentation frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameHeaderView {
    /// Stable view schema version, checked against [`PRESENTATION_VIEW_SCHEMA_VERSION`].
    pub schema: u16,
    /// Snapshot identity produced by this frame.
    pub snapshot: SnapshotId,
    /// Accepted base snapshot; `None` iff this frame is a keyframe.
    pub base: Option<SnapshotId>,
    /// Post-step tick boundary.
    pub tick: Tick,
    /// Exact rational authoritative tick duration, canonical `1/30` second.
    pub tick_duration: TickDurationView,
}

impl FrameHeaderView {
    /// Creates a keyframe header with the current view schema version.
    pub fn keyframe(snapshot: SnapshotId, tick: Tick, tick_duration: TickDurationView) -> Self {
        Self {
            schema: PRESENTATION_VIEW_SCHEMA_VERSION,
            snapshot,
            base: None,
            tick,
            tick_duration,
        }
    }

    /// Creates a delta header with the current view schema version.
    pub fn delta(
        snapshot: SnapshotId,
        base: SnapshotId,
        tick: Tick,
        tick_duration: TickDurationView,
    ) -> Self {
        Self {
            schema: PRESENTATION_VIEW_SCHEMA_VERSION,
            snapshot,
            base: Some(base),
            tick,
            tick_duration,
        }
    }
}

/// Payload carried by a presentation frame.
#[derive(Clone, Debug, PartialEq)]
pub enum PresentationPayloadView {
    /// Self-contained keyframe.
    Keyframe(KeyframeView),
    /// Incremental delta.
    Delta(DeltaView),
}

/// Validated presentation frame view handed to the display bridge.
#[derive(Clone, Debug, PartialEq)]
pub struct PresentationFrameView {
    /// Frame header including snapshot and base identity.
    pub header: FrameHeaderView,
    /// Self-contained keyframe or incremental delta.
    pub payload: PresentationPayloadView,
    /// Whole-payload SHA-256 digest verified by the client-api/frame adapter.
    ///
    /// The renderer compares this verified digest for idempotent replay and
    /// conflicting duplicate identity; it never hashes the view itself, never
    /// accepts arbitrary caller bytes as a fingerprint, and never treats a bare
    /// snapshot ID as sufficient.
    pub payload_digest: VerifiedPayloadDigest,
}

impl PresentationFrameView {
    /// Creates a keyframe frame view with schema set to the local view version.
    pub fn keyframe(
        snapshot: SnapshotId,
        tick: Tick,
        tick_duration: TickDurationView,
        payload_digest: VerifiedPayloadDigest,
        keyframe: KeyframeView,
    ) -> Self {
        Self {
            header: FrameHeaderView::keyframe(snapshot, tick, tick_duration),
            payload: PresentationPayloadView::Keyframe(keyframe),
            payload_digest,
        }
    }

    /// Creates a delta frame view with schema set to the local view version.
    pub fn delta(
        snapshot: SnapshotId,
        base: SnapshotId,
        tick: Tick,
        tick_duration: TickDurationView,
        payload_digest: VerifiedPayloadDigest,
        delta: DeltaView,
    ) -> Self {
        Self {
            header: FrameHeaderView::delta(snapshot, base, tick, tick_duration),
            payload: PresentationPayloadView::Delta(delta),
            payload_digest,
        }
    }
}
