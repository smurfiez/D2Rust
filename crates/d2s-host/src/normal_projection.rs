//! Read-only conversion from the authoritative Normal `GameView` into
//! canonical `d2s-client-api` presentation data.
//!
//! The authoritative position is transported as exact Q16.16 raw integers and
//! the continuous `UnitVector` facing is transported through checked
//! `Facing::from_fixed` (no re-normalization, no cardinal snapping and no
//! coordinate-axis reinterpretation). Sprite/cardinal selection belongs to a
//! later renderer/profile layer. Both the hero and genuine Normal staged-fixture
//! actors (`NormalWorldActorProjection` attached to the Foe projection input)
//! travel through the same checked raw path; synthetic Foe inputs without that
//! grounded projection are rejected typed and never become Normal actors.
//!
//! Animation is transported as the typed client [`ClientAnimation`] availability
//! contract (frame protocol v6; animation availability carried from v5):
//! - the hero has no authoritative animation timeline and reports
//!   `ProjectionField::Unavailable(AnimationStateNotModelled)`, mapped honestly to
//!   `ClientAnimation::Unavailable(AnimationUnavailable::HeroAnimationNotModelled)`;
//! - a Normal-world actor in source `MonsterMode::Normal` reports
//!   `NormalWorldAnimationUnavailable::NormalModeDoesNotDistinguishIdleWalkOrStand`,
//!   mapped honestly to
//!   `ClientAnimation::Unavailable(AnimationUnavailable::ActorModeDoesNotDistinguishIdleWalkOrStand)`
//!   (that reason is only emitted when the authoritative actor mode is really
//!   `Normal`);
//! - a Normal-world actor in `Attack` mode maps losslessly to
//!   `ClientAnimation::TimedAttack(ClientTimedAttackState)` carrying the exact
//!   verified source attack mode (A1/A2), reduced non-zero fps rational, exact
//!   action clock in the explicit 30,000-units/second source domain, derived
//!   source frame, frames per direction, event frame and event-fired flag. The
//!   values are read from the authoritative read-only world view and content
//!   timing at this tick; no fps is guessed, no fractional frame timing is
//!   rounded into fake 30 Hz `duration_ticks`, no interpolation/wall clock is
//!   applied and no attack-start serial is invented. Genuine source/timing
//!   incompatibilities remain typed errors rather than fabricated visuals.
//!
//! Live authoritative Normal-world projectiles are mapped through the shared
//! read-only [`crate::projectile_projection`] datum boundary from exact
//! `NormalCombatWorld::view()` objects (raw position/facing, closed semantic
//! appearance and `DomainEntityId::Projectile` key) into presentation entities
//! carrying `ClientAnimation::TimedProjectile(ClientTimedProjectileState)`:
//! closed opening skill, exact raw `Turn` direction, exact absolute source
//! clock (authoritative tick times 1,000 units at 30,000 units/second), initial
//! rule lifetime and completed post-tick elapsed age. Projectiles are never
//! inferred from counts, never aliased with a `FoeId`, and never given a
//! fabricated monster/hero appearance or animation clip. Speed/damage/radius/
//! hits/chill/timer/residuals stay host-side read-only observations on the
//! staged boundary, not renderer control.
//!
//! Caller-supplied legitimate typed semantic clip facts keyed by the exact
//! authoritative hero [`DomainEntityKey`] become `ClientAnimation::Known(...)`
//! only after their fields are validated. Actor animation is authoritative-derived
//! only; caller facts naming a live or dead Normal actor are rejected typed.
//! Nothing in this module infers animation. The timed attack metadata is
//! presentation-only protocol/host availability, not damage logic and NOT live
//! Classic attack rendering acceptance; renderers still decide their own
//! profile/frame compatibility explicitly.
//!
//! Dead actors remain visible in the authoritative world view (`alive == false`,
//! zero half health) and are cloned into the actor boundary, but they are not
//! emitted as live presentation entities: the client adapter retires their key
//! (tombstoning the presentation slot, never reusing it) with no invented death
//! animation. Live projectiles are projected as typed `TimedProjectile`
//! entities; gems present in the authoritative world remain counted only in the
//! actor boundary. This is an explicitly staged fixture boundary, not a complete
//! world visual pipeline or Classic projectile renderer claim.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;

use d2s_client_api::normal_offer::NormalOfferIdentity;
use d2s_client_api::{
    AnimState, AnimationUnavailable, Appearance, CANONICAL_TICK_DURATION, CardOfferUi,
    ClientAnimation, ClientTimedAttackState, Facing, FacingError, FixedCoord, GenerationId, HudUi,
    LevelUpUi, MAX_TIMED_PROJECTILE_CLOCK_UNITS, Position, ProjectedEntity, ProtocolError,
    ReadOnlyProjectionView, SessionId, SnapshotId, Tick, TickDuration, TimedAttackError,
    TimedAttackFrameRate, TimedAttackMode, TimedProjectileError, UiSchemaError, UiScreen,
    UiSnapshot, UiTextId, VisualId, validate_ui_snapshot,
};
use d2s_sim::game::{
    GameModeKind, LevelUpOffer, NormalFixtureOpening, NormalProfileIdentity,
    NormalUnsupportedMechanism, PlayState,
};
use d2s_sim::monster::{AttackMode, MonsterId, MonsterKind, MonsterMode};
use d2s_sim::normal_offers::{
    NormalOfferError, OfferCardApplication, OfferCardKey, OfferCreationKind, OfferEpoch,
};
use d2s_sim::normal_world::{
    NormalWorldActorAnimation, NormalWorldActorView, NormalWorldAnimationUnavailable,
    NormalWorldScenarioKind,
};
use d2s_sim::projection::{
    NormalStagedFixtureProjection, NormalWorldActorProjection, UiProjectionScreen, WorldFacing,
    WorldPosition,
};
use d2s_sim::{
    AnimationProjection, DomainEntityId, DomainEntityKey, EntityProjectionInput,
    FoeProjectionInput, GameView, OpeningSkill, ProjectionField, ProjectionUnavailable,
    TIME_UNITS_PER_TICK,
};

use crate::normal_offer_presentation::{
    NormalOfferNotPresentReason, NormalOfferPresentation, NormalOfferPresentationError,
    NormalOfferPresentationOutcome, map_normal_offer_presentation,
};
use crate::projectile_projection::{
    NormalProjectileBoundary, NormalProjectileBoundaryItem, NormalProjectileProjectionError,
    project_normal_world_view, timed_projectile_state,
};

/// Human-readable scope statement carried by [`NormalInspection`]. This is a
/// bounded movement/opening-hand slice, not a complete Act I or full game.
pub const NORMAL_SLICE_SCOPE: &str = "bounded verified Normal Sorceress Act I movement/opening-hand slice; not a complete Act I or full game";

/// Host-local semantic visual id for the Normal hero. Asset resolution (classic
/// sprites or D2R art) maps this semantic id; it is not a D2R/classic asset claim.
pub const HERO_VISUAL_ID: VisualId = VisualId::new(0x0001);
/// Host-local semantic appearance variant for the Normal hero.
pub const HERO_VARIANT: u16 = 0;

/// Version of the host-local bounded Normal-actor semantic visual mapping. This
/// is a presentation-contract version, not a classic sprite/atlas asset id,
/// image filename or media path claim.
pub const NORMAL_ACTOR_VISUAL_MAPPING_VERSION: u16 = 1;
/// Base of the host-local semantic visual id block reserved for bounded Normal
/// staged-fixture actors (`0x0200..=0x02FF`). `0x0001` is the hero and
/// `0x0100..` is the opening-skill block; this block is disjoint from both.
pub const NORMAL_ACTOR_VISUAL_BASE: u32 = 0x0200;
/// Host-local semantic visual id for the bounded `fallen1` Normal actor. Not a
/// D2R/classic sprite asset identifier or file path.
pub const FALLEN1_ACTOR_VISUAL_ID: VisualId = VisualId::new(NORMAL_ACTOR_VISUAL_BASE + 0x0001);
/// Host-local semantic visual id for the bounded `zombie1` Normal actor. Not a
/// D2R/classic sprite asset identifier or file path.
pub const ZOMBIE1_ACTOR_VISUAL_ID: VisualId = VisualId::new(NORMAL_ACTOR_VISUAL_BASE + 0x0002);
/// Host-local bounded Normal actor appearance variant (the mapping version, not
/// asset frame/variant data).
pub const NORMAL_ACTOR_VARIANT: u16 = NORMAL_ACTOR_VISUAL_MAPPING_VERSION;

/// Bounded semantic appearance for the only two content-validated Normal actor
/// kinds (`fallen1`, `zombie1`). Every other kind returns `None` and the caller
/// rejects it typed; no arbitrary asset id is ever synthesized. This is a
/// stable versioned host-local semantic mapping, NOT a claim about classic
/// sprite filenames, atlas coordinates or D2R art.
pub const fn normal_actor_appearance(kind: MonsterKind) -> Option<Appearance> {
    match kind {
        MonsterKind::Fallen1 => Some(Appearance::new(
            FALLEN1_ACTOR_VISUAL_ID,
            NORMAL_ACTOR_VARIANT,
        )),
        MonsterKind::Zombie1 => Some(Appearance::new(
            ZOMBIE1_ACTOR_VISUAL_ID,
            NORMAL_ACTOR_VARIANT,
        )),
    }
}

/// One offered card in the immutable bounded Normal level-2 offer hand captured from
/// the authoritative read-only view. Fields are private; only
/// [`capture_normal_level_up_offer`] constructs one from real authority state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NormalLevelUpCardFacts {
    index: u8,
    card_key: OfferCardKey,
    application: OfferCardApplication,
}

impl NormalLevelUpCardFacts {
    /// Zero-based canonical index of this card in the immutable offered hand (the exact
    /// value used by canonical `PickCard { index }`).
    pub const fn index(&self) -> u8 {
        self.index
    }

    /// Exact canonical catalog card identity (`skill:fireBolt`, `passive:warmth`, ...).
    pub const fn card_key(&self) -> OfferCardKey {
        self.card_key
    }

    /// Typed application status at the offer tick: supported held Fire/Ice rank-1 ->
    /// rank-2 upgrade, or an explicit unsupported card application.
    pub const fn application(&self) -> OfferCardApplication {
        self.application
    }
}

/// Immutable read-only facts for an actually displayed bounded Normal level-2 offer,
/// captured from the same authoritative [`GameView`] as presentation publication.
/// Fields are private and only [`capture_normal_level_up_offer`] builds one; a later
/// view read can never alter these captured facts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NormalLevelUpOfferFacts {
    offer_epoch: OfferEpoch,
    creation: OfferCreationKind,
    opened_tick: d2s_sim::Tick,
    opener: OpeningSkill,
    skip_remaining: u8,
    cards: Vec<NormalLevelUpCardFacts>,
}

impl NormalLevelUpOfferFacts {
    /// Monotonic immutable offer epoch allocating this hand (never reused/re-rendered).
    pub const fn offer_epoch(&self) -> OfferEpoch {
        self.offer_epoch
    }

    /// Explicit creation kind; always `OfferCreationKind::NormalLevelUp` here and never
    /// an opening first pick.
    pub const fn creation(&self) -> OfferCreationKind {
        self.creation
    }

    /// Authoritative tick whose end opened this hand.
    pub const fn opened_tick(&self) -> d2s_sim::Tick {
        self.opened_tick
    }

    /// Held opening skill whose level-2 pool produced this hand.
    pub const fn opener(&self) -> OpeningSkill {
        self.opener
    }

    /// Bounded per-run skip count remaining in the authoritative offer runtime.
    pub const fn skip_remaining(&self) -> u8 {
        self.skip_remaining
    }

    /// Offered cards in immutable roll/display order (`index 0, 1, 2`).
    pub fn cards(&self) -> &[NormalLevelUpCardFacts] {
        &self.cards
    }

    /// Number of offered cards in the immutable hand.
    pub fn len(&self) -> usize {
        self.cards.len()
    }

    /// Whether the immutable hand is empty (never for a reachable normal offer).
    pub fn is_empty(&self) -> bool {
        self.cards.is_empty()
    }

    /// Look up one offered card by its exact zero-based index.
    pub fn card(&self, index: u8) -> Option<&NormalLevelUpCardFacts> {
        self.cards.iter().find(|card| card.index == index)
    }
}

/// Capture immutable bounded Normal level-2 offer facts from one read-only
/// authoritative [`GameView`]. Returns `Ok(None)` when any other state is displayed
/// (HUD/playing, pause, opening first pick or the explicit unsupported non-opening
/// level-up state). Incoherent authority hand/runtime/application state fails typed via
/// [`NormalProjectionError::InvalidNormalLevelUpOffer`] rather than defaulting facts.
pub fn capture_normal_level_up_offer(
    view: &GameView<'_>,
) -> Result<Option<NormalLevelUpOfferFacts>, NormalProjectionError> {
    let PlayState::LevelUp(level) = view.state() else {
        return Ok(None);
    };
    if level.offer != LevelUpOffer::NormalLevelUp {
        return Ok(None);
    }
    level
        .validate_hand_contract()
        .map_err(NormalProjectionError::InvalidNormalLevelUpOffer)?;
    let hand = level
        .hand
        .as_ref()
        .ok_or(NormalProjectionError::InvalidNormalLevelUpOffer(
            NormalOfferError::MissingHandIdentity,
        ))?;
    let runtime =
        view.normal_offer_runtime()
            .ok_or(NormalProjectionError::InvalidNormalLevelUpOffer(
                NormalOfferError::MissingHandIdentity,
            ))?;
    runtime
        .validate()
        .map_err(NormalProjectionError::InvalidNormalLevelUpOffer)?;
    runtime
        .validate_open_hand(hand)
        .map_err(NormalProjectionError::InvalidNormalLevelUpOffer)?;
    let opener = hand
        .opener
        .ok_or(NormalProjectionError::InvalidNormalLevelUpOffer(
            NormalOfferError::NormalOfferMissingOpener,
        ))?;
    let mut cards = Vec::with_capacity(hand.len());
    for index in 0..hand.len() {
        let index = u8::try_from(index).map_err(|_| {
            NormalProjectionError::InvalidNormalLevelUpOffer(
                NormalOfferError::HandCardCountMismatch {
                    expected: hand.len(),
                    found: hand.len(),
                },
            )
        })?;
        let application = view
            .normal_offer_card_application(index)
            .map_err(NormalProjectionError::InvalidNormalLevelUpOffer)?;
        cards.push(NormalLevelUpCardFacts {
            index,
            card_key: hand.offered_card_keys[usize::from(index)],
            application,
        });
    }
    Ok(Some(NormalLevelUpOfferFacts {
        offer_epoch: hand.offer_epoch,
        creation: hand.creation,
        opened_tick: hand.opened_tick,
        opener,
        skip_remaining: runtime.skip_remaining,
        cards,
    }))
}

/// Explicit typed error boundary for read-only conversion and publication
/// preparation. No variant substitutes a guessed default frame or position.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NormalProjectionError {
    /// Only the verified Normal mode flow is accepted; synthetic controllers are
    /// never silently converted through it.
    WrongMode {
        found: GameModeKind,
    },
    MissingNormalState,
    NonCanonicalTickDuration {
        numerator: u64,
        denominator: u64,
    },
    StaleEntityGeneration {
        key: DomainEntityKey,
        expected: u32,
    },
    EntityKeyMismatch {
        key: DomainEntityKey,
    },
    DuplicateEntityKey {
        key: DomainEntityKey,
    },
    MissingHero,
    /// A non-hero input is not a genuine authoritative
    /// [`NormalWorldActorProjection`] (for example a synthetic Foe whose
    /// `normal_world_actor` is `None`). It is refused explicitly rather than
    /// fabricated into a Normal actor from synthetic `FoeState` ids/distances or
    /// legacy stats.
    UnsupportedActorProjection {
        key: DomainEntityKey,
    },
    /// The actor projection's raw `MonsterId`, its `FoeId` projection id, its
    /// payload key and the generation-scoped `GameView::monster_key` linkage do
    /// not agree. No random or generated identity is ever invented.
    ActorIdentityMismatch {
        key: DomainEntityKey,
    },
    /// The actor projection and the authoritative read-only world view disagree
    /// about this actor's identity, position, facing, half health, mode, alive
    /// state or verified attack timing.
    ActorViewMismatch {
        key: DomainEntityKey,
    },
    /// Only `fallen1` and `zombie1` have a bounded host semantic visual id; any
    /// other actor kind is rejected typed rather than assigned an arbitrary id.
    UnsupportedActorKind {
        key: DomainEntityKey,
        kind: MonsterKind,
    },
    /// The authoritative actor mode and its raw animation semantic disagree
    /// (for example an `Attack` animation while the mode is `Normal`, or an
    /// `Unavailable` animation while the mode is `Attack`). The truthful
    /// unavailable actor reason is never emitted for an attacking actor.
    ActorAnimationModeMismatch {
        key: DomainEntityKey,
    },
    /// The actor's animation is typed unavailable for a source reason this
    /// bounded adapter does not recognize. It fails closed rather than being
    /// coerced to the hero reason or a guessed pose.
    ActorAnimationUnavailable {
        key: DomainEntityKey,
        reason: NormalWorldAnimationUnavailable,
    },
    /// The actor's verified source attack timing cannot be represented by the
    /// strictly validated client timed-attack contract (for example a
    /// non-positive or non-reduced fps rational, a frame/event mismatch or a
    /// clock at/past completion). This is a genuine typed incompatibility and
    /// never falls back to a fabricated pose or guessed timing.
    InvalidActorAttackAnimation {
        key: DomainEntityKey,
        error: TimedAttackError,
    },
    /// The verified source attack fps rational does not fit the bounded client
    /// protocol integer components. A future monster with out-of-range timing
    /// remains explicitly unrepresentable instead of rounding or truncating.
    ActorAttackTimingOutOfRange {
        key: DomainEntityKey,
    },
    /// Caller-supplied semantic clip facts named an existing non-hero Normal
    /// actor. Actor animation is derived only from the authoritative world
    /// projection in this stage; facts may not overwrite/forge it.
    AnimationFactsForActor {
        key: DomainEntityKey,
    },
    PositionUnavailable {
        key: DomainEntityKey,
        reason: ProjectionUnavailable,
    },
    FacingUnavailable {
        key: DomainEntityKey,
        reason: ProjectionUnavailable,
    },
    /// The authoritative facing raw components are not a valid bounded unit
    /// vector for the client contract. No re-normalization or snap is attempted.
    InvalidFacing {
        key: DomainEntityKey,
        error: FacingError,
    },
    /// The authoritative projection reported an animation unavailability reason
    /// this bounded Normal hero mapping does not understand. The current hero
    /// reason (`AnimationStateNotModelled`) maps to the typed client
    /// unavailable state instead of failing; any other source reason fails
    /// closed rather than being guessed or replaced with a pose.
    AnimationUnavailable {
        key: DomainEntityKey,
        reason: ProjectionUnavailable,
    },
    InvalidAnimation {
        key: DomainEntityKey,
    },
    /// Typed animation facts named an entity that is not present in the current
    /// authoritative view.
    UnknownAnimationKey {
        key: DomainEntityKey,
    },
    UiUnavailable {
        field: &'static str,
        reason: ProjectionUnavailable,
    },
    UiSchema(UiSchemaError),
    /// The shared read-only Normal projectile datum mapping rejected an
    /// authoritative projectile view (identity/element/lifetime/facing/etc.).
    ProjectileProjection(NormalProjectileProjectionError),
    /// The staged fixture's authoritative view snapshot and the exact
    /// `NormalCombatWorld::view()` projectile set disagree; no actor/projectile
    /// view matching is weakened to counts.
    ProjectileViewMismatch,
    /// A mapped authoritative projectile's exact timing could not be
    /// represented by the strict client timed-projectile contract.
    InvalidProjectileAnimation {
        key: DomainEntityKey,
        error: TimedProjectileError,
    },
    /// The authoritative absolute clock (tick times 1,000 units) overflows the
    /// bounded safe clock domain; no clock is clamped or invented.
    ProjectileClockOutOfRange {
        tick: u64,
    },
    /// A bounded Normal level-2 offer cannot be projected without the real
    /// publisher's next snapshot sequence: forming a checked `NormalOfferIdentity`
    /// requires that exact sequence (or an exhausted publisher has no next frame),
    /// and inspection outside a publication context must not fabricate one.
    NormalOfferSnapshotSequenceUnavailable,
    /// Typed failure from the checked same-view Normal offer mapping
    /// (`capture_normal_offer_authority` / `map_normal_offer_presentation`).
    NormalOffer(Box<NormalOfferPresentationError>),
    /// The checked same-view mapping reported no normal offer even though the
    /// authoritative UI projection was a normal level-up screen (for example a
    /// dead hero or incoherent state). Never collapsed into an opening/HUD screen.
    NormalOfferNotPresent(NormalOfferNotPresentReason),
    /// Complete embedded Normal offer UI failed full frame/UI v6 validation.
    InvalidNormalOfferUi(Box<ProtocolError>),
    /// A bounded Normal level-2 offer's authoritative hand/runtime/application state was
    /// incoherent in the legacy read-only fact capture; never defaulted or guessed.
    InvalidNormalLevelUpOffer(NormalOfferError),
}

impl fmt::Display for NormalProjectionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WrongMode { found } => write!(
                f,
                "normal host projection requires Normal mode, found {} mode",
                found.name()
            ),
            Self::MissingNormalState => f.write_str("authoritative view has no Normal state"),
            Self::NonCanonicalTickDuration {
                numerator,
                denominator,
            } => write!(
                f,
                "authoritative tick duration {numerator}/{denominator} is not canonical 1/30"
            ),
            Self::StaleEntityGeneration { key, expected } => write!(
                f,
                "entity key generation {} does not match authoritative generation {expected}",
                key.generation().get()
            ),
            Self::EntityKeyMismatch { key } => {
                write!(f, "entity projection payload key does not match {key:?}")
            }
            Self::DuplicateEntityKey { key } => {
                write!(f, "duplicate authoritative domain entity key {key:?}")
            }
            Self::MissingHero => f.write_str("authoritative Normal view has no hero projection"),
            Self::UnsupportedActorProjection { key } => write!(
                f,
                "non-hero projection key {key:?} carries no genuine authoritative NormalWorldActorProjection"
            ),
            Self::ActorIdentityMismatch { key } => write!(
                f,
                "actor projection identity for {key:?} does not link to its authoritative actor key"
            ),
            Self::ActorViewMismatch { key } => write!(
                f,
                "actor projection for {key:?} does not match the authoritative Normal world view"
            ),
            Self::UnsupportedActorKind { key, kind } => write!(
                f,
                "Normal actor kind {kind:?} at {key:?} has no bounded semantic visual mapping"
            ),
            Self::ActorAnimationModeMismatch { key } => write!(
                f,
                "Normal actor {key:?} mode and raw animation semantic disagree"
            ),
            Self::ActorAnimationUnavailable { key, reason } => write!(
                f,
                "Normal actor {key:?} animation unavailable for unsupported reason {reason:?}"
            ),
            Self::InvalidActorAttackAnimation { key, error } => write!(
                f,
                "Normal actor {key:?} verified source attack animation is not representable: {error}"
            ),
            Self::ActorAttackTimingOutOfRange { key } => write!(
                f,
                "Normal actor {key:?} verified source attack timing exceeds the bounded client protocol range"
            ),
            Self::AnimationFactsForActor { key } => write!(
                f,
                "caller animation facts for non-hero Normal actor {key:?} are not supported"
            ),
            Self::PositionUnavailable { key, reason } => {
                write!(f, "position unavailable for {key:?}: {reason}")
            }
            Self::FacingUnavailable { key, reason } => {
                write!(f, "facing unavailable for {key:?}: {reason}")
            }
            Self::InvalidFacing { key, error } => {
                write!(f, "authoritative facing for {key:?} is invalid: {error}")
            }
            Self::AnimationUnavailable { key, reason } => {
                write!(f, "animation unavailable for {key:?}: {reason}")
            }
            Self::InvalidAnimation { key } => {
                write!(f, "animation facts for {key:?} are invalid")
            }
            Self::UnknownAnimationKey { key } => {
                write!(f, "animation facts name absent entity {key:?}")
            }
            Self::UiUnavailable { field, reason } => {
                write!(f, "UI field `{field}` unavailable: {reason}")
            }
            Self::UiSchema(error) => write!(f, "{error}"),
            Self::ProjectileProjection(error) => write!(f, "{error}"),
            Self::ProjectileViewMismatch => f.write_str(
                "staged fixture projectile snapshot disagrees with exact NormalCombatWorld::view() projectiles",
            ),
            Self::InvalidProjectileAnimation { key, error } => write!(
                f,
                "authoritative projectile {key:?} timing is not representable: {error}"
            ),
            Self::ProjectileClockOutOfRange { tick } => write!(
                f,
                "authoritative tick {tick} absolute clock exceeds the bounded projectile clock domain"
            ),
            Self::NormalOfferSnapshotSequenceUnavailable => f.write_str(
                "normal level-2 offer projection requires the real publisher's next snapshot sequence; no checked NormalOfferIdentity is fabricated",
            ),
            Self::NormalOffer(error) => {
                write!(f, "normal level-2 offer mapping failed: {error}")
            }
            Self::NormalOfferNotPresent(reason) => write!(
                f,
                "normal level-2 offer mapping reported no present offer for a level-up screen: {reason:?}"
            ),
            Self::InvalidNormalOfferUi(error) => {
                write!(f, "embedded normal level-2 offer UI failed full v6 validation: {error}")
            }
            Self::InvalidNormalLevelUpOffer(error) => {
                write!(f, "invalid normal level-up offer: {error}")
            }
        }
    }
}

impl std::error::Error for NormalProjectionError {}

impl From<NormalProjectileProjectionError> for NormalProjectionError {
    fn from(error: NormalProjectileProjectionError) -> Self {
        Self::ProjectileProjection(error)
    }
}

/// Exact preserved authoritative attack timing for one Normal actor in verified
/// `Attack` mode. `frame`/`frames_per_direction`/`event_fired`/`attack` mirror
/// the world view's semantic animation result; the fps rational, event frame
/// and action clock come from the public read-only `MonsterDefinition` timing
/// and `NormalWorldActorView` at this tick (source time is 30,000 units per
/// second). These are the same exact facts carried losslessly by frame protocol
/// v6 `ClientAnimation::TimedAttack` (availability carries from v5); this sidecar boundary remains available
/// for host inspection and is never a rounded `AnimState`. Protocol/host
/// presentation availability only — not live Classic attack rendering
/// acceptance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NormalActorAttackBoundary {
    pub attack: AttackMode,
    pub frame: u32,
    pub frames_per_direction: u32,
    pub event_fired: bool,
    /// Verified source fps rational from the actor's content-bound definition.
    pub fps_numerator: i64,
    pub fps_denominator: u64,
    /// Verified source attack event frame from the definition timing.
    pub event_frame: u32,
    /// Authoritative action clock in source time units (30,000 per second).
    pub action_clock_units: i64,
}

/// One authoritative Normal world actor cloned into the immutable host actor
/// boundary (exact Q16.16 position, checked continuous facing, exact half health,
/// raw mode/animation and preserved attack timing). Cloned from read-only public
/// simulation views; never mutable world access and never a parallel history.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NormalActorBoundaryActor {
    /// Generation-scoped domain key linked to the raw `MonsterId` by
    /// `GameView::monster_key` (no Bevy id, no RNG-generated key).
    pub key: DomainEntityKey,
    pub id: MonsterId,
    pub kind: MonsterKind,
    /// Exact raw Q16.16 position transported as the client `Position`.
    pub position: Position,
    /// Checked continuous `Facing` (no re-normalization/cardinal snap).
    pub facing: Facing,
    /// Bounded host-local semantic appearance (`fallen1`/`zombie1` only).
    pub appearance: Appearance,
    /// Client animation to present for a live actor in this frame:
    /// `Unavailable(ActorModeDoesNotDistinguishIdleWalkOrStand)` for source
    /// `MonsterMode::Normal`, or `TimedAttack(ClientTimedAttackState)` with
    /// exact source-timed metadata for authoritative `MonsterMode::Attack`.
    pub animation: ClientAnimation,
    /// Exact raw authoritative animation semantic cloned from the world view
    /// (preserves `Attack` facts for the next richer timing stage).
    pub source_animation: NormalWorldActorAnimation,
    pub health_half: u32,
    pub max_health_half: u32,
    /// Whether the actor is alive (`health_half > 0`). Dead actors stay in the
    /// boundary with `alive == false` but are not emitted as live presentation
    /// entities (their presentation key is retired/tombstoned).
    pub alive: bool,
    pub mode: MonsterMode,
    /// Preserved exact attack timing when `mode` is `Attack`; `None` in plain
    /// `Normal` mode.
    pub attack: Option<NormalActorAttackBoundary>,
    /// Authoritative action clock in source time units (30,000/second).
    pub action_clock_units: i64,
    pub cooldown_units: i64,
    pub chilled_for_units: i64,
}

/// Grounded boundary for an active bounded Normal staged-fixture world. Actors
/// are cloned in authoritative ascending `MonsterId` order with the explicit
/// fixture marker. Authoritative live projectiles are cloned through the shared
/// read-only projectile datum boundary in ascending generation-scoped
/// `DomainEntityId::Projectile` key order and projected as typed
/// `TimedProjectile` presentation entities; gems remain counted only. This is
/// an explicit staged fixture boundary, not a complete world visual pipeline.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NormalStagedActorBoundary {
    pub scenario: NormalWorldScenarioKind,
    pub staged_fixture: bool,
    pub opening: NormalFixtureOpening,
    pub actors: Vec<NormalActorBoundaryActor>,
    /// Live authoritative projectiles mapped from exact
    /// `NormalCombatWorld::view()` objects in ascending generation-scoped
    /// domain key order. Each entry carries its exact raw position/facing,
    /// closed semantic appearance, timing datum and read-only host-side
    /// speed/damage/radius/hits/chill/timer/residual observations.
    pub projectiles: Vec<NormalProjectileBoundaryItem>,
    /// Authoritative live projectile count in the world view at this tick;
    /// equals `projectiles.len()`.
    pub world_projectile_count: usize,
    /// Authoritative live XP gem count in the world view at this tick; gems are
    /// not yet projected as presentation entities.
    pub world_gem_count: usize,
}

/// Explicit boundary describing the additional Normal-world actor projections
/// available in the current bounded Normal view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NormalActorBoundary {
    /// No active bounded Normal combat world: the legacy movement/opening-hand
    /// Normal slice exposes only the hero and has no grounded world actors,
    /// projectiles or gems.
    NoActiveWorld,
    /// The bounded staged-fixture Normal world is active with cloned immutable
    /// authoritative actor values and its explicit fixture marker.
    StagedFixture(NormalStagedActorBoundary),
}

/// Captured frame/stream metadata validated from the authoritative `GameView`.
/// All values are transport integers/rationals (no floating-point time).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct NormalFrameMeta {
    pub session: SessionId,
    pub generation: GenerationId,
    pub tick: Tick,
    pub tick_duration: TickDuration,
}

/// Read-only typed entity inspection produced without animation facts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NormalEntityView {
    pub key: DomainEntityKey,
    pub position: Position,
    pub facing: Facing,
    pub appearance: Appearance,
    /// Explicit typed client animation availability: the authoritative hero
    /// maps to `Unavailable(HeroAnimationNotModelled)` unless real validated
    /// typed semantic clip facts were supplied during projection preparation,
    /// in which case this is `Known(state)`. Never an inferred idle pose.
    pub animation: ClientAnimation,
}

/// Read-only inspection of the authoritative Normal view. This is available
/// even before animation profile/asset metadata exists: the hero's animation
/// is explicit typed `Unavailable(HeroAnimationNotModelled)`, which is valid
/// first-class presentation data for publication as well as inspection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NormalInspection {
    pub meta: NormalFrameMeta,
    pub ui: UiSnapshot,
    pub hero: NormalEntityView,
    pub actors: NormalActorBoundary,
    pub profile: NormalProfileIdentity,
    /// Mechanisms explicitly not implemented by the bounded Normal slice.
    pub unsupported_mechanisms: &'static [NormalUnsupportedMechanism],
    pub scope: &'static str,
}

/// Caller-supplied typed semantic animation facts for publication.
///
/// The host does not derive animation from movement, attack state, distance,
/// cooldown or default values. Callers may only pass actual typed semantic clip
/// facts keyed by an existing authoritative hero [`DomainEntityKey`]; entries
/// are validated (`AnimState::validate`, finite/typed fields only) and stored as
/// explicit `ClientAnimation::Known(state)` with the bounded mapping. Absence
/// of facts keeps the authoritative typed unavailable state; it is never
/// wrapped into `Known` or an idle pose. Keys not present in the current view
/// are rejected as [`NormalProjectionError::UnknownAnimationKey`]; facts naming
/// an existing Normal actor are rejected as
/// [`NormalProjectionError::AnimationFactsForActor`] (actor animation is derived
/// only from the authoritative actor projection in this stage).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NormalAnimationFacts {
    states: BTreeMap<DomainEntityKey, ClientAnimation>,
}

impl NormalAnimationFacts {
    pub fn new() -> Self {
        Self::default()
    }

    /// Insert validated typed semantic clip facts as explicit
    /// `ClientAnimation::Known`. A zero-duration animation is rejected
    /// explicitly rather than wrapped.
    pub fn insert(
        &mut self,
        key: DomainEntityKey,
        state: AnimState,
    ) -> Result<(), NormalProjectionError> {
        state
            .validate()
            .map_err(|_| NormalProjectionError::InvalidAnimation { key })?;
        self.states.insert(key, ClientAnimation::Known(state));
        Ok(())
    }

    pub fn get(&self, key: DomainEntityKey) -> Option<ClientAnimation> {
        self.states.get(&key).copied()
    }

    pub fn len(&self) -> usize {
        self.states.len()
    }

    pub fn is_empty(&self) -> bool {
        self.states.is_empty()
    }
}

/// Semantic visual id for one evidenced Sorceress opening card. Local to the
/// host presentation contract; not an exact D2R/classic asset identifier.
pub const fn opening_skill_visual_id(skill: OpeningSkill) -> VisualId {
    VisualId::new(0x0100 + opening_skill_code(skill) as u32)
}

/// Semantic title text template id for one opening skill.
pub const fn opening_skill_title_text_id(skill: OpeningSkill) -> UiTextId {
    UiTextId::new(0x0100 + opening_skill_code(skill))
}

/// Semantic description text template id for one opening skill.
pub const fn opening_skill_description_text_id(skill: OpeningSkill) -> UiTextId {
    UiTextId::new(0x0200 + opening_skill_code(skill))
}

/// Host-local semantic appearance for the hero entity.
pub const fn hero_appearance() -> Appearance {
    Appearance::new(HERO_VISUAL_ID, HERO_VARIANT)
}

const fn opening_skill_code(skill: OpeningSkill) -> u16 {
    match skill {
        OpeningSkill::FireBolt => 1,
        OpeningSkill::ChargedBolt => 2,
        OpeningSkill::IceBolt => 3,
    }
}

/// Validate and capture session/generation/tick/tick-duration metadata from the
/// authoritative read-only view. Non-Normal controllers and non-canonical tick
/// durations fail explicitly.
pub fn frame_meta(view: &GameView<'_>) -> Result<NormalFrameMeta, NormalProjectionError> {
    if view.mode() != GameModeKind::Normal || !view.is_normal() {
        return Err(NormalProjectionError::WrongMode { found: view.mode() });
    }
    if view.normal().is_none() {
        return Err(NormalProjectionError::MissingNormalState);
    }
    let duration = view.tick_duration_metadata();
    let numerator = duration.numerator_seconds();
    let denominator = duration.denominator_seconds();
    if numerator != 1 || denominator != 30 {
        return Err(NormalProjectionError::NonCanonicalTickDuration {
            numerator,
            denominator,
        });
    }
    Ok(NormalFrameMeta {
        session: SessionId::new(view.session_id().get()),
        generation: GenerationId::new(view.generation_id().get()),
        tick: Tick::new(view.tick().get()),
        tick_duration: CANONICAL_TICK_DURATION,
    })
}

/// Convert the authoritative projection inputs to typed read-only inspection.
///
/// The hero maps to explicit `Unavailable(HeroAnimationNotModelled)`; each
/// genuine authoritative Normal staged-fixture actor is mapped through its
/// exact raw position/facing, bounded `fallen1`/`zombie1` semantic appearance and
/// truthful typed animation, and cloned into the grounded
/// [`NormalActorBoundary`]. A synthetic controller is rejected rather than
/// converted, and a non-hero input without a genuine
/// `NormalWorldActorProjection` fails typed.
pub fn inspect_view(view: &GameView<'_>) -> Result<NormalInspection, NormalProjectionError> {
    inspect_view_with_sequence(view, None)
}

/// Same read-only inspection with an optional next publisher snapshot
/// sequence. A bounded Normal level-2 offer requires that exact sequence to
/// form a checked `NormalOfferIdentity`; callers with a real host publisher
/// pass `publisher.next_sequence()`. Without one (or when exhausted) the
/// inspection fails typed with
/// [`NormalProjectionError::NormalOfferSnapshotSequenceUnavailable`] instead
/// of fabricating an identity. Non-offer screens ignore the sequence.
pub(crate) fn inspect_view_with_sequence(
    view: &GameView<'_>,
    next_sequence: Option<u64>,
) -> Result<NormalInspection, NormalProjectionError> {
    let meta = frame_meta(view)?;
    let mapped_ui = client_ui_with_sequence(view, next_sequence)?;
    let ui = mapped_ui.ui;
    let (mut entity_views, actors) = collect_entity_views(view, None)?;
    let hero_index = entity_views
        .iter()
        .position(|(key, _)| key.domain() == DomainEntityId::Hero)
        .ok_or(NormalProjectionError::MissingHero)?;
    let (_, hero) = entity_views.remove(hero_index);
    // Remaining entity views must correspond exactly to the live actors in the
    // grounded boundary (dead actors are boundary-only and retracted).
    let expected_live: BTreeSet<DomainEntityKey> = match &actors {
        NormalActorBoundary::NoActiveWorld => BTreeSet::new(),
        NormalActorBoundary::StagedFixture(staged) => staged
            .actors
            .iter()
            .filter(|actor| actor.alive)
            .map(|actor| actor.key)
            .chain(staged.projectiles.iter().map(|projectile| projectile.key))
            .collect(),
    };
    for (key, _) in &entity_views {
        if !expected_live.contains(key) {
            return Err(NormalProjectionError::ActorViewMismatch { key: *key });
        }
    }
    if entity_views.len() != expected_live.len() {
        let key = expected_live
            .iter()
            .find(|key| !entity_views.iter().any(|(present, _)| present == *key))
            .copied()
            .unwrap_or(hero.key);
        return Err(NormalProjectionError::ActorViewMismatch { key });
    }
    let normal = view
        .normal()
        .ok_or(NormalProjectionError::MissingNormalState)?;
    Ok(NormalInspection {
        meta,
        ui,
        hero,
        actors,
        profile: normal.profile.clone(),
        unsupported_mechanisms: view.unsupported_normal_mechanisms(),
        scope: NORMAL_SLICE_SCOPE,
    })
}

/// Borrowed read-only projection view consumed by
/// [`d2s_client_api::ProjectionAdapter`].
///
/// It holds the actual authoritative [`GameView`] borrow and a pre-validated,
/// deterministic conversion of that view. The adapter only reads through
/// `visit_entities`/`ui_snapshot`; the renderer never receives a mutable
/// controller, and snapshotting never mutates the controller.
pub struct NormalProjectionView<'a> {
    view: GameView<'a>,
    meta: NormalFrameMeta,
    entities: Vec<(DomainEntityKey, ProjectedEntity)>,
    ui: UiSnapshot,
    actors: NormalActorBoundary,
    normal_offer: Option<NormalOfferPresentation>,
}

impl fmt::Debug for NormalProjectionView<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NormalProjectionView")
            .field("meta", &self.meta)
            .field("entities", &self.entities)
            .field("ui", &self.ui)
            .field("actors", &self.actors)
            .finish_non_exhaustive()
    }
}

impl<'a> NormalProjectionView<'a> {
    /// Build a validated projection view from the authoritative borrow plus
    /// caller-supplied typed semantic clip facts. Entities with validated facts
    /// carry explicit `ClientAnimation::Known`; entities without facts carry the
    /// authoritative typed `ClientAnimation::Unavailable` reason and remain
    /// valid for honest publication. Nothing is mutated.
    pub fn try_new(
        view: GameView<'a>,
        animation_facts: &NormalAnimationFacts,
    ) -> Result<Self, NormalProjectionError> {
        Self::try_new_with_sequence(view, animation_facts, None)
    }

    /// Publication-only projection with the real host publisher's next
    /// snapshot sequence. Used by [`crate::NormalController`] immediately
    /// before publication so a bounded Normal level-2 offer is mapped once from
    /// this same `GameView` borrow into a checked `NormalOfferFrame` bound to
    /// that exact sequence/tick/UI revision. The returned view carries the
    /// same-view immutable `NormalOfferPresentation` for sealed-frame binding
    /// after the publisher commits.
    pub(crate) fn try_new_for_publication(
        view: GameView<'a>,
        animation_facts: &NormalAnimationFacts,
        next_sequence: u64,
    ) -> Result<Self, NormalProjectionError> {
        Self::try_new_with_sequence(view, animation_facts, Some(next_sequence))
    }

    fn try_new_with_sequence(
        view: GameView<'a>,
        animation_facts: &NormalAnimationFacts,
        next_sequence: Option<u64>,
    ) -> Result<Self, NormalProjectionError> {
        let meta = frame_meta(&view)?;
        let mapped_ui = client_ui_with_sequence(&view, next_sequence)?;
        let (entity_views, actors) = collect_entity_views(&view, Some(animation_facts))?;
        let mut entities = Vec::with_capacity(entity_views.len());
        for (key, entity) in entity_views {
            entities.push((
                key,
                ProjectedEntity {
                    visual: entity.appearance.visual,
                    variant: entity.appearance.variant,
                    position: entity.position,
                    facing: entity.facing,
                    animation: entity.animation,
                },
            ));
        }
        Ok(Self {
            view,
            meta,
            entities,
            ui: mapped_ui.ui,
            actors,
            normal_offer: mapped_ui.normal_offer,
        })
    }

    /// Same-view checked Normal offer presentation constructed for this
    /// publication attempt, if the authoritative state is a bounded Normal
    /// level-2 offer.
    pub(crate) fn normal_offer_presentation(&self) -> Option<&NormalOfferPresentation> {
        self.normal_offer.as_ref()
    }

    /// Consume the projection and take the same-view Normal offer presentation
    /// for post-publication sealed-frame binding.
    pub(crate) fn into_normal_offer_presentation(self) -> Option<NormalOfferPresentation> {
        self.normal_offer
    }

    pub fn meta(&self) -> NormalFrameMeta {
        self.meta
    }

    pub fn entities(&self) -> &[(DomainEntityKey, ProjectedEntity)] {
        &self.entities
    }

    pub fn ui(&self) -> &UiSnapshot {
        &self.ui
    }

    pub fn actor_boundary(&self) -> NormalActorBoundary {
        self.actors.clone()
    }

    /// Mapped live authoritative projectiles in ascending generation-scoped
    /// domain key order, or an empty slice when no bounded world is active.
    pub fn projectiles(&self) -> &[NormalProjectileBoundaryItem] {
        match &self.actors {
            NormalActorBoundary::NoActiveWorld => &[],
            NormalActorBoundary::StagedFixture(staged) => &staged.projectiles,
        }
    }

    /// The authoritative read-only source view this projection borrows from.
    pub fn source_view(&self) -> &GameView<'_> {
        &self.view
    }
}

impl ReadOnlyProjectionView for NormalProjectionView<'_> {
    type Key = DomainEntityKey;

    fn visit_entities(&self, visit: &mut dyn FnMut(Self::Key, ProjectedEntity)) {
        for (key, entity) in &self.entities {
            visit(*key, *entity);
        }
    }

    fn ui_snapshot(&self) -> UiSnapshot {
        self.ui.clone()
    }

    // The bounded Normal slice has no pending cosmetic event source; the
    // default empty repeatable visitor is intentional (no invented events).
}

/// Exact authoritative absolute source clock for one tick in the explicit
/// 30,000 units/second domain (`tick * 1,000`), rejected rather than clamped if
/// it exceeds the bounded safe integer clock domain.
pub(crate) fn absolute_clock_units_for_tick(tick_raw: u64) -> Result<i64, NormalProjectionError> {
    let ticks = i64::try_from(tick_raw)
        .map_err(|_| NormalProjectionError::ProjectileClockOutOfRange { tick: tick_raw })?;
    let units = ticks
        .checked_mul(TIME_UNITS_PER_TICK)
        .ok_or(NormalProjectionError::ProjectileClockOutOfRange { tick: tick_raw })?;
    if !(0..=MAX_TIMED_PROJECTILE_CLOCK_UNITS).contains(&units) {
        return Err(NormalProjectionError::ProjectileClockOutOfRange { tick: tick_raw });
    }
    Ok(units)
}

/// Build the canonical projected entity for one authoritative mapped projectile
/// at `tick`: exact raw position/facing, closed semantic projectile appearance
/// (never hero/monster) and strict frame protocol v6 `TimedProjectile` timing.
pub(crate) fn projectile_projected_entity(
    item: &NormalProjectileBoundaryItem,
    tick: d2s_sim::Tick,
) -> Result<ProjectedEntity, NormalProjectionError> {
    let absolute_clock_units = absolute_clock_units_for_tick(tick.get())?;
    let state = timed_projectile_state(item, absolute_clock_units).map_err(|error| {
        NormalProjectionError::InvalidProjectileAnimation {
            key: item.key,
            error,
        }
    })?;
    Ok(ProjectedEntity {
        visual: item.appearance.semantic_visual_id(),
        variant: item.appearance.variant(),
        position: item.position,
        facing: item.facing,
        animation: ClientAnimation::TimedProjectile(state),
    })
}

fn collect_entity_views(
    view: &GameView<'_>,
    facts: Option<&NormalAnimationFacts>,
) -> Result<
    (
        Vec<(DomainEntityKey, NormalEntityView)>,
        NormalActorBoundary,
    ),
    NormalProjectionError,
> {
    if view.mode() != GameModeKind::Normal || !view.is_normal() {
        return Err(NormalProjectionError::WrongMode { found: view.mode() });
    }
    if view.normal().is_none() {
        return Err(NormalProjectionError::MissingNormalState);
    }
    let fixture = view.normal_staged_fixture();
    let combat_world = view.normal_world();
    let sim_generation = view.generation_id();
    let tick = view.tick();
    let mut raw_inputs = Vec::new();
    view.visit_entity_projections(&mut |key, input| raw_inputs.push((key, input)));
    let expected_generation = sim_generation.get();
    let mut entities: BTreeMap<DomainEntityKey, NormalEntityView> = BTreeMap::new();
    let mut seen_keys: BTreeSet<DomainEntityKey> = BTreeSet::new();
    let mut actor_entries: Vec<NormalActorBoundaryActor> = Vec::new();
    for (key, input) in raw_inputs {
        if key.generation().get() != expected_generation {
            return Err(NormalProjectionError::StaleEntityGeneration {
                key,
                expected: expected_generation,
            });
        }
        if !seen_keys.insert(key) {
            return Err(NormalProjectionError::DuplicateEntityKey { key });
        }
        match input {
            EntityProjectionInput::Hero(hero) => {
                if hero.key != key {
                    return Err(NormalProjectionError::EntityKeyMismatch { key });
                }
                let entity = convert_hero(key, hero.position, hero.facing, hero.animation, facts)?;
                entities.insert(key, entity);
            }
            EntityProjectionInput::Foe(foe) => {
                let actor = require_actor_projection(key, &foe)?;
                let actor_entry =
                    convert_actor(view, fixture.as_ref(), combat_world, key, &foe, actor)?;
                if actor_entry.alive {
                    // Live actors publish as presentation entities; dead actors
                    // stay in the boundary but are retracted (never a forged
                    // death animation or resurrected authority).
                    let entity = NormalEntityView {
                        key,
                        position: actor_entry.position,
                        facing: actor_entry.facing,
                        appearance: actor_entry.appearance,
                        animation: actor_entry.animation,
                    };
                    entities.insert(key, entity);
                }
                actor_entries.push(actor_entry);
            }
        }
    }
    // Exact authoritative projectile projection from `NormalCombatWorld::view()`
    // objects through the shared read-only datum boundary. The staged fixture
    // snapshot must agree with the exact combat-world projectile view; counts
    // alone are never accepted in place of exact identity/values.
    let mut projectile_items: Vec<NormalProjectileBoundaryItem> = Vec::new();
    match combat_world {
        Some(world) => {
            let world_view = world.view();
            if let Some(fixture) = &fixture
                && fixture.world.projectiles != world_view.projectiles
            {
                return Err(NormalProjectionError::ProjectileViewMismatch);
            }
            let boundary = project_normal_world_view(sim_generation, world.rules(), &world_view)
                .map_err(NormalProjectionError::ProjectileProjection)?;
            projectile_items = match boundary {
                NormalProjectileBoundary::Active(active) => active.projectiles,
                NormalProjectileBoundary::NoActiveWorld => Vec::new(),
            };
        }
        None => {
            if fixture.is_some() {
                return Err(NormalProjectionError::ProjectileViewMismatch);
            }
        }
    }
    let mut projectile_keys: BTreeSet<DomainEntityKey> = BTreeSet::new();
    for item in &projectile_items {
        let expected_key =
            DomainEntityKey::new(sim_generation, DomainEntityId::Projectile(item.id));
        if item.key != expected_key || item.key.generation() != sim_generation {
            return Err(NormalProjectionError::EntityKeyMismatch { key: item.key });
        }
        if !seen_keys.insert(item.key) || !projectile_keys.insert(item.key) {
            return Err(NormalProjectionError::DuplicateEntityKey { key: item.key });
        }
        let projected = projectile_projected_entity(item, tick)?;
        let entity = NormalEntityView {
            key: item.key,
            position: projected.position,
            facing: projected.facing,
            appearance: d2s_client_api::Appearance::new(projected.visual, projected.variant),
            animation: projected.animation,
        };
        entities.insert(item.key, entity);
    }
    let actors = match fixture {
        Some(fixture) => {
            if actor_entries.len() != fixture.world.actors.len() {
                let key = fixture
                    .world
                    .actors
                    .get(actor_entries.len())
                    .map_or_else(|| view.hero_key(), |actor| view.monster_key(actor.id));
                return Err(NormalProjectionError::ActorViewMismatch { key });
            }
            for (entry, world_actor) in actor_entries.iter().zip(fixture.world.actors.iter()) {
                if entry.id != world_actor.id {
                    return Err(NormalProjectionError::ActorViewMismatch {
                        key: view.monster_key(world_actor.id),
                    });
                }
            }
            let world_projectile_count = projectile_items.len();
            NormalActorBoundary::StagedFixture(NormalStagedActorBoundary {
                scenario: fixture.scenario,
                staged_fixture: fixture.staged_fixture,
                opening: fixture.opening,
                actors: actor_entries,
                projectiles: projectile_items,
                world_projectile_count,
                world_gem_count: fixture.world.gems.len(),
            })
        }
        None => {
            if let Some(entry) = actor_entries.first() {
                return Err(NormalProjectionError::ActorViewMismatch { key: entry.key });
            }
            NormalActorBoundary::NoActiveWorld
        }
    };
    if let Some(facts) = facts {
        for &key in facts.states.keys() {
            if key.domain() != DomainEntityId::Hero
                && (seen_keys.contains(&key) || projectile_keys.contains(&key))
            {
                return Err(NormalProjectionError::AnimationFactsForActor { key });
            }
            if !entities.contains_key(&key) {
                return Err(NormalProjectionError::UnknownAnimationKey { key });
            }
        }
    }
    if !entities
        .keys()
        .any(|key| key.domain() == DomainEntityId::Hero)
    {
        return Err(NormalProjectionError::MissingHero);
    }
    Ok((entities.into_iter().collect(), actors))
}

/// Require the Foe projection input to carry a genuine authoritative
/// [`NormalWorldActorProjection`]. A synthetic Foe (`normal_world_actor == None`)
/// is refused explicitly and never converted into a Normal actor.
fn require_actor_projection(
    key: DomainEntityKey,
    foe: &FoeProjectionInput,
) -> Result<&NormalWorldActorProjection, NormalProjectionError> {
    foe.normal_world_actor
        .as_ref()
        .ok_or(NormalProjectionError::UnsupportedActorProjection { key })
}

/// Convert one genuine authoritative Normal actor projection into its immutable
/// boundary entry (or a typed rejection). Every field is cloned/copied from the
/// read-only `GameView` public views; nothing is inferred, re-normalized or
/// fabricated.
fn convert_actor(
    view: &GameView<'_>,
    fixture: Option<&NormalStagedFixtureProjection>,
    combat_world: Option<&d2s_sim::normal_world::NormalCombatWorld>,
    key: DomainEntityKey,
    foe: &FoeProjectionInput,
    actor: &NormalWorldActorProjection,
) -> Result<NormalActorBoundaryActor, NormalProjectionError> {
    if foe.key != key || actor.key != key {
        return Err(NormalProjectionError::EntityKeyMismatch { key });
    }
    if foe.id.get() != actor.id.get() || view.monster_key(actor.id) != key {
        return Err(NormalProjectionError::ActorIdentityMismatch { key });
    }
    let Some(fixture) = fixture else {
        // A genuine actor projection cannot exist without an active bounded
        // world; fail closed instead of inventing one.
        return Err(NormalProjectionError::ActorViewMismatch { key });
    };
    let Some(world_actor) = fixture
        .world
        .actors
        .iter()
        .find(|candidate| candidate.id == actor.id)
    else {
        return Err(NormalProjectionError::ActorViewMismatch { key });
    };
    if world_actor.kind != actor.kind
        || world_actor.position != actor.position
        || world_actor.facing != actor.facing
        || world_actor.health_half != actor.health_half
        || world_actor.max_health_half != actor.max_health_half
        || world_actor.mode != actor.mode
        || world_actor.animation != actor.animation
        || world_actor.alive != (actor.health_half > 0)
    {
        return Err(NormalProjectionError::ActorViewMismatch { key });
    }
    let appearance =
        normal_actor_appearance(actor.kind).ok_or(NormalProjectionError::UnsupportedActorKind {
            key,
            kind: actor.kind,
        })?;
    let position = Position::from_raw(actor.position.x.raw(), actor.position.y.raw());
    let facing = {
        let (x_raw, y_raw) = actor.facing.raw_components();
        Facing::from_fixed(FixedCoord::from_raw(x_raw), FixedCoord::from_raw(y_raw))
            .map_err(|error| NormalProjectionError::InvalidFacing { key, error })?
    };
    let (animation, attack) = match &actor.animation {
        NormalWorldActorAnimation::Unavailable { reason } => {
            if !actor.mode.is_normal() {
                return Err(NormalProjectionError::ActorAnimationModeMismatch { key });
            }
            let animation = map_actor_unavailable_reason(key, *reason)?;
            (animation, None)
        }
        NormalWorldActorAnimation::Attack {
            attack,
            frame,
            frames_per_direction,
            event_fired,
        } => {
            match actor.mode {
                MonsterMode::Attack {
                    attack: mode_attack,
                    event_fired: mode_event,
                } if mode_attack == *attack && mode_event == *event_fired => {}
                _ => return Err(NormalProjectionError::ActorAnimationModeMismatch { key }),
            }
            // Preserve the exact verified source timing (definition fps/event
            // frame and read-only world action clock) and carry it losslessly as
            // the frame protocol v6 source-timed attack availability variant
            // (animation tags carried from v5).
            let timing = actor_attack_timing(
                combat_world,
                key,
                actor.id,
                *attack,
                *frame,
                *frames_per_direction,
                *event_fired,
                world_actor,
            )?;
            let timed = map_actor_attack_animation(key, &timing)?;
            (ClientAnimation::TimedAttack(timed), Some(timing))
        }
    };
    Ok(NormalActorBoundaryActor {
        key,
        id: actor.id,
        kind: actor.kind,
        position,
        facing,
        appearance,
        animation,
        source_animation: actor.animation.clone(),
        health_half: actor.health_half,
        max_health_half: actor.max_health_half,
        alive: world_actor.alive,
        mode: actor.mode,
        attack,
        action_clock_units: world_actor.action_clock_units,
        cooldown_units: world_actor.cooldown_units,
        chilled_for_units: world_actor.chilled_for_units,
    })
}

/// Map one raw Normal actor unavailable reason to the typed client unavailable
/// state. Only the truthful source `Normal` mode reason maps; an unrecognized
/// future source reason fails closed with the actor-specific error variant (it
/// is never mapped to the hero reason or a guessed pose).
fn map_actor_unavailable_reason(
    key: DomainEntityKey,
    reason: NormalWorldAnimationUnavailable,
) -> Result<ClientAnimation, NormalProjectionError> {
    match reason {
        NormalWorldAnimationUnavailable::NormalModeDoesNotDistinguishIdleWalkOrStand => {
            Ok(ClientAnimation::Unavailable(
                AnimationUnavailable::ActorModeDoesNotDistinguishIdleWalkOrStand,
            ))
        }
        // The source enum is currently closed with the single truthful Normal
        // reason above; a future source reason must fail closed typed here.
        #[allow(unreachable_patterns)]
        other => Err(NormalProjectionError::ActorAnimationUnavailable { key, reason: other }),
    }
}

#[allow(clippy::too_many_arguments)]
fn actor_attack_timing(
    combat_world: Option<&d2s_sim::normal_world::NormalCombatWorld>,
    key: DomainEntityKey,
    id: MonsterId,
    attack: AttackMode,
    frame: u32,
    frames_per_direction: u32,
    event_fired: bool,
    world_actor: &NormalWorldActorView,
) -> Result<NormalActorAttackBoundary, NormalProjectionError> {
    let world = combat_world.ok_or(NormalProjectionError::ActorViewMismatch { key })?;
    let monster = world
        .actor(id)
        .ok_or(NormalProjectionError::ActorViewMismatch { key })?;
    let timing = monster.definition().attack_timing(attack);
    if timing.frames_per_direction() != frames_per_direction {
        return Err(NormalProjectionError::ActorViewMismatch { key });
    }
    Ok(NormalActorAttackBoundary {
        attack,
        frame,
        frames_per_direction,
        event_fired,
        fps_numerator: timing.fps_numerator(),
        fps_denominator: timing.fps_denominator(),
        event_frame: timing.event_frame(),
        action_clock_units: world_actor.action_clock_units,
    })
}

/// Map exact preserved authoritative attack timing into the strictly validated
/// client frame protocol v6 timed-attack state. No timing is rounded, clamped
/// or inferred: genuine incompatibilities are typed errors.
fn map_actor_attack_animation(
    key: DomainEntityKey,
    timing: &NormalActorAttackBoundary,
) -> Result<ClientTimedAttackState, NormalProjectionError> {
    let mode = match timing.attack {
        AttackMode::A1 => TimedAttackMode::A1,
        AttackMode::A2 => TimedAttackMode::A2,
    };
    let numerator = u32::try_from(timing.fps_numerator)
        .ok()
        .filter(|value| *value > 0)
        .ok_or(NormalProjectionError::ActorAttackTimingOutOfRange { key })?;
    let denominator = u32::try_from(timing.fps_denominator)
        .ok()
        .filter(|value| *value > 0)
        .ok_or(NormalProjectionError::ActorAttackTimingOutOfRange { key })?;
    let frame_rate = TimedAttackFrameRate::new(numerator, denominator)
        .map_err(|error| NormalProjectionError::InvalidActorAttackAnimation { key, error })?;
    let state = ClientTimedAttackState::new(
        mode,
        frame_rate,
        timing.frames_per_direction,
        timing.event_frame,
        timing.action_clock_units,
    )
    .map_err(|error| NormalProjectionError::InvalidActorAttackAnimation { key, error })?;
    if state.frame != timing.frame || state.event_fired != timing.event_fired {
        return Err(NormalProjectionError::ActorViewMismatch { key });
    }
    Ok(state)
}

fn convert_hero(
    key: DomainEntityKey,
    position: ProjectionField<WorldPosition>,
    facing: ProjectionField<WorldFacing>,
    animation: ProjectionField<AnimationProjection>,
    facts: Option<&NormalAnimationFacts>,
) -> Result<NormalEntityView, NormalProjectionError> {
    let position = match position {
        ProjectionField::Available(point) => {
            // Exact raw Q16.16 integer transport; never float, never inferred.
            Position::from_raw(point.x.raw(), point.y.raw())
        }
        ProjectionField::Unavailable(reason) => {
            return Err(NormalProjectionError::PositionUnavailable { key, reason });
        }
    };
    let facing = match facing {
        ProjectionField::Available(unit) => {
            let (x_raw, y_raw) = unit.raw_components();
            // Checked fixed-point acceptance only: no re-normalization, no
            // cardinal snap, no y-axis inversion. Sprite-direction mapping is
            // a renderer/profile concern.
            Facing::from_fixed(FixedCoord::from_raw(x_raw), FixedCoord::from_raw(y_raw))
                .map_err(|error| NormalProjectionError::InvalidFacing { key, error })?
        }
        ProjectionField::Unavailable(reason) => {
            return Err(NormalProjectionError::FacingUnavailable { key, reason });
        }
    };
    let source_animation = match animation {
        ProjectionField::Unavailable(reason) => match reason {
            ProjectionUnavailable::AnimationStateNotModelled => {
                ClientAnimation::Unavailable(AnimationUnavailable::HeroAnimationNotModelled)
            }
            other => {
                return Err(NormalProjectionError::AnimationUnavailable { key, reason: other });
            }
        },
        // `AnimationProjection` is intentionally uninhabited: the current
        // authoritative model cannot supply animation through it.
        ProjectionField::Available(never) => match never {},
    };
    let animation = match facts.and_then(|facts| facts.get(key)) {
        Some(animation) => animation,
        None => source_animation,
    };
    Ok(NormalEntityView {
        key,
        position,
        facing,
        appearance: hero_appearance(),
        animation,
    })
}

struct MappedUi {
    ui: UiSnapshot,
    normal_offer: Option<NormalOfferPresentation>,
}

/// Map the authoritative UI projection into a complete client snapshot.
///
/// `next_sequence` is required only for a bounded Normal level-2 offer: its
/// `UiScreen::NormalOffer` payload must carry a checked `NormalOfferIdentity`
/// bound to that exact publication sequence, the authoritative canonical tick
/// metadata and the actual view UI revision. Inspection without a publisher
/// sequence (or an exhausted publisher) fails typed instead of fabricating an
/// identity. Every other screen is independent of the sequence.
fn client_ui_with_sequence(
    view: &GameView<'_>,
    next_sequence: Option<u64>,
) -> Result<MappedUi, NormalProjectionError> {
    let input = view.ui_projection();
    let revision = input.revision.get();
    match input.screen {
        UiProjectionScreen::Hud(hud) => {
            let screen = UiScreen::Hud(HudUi {
                life: hud.life,
                max_life: hud.max_life,
                mana: require_ui_field(hud.mana, "mana")?,
                max_mana: require_ui_field(hud.max_mana, "max_mana")?,
                level: require_ui_field(hud.level, "level")?,
                experience: require_ui_field(hud.experience, "experience")?,
                experience_to_next: require_ui_field(hud.experience_to_next, "experience_to_next")?,
                gold: require_ui_field(hud.gold, "gold")?,
                kills: require_ui_field(hud.kills, "kills")?,
                elapsed_ticks: hud.elapsed_ticks,
            });
            let snapshot = UiSnapshot::new(revision, screen);
            snapshot
                .validate()
                .map_err(NormalProjectionError::UiSchema)?;
            Ok(MappedUi {
                ui: snapshot,
                normal_offer: None,
            })
        }
        UiProjectionScreen::Pause => {
            let snapshot = UiSnapshot::new(revision, UiScreen::Pause);
            snapshot
                .validate()
                .map_err(NormalProjectionError::UiSchema)?;
            Ok(MappedUi {
                ui: snapshot,
                normal_offer: None,
            })
        }
        UiProjectionScreen::LevelUp(level) if level.offer == LevelUpOffer::NormalLevelUp => {
            let sequence = next_sequence
                .ok_or(NormalProjectionError::NormalOfferSnapshotSequenceUnavailable)?;
            let meta = frame_meta(view)?;
            let ui_revision = view.ui_revision().get();
            let identity = NormalOfferIdentity::new(
                SnapshotId::new(meta.session, meta.generation, sequence),
                meta.tick,
                ui_revision,
            )
            .map_err(|error| {
                NormalProjectionError::NormalOffer(Box::new(
                    NormalOfferPresentationError::InvalidIdentity(error),
                ))
            })?;
            let presentation = match map_normal_offer_presentation(identity, view)
                .map_err(|error| NormalProjectionError::NormalOffer(Box::new(error)))?
            {
                NormalOfferPresentationOutcome::Presentation(presentation) => *presentation,
                NormalOfferPresentationOutcome::NotNormalOffer(reason) => {
                    return Err(NormalProjectionError::NormalOfferNotPresent(reason));
                }
            };
            let embedded = Arc::new(presentation.frame().clone());
            let snapshot = UiSnapshot::new(ui_revision, UiScreen::NormalOffer(embedded));
            snapshot
                .validate()
                .map_err(NormalProjectionError::UiSchema)?;
            // Full frame/UI v6 validation: checked offer DTO invariants and
            // identity.ui_revision == UiSnapshot.revision.
            validate_ui_snapshot(&snapshot)
                .map_err(|error| NormalProjectionError::InvalidNormalOfferUi(Box::new(error)))?;
            Ok(MappedUi {
                ui: snapshot,
                normal_offer: Some(presentation),
            })
        }
        UiProjectionScreen::LevelUp(level) => {
            // Opening first-pick and the explicit legacy unsupported
            // non-opening level-up keep their exact `UiScreen::LevelUp`
            // mapping (opening cards unchanged; canonical empty offers list for
            // the legacy unsupported state). Only the bounded Normal level-2
            // offer maps to `UiScreen::NormalOffer` above.
            let screen = UiScreen::LevelUp(LevelUpUi {
                offers: level
                    .offers
                    .iter()
                    .map(|offer| CardOfferUi {
                        visual: opening_skill_visual_id(offer.skill),
                        variant: u16::from(offer.level),
                        title: opening_skill_title_text_id(offer.skill),
                        description: opening_skill_description_text_id(offer.skill),
                    })
                    .collect(),
            });
            let snapshot = UiSnapshot::new(revision, screen);
            snapshot
                .validate()
                .map_err(NormalProjectionError::UiSchema)?;
            Ok(MappedUi {
                ui: snapshot,
                normal_offer: None,
            })
        }
    }
}

fn require_ui_field<T: Copy>(
    field: ProjectionField<T>,
    name: &'static str,
) -> Result<T, NormalProjectionError> {
    match field {
        ProjectionField::Available(value) => Ok(value),
        ProjectionField::Unavailable(reason) => Err(NormalProjectionError::UiUnavailable {
            field: name,
            reason,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use d2s_sim::ids::FoeId;
    use d2s_sim::synthetic::Health;

    #[test]
    fn actor_visual_mapping_is_bounded_to_fallen1_and_zombie1() {
        assert_eq!(NORMAL_ACTOR_VISUAL_MAPPING_VERSION, 1);
        assert_eq!(NORMAL_ACTOR_VARIANT, 1);
        let fallen = normal_actor_appearance(MonsterKind::Fallen1).unwrap();
        let zombie = normal_actor_appearance(MonsterKind::Zombie1).unwrap();
        assert_eq!(fallen, Appearance::new(VisualId::new(0x0201), 1));
        assert_eq!(zombie, Appearance::new(VisualId::new(0x0202), 1));
        // Disjoint from the hero (0x0001) and opening-skill (0x0100+) blocks.
        for appearance in [fallen, zombie] {
            assert!(appearance.visual.get() >= NORMAL_ACTOR_VISUAL_BASE);
            assert!(appearance.visual.get() < NORMAL_ACTOR_VISUAL_BASE + 0x0100);
            assert_ne!(appearance.visual, HERO_VISUAL_ID);
            for skill in [
                OpeningSkill::FireBolt,
                OpeningSkill::ChargedBolt,
                OpeningSkill::IceBolt,
            ] {
                assert_ne!(appearance.visual, opening_skill_visual_id(skill));
            }
        }
        assert_ne!(fallen.visual, zombie.visual);
    }

    #[test]
    fn normal_mode_unavailable_reason_maps_only_to_actor_reason() {
        let key = DomainEntityKey::new(
            d2s_sim::GenerationId::new(1),
            DomainEntityId::Foe(FoeId::new(1)),
        );
        let mapped = map_actor_unavailable_reason(
            key,
            NormalWorldAnimationUnavailable::NormalModeDoesNotDistinguishIdleWalkOrStand,
        )
        .unwrap();
        assert_eq!(
            mapped,
            ClientAnimation::Unavailable(
                AnimationUnavailable::ActorModeDoesNotDistinguishIdleWalkOrStand
            )
        );
        assert_ne!(
            mapped,
            ClientAnimation::Unavailable(AnimationUnavailable::HeroAnimationNotModelled)
        );
    }

    #[test]
    fn synthetic_foe_without_normal_world_actor_is_rejected_typed() {
        let key = DomainEntityKey::new(
            d2s_sim::GenerationId::new(3),
            DomainEntityId::Foe(FoeId::new(3)),
        );
        let synthetic_foe = FoeProjectionInput {
            key,
            id: FoeId::new(3),
            health: Health::full(5).unwrap(),
            distance: 10,
            target_eligible: true,
            position: ProjectionField::Unavailable(ProjectionUnavailable::PositionNotModelled),
            facing: ProjectionField::Unavailable(ProjectionUnavailable::FacingNotModelled),
            animation: ProjectionField::Unavailable(
                ProjectionUnavailable::AnimationStateNotModelled,
            ),
            normal_world_actor: None,
        };
        assert_eq!(
            require_actor_projection(key, &synthetic_foe).unwrap_err(),
            NormalProjectionError::UnsupportedActorProjection { key }
        );
    }
    #[test]
    fn attack_mapping_is_exact_and_genuine_incompatibilities_stay_typed() {
        let key = DomainEntityKey::new(
            d2s_sim::GenerationId::new(1),
            DomainEntityId::Foe(FoeId::new(1)),
        );
        let valid = NormalActorAttackBoundary {
            attack: AttackMode::A1,
            frame: 7,
            frames_per_direction: 10,
            event_fired: true,
            fps_numerator: 25,
            fps_denominator: 1,
            event_frame: 7,
            action_clock_units: 9_000,
        };
        let mapped = map_actor_attack_animation(key, &valid).unwrap();
        assert_eq!(mapped.mode, TimedAttackMode::A1);
        assert_eq!(mapped.frame, 7);
        assert!(mapped.event_fired);
        assert_eq!(mapped.frame_rate, TimedAttackFrameRate::new(25, 1).unwrap());
        assert_eq!(mapped.action_clock_units, 9_000);

        let mut non_reduced = valid;
        non_reduced.fps_numerator = 50;
        non_reduced.fps_denominator = 2;
        assert_eq!(
            map_actor_attack_animation(key, &non_reduced),
            Err(NormalProjectionError::InvalidActorAttackAnimation {
                key,
                error: TimedAttackError::NonReducedFrameRate {
                    numerator: 50,
                    denominator: 2
                }
            })
        );

        let mut negative_fps = valid;
        negative_fps.fps_numerator = -25;
        assert_eq!(
            map_actor_attack_animation(key, &negative_fps),
            Err(NormalProjectionError::ActorAttackTimingOutOfRange { key })
        );
        let mut wide_denominator = valid;
        wide_denominator.fps_denominator = u64::from(u32::MAX) + 1;
        assert_eq!(
            map_actor_attack_animation(key, &wide_denominator),
            Err(NormalProjectionError::ActorAttackTimingOutOfRange { key })
        );

        let mut past_completion = valid;
        past_completion.action_clock_units = 12_000;
        past_completion.frame = 9;
        assert_eq!(
            map_actor_attack_animation(key, &past_completion),
            Err(NormalProjectionError::InvalidActorAttackAnimation {
                key,
                error: TimedAttackError::ActionClockPastCompletion { units: 12_000 }
            })
        );

        let mut view_mismatch = valid;
        view_mismatch.frame = 6;
        assert_eq!(
            map_actor_attack_animation(key, &view_mismatch),
            Err(NormalProjectionError::ActorViewMismatch { key })
        );
    }
}
