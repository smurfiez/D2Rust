//! Stable renderer-facing view of accepted client-api presentation frames.
//!
//! `d2s-client-api` owns validation of the authoritative wire protocol and its
//! per-tick validated cursor; [`super::ClientFrameAdapter`] maps only
//! cursor-accepted frames into this small, renderer-local view, which the
//! display bridge consumes through [`super::PresentationFrameCursor`]. The view
//! deliberately defines its own schema constant and semantic types so no
//! cross-crate constant has to move when the client-api protocol evolves: an
//! adapter maps an already-validated, self-contained keyframe or delta into
//! these values (including the verified whole-payload SHA-256 digest).
//!
//! There is no command, authoritative input or simulation reference in this
//! module. Renderer state is presentation-only and never written back.

use d2s_client_api::{
    ClientTimedAttackState, ClientTimedProjectileState, TimedAttackFrameRate, TimedAttackMode,
    TimedProjectileSkill,
};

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
///
/// `variant` preserves the client-api presentation variant alongside the
/// semantic visual ID; real sprite/atlas selection consumes both later.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AppearanceView {
    /// Stable semantic visual ID.
    pub visual: VisualIdView,
    /// Versioned visual variant from the projection.
    pub variant: u16,
    /// Fill color in sRGB channels (0.0..=1.0).
    pub color_srgb: [f32; 3],
    /// Square edge length in logical pixels (both components > 0).
    pub size: [f32; 2],
}

impl AppearanceView {
    /// Creates a procedural placeholder appearance with the default variant 0.
    pub const fn placeholder(visual: u32, color_srgb: [f32; 3], size: [f32; 2]) -> Self {
        Self::placeholder_with_variant(visual, 0, color_srgb, size)
    }

    /// Creates a procedural placeholder preserving the projection variant.
    pub const fn placeholder_with_variant(
        visual: u32,
        variant: u16,
        color_srgb: [f32; 3],
        size: [f32; 2],
    ) -> Self {
        Self {
            visual: VisualIdView(visual),
            variant,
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

/// Closed renderer-local reason a presentation entity's semantic animation is
/// explicitly unavailable.
///
/// Mirrors the reviewed client animation availability contract without open
/// strings or invented fallback poses. These reasons are preserved as typed
/// presentation truth; the renderer must not convert them into `Idle`, another
/// [`AnimSemanticView`], or a fabricated classic player pose.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AnimationUnavailableView {
    /// The current Normal hero has no authoritative semantic animation timeline.
    HeroAnimationNotModelled,
    /// Source `MonsterMode::Normal` covers idle/chase/stand and does not
    /// distinguish idle/walk/stand.
    ActorModeDoesNotDistinguishIdleWalkOrStand,
}

/// Source attack animation mode carried by [`TimedAttackView`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TimedAttackModeView {
    /// Source attack mode `A1`.
    A1,
    /// Source attack mode `A2`.
    A2,
}

/// Exact source-timed attack metadata transcribed verbatim from validated
/// frame protocol v4 [`ClientAnimationView::TimedAttack`].
///
/// This is protocol/host presentation availability only, NOT live Classic
/// attack rendering acceptance: renderers decide their own profile/frame
/// compatibility explicitly from these facts. No floating point, wall clock,
/// interpolation or invented attack-start serial is present; the absolute
/// source action clock and derived frame are sufficient.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TimedAttackView {
    /// Authoritative source attack mode selected by the simulation.
    pub mode: TimedAttackModeView,
    /// Reduced non-zero source animation fps numerator.
    pub fps_numerator: u32,
    /// Reduced non-zero source animation fps denominator.
    pub fps_denominator: u32,
    /// Exact source action clock at 30,000 units per second.
    pub action_clock_units: i64,
    /// Exact derived source frame index.
    pub frame: u32,
    /// Source frames per animation direction.
    pub frames_per_direction: u32,
    /// Source attack event frame index.
    pub event_frame: u32,
    /// Whether the source attack event frame has been reached.
    pub event_fired: bool,
}

impl TimedAttackView {
    /// Convert back to the canonical client-api state so the bridge validates
    /// the exact same strict rules (reduced non-zero fps, bounded non-negative
    /// 30,000-units/second clock, active-before-completion, exact widened
    /// frame derivation/clamp, event-bound and event-flag coherence) instead of
    /// duplicating or weakening that policy locally.
    pub(crate) fn to_client_state(self) -> Option<ClientTimedAttackState> {
        let state = ClientTimedAttackState {
            mode: match self.mode {
                TimedAttackModeView::A1 => TimedAttackMode::A1,
                TimedAttackModeView::A2 => TimedAttackMode::A2,
            },
            frame_rate: TimedAttackFrameRate {
                numerator: self.fps_numerator,
                denominator: self.fps_denominator,
            },
            action_clock_units: self.action_clock_units,
            frame: self.frame,
            frames_per_direction: self.frames_per_direction,
            event_frame: self.event_frame,
            event_fired: self.event_fired,
        };
        state.validate().ok()?;
        Some(state)
    }

    pub(crate) fn is_valid(self) -> bool {
        self.to_client_state().is_some()
    }
}

/// Closed opening projectile skill carried by [`TimedProjectileView`].
///
/// Mirrors the three authoritative `SkillKind` variants one-to-one
/// (`FireBolt`, `ChargedBolt`, `IceBolt`); it is not a missile/monster kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ProjectileSkillView {
    /// Fire Bolt.
    FireBolt,
    /// Charged Bolt.
    ChargedBolt,
    /// Ice Bolt.
    IceBolt,
}

/// Exact source-timed projectile metadata transcribed verbatim from validated
/// frame protocol v5 [`ClientAnimationView::TimedProjectile`].
///
/// This is validated protocol/host presentation metadata, not unconditional live
/// Classic rendering acceptance. Legacy construction without a primary-projectile
/// capability binding still rejects `TimedProjectile` rather than fabricating an
/// image or pose. `ClassicLiveScenePlugin::new_with_projectiles` supplies the
/// bounded Fire/Charged/Ice primary-body renderer for these states; secondary
/// effects remain deferred. No trajectory/jitter/RNG, interpolation or wall clock
/// is present: the closed skill, raw `Turn` and absolute/lifetime/elapsed clocks
/// are sufficient for the supported primary-frame presentation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TimedProjectileView {
    /// Closed authoritative opening projectile skill.
    pub skill: ProjectileSkillView,
    /// Exact authoritative raw `Turn` direction in `0..=65_535`.
    pub direction_turn: u16,
    /// Exact absolute authoritative source clock (30,000 units/second).
    pub absolute_clock_units: i64,
    /// Exact initial/source lifetime in integer time units.
    pub lifetime_units: i64,
    /// Exact completed post-spawn-tick elapsed age in integer time units.
    pub elapsed_units: i64,
}

impl TimedProjectileView {
    /// Convert back to the canonical client-api state so the bridge validates
    /// the exact same strict rules (closed skill, positive lifetime, positive
    /// elapsed below lifetime, bounded non-negative absolute clock not before
    /// elapsed, widened checked remaining arithmetic) instead of duplicating or
    /// weakening that policy locally.
    pub(crate) fn to_client_state(self) -> Option<ClientTimedProjectileState> {
        let state = ClientTimedProjectileState {
            skill: match self.skill {
                ProjectileSkillView::FireBolt => TimedProjectileSkill::FireBolt,
                ProjectileSkillView::ChargedBolt => TimedProjectileSkill::ChargedBolt,
                ProjectileSkillView::IceBolt => TimedProjectileSkill::IceBolt,
            },
            direction_turn: self.direction_turn,
            absolute_clock_units: self.absolute_clock_units,
            lifetime_units: self.lifetime_units,
            elapsed_units: self.elapsed_units,
        };
        state.validate().ok()?;
        Some(state)
    }

    pub(crate) fn is_valid(self) -> bool {
        self.to_client_state().is_some()
    }
}

/// Typed semantic animation availability carried by the presentation view.
///
/// `Known` carries a complete semantic [`AnimStateView`]; `Unavailable` carries
/// an explicit closed [`AnimationUnavailableView`] reason; `TimedAttack`
/// carries exact source-timed attack metadata ([`TimedAttackView`]);
/// `TimedProjectile` carries exact source-timed projectile metadata
/// ([`TimedProjectileView`]). No variant is rounded into fake `AnimStateView`
/// ticks. Optional update facets use `Option<ClientAnimationView>` where `None`
/// means the animation facet is unchanged (preserving the previous exact
/// `Known`, `Unavailable`, `TimedAttack` or `TimedProjectile` state), never
/// unavailability.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ClientAnimationView {
    /// Authoritative known semantic animation state.
    Known(AnimStateView),
    /// Explicit typed unavailability; never a default or fallback pose.
    Unavailable(AnimationUnavailableView),
    /// Exact source-timed attack metadata carried by frame protocol v4+.
    TimedAttack(TimedAttackView),
    /// Exact source-timed projectile metadata carried by frame protocol v5.
    TimedProjectile(TimedProjectileView),
}

impl ClientAnimationView {
    /// Constructs a known semantic animation view.
    pub const fn known(state: AnimStateView) -> Self {
        Self::Known(state)
    }

    /// Constructs an explicit unavailable animation view.
    pub const fn unavailable(reason: AnimationUnavailableView) -> Self {
        Self::Unavailable(reason)
    }

    /// Constructs a source-timed attack animation view.
    pub const fn timed_attack(state: TimedAttackView) -> Self {
        Self::TimedAttack(state)
    }

    /// Constructs a source-timed projectile animation view.
    pub const fn timed_projectile(state: TimedProjectileView) -> Self {
        Self::TimedProjectile(state)
    }

    /// Known semantic state, if any.
    pub const fn known_state(self) -> Option<AnimStateView> {
        match self {
            Self::Known(state) => Some(state),
            Self::Unavailable(_) | Self::TimedAttack(_) | Self::TimedProjectile(_) => None,
        }
    }

    /// Explicit unavailable reason, if any.
    pub const fn unavailable_reason(self) -> Option<AnimationUnavailableView> {
        match self {
            Self::Known(_) | Self::TimedAttack(_) | Self::TimedProjectile(_) => None,
            Self::Unavailable(reason) => Some(reason),
        }
    }

    /// Exact source-timed attack metadata, if any.
    pub const fn timed_attack_state(self) -> Option<TimedAttackView> {
        match self {
            Self::TimedAttack(state) => Some(state),
            Self::Known(_) | Self::Unavailable(_) | Self::TimedProjectile(_) => None,
        }
    }

    /// Exact source-timed projectile metadata, if any.
    pub const fn timed_projectile_state(self) -> Option<TimedProjectileView> {
        match self {
            Self::TimedProjectile(state) => Some(state),
            Self::Known(_) | Self::Unavailable(_) | Self::TimedAttack(_) => None,
        }
    }

    /// Known presentation sequence number used to reset interpolation/playhead
    /// on semantic sequence changes. Explicit unavailability and source-timed
    /// attack/projectile metadata have no sequence (the presented absolute
    /// clock/frame is sufficient; no start serial is invented).
    pub const fn sequence(self) -> Option<u32> {
        match self {
            Self::Known(state) => Some(state.sequence),
            Self::Unavailable(_) | Self::TimedAttack(_) | Self::TimedProjectile(_) => None,
        }
    }

    pub(crate) fn is_valid(self) -> bool {
        match self {
            Self::Known(state) => state.is_valid(),
            Self::Unavailable(_) => true,
            Self::TimedAttack(state) => state.is_valid(),
            Self::TimedProjectile(state) => state.is_valid(),
        }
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
    /// Current typed semantic animation availability (known or explicitly
    /// unavailable; never an implicit idle default).
    pub animation: ClientAnimationView,
    /// Current appearance.
    pub appearance: AppearanceView,
}

impl PresentationEntityView {
    /// Creates an entity with default zero facing.
    pub const fn new(
        id: PresentationEntityId,
        position: PositionView,
        animation: ClientAnimationView,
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
    /// Optional replacement animation availability; `None` keeps the previous
    /// exact `Known`, `Unavailable`, `TimedAttack` or `TimedProjectile` state.
    /// Known sequence changes reset interpolation; explicit unavailability and
    /// source-timed attack/projectile metadata are real typed changes, never
    /// conflated with `None`.
    pub animation: Option<ClientAnimationView>,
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
    pub const fn with_animation(mut self, animation: ClientAnimationView) -> Self {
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
/// order is preserved in [`DeltaView::cosmetic_events`] and
/// [`KeyframeView::cosmetic_events`]. The token is the deterministic semantic
/// event-kind tag from [`CosmeticEventKind::token`]; payload details live in
/// the aligned `cosmetic_event_payloads` vector. Presentation-side cosmetic
/// handling is intentionally allowed to differ or skip work without affecting
/// simulation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CosmeticEventView(pub u32);

/// Versioned cosmetic event kind with deterministic ordinal tags.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CosmeticEventKind {
    /// Spawn a cosmetic visual effect.
    Effect,
    /// Play a sound.
    Sound,
    /// Show floating text.
    FloatingText,
    /// Shake the presentation camera.
    ScreenShake,
}

impl CosmeticEventKind {
    /// Deterministic ordinal tag used as [`CosmeticEventView`] token.
    pub const fn ordinal(self) -> u32 {
        match self {
            Self::Effect => 0,
            Self::Sound => 1,
            Self::FloatingText => 2,
            Self::ScreenShake => 3,
        }
    }

    /// Canonical opaque token for this event kind.
    pub const fn token(self) -> CosmeticEventView {
        CosmeticEventView(self.ordinal())
    }

    /// Decodes a token ordinal; unknown tags are explicitly rejected.
    pub const fn from_ordinal(ordinal: u32) -> Option<Self> {
        match ordinal {
            0 => Some(Self::Effect),
            1 => Some(Self::Sound),
            2 => Some(Self::FloatingText),
            3 => Some(Self::ScreenShake),
            _ => None,
        }
    }
}

/// Renderer-local cosmetic event payload preserving source order with tokens.
///
/// These are presentation-only droppable hints; they never affect simulation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CosmeticEventPayloadView {
    /// Cosmetic effect spawn.
    Effect {
        /// Semantic visual ID.
        visual: VisualIdView,
        /// Versioned visual variant.
        variant: u16,
        /// Display-space position.
        position: PositionView,
    },
    /// Sound event, optionally positional.
    Sound {
        /// Opaque semantic sound ID.
        sound: u32,
        /// Versioned sound variant.
        variant: u16,
        /// Optional display-space position.
        position: Option<PositionView>,
    },
    /// Floating text template plus numeric value.
    FloatingText {
        /// Opaque semantic floating-text template ID.
        text: u16,
        /// Displayed numeric value.
        value: i32,
        /// Display-space position.
        position: PositionView,
    },
    /// Bounded presentation camera shake.
    ScreenShake {
        /// Shake strength.
        strength: u16,
        /// Shake duration in ticks.
        duration_ticks: u32,
    },
}

impl CosmeticEventPayloadView {
    /// Semantic kind of this payload.
    pub const fn kind(&self) -> CosmeticEventKind {
        match self {
            Self::Effect { .. } => CosmeticEventKind::Effect,
            Self::Sound { .. } => CosmeticEventKind::Sound,
            Self::FloatingText { .. } => CosmeticEventKind::FloatingText,
            Self::ScreenShake { .. } => CosmeticEventKind::ScreenShake,
        }
    }
}

/// Version of the renderer-local semantic UI projection mapping.
///
/// This versions the representation of semantic screen data carried in
/// [`UiSnapshotView::semantic`] and the canonical [`UiScreenClass`] ordinal
/// table, independently of the client-api wire UI schema.
pub const UI_SEMANTIC_VIEW_VERSION: u16 = 2;

/// Stable semantic UI screen class with deterministic canonical ordinals.
///
/// All seven client-api UI screens have an explicit entry in one canonical
/// table. `None` is the explicit empty screen; every present screen uses a
/// deterministic `UiScreenView::Present` id (`1..=6`) and is never conflated
/// with `None`. Unknown present ids decode to a typed error rather than an
/// empty screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum UiScreenClass {
    /// Explicitly empty screen.
    None,
    /// Main menu screen.
    MainMenu,
    /// In-run HUD screen.
    Hud,
    /// Opening level-up card choice screen.
    LevelUp,
    /// Pause screen.
    Pause,
    /// Death screen.
    Death,
    /// Complete immutable Normal level-up offer.
    NormalOffer,
}

/// Error decoding an unknown opaque UI screen id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UnknownUiScreenId {
    /// Unknown screen identifier.
    pub screen_id: u32,
}

impl core::fmt::Display for UnknownUiScreenId {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "unknown presentation UI screen id {}", self.screen_id)
    }
}

impl std::error::Error for UnknownUiScreenId {}

impl UiScreenClass {
    /// Deterministic ordinal of this class in the versioned canonical table.
    pub const fn ordinal(self) -> u32 {
        match self {
            Self::None => 0,
            Self::MainMenu => 1,
            Self::Hud => 2,
            Self::LevelUp => 3,
            Self::Pause => 4,
            Self::Death => 5,
            Self::NormalOffer => 6,
        }
    }

    /// Canonical opaque `screen_id` for `UiScreenView::Present`; `None` is the
    /// explicit empty screen `UiScreenView::None`.
    pub const fn canonical_screen_id(self) -> Option<u32> {
        match self {
            Self::None => None,
            Self::MainMenu => Some(1),
            Self::Hud => Some(2),
            Self::LevelUp => Some(3),
            Self::Pause => Some(4),
            Self::Death => Some(5),
            Self::NormalOffer => Some(6),
        }
    }

    /// Decodes an opaque present screen id; unknown ids are a typed error.
    pub const fn from_screen_id(screen_id: u32) -> Result<Self, UnknownUiScreenId> {
        match screen_id {
            1 => Ok(Self::MainMenu),
            2 => Ok(Self::Hud),
            3 => Ok(Self::LevelUp),
            4 => Ok(Self::Pause),
            5 => Ok(Self::Death),
            6 => Ok(Self::NormalOffer),
            other => Err(UnknownUiScreenId { screen_id: other }),
        }
    }

    /// Decodes a complete view screen; unknown present ids are a typed error,
    /// never conflated with `UiScreenView::None`.
    pub const fn from_screen_view(view: &UiScreenView) -> Result<Self, UnknownUiScreenId> {
        match view {
            UiScreenView::None => Ok(Self::None),
            UiScreenView::Present { screen_id } => Self::from_screen_id(*screen_id),
        }
    }

    /// The canonical view screen value for this class.
    pub const fn screen_view(self) -> UiScreenView {
        match self.canonical_screen_id() {
            None => UiScreenView::None,
            Some(screen_id) => UiScreenView::Present { screen_id },
        }
    }
}

/// Opaque semantic UI text/template identifier (card title/description).
///
/// Text resolution belongs to presentation content, not this bridge; the ID is
/// preserved unchanged as an opaque semantic identifier.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct UiTextIdView(pub u16);

/// Complete HUD presentation values (data only; no game widgets are claimed).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct HudUiView {
    /// Current life.
    pub life: u32,
    /// Maximum life.
    pub max_life: u32,
    /// Current mana.
    pub mana: u32,
    /// Maximum mana.
    pub max_mana: u32,
    /// Character level.
    pub level: u32,
    /// Current experience.
    pub experience: u64,
    /// Experience required for the next level.
    pub experience_to_next: u64,
    /// Collected gold.
    pub gold: u64,
    /// Kill count.
    pub kills: u32,
    /// Elapsed run ticks.
    pub elapsed_ticks: u64,
}

/// One level-up card offer with opaque semantic title/description IDs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CardOfferView {
    /// Semantic visual ID for the card.
    pub visual: VisualIdView,
    /// Versioned card visual variant.
    pub variant: u16,
    /// Opaque semantic title text/template ID.
    pub title: UiTextIdView,
    /// Opaque semantic description text/template ID.
    pub description: UiTextIdView,
}

/// A complete checked Normal offer retained by the renderer adapter.
///
/// Only the sealed-frame client adapter constructs this wrapper. The complete
/// validated DTO remains immutable in the `Arc`; no card keys, source text,
/// support states or controls are discarded.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct NormalOfferView(std::sync::Arc<d2s_client_api::normal_offer::NormalOfferFrame>);

impl NormalOfferView {
    pub(crate) fn from_checked(
        frame: std::sync::Arc<d2s_client_api::normal_offer::NormalOfferFrame>,
    ) -> Self {
        Self(frame)
    }

    /// The complete validated immutable offer from the accepted UI snapshot.
    pub fn frame(&self) -> &std::sync::Arc<d2s_client_api::normal_offer::NormalOfferFrame> {
        &self.0
    }
}

impl PartialOrd for NormalOfferView {
    fn partial_cmp(&self, other: &Self) -> Option<core::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for NormalOfferView {
    fn cmp(&self, other: &Self) -> core::cmp::Ordering {
        let mut left = Vec::new();
        let mut right = Vec::new();
        self.0.encode_canonical(&mut left);
        other.0.encode_canonical(&mut right);
        left.cmp(&right)
    }
}

/// Complete renderer-local semantic UI screen view.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum UiScreenSemanticView {
    /// Explicitly empty screen.
    None,
    /// Main menu.
    MainMenu,
    /// In-run HUD with complete values.
    Hud(HudUiView),
    /// Opening level-up card offers with opaque semantic text IDs.
    LevelUp {
        /// Card offers in projection order.
        offers: Vec<CardOfferView>,
    },
    /// Pause screen.
    Pause,
    /// Death screen.
    Death,
    /// Complete immutable Normal offer, distinct from opening `LevelUp`.
    NormalOffer(NormalOfferView),
}

impl UiScreenSemanticView {
    /// Semantic screen class of this value.
    pub fn class(&self) -> UiScreenClass {
        match self {
            Self::None => UiScreenClass::None,
            Self::MainMenu => UiScreenClass::MainMenu,
            Self::Hud(_) => UiScreenClass::Hud,
            Self::LevelUp { .. } => UiScreenClass::LevelUp,
            Self::Pause => UiScreenClass::Pause,
            Self::Death => UiScreenClass::Death,
            Self::NormalOffer(_) => UiScreenClass::NormalOffer,
        }
    }
}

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
    /// Complete semantic screen mapped by the client-api adapter.
    ///
    /// `None` means a host-opaque/legacy screen without semantic data (for
    /// example the public [`Self::screen`] test/helper constructor). The
    /// client-api adapter always populates this so HUD values, card offers and
    /// opaque title/description IDs are never dropped.
    pub semantic: Option<UiScreenSemanticView>,
}

impl UiSnapshotView {
    /// The explicit empty UI screen.
    pub const fn none() -> Self {
        Self {
            revision: 0,
            screen: UiScreenView::None,
            semantic: None,
        }
    }

    /// A complete opaque UI screen with a projected revision.
    pub const fn screen(revision: u64, screen_id: u32) -> Self {
        Self {
            revision,
            screen: UiScreenView::Present { screen_id },
            semantic: None,
        }
    }

    /// Builds a complete snapshot from the canonical semantic screen value.
    ///
    /// The opaque screen identifier is derived from the single canonical
    /// [`UiScreenClass`] table, so the semantic content and screen id cannot
    /// disagree.
    pub fn from_semantic(revision: u64, semantic: UiScreenSemanticView) -> Self {
        let class = semantic.class();
        Self {
            revision,
            screen: class.screen_view(),
            semantic: Some(semantic),
        }
    }

    /// Whether the complete screen value changed (ignoring revision).
    ///
    /// Compares both the opaque screen id and complete semantic screen where
    /// present, so HUD/card content changes are not mistaken for identical
    /// screens.
    pub fn screen_changed(&self, other: &Self) -> bool {
        self.screen != other.screen || self.semantic != other.semantic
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
    /// Source-ordered cosmetic events admitted with this keyframe.
    ///
    /// Empty for ordinary keyframes without events and for idempotent replay
    /// (receipt events are delivered once, never replayed).
    pub cosmetic_events: Vec<CosmeticEventView>,
    /// Aligned source-ordered payloads for [`Self::cosmetic_events`].
    ///
    /// When populated this vector has the same length and order as
    /// `cosmetic_events`, and each token equals `payload.kind().token()`.
    /// Host-constructed views may leave it empty for opaque token-only
    /// events; [`super::ClientFrameAdapter`] always populates it.
    pub cosmetic_event_payloads: Vec<CosmeticEventPayloadView>,
}

impl KeyframeView {
    /// Creates a keyframe payload with no cosmetic events.
    pub const fn new(entities: Vec<PresentationEntityView>, ui: UiSnapshotView) -> Self {
        Self {
            entities,
            ui,
            cosmetic_events: Vec::new(),
            cosmetic_event_payloads: Vec::new(),
        }
    }

    /// Creates a keyframe payload carrying source-ordered cosmetic events.
    pub fn with_cosmetic_events(
        entities: Vec<PresentationEntityView>,
        ui: UiSnapshotView,
        cosmetic_events: Vec<CosmeticEventView>,
        cosmetic_event_payloads: Vec<CosmeticEventPayloadView>,
    ) -> Self {
        Self {
            entities,
            ui,
            cosmetic_events,
            cosmetic_event_payloads,
        }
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
    /// Aligned source-ordered payloads for [`Self::cosmetic_events`].
    ///
    /// When populated this vector has the same length and order as
    /// `cosmetic_events`, and each token equals `payload.kind().token()`.
    /// Host-constructed views may leave it empty for opaque token-only
    /// events; [`super::ClientFrameAdapter`] always populates it.
    pub cosmetic_event_payloads: Vec<CosmeticEventPayloadView>,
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
            cosmetic_event_payloads: Vec::new(),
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

#[cfg(test)]
mod tests {
    use super::*;
    use d2s_client_api::{
        MAX_TIMED_ATTACK_CLOCK_UNITS, MAX_TIMED_PROJECTILE_CLOCK_UNITS, TimedAttackError,
        TimedProjectileError,
    };

    fn a1(clock: i64, frame: u32, event_fired: bool) -> TimedAttackView {
        TimedAttackView {
            mode: TimedAttackModeView::A1,
            fps_numerator: 25,
            fps_denominator: 1,
            action_clock_units: clock,
            frame,
            frames_per_direction: 10,
            event_frame: 7,
            event_fired,
        }
    }

    fn a2(clock: i64, frame: u32, event_fired: bool) -> TimedAttackView {
        TimedAttackView {
            mode: TimedAttackModeView::A2,
            fps_numerator: 25,
            fps_denominator: 1,
            action_clock_units: clock,
            frame,
            frames_per_direction: 15,
            event_frame: 8,
            event_fired,
        }
    }

    fn canonical(view: TimedAttackView) -> ClientTimedAttackState {
        ClientTimedAttackState {
            mode: match view.mode {
                TimedAttackModeView::A1 => TimedAttackMode::A1,
                TimedAttackModeView::A2 => TimedAttackMode::A2,
            },
            frame_rate: TimedAttackFrameRate {
                numerator: view.fps_numerator,
                denominator: view.fps_denominator,
            },
            action_clock_units: view.action_clock_units,
            frame: view.frame,
            frames_per_direction: view.frames_per_direction,
            event_frame: view.event_frame,
            event_fired: view.event_fired,
        }
    }

    fn assert_matches_canonical(view: TimedAttackView, expected_valid: bool) {
        let state = canonical(view);
        let canonical_valid = state.validate().is_ok();
        assert_eq!(
            canonical_valid,
            expected_valid,
            "canonical expectation mismatch for {view:?}: {:?}",
            state.validate()
        );
        assert_eq!(view.is_valid(), canonical_valid, "view validity diverged");
        assert_eq!(
            view.to_client_state(),
            if canonical_valid { Some(state) } else { None },
            "converted canonical state must match exact validated values"
        );
    }

    #[test]
    fn timed_attack_view_validation_matches_canonical_protocol_exactly() {
        // Valid active source states, including thresholds and the chilled
        // sub-tick clock case.
        for view in [
            a1(0, 0, false),
            a1(1, 0, false),
            a1(8_399, 6, false),
            a1(8_400, 7, true),
            a1(9_000, 7, true),
            a1(9_500, 7, true),
            a1(10_000, 8, true),
            a1(11_000, 9, true),
            a1(11_999, 9, true),
            a2(0, 0, false),
            a2(9_599, 7, false),
            a2(9_600, 8, true),
            a2(10_000, 8, true),
            a2(17_000, 14, true),
        ] {
            assert_matches_canonical(view, true);
            let animation = ClientAnimationView::timed_attack(view);
            assert!(animation.is_valid());
            assert_eq!(animation.timed_attack_state(), Some(view));
            assert_eq!(animation.known_state(), None);
            assert_eq!(animation.unavailable_reason(), None);
            assert_eq!(animation.sequence(), None);
        }

        // Inconsistent states reproduced by both reviewers: frame mismatch at
        // A1 clock 9000 (frame 7 is canonical), event-flag mismatch and clocks
        // at/after completion or outside the safe domain.
        for view in [
            a1(9_000, 6, false),
            a1(9_000, 6, true),
            a1(9_000, 7, false),
            a1(9_000, 8, true),
            a1(12_000, 9, true),
            a1(MAX_TIMED_ATTACK_CLOCK_UNITS + 1, 0, false),
            a1(i64::MAX, 9, true),
            a1(-1, 0, false),
            a1(10, 10, true),
            a2(10_000, 7, false),
            a2(18_000, 14, true),
            a2(i64::MAX, 14, true),
        ] {
            assert_matches_canonical(view, false);
            assert!(!ClientAnimationView::timed_attack(view).is_valid());
        }

        // Non-reduced, zero and out-of-range fps rationals.
        let mut zero_numerator = a1(9_000, 7, true);
        zero_numerator.fps_numerator = 0;
        assert_matches_canonical(zero_numerator, false);
        assert_eq!(
            canonical(zero_numerator).validate().unwrap_err(),
            TimedAttackError::ZeroFpsNumerator
        );
        let mut zero_denominator = a1(9_000, 7, true);
        zero_denominator.fps_denominator = 0;
        assert_matches_canonical(zero_denominator, false);
        assert_eq!(
            canonical(zero_denominator).validate().unwrap_err(),
            TimedAttackError::ZeroFpsDenominator
        );
        for (numerator, denominator) in [(50, 2), (25, 5)] {
            let mut non_reduced = a1(9_000, 7, true);
            non_reduced.fps_numerator = numerator;
            non_reduced.fps_denominator = denominator;
            assert_matches_canonical(non_reduced, false);
            assert_eq!(
                canonical(non_reduced).validate().unwrap_err(),
                TimedAttackError::NonReducedFrameRate {
                    numerator,
                    denominator
                }
            );
        }

        // Frame/event-count bounds are enforced identically.
        let mut zero_frames = a1(0, 0, false);
        zero_frames.frames_per_direction = 0;
        assert_matches_canonical(zero_frames, false);
        let mut event_out_of_range = a1(9_000, 7, true);
        event_out_of_range.event_frame = 10;
        assert_matches_canonical(event_out_of_range, false);
        let mut frame_out_of_range = a1(0, 10, false);
        frame_out_of_range.frames_per_direction = 10;
        assert_matches_canonical(frame_out_of_range, false);
    }

    fn projectile(
        skill: ProjectileSkillView,
        turn: u16,
        clock: i64,
        lifetime: i64,
        elapsed: i64,
    ) -> TimedProjectileView {
        TimedProjectileView {
            skill,
            direction_turn: turn,
            absolute_clock_units: clock,
            lifetime_units: lifetime,
            elapsed_units: elapsed,
        }
    }

    fn canonical_projectile(view: TimedProjectileView) -> ClientTimedProjectileState {
        ClientTimedProjectileState {
            skill: match view.skill {
                ProjectileSkillView::FireBolt => TimedProjectileSkill::FireBolt,
                ProjectileSkillView::ChargedBolt => TimedProjectileSkill::ChargedBolt,
                ProjectileSkillView::IceBolt => TimedProjectileSkill::IceBolt,
            },
            direction_turn: view.direction_turn,
            absolute_clock_units: view.absolute_clock_units,
            lifetime_units: view.lifetime_units,
            elapsed_units: view.elapsed_units,
        }
    }

    fn assert_projectile_matches_canonical(view: TimedProjectileView, expected_valid: bool) {
        let state = canonical_projectile(view);
        let canonical_valid = state.validate().is_ok();
        assert_eq!(
            canonical_valid,
            expected_valid,
            "canonical expectation mismatch for {view:?}: {:?}",
            state.validate()
        );
        assert_eq!(view.is_valid(), canonical_valid);
        assert_eq!(
            view.to_client_state(),
            if canonical_valid { Some(state) } else { None }
        );
    }

    #[test]
    fn timed_projectile_view_validation_matches_canonical_protocol_exactly() {
        for view in [
            projectile(ProjectileSkillView::FireBolt, 0, 1_000, 150_000, 1_000),
            projectile(
                ProjectileSkillView::ChargedBolt,
                48_723,
                4_000,
                82_320,
                4_000,
            ),
            // Positive sub-tick remaining lifetime (320 < 1,000) is valid; no
            // whole-tick multiple is required by the protocol contract.
            projectile(
                ProjectileSkillView::ChargedBolt,
                48_723,
                82_000,
                82_320,
                82_000,
            ),
            projectile(
                ProjectileSkillView::ChargedBolt,
                65_535,
                82_319,
                82_320,
                82_319,
            ),
            projectile(
                ProjectileSkillView::IceBolt,
                65_535,
                150_000,
                150_000,
                149_000,
            ),
            projectile(
                ProjectileSkillView::IceBolt,
                12_345,
                MAX_TIMED_PROJECTILE_CLOCK_UNITS,
                MAX_TIMED_PROJECTILE_CLOCK_UNITS,
                1_000,
            ),
        ] {
            assert_projectile_matches_canonical(view, true);
            let animation = ClientAnimationView::timed_projectile(view);
            assert!(animation.is_valid());
            assert_eq!(animation.sequence(), None);
            assert_eq!(animation.known_state(), None);
            assert_eq!(animation.unavailable_reason(), None);
            assert_eq!(animation.timed_attack_state(), None);
            assert_eq!(animation.timed_projectile_state(), Some(view));
        }

        for view in [
            projectile(ProjectileSkillView::FireBolt, 0, 1_000, 150_000, 0),
            projectile(ProjectileSkillView::FireBolt, 0, 1_000, 0, 1_000),
            projectile(ProjectileSkillView::FireBolt, 0, 2_000, 2_000, 2_000),
            projectile(
                ProjectileSkillView::ChargedBolt,
                48_723,
                82_320,
                82_320,
                82_320,
            ),
            projectile(
                ProjectileSkillView::ChargedBolt,
                48_723,
                82_321,
                82_320,
                82_321,
            ),
            projectile(ProjectileSkillView::FireBolt, 0, 1_000, 1_000, 2_000),
            projectile(ProjectileSkillView::FireBolt, 0, 500, 150_000, 1_000),
            projectile(ProjectileSkillView::FireBolt, 0, -1, 150_000, 1_000),
            projectile(
                ProjectileSkillView::FireBolt,
                0,
                MAX_TIMED_PROJECTILE_CLOCK_UNITS + 1,
                150_000,
                1_000,
            ),
            projectile(
                ProjectileSkillView::FireBolt,
                0,
                1_000,
                MAX_TIMED_PROJECTILE_CLOCK_UNITS + 1,
                1_000,
            ),
        ] {
            assert_projectile_matches_canonical(view, false);
            assert!(!ClientAnimationView::timed_projectile(view).is_valid());
        }
        assert_eq!(
            canonical_projectile(projectile(
                ProjectileSkillView::FireBolt,
                0,
                1_000,
                1_000,
                1_000
            ))
            .validate()
            .unwrap_err(),
            TimedProjectileError::ElapsedNotBeforeLifetime {
                elapsed: 1_000,
                lifetime: 1_000
            }
        );
        assert_eq!(
            canonical_projectile(projectile(
                ProjectileSkillView::FireBolt,
                0,
                1_000,
                150_000,
                0
            ))
            .validate()
            .unwrap_err(),
            TimedProjectileError::ZeroElapsed { units: 0 }
        );
    }
}
