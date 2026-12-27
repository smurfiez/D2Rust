//! Read-only projection inputs for the future `d2s-client-api` adapter.
//!
//! The simulation never depends on `d2s-client-api` or Bevy. This module exposes the data a
//! host-side `ReadOnlyProjectionView` implementation needs to map authoritative state into
//! presentation projections:
//!
//! - stable domain entity keys carrying the authoritative `GenerationId` (hero, foes and
//!   appended Normal-world projectile keys whose numeric ids never alias foe ids);
//! - a typed controller UI revision ([`UiRevision`]);
//! - hero/foe stats and action state, plus a deterministic read-only visitor of
//!   `NormalWorldProjectileView` data kept separate from the entity/frame collections;
//! - typed availability for presentation inputs the currently evidenced model does NOT define.
//!
//! Important honesty boundaries:
//! - The synthetic encounter has only a synthetic `distance` for foes and no authoritative
//!   hero position, facing or animation/frame state. Its positions/facings/animations are
//!   therefore reported as [`ProjectionField::Unavailable`] rather than assuming `distance`
//!   equals screen coordinates or inferring animation from range, velocity or cooldown.
//! - The verified Normal-mode slice reports the hero's genuine Q16.16 world position and
//!   continuous facing through [`WorldPosition`] / [`WorldFacing`] (host adapters map raw
//!   values to client-api presentation; simulation never imports that crate). Animation stays
//!   explicitly unavailable: no semantic clip/frame profile is fabricated.
//! - Presentation positions, if added later, are logical 800x600-style pixels (right/down).
//! - Mana/max-mana is NOT derived from Energy in synthetic mode: the synthetic prototype does
//!   not establish an Energy -> max mana relation. [`ProjectionUnavailable::ManaRelationNotEvidenced`]
//!   stays explicit there. The Normal slice reports verified level-1 35/35 mana (and zero
//!   ordinary cast cost) from the verified opening content manifest.
//! - The synthetic cast currency and synthetic XP fields are explicitly synthetic prototype
//!   amounts, not claimed D2 mana/experience rules; Normal mode stores those values at 0 and
//!   projects real Normal HUD fields instead.

use std::collections::BTreeSet;
use std::fmt;

use d2s_model::geometry::{Turn, UnitVector, WorldCoord, WorldPoint};
use d2s_model::{GenerationId, MAX_SAFE_INTEGER, NumericError, SupportedAct, SupportedClass, Tick};
use serde::Serialize;

use crate::game::{ActionState, GameView, LevelUpOffer, NormalModeState, PlayState};
use crate::ids::FoeId;
use crate::monster::{MonsterId, MonsterKind, MonsterMode};
use crate::normal_offers::{
    OfferCardApplication, OfferCardKey, OfferCreationKind, OfferEpoch, card_application,
    opening_skill_kind,
};
use crate::normal_world::{
    NormalCombatWorld, NormalWorldActorAnimation, NormalWorldProjectileView,
    NormalWorldScenarioKind, NormalWorldView,
};
use crate::opening::{Card, OpeningSkill};
use crate::projectiles::ProjectileId;
use crate::synthetic::Health;

/// Controller-owned model-level UI revision, bounded to the canonical JSON-safe integer range.
///
/// It increases exactly when the projected UI screen content changes (including ordinary tick
/// HUD `elapsed_ticks`/life updates, modal offer/card transitions and pause/resume), never on
/// host/renderer frames, failed transactions or NoAdvance calls. Unchanged screen content keeps
/// the same revision, matching the client-api adapter/keyframe comparison contract. The
/// canonical save identity stores its raw value, so the type enforces the same safe-integer
/// bound instead of allowing an unsaveable revision.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct UiRevision(u64);

impl UiRevision {
    /// Initial authoritative UI revision for a newly constructed controller.
    pub const INITIAL: Self = Self(1);
    /// Highest representable/savable UI revision (the canonical safe-integer bound).
    pub const MAX: Self = Self(MAX_SAFE_INTEGER);

    /// Construct a bounded UI revision.
    pub fn new(raw: u64) -> Result<Self, NumericError> {
        if raw > MAX_SAFE_INTEGER {
            Err(NumericError::AboveMaxSafeInteger)
        } else {
            Ok(Self(raw))
        }
    }

    /// Raw numeric value for canonical save identity and command validation.
    pub const fn get(self) -> u64 {
        self.0
    }

    /// Checked increment, rejecting values above the safe-integer bound without wrapping.
    pub fn checked_next(self) -> Result<Self, NumericError> {
        let next = self.0.checked_add(1).ok_or(NumericError::Overflow)?;
        if next > MAX_SAFE_INTEGER {
            Err(NumericError::Overflow)
        } else {
            Ok(Self(next))
        }
    }
}

impl fmt::Display for UiRevision {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Stable authoritative entity key for projection (`Key` of a future `ReadOnlyProjectionView`).
///
/// It carries the authoritative generation so a generation transition cannot alias old and new
/// domain entities. It is not a presentation slot or Bevy handle; the client adapter allocates
/// those monotonically.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DomainEntityKey {
    generation: GenerationId,
    domain: DomainEntityId,
}

impl DomainEntityKey {
    pub const fn new(generation: GenerationId, domain: DomainEntityId) -> Self {
        Self { generation, domain }
    }

    pub const fn generation(self) -> GenerationId {
        self.generation
    }

    pub const fn domain(self) -> DomainEntityId {
        self.domain
    }
}

/// Stable domain entity identity within a generation.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DomainEntityId {
    Hero,
    Foe(FoeId),
    /// Authoritative Normal-world projectile identity. Appended after the existing `Hero` and
    /// `Foe` variants so all existing key ordering is unchanged; a projectile id at the same
    /// raw numeric value as a `FoeId` is a distinct domain entity and never aliases it.
    Projectile(ProjectileId),
}

/// Typed validation failure for a projectile domain entity key or view visitor.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ProjectileIdentityError {
    /// Projectile ids are one-based; zero is never a valid identity.
    ZeroProjectileId,
    /// Raw projectile id is above the canonical JSON-safe integer bound.
    AboveSafeInteger { raw: u64 },
    /// Two projectile views carried one id, which would alias a single domain key.
    DuplicateProjectileId { id: ProjectileId },
}

impl fmt::Display for ProjectileIdentityError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ZeroProjectileId => f.write_str("projectile id must be non-zero"),
            Self::AboveSafeInteger { raw } => write!(
                f,
                "projectile id {raw} exceeds the canonical safe-integer bound {MAX_SAFE_INTEGER}"
            ),
            Self::DuplicateProjectileId { id } => {
                write!(
                    f,
                    "duplicate projectile id {} in projectile view set",
                    id.get()
                )
            }
        }
    }
}

impl std::error::Error for ProjectileIdentityError {}

fn validate_projectile_domain(id: ProjectileId) -> Result<DomainEntityId, ProjectileIdentityError> {
    if id.get() == 0 {
        return Err(ProjectileIdentityError::ZeroProjectileId);
    }
    if id.get() > MAX_SAFE_INTEGER {
        return Err(ProjectileIdentityError::AboveSafeInteger { raw: id.get() });
    }
    Ok(DomainEntityId::Projectile(id))
}

/// Deterministic read-only visitor over Normal-world projectile views.
///
/// Every projectile id is validated first (non-zero and within the canonical safe-integer
/// bound) and duplicate ids are rejected before any visit, so an invalid set never partially
/// aliases or emits keys. Visits happen in strictly ascending [`ProjectileId`] order with keys
/// carrying `generation` and [`DomainEntityId::Projectile`]. The input slice is only read.
pub fn visit_normal_world_projectile_views(
    generation: GenerationId,
    projectiles: &[NormalWorldProjectileView],
    visit: &mut dyn FnMut(DomainEntityKey, NormalWorldProjectileView),
) -> Result<(), ProjectileIdentityError> {
    let mut seen = BTreeSet::new();
    let mut ordered: Vec<(DomainEntityKey, &NormalWorldProjectileView)> =
        Vec::with_capacity(projectiles.len());
    for projectile in projectiles {
        let domain = validate_projectile_domain(projectile.id)?;
        if !seen.insert(projectile.id) {
            return Err(ProjectileIdentityError::DuplicateProjectileId { id: projectile.id });
        }
        ordered.push((DomainEntityKey::new(generation, domain), projectile));
    }
    ordered.sort_by_key(|(key, _)| *key);
    for (key, projectile) in ordered {
        visit(key, projectile.clone());
    }
    Ok(())
}

impl GameView<'_> {
    /// Stable generation-scoped domain key for a projectile id.
    ///
    /// The generation is the actual authoritative controller generation
    /// ([`GameView::generation_id`]) shared with the live Normal world; zero and
    /// above-safe-integer ids fail typed instead of aliasing or wrapping.
    pub fn projectile_key(
        &self,
        id: ProjectileId,
    ) -> Result<DomainEntityKey, ProjectileIdentityError> {
        let domain = validate_projectile_domain(id)?;
        Ok(DomainEntityKey::new(self.generation_id(), domain))
    }

    /// Visit live authoritative Normal-world projectiles in strictly ascending
    /// [`ProjectileId`] order with generation-scoped [`DomainEntityId::Projectile`] keys.
    ///
    /// Empty when no bounded Normal combat world is active (synthetic or movement-only Normal).
    /// This read-only visitor is separate from [`GameView::visit_entity_projections`] so no
    /// projectile is silently injected into the hero/foe presentation collection or client-api
    /// frame entities; it performs no time interpolation or trajectory reconstruction.
    pub fn visit_normal_world_projectile_projections(
        &self,
        visit: &mut dyn FnMut(DomainEntityKey, NormalWorldProjectileView),
    ) -> Result<(), ProjectileIdentityError> {
        let Some(world) = self.normal_world() else {
            return Ok(());
        };
        let view = world.view();
        visit_normal_world_projectile_views(self.generation_id(), &view.projectiles, visit)
    }
}

/// Why a projection input is not available from the current authoritative model/content.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ProjectionUnavailable {
    /// No authoritative hero/foe position exists in the current synthetic encounter; synthetic
    /// `distance` is not assumed to be a screen coordinate.
    PositionNotModelled,
    /// No authoritative facing direction exists in the current model.
    FacingNotModelled,
    /// No authoritative semantic animation timeline exists in the current model.
    AnimationStateNotModelled,
    /// The Energy -> max mana relation is not established by current content evidence, and the
    /// synthetic cast currency is not mana.
    ManaRelationNotEvidenced,
    /// Character level progression is not modelled in this prototype.
    LevelNotModelled,
    /// Experience and the next-level threshold are synthetic prototype amounts, not D2 XP rules.
    ExperienceRuleNotEvidenced,
    /// Gold is not modelled in this prototype.
    GoldNotModelled,
    /// Kill counting is not modelled in this prototype.
    KillsNotModelled,
    /// The bounded verified experience curve stops after level 2's 9-XP threshold; the
    /// subsequent `xpForLevel(3)` formula is outside the accepted exact slice.
    ExperienceSubsequentCurveNotEvidenced,
}

impl fmt::Display for ProjectionUnavailable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PositionNotModelled => f.write_str("authoritative position is not modelled"),
            Self::FacingNotModelled => f.write_str("authoritative facing is not modelled"),
            Self::AnimationStateNotModelled => {
                f.write_str("authoritative animation state is not modelled")
            }
            Self::ManaRelationNotEvidenced => {
                f.write_str("max mana from Energy is not evidenced by current content")
            }
            Self::LevelNotModelled => f.write_str("character level is not modelled"),
            Self::ExperienceRuleNotEvidenced => {
                f.write_str("D2 experience rules are not evidenced in this prototype")
            }
            Self::GoldNotModelled => f.write_str("gold is not modelled"),
            Self::KillsNotModelled => f.write_str("kill count is not modelled"),
            Self::ExperienceSubsequentCurveNotEvidenced => {
                f.write_str("experience threshold past the bounded level-2 curve is not evidenced")
            }
        }
    }
}

impl std::error::Error for ProjectionUnavailable {}

/// Typed projection input availability: either an authoritative value or an explicit reason.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ProjectionField<T> {
    Available(T),
    Unavailable(ProjectionUnavailable),
}

impl<T: Copy> ProjectionField<T> {
    pub const fn value(self) -> Option<T> {
        match self {
            Self::Available(value) => Some(value),
            Self::Unavailable(_) => None,
        }
    }

    pub const fn unavailable_reason(self) -> Option<ProjectionUnavailable> {
        match self {
            Self::Available(_) => None,
            Self::Unavailable(reason) => Some(reason),
        }
    }
}

/// Logical screen-space position in whole pixels (x right, y down), 800x600-style layout.
///
/// Not currently produced by the synthetic encounter because it has no authoritative position.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ScreenPointPx {
    pub x: i32,
    pub y: i32,
}

/// Logical screen-space facing as an 8-way cardinal index (0 = +x/right, increasing
/// counter-clockwise) matching the client presentation facing table.
///
/// Not currently produced because the authoritative model has no facing state.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ScreenFacing {
    pub cardinal: u8,
}

/// Authoritative world position projection input (bounded Q16.16 raw integers).
///
/// Used for real Normal-mode hero state. The host adapter converts the raw
/// integers to `d2s-client-api` `Position::from_raw` at the presentation
/// boundary; simulation never imports the client API. The old synthetic
/// prototype reports this field as typed unavailable (`PositionNotModelled`).
pub type WorldPosition = WorldPoint;

/// Authoritative continuous world facing projection input (normalized Q16.16
/// unit vector, never an 8-way sprite cardinal or animation frame).
///
/// Used for real Normal-mode hero state; the host adapter maps raw components
/// to `d2s-client-api` `Facing::from_fixed`. Synthetic mode stays typed
/// unavailable.
pub type WorldFacing = UnitVector;

/// Authoritative quantized world/projectile direction in full-turn positions
/// (`0 = +x/east`, advancing clockwise; see `d2s_model::geometry::Turn`).
///
/// Preserved as the exact raw turn for projectile projection and future
/// direction-table lookup; never replaced by a cardinal or animation frame.
pub type WorldDirection = Turn;

/// Authoritative bounded Q16.16 world radius (raw integer magnitude).
pub type WorldRadius = WorldCoord;

/// Authoritative animation projection input.
///
/// The current model has no authoritative animation/frame timeline (no grounded semantic action,
/// facing-dependent clip, sequence or duration state). Every hero/foe projection therefore
/// reports `ProjectionField::Unavailable(ProjectionUnavailable::AnimationStateNotModelled)`.
/// This type is intentionally uninhabited today so a host adapter cannot fabricate or receive an
/// `Available` animation value until grounded authoritative animation state exists; future
/// grounded fields must extend/replace this type rather than inferring animation from synthetic
/// range, velocity or cooldown.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AnimationProjection {}

/// Read-only hero projection input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeroProjectionInput {
    pub key: DomainEntityKey,
    pub class: SupportedClass,
    pub act: SupportedAct,
    /// Whether initial facts come from verified `d2s-content` or the explicit synthetic fixture.
    pub content_verified: bool,
    pub health: Health,
    /// Verified base attributes (from `sorceress.base_attributes`); `None` for the synthetic
    /// prototype, which has no content-backed attributes.
    pub attributes: Option<crate::content::HeroAttributes>,
    /// Synthetic prototype cast currency. This is NOT mana; do not map it to mana.
    pub cast_currency: u32,
    /// Synthetic prototype XP amount (not D2 experience).
    pub synthetic_xp: u32,
    pub pending_level_ups: u32,
    pub action: Option<ActionState>,
    pub position: ProjectionField<WorldPosition>,
    pub facing: ProjectionField<WorldFacing>,
    /// Always explicitly unavailable until authoritative animation/frame semantics exist.
    pub animation: ProjectionField<AnimationProjection>,
}

/// Read-only projection of one authoritative Normal staging-fixture actor.
///
/// Reuses the bounded world's semantic animation result (`Attack` with its verified timing
/// frame or typed `Unavailable` in plain `Normal` mode, where source does not distinguish
/// idle/chase/stand). There is no invented clip, cardinal direction or frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NormalWorldActorProjection {
    pub key: DomainEntityKey,
    pub id: MonsterId,
    pub kind: MonsterKind,
    pub position: WorldPoint,
    pub facing: UnitVector,
    pub health_half: u32,
    pub max_health_half: u32,
    pub mode: MonsterMode,
    pub animation: NormalWorldActorAnimation,
}

/// Read-only staged-fixture marker plus the bounded world's read-only view.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct NormalStagedFixtureProjection {
    pub scenario: NormalWorldScenarioKind,
    pub staged_fixture: bool,
    pub opening: crate::game::NormalFixtureOpening,
    pub world: NormalWorldView,
}

/// Read-only foe projection input.
///
/// For the synthetic prototype, `health`/`distance`/`target_eligible` are the legacy synthetic
/// fields and positions/facings are typed unavailable. For Normal staged-fixture actors derived
/// from the authoritative world, `normal_world_actor` is the typed authoritative projection
/// (exact half health, kind, position, facing and semantic animation from the world view); the
/// legacy `health`, `distance` and `target_eligible` fields are not authority and `distance` is
/// kept at 0 with eligibility false so no synthetic rule is implied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoeProjectionInput {
    pub key: DomainEntityKey,
    pub id: FoeId,
    pub health: Health,
    /// Synthetic prototype distance in test distance units, not screen pixels.
    pub distance: u32,
    /// Synthetic eligibility predicate (alive and within synthetic cast range).
    pub target_eligible: bool,
    pub position: ProjectionField<WorldPosition>,
    pub facing: ProjectionField<WorldFacing>,
    /// Always explicitly unavailable until authoritative animation/frame semantics exist.
    pub animation: ProjectionField<AnimationProjection>,
    /// Authoritative Normal staged-fixture actor projection when this foe input represents a
    /// bounded Normal world actor; `None` for the synthetic prototype.
    pub normal_world_actor: Option<NormalWorldActorProjection>,
}

/// Source `lifeShown(life, maxLife)` presentation pair in whole life points.
///
/// Pinned `/src/game/life.ts:117..124`: `max = floor(maxLife)` and
/// `now = min(max, max(0, ceil(life)))`. For the bounded half-point authority this is
/// `max = max_half / 2` and `now = min(max, ceil(current_half / 2))`, so a living 0.5 half
/// point reads `1` and never `0`. This is presentation only; authority stays in `HealthHalf`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub struct NormalLifeShown {
    pub current: u32,
    pub max: u32,
}

/// Exact integer `lifeShown` conversion from half-point authority to displayed whole life.
#[allow(clippy::manual_div_ceil)] // const fn: `u64::div_ceil` is not const-stable on this toolchain
pub const fn normal_life_shown(current_half: u32, max_half: u32) -> NormalLifeShown {
    let max = max_half / 2;
    let rounded_up = (current_half as u64 + 1) / 2;
    let current = if rounded_up > max as u64 {
        max
    } else {
        rounded_up as u32
    };
    NormalLifeShown { current, max }
}

/// One entity's projection input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EntityProjectionInput {
    Hero(HeroProjectionInput),
    Foe(FoeProjectionInput),
}

impl EntityProjectionInput {
    pub fn key(&self) -> DomainEntityKey {
        match self {
            Self::Hero(hero) => hero.key,
            Self::Foe(foe) => foe.key,
        }
    }

    pub fn position(&self) -> ProjectionField<WorldPosition> {
        match self {
            Self::Hero(hero) => hero.position,
            Self::Foe(foe) => foe.position,
        }
    }

    pub fn facing(&self) -> ProjectionField<WorldFacing> {
        match self {
            Self::Hero(hero) => hero.facing,
            Self::Foe(foe) => foe.facing,
        }
    }

    pub fn animation(&self) -> ProjectionField<AnimationProjection> {
        match self {
            Self::Hero(hero) => hero.animation,
            Self::Foe(foe) => foe.animation,
        }
    }
}

/// One offered card on the level-up screen, mapped from authoritative card state.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct OfferedCardProjection {
    pub skill: OpeningSkill,
    pub level: u8,
    /// Evidenced skill name (client-api owns visual id/text mapping).
    pub name: &'static str,
    /// 1 = Fire, 2 = Lightning, 3 = Cold.
    pub tree: u8,
}

impl OfferedCardProjection {
    pub fn from_card(card: Card) -> Self {
        Self {
            skill: card.skill,
            level: card.level,
            name: card.name(),
            tree: card.tree(),
        }
    }
}

/// One offered card identity/application in the bounded Normal level-2 offer projection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NormalLevelUpCardProjection {
    /// Zero-based index of this card in the immutable hand / `PickCard { index }` domain.
    pub index: u8,
    /// Exact canonical catalog card key (`skill:fireBolt`, `passive:warmth`, ...).
    pub card_key: OfferCardKey,
    /// Typed application status at this tick (supported held rank upgrade or explicit
    /// unsupported card application).
    pub application: OfferCardApplication,
}

/// Stable typed semantic data for the immutable bounded Normal level-2 offer hand
/// displayed at this tick: epoch, creation kind, opened tick, held opener, bounded
/// remaining skip count and the canonical card keys in roll order with per-card
/// application status. This is never an opening hand and fabricates no text/visual ids.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NormalLevelUpOfferProjection {
    pub offer_epoch: OfferEpoch,
    pub creation: OfferCreationKind,
    pub opened_tick: Tick,
    pub opener: OpeningSkill,
    pub skip_remaining: u8,
    pub cards: Vec<NormalLevelUpCardProjection>,
}

/// Level-up screen projection input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LevelUpProjectionInput {
    pub offer: LevelUpOffer,
    pub offer_tick: Tick,
    /// Opening first-pick cards in canonical tree order; empty for a bounded Normal
    /// level-2 offer and for the explicit unsupported non-opening state.
    pub offers: Vec<OfferedCardProjection>,
    /// True for the explicit unsupported non-opening level-up state (empty offers).
    pub unsupported_non_opening: bool,
    /// Immutable bounded Normal level-2 offer facts; `Some` exactly when the displayed
    /// offer is `LevelUpOffer::NormalLevelUp` with coherent authoritative hand/runtime, so
    /// an empty opening `offers` list is never mistaken for no hand. `None` for the opening
    /// first pick, the unsupported non-opening state, and non-Normal/synthetic views.
    pub normal_offer: Option<NormalLevelUpOfferProjection>,
}

/// HUD projection input.
///
/// Only life/max-life and elapsed ticks are authoritative/evidenced here. Mana/max-mana, level,
/// experience, experience-to-next, gold and kills are explicitly typed unavailable rather than
/// fabricated valid HUD counters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HudProjectionInput {
    pub life: u32,
    pub max_life: u32,
    pub mana: ProjectionField<u32>,
    pub max_mana: ProjectionField<u32>,
    pub level: ProjectionField<u32>,
    pub experience: ProjectionField<u64>,
    pub experience_to_next: ProjectionField<u64>,
    pub gold: ProjectionField<u64>,
    pub kills: ProjectionField<u32>,
    pub elapsed_ticks: u64,
}

/// Complete UI input for client-api snapshot mapping.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UiProjectionInput {
    pub revision: UiRevision,
    pub screen: UiProjectionScreen,
}

/// Screen variant mapped from authoritative `PlayState`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UiProjectionScreen {
    Hud(HudProjectionInput),
    LevelUp(LevelUpProjectionInput),
    Pause,
}

impl UiProjectionInput {
    /// Build from authoritative controller state. The client adapter maps this into the
    /// versioned `UiSnapshot` screen; unavailable fields remain explicit.
    pub fn from_parts(
        revision: UiRevision,
        tick: Tick,
        state: &PlayState,
        hero: &crate::game::HeroState,
        rules: &crate::synthetic::SyntheticRules,
        synthetic_xp: u32,
        pending_level_ups: u32,
    ) -> Self {
        Self {
            revision,
            screen: project_ui_screen(
                tick,
                state,
                hero,
                rules,
                synthetic_xp,
                pending_level_ups,
                None,
                None,
            ),
        }
        // `synthetic_xp` and `pending_level_ups` are intentionally not used by the HUD
        // experience fields: the synthetic prototype amounts are not D2 experience rules.
        // Keep them out of presentation until evidenced; hero/synthetic controls are exposed on
        // HeroProjectionInput for prototype tests.
    }

    /// Build from authoritative controller state including the optional Normal-mode
    /// substate and optional active bounded combat world. Normal HUD fields are available only
    /// when a validated Normal substate is supplied; synthetic games keep the existing
    /// typed-unavailable fields unchanged. When an active world is present the HUD life/level/
    /// XP/XP-to-next derive from that world's authoritative half health and `ExperienceProgress`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn from_parts_with_normal(
        revision: UiRevision,
        tick: Tick,
        state: &PlayState,
        hero: &crate::game::HeroState,
        rules: &crate::synthetic::SyntheticRules,
        synthetic_xp: u32,
        pending_level_ups: u32,
        normal: Option<&NormalModeState>,
        normal_world: Option<&NormalCombatWorld>,
    ) -> Self {
        Self {
            revision,
            screen: project_ui_screen(
                tick,
                state,
                hero,
                rules,
                synthetic_xp,
                pending_level_ups,
                normal,
                normal_world,
            ),
        }
    }
}

/// Build the immutable bounded Normal level-2 offer projection from the same authoritative
/// controller state passed to [`project_ui_screen`]. Returns `None` outside
/// `LevelUpOffer::NormalLevelUp` and for synthetic/legacy views without the authoritative
/// world/runtime backbone; it never invents keys, epochs or application status.
fn normal_level_up_offer_projection(
    level: &crate::game::LevelUpState,
    normal: Option<&NormalModeState>,
    normal_world: Option<&NormalCombatWorld>,
) -> Option<NormalLevelUpOfferProjection> {
    if level.offer != LevelUpOffer::NormalLevelUp {
        return None;
    }
    let hand = level.hand.as_ref()?;
    let runtime = normal?.offer_runtime.as_ref()?;
    level.validate_hand_contract().ok()?;
    runtime.validate_open_hand(hand).ok()?;
    let opener = hand.opener?;
    let world = normal_world?;
    let held_rank = world.skills().rank_of_skill(opening_skill_kind(opener));
    let mut cards = Vec::with_capacity(hand.len());
    for index in 0..hand.len() {
        let index = u8::try_from(index).ok()?;
        let card_key = hand.offered_card_keys[usize::from(index)];
        let application = card_application(opener, card_key, held_rank).ok()?;
        cards.push(NormalLevelUpCardProjection {
            index,
            card_key,
            application,
        });
    }
    Some(NormalLevelUpOfferProjection {
        offer_epoch: hand.offer_epoch,
        creation: hand.creation,
        opened_tick: hand.opened_tick,
        opener,
        skip_remaining: runtime.skip_remaining,
        cards,
    })
}

/// Project the authoritative UI screen content for controller state.
///
/// The controller compares this pure projection before and after every authoritative transition
/// and bumps its UI revision exactly when the screen content changes. Client-api adapters map
/// the returned screen to a versioned `UiSnapshot`; two different `UiProjectionScreen` values
/// always map to different client-api screens, and equal screens map to equal client-api screens.
#[allow(clippy::too_many_arguments)]
pub(crate) fn project_ui_screen(
    tick: Tick,
    state: &PlayState,
    hero: &crate::game::HeroState,
    rules: &crate::synthetic::SyntheticRules,
    synthetic_xp: u32,
    _pending_level_ups: u32,
    normal: Option<&NormalModeState>,
    normal_world: Option<&NormalCombatWorld>,
) -> UiProjectionScreen {
    match state {
        PlayState::Playing => UiProjectionScreen::Hud(hud_input(
            tick,
            hero,
            rules,
            synthetic_xp,
            normal,
            normal_world,
        )),
        PlayState::Paused => UiProjectionScreen::Pause,
        PlayState::LevelUp(level) => UiProjectionScreen::LevelUp(LevelUpProjectionInput {
            offer: level.offer,
            offer_tick: level.offer_tick,
            offers: level
                .cards
                .iter()
                .copied()
                .map(OfferedCardProjection::from_card)
                .collect(),
            unsupported_non_opening: level.offer == LevelUpOffer::UnsupportedNonOpeningLevelUp,
            normal_offer: normal_level_up_offer_projection(level, normal, normal_world),
        }),
    }
}

/// Verified Sorceress level-1 experience threshold (`/src/game/experience.ts`
/// `xpForLevel(1) = 5`). Only the level-1 opening threshold is modelled in the
/// Normal slice; later positive curves are not invented here.
pub const NORMAL_LEVEL_1_XP_TO_NEXT: u64 = 5;

fn hud_input(
    tick: Tick,
    hero: &crate::game::HeroState,
    _rules: &crate::synthetic::SyntheticRules,
    _synthetic_xp: u32,
    normal: Option<&NormalModeState>,
    normal_world: Option<&NormalCombatWorld>,
) -> HudProjectionInput {
    let (life, max_life, mana, max_mana, level, experience, experience_to_next, gold, kills) =
        match (normal, normal_world) {
            (Some(normal), Some(world)) => {
                let shown =
                    normal_life_shown(world.hero_health().current(), world.hero_health().max());
                let experience_to_next = match world.level() {
                    1 => ProjectionField::Available(NORMAL_LEVEL_1_XP_TO_NEXT),
                    2 => ProjectionField::Available(crate::pickups::XP_FOR_LEVEL_2),
                    _ => ProjectionField::Unavailable(
                        ProjectionUnavailable::ExperienceSubsequentCurveNotEvidenced,
                    ),
                };
                (
                    shown.current,
                    shown.max,
                    ProjectionField::Available(normal.mana_current),
                    ProjectionField::Available(normal.mana_max),
                    ProjectionField::Available(world.level()),
                    ProjectionField::Available(world.xp_into_level()),
                    experience_to_next,
                    ProjectionField::Available(normal.run_gold),
                    ProjectionField::Available(normal.kills),
                )
            }
            (Some(normal), None) => (
                hero.health.current(),
                hero.health.max(),
                ProjectionField::Available(normal.mana_current),
                ProjectionField::Available(normal.mana_max),
                ProjectionField::Available(normal.level),
                ProjectionField::Available(u64::from(hero.xp)),
                ProjectionField::Available(NORMAL_LEVEL_1_XP_TO_NEXT),
                ProjectionField::Available(normal.run_gold),
                ProjectionField::Available(normal.kills),
            ),
            (None, None) => (
                hero.health.current(),
                hero.health.max(),
                ProjectionField::Unavailable(ProjectionUnavailable::ManaRelationNotEvidenced),
                ProjectionField::Unavailable(ProjectionUnavailable::ManaRelationNotEvidenced),
                ProjectionField::Unavailable(ProjectionUnavailable::LevelNotModelled),
                ProjectionField::Unavailable(ProjectionUnavailable::ExperienceRuleNotEvidenced),
                ProjectionField::Unavailable(ProjectionUnavailable::ExperienceRuleNotEvidenced),
                ProjectionField::Unavailable(ProjectionUnavailable::GoldNotModelled),
                ProjectionField::Unavailable(ProjectionUnavailable::KillsNotModelled),
            ),
            (None, Some(_)) => (
                hero.health.current(),
                hero.health.max(),
                ProjectionField::Unavailable(ProjectionUnavailable::ManaRelationNotEvidenced),
                ProjectionField::Unavailable(ProjectionUnavailable::ManaRelationNotEvidenced),
                ProjectionField::Unavailable(ProjectionUnavailable::LevelNotModelled),
                ProjectionField::Unavailable(ProjectionUnavailable::ExperienceRuleNotEvidenced),
                ProjectionField::Unavailable(ProjectionUnavailable::ExperienceRuleNotEvidenced),
                ProjectionField::Unavailable(ProjectionUnavailable::GoldNotModelled),
                ProjectionField::Unavailable(ProjectionUnavailable::KillsNotModelled),
            ),
        };
    HudProjectionInput {
        life,
        max_life,
        mana,
        max_mana,
        level,
        experience,
        experience_to_next,
        gold,
        kills,
        elapsed_ticks: tick.get(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    use d2s_model::{CommandEnvelope, CommandId};

    use crate::command::ClientCommand;
    use crate::game::{Game, GameInit, TickOutcome};
    use crate::ids::{FoeId, SessionId};

    fn session() -> SessionId {
        SessionId::new(77).unwrap()
    }

    fn tick(n: u64) -> Tick {
        Tick::new(n).unwrap()
    }

    fn game_default() -> Game {
        Game::new(GameInit::synthetic(0x1234_5678, session())).unwrap()
    }

    fn pick_command(game: &Game, id: u64, index: u8) -> CommandEnvelope {
        CommandEnvelope::new(
            CommandId::new(id).unwrap(),
            game.view().session_id(),
            game.view().generation_id(),
            game.view().next_tick().unwrap(),
            0,
            Some(game.view().ui_revision().get()),
            ClientCommand::PickCard { index },
        )
        .unwrap()
    }

    #[test]
    fn typed_ui_revision_is_bounded_and_never_wraps() {
        assert_eq!(UiRevision::INITIAL.get(), 1);
        assert_eq!(UiRevision::MAX.get(), MAX_SAFE_INTEGER);
        assert_eq!(UiRevision::new(0).unwrap().get(), 0);
        assert_eq!(
            UiRevision::new(MAX_SAFE_INTEGER + 1),
            Err(NumericError::AboveMaxSafeInteger)
        );
        assert_eq!(UiRevision::MAX.checked_next(), Err(NumericError::Overflow));
        assert_eq!(
            UiRevision::new(MAX_SAFE_INTEGER - 1)
                .unwrap()
                .checked_next()
                .unwrap(),
            UiRevision::MAX
        );
    }

    #[test]
    fn projection_inputs_expose_keys_stats_action_and_typed_unavailable_fields() {
        let mut game = game_default();
        assert!(!game.view().content_verified());
        assert_eq!(
            game.view().content_version().as_str(),
            crate::save::SYNTHETIC_CONTENT_VERSION
        );
        let generation = game.view().generation_id();
        assert_eq!(generation, crate::ids::INITIAL_GENERATION);

        // Stable generation-scoped keys for hero/foes in deterministic domain order.
        let hero_key = game.view().hero_key();
        assert_eq!(hero_key.generation(), generation);
        assert_eq!(hero_key.domain(), DomainEntityId::Hero);
        let foe_key = game.view().foe_key(FoeId::new(1));
        assert_eq!(foe_key.generation(), generation);
        assert_eq!(foe_key.domain(), DomainEntityId::Foe(FoeId::new(1)));
        assert!(hero_key < foe_key);
        let mut visited = Vec::new();
        game.view()
            .visit_entity_projections(&mut |key, entity| visited.push((key, entity)));
        assert_eq!(
            visited.iter().map(|(key, _)| *key).collect::<Vec<_>>(),
            vec![hero_key, foe_key]
        );
        let mut keys = BTreeSet::new();
        keys.insert(hero_key);
        keys.insert(foe_key);
        assert_eq!(keys.len(), 2);

        // Hero/foe stats and action state; positions/facings are explicitly unavailable rather
        // than derived from synthetic distance.
        let hero = game.view().hero_projection();
        assert_eq!(hero.key, hero_key);
        assert_eq!(hero.class, SupportedClass::Sorceress);
        assert_eq!(hero.act, SupportedAct::ActI);
        assert_eq!(hero.health.current(), 100);
        assert_eq!(hero.health.max(), 100);
        assert_eq!(hero.attributes, None);
        assert_eq!(hero.cast_currency, 10);
        assert!(hero.action.is_none());
        assert_eq!(
            hero.position.unavailable_reason(),
            Some(ProjectionUnavailable::PositionNotModelled)
        );
        assert_eq!(
            hero.facing.unavailable_reason(),
            Some(ProjectionUnavailable::FacingNotModelled)
        );
        assert_eq!(
            hero.animation.unavailable_reason(),
            Some(ProjectionUnavailable::AnimationStateNotModelled)
        );
        assert!(matches!(
            hero.animation,
            ProjectionField::Unavailable(ProjectionUnavailable::AnimationStateNotModelled)
        ));
        let roar = {
            let view = game.view();
            view.foes().next().unwrap().clone()
        };
        let foe_projection = game.view().foe_projection(&roar);
        assert_eq!(foe_projection.key, foe_key);
        assert_eq!(foe_projection.health.current(), 30);
        // Synthetic distance is exposed as such, never as a screen position.
        assert_eq!(foe_projection.distance, 10);
        assert!(foe_projection.target_eligible);
        assert_eq!(
            foe_projection.position.unavailable_reason(),
            Some(ProjectionUnavailable::PositionNotModelled)
        );
        assert_eq!(
            foe_projection.facing.unavailable_reason(),
            Some(ProjectionUnavailable::FacingNotModelled)
        );
        assert_eq!(
            foe_projection.animation.unavailable_reason(),
            Some(ProjectionUnavailable::AnimationStateNotModelled)
        );
        // A foe is alive/within synthetic range with a small synthetic distance; animation must
        // still be explicitly unavailable (never inferred from range/distance/eligibility).
        assert!(foe_projection.target_eligible);
        assert!(matches!(
            foe_projection.animation,
            ProjectionField::Unavailable(ProjectionUnavailable::AnimationStateNotModelled)
        ));
        // Both visited entity projections carry explicit animation unavailability.
        for (_, entity) in &visited {
            assert_eq!(
                entity.animation().unavailable_reason(),
                Some(ProjectionUnavailable::AnimationStateNotModelled)
            );
        }

        // HUD input: life/max life/elapsed ticks are authoritative; mana is never fabricated from
        // energy or synthetic currency; other unproven counters stay typed unavailable.
        let ui = game.view().ui_projection();
        assert_eq!(ui.revision, game.view().ui_revision());
        let UiProjectionScreen::Hud(hud) = ui.screen else {
            panic!("initial state should project a HUD");
        };
        assert_eq!(hud.life, 100);
        assert_eq!(hud.max_life, 100);
        assert_eq!(hud.elapsed_ticks, 0);
        assert_eq!(
            hud.mana.unavailable_reason(),
            Some(ProjectionUnavailable::ManaRelationNotEvidenced)
        );
        assert_eq!(
            hud.max_mana.unavailable_reason(),
            Some(ProjectionUnavailable::ManaRelationNotEvidenced)
        );
        assert_eq!(hud.mana.value(), None);
        assert_eq!(hud.max_mana.value(), None);
        assert_eq!(
            hud.level.unavailable_reason(),
            Some(ProjectionUnavailable::LevelNotModelled)
        );
        assert_eq!(
            hud.experience.unavailable_reason(),
            Some(ProjectionUnavailable::ExperienceRuleNotEvidenced)
        );
        assert_eq!(
            hud.experience_to_next.unavailable_reason(),
            Some(ProjectionUnavailable::ExperienceRuleNotEvidenced)
        );
        assert_eq!(
            hud.gold.unavailable_reason(),
            Some(ProjectionUnavailable::GoldNotModelled)
        );
        assert_eq!(
            hud.kills.unavailable_reason(),
            Some(ProjectionUnavailable::KillsNotModelled)
        );

        // Opening tick -> LevelUp projection offers the canonical triple at the new revision.
        let _ = game.step_tick().unwrap();
        let ui = game.view().ui_projection();
        let UiProjectionScreen::LevelUp(level_up) = ui.screen else {
            panic!("opening tick should project a level-up screen");
        };
        assert_eq!(level_up.offer, LevelUpOffer::OpeningFirstPick);
        assert_eq!(level_up.offer_tick, tick(1));
        assert!(!level_up.unsupported_non_opening);
        assert!(level_up.normal_offer.is_none());
        assert_eq!(
            level_up
                .offers
                .iter()
                .map(|offer| offer.name)
                .collect::<Vec<_>>(),
            vec!["Fire Bolt", "Charged Bolt", "Ice Bolt"]
        );
        assert_eq!(
            level_up
                .offers
                .iter()
                .map(|offer| offer.tree)
                .collect::<Vec<_>>(),
            vec![1, 2, 3]
        );
        assert_eq!(ui.revision, game.view().ui_revision());

        // Between-tick pick updates action state and UI screen back to HUD without time advance.
        game.apply_commands(vec![pick_command(&game, 1, 1)])
            .unwrap();
        let _ = game.apply_between_tick_commands().unwrap();
        let hero = game.view().hero_projection();
        assert!(hero.action.is_some());
        assert_eq!(
            hero.action.as_ref().unwrap().skill,
            crate::opening::OpeningSkill::ChargedBolt
        );
        assert_eq!(
            hero.animation.unavailable_reason(),
            Some(ProjectionUnavailable::AnimationStateNotModelled)
        );
        // Casting/cooldown/action state must not invent animation either.
        {
            let view = game.view();
            let foe = view.foes().next().unwrap().clone();
            let foe_projection = view.foe_projection(&foe);
            assert_eq!(
                foe_projection.animation.unavailable_reason(),
                Some(ProjectionUnavailable::AnimationStateNotModelled)
            );
        }
        let UiProjectionScreen::Hud(hud) = game.view().ui_projection().screen else {
            panic!("post-pick should project a HUD");
        };
        assert_eq!(hud.elapsed_ticks, 1);

        // Pause projects Pause with a bumped typed revision.
        let paused = game.pause().unwrap();
        let ui = game.view().ui_projection();
        assert_eq!(ui.revision, paused.ui_revision);
        assert!(matches!(ui.screen, UiProjectionScreen::Pause));
    }

    #[derive(Debug, PartialEq, Eq)]
    enum MirroredUiRuleError {
        RevisionRegressed,
        RevisionNotIncreased,
        WithoutScreenChange,
        UnchangedInDelta,
    }

    type UiSnapshotLike = (u64, UiProjectionScreen);

    fn view_ui(game: &Game) -> UiSnapshotLike {
        let ui = game.view().ui_projection();
        (ui.revision.get(), ui.screen)
    }

    /// Mirrors the current `d2s-client-api/src/projection.rs` `reconcile_staged` UI comparison
    /// rules exactly (no production or test dependency sim -> client-api; ownership DAG kept).
    fn client_api_adapter_rule(
        previous: &UiSnapshotLike,
        incoming: &UiSnapshotLike,
    ) -> Result<bool, MirroredUiRuleError> {
        if incoming == previous {
            Ok(false)
        } else {
            if incoming.0 < previous.0 {
                return Err(MirroredUiRuleError::RevisionRegressed);
            }
            if incoming.1 == previous.1 {
                return Err(MirroredUiRuleError::WithoutScreenChange);
            }
            if incoming.0 <= previous.0 {
                return Err(MirroredUiRuleError::RevisionNotIncreased);
            }
            Ok(true)
        }
    }

    /// Mirrors `d2s-client-api/src/state.rs` `accept_keyframe` UI comparison rules.
    fn client_api_keyframe_rule(
        previous: &UiSnapshotLike,
        incoming: &UiSnapshotLike,
    ) -> Result<(), MirroredUiRuleError> {
        if incoming.0 < previous.0 {
            return Err(MirroredUiRuleError::RevisionRegressed);
        }
        if incoming.1 != previous.1 {
            if incoming.0 <= previous.0 {
                return Err(MirroredUiRuleError::RevisionNotIncreased);
            }
        } else if incoming.0 != previous.0 {
            return Err(MirroredUiRuleError::WithoutScreenChange);
        }
        Ok(())
    }

    /// Mirrors `d2s-client-api/src/state.rs` `validate_delta` UI comparison rules.
    fn client_api_delta_rule(
        previous: &UiSnapshotLike,
        incoming: &UiSnapshotLike,
    ) -> Result<(), MirroredUiRuleError> {
        if incoming.0 <= previous.0 {
            return Err(MirroredUiRuleError::RevisionNotIncreased);
        }
        if incoming.1 == previous.1 {
            return Err(MirroredUiRuleError::UnchangedInDelta);
        }
        Ok(())
    }

    #[test]
    fn ui_revision_mirror_rules_proof_detects_each_violation() {
        let game = game_default();
        let hud = view_ui(&game);
        assert!(matches!(hud.1, UiProjectionScreen::Hud(_)));
        let pause = (hud.0, UiProjectionScreen::Pause);
        assert_ne!(hud.1, pause.1);

        // Identical snapshot: adapter sees no change, keyframe accepts unchanged UI.
        assert_eq!(client_api_adapter_rule(&hud, &hud), Ok(false));
        assert_eq!(client_api_keyframe_rule(&hud, &hud), Ok(()));

        // Changed screen with same revision: rejected as stale revision (both adapter/keyframe),
        // and delta rejects non-increased revision too.
        let changed_same_rev = (hud.0, pause.1.clone());
        assert_eq!(
            client_api_adapter_rule(&hud, &changed_same_rev),
            Err(MirroredUiRuleError::RevisionNotIncreased)
        );
        assert_eq!(
            client_api_keyframe_rule(&hud, &changed_same_rev),
            Err(MirroredUiRuleError::RevisionNotIncreased)
        );
        assert_eq!(
            client_api_delta_rule(&hud, &changed_same_rev),
            Err(MirroredUiRuleError::RevisionNotIncreased)
        );

        // Increased revision on unchanged screen: rejected (adapter WithoutScreenChange,
        // keyframe WithoutScreenChange, delta UnchangedInDelta).
        let same_screen_bumped = (hud.0 + 1, hud.1.clone());
        assert_eq!(
            client_api_adapter_rule(&hud, &same_screen_bumped),
            Err(MirroredUiRuleError::WithoutScreenChange)
        );
        assert_eq!(
            client_api_keyframe_rule(&hud, &same_screen_bumped),
            Err(MirroredUiRuleError::WithoutScreenChange)
        );
        assert_eq!(
            client_api_delta_rule(&hud, &same_screen_bumped),
            Err(MirroredUiRuleError::UnchangedInDelta)
        );

        // Regression with changed screen is rejected before/at the stale check.
        let changed_lower_rev = (hud.0 - 1, pause.1.clone());
        assert_eq!(
            client_api_adapter_rule(&hud, &changed_lower_rev),
            Err(MirroredUiRuleError::RevisionRegressed)
        );
        assert_eq!(
            client_api_keyframe_rule(&hud, &changed_lower_rev),
            Err(MirroredUiRuleError::RevisionRegressed)
        );
        assert_eq!(
            client_api_delta_rule(&hud, &changed_lower_rev),
            Err(MirroredUiRuleError::RevisionNotIncreased)
        );

        // Changed screen with increased revision passes every current client-api comparison.
        let changed_bumped = (hud.0 + 1, pause.1.clone());
        assert_eq!(client_api_adapter_rule(&hud, &changed_bumped), Ok(true));
        assert_eq!(client_api_keyframe_rule(&hud, &changed_bumped), Ok(()));
        assert_eq!(client_api_delta_rule(&hud, &changed_bumped), Ok(()));
    }

    #[test]
    fn projected_ui_sequence_over_ticks_pause_resume_satisfies_client_api_rules() {
        let mut game = game_default();
        let mut views: Vec<UiSnapshotLike> = vec![view_ui(&game)];
        assert_eq!(views[0].0, 1, "initial UI revision");
        match &views[0].1 {
            UiProjectionScreen::Hud(hud) => {
                assert_eq!(hud.elapsed_ticks, 0);
                assert_eq!(hud.life, 100);
            }
            other => panic!("expected initial HUD, got {other:?}"),
        }

        // Opening successful tick: HUD -> LevelUp, exactly one checked bump.
        let _ = game.step_tick().unwrap();
        let opening = view_ui(&game);
        assert_eq!(opening.0, views[0].0 + 1);
        assert!(matches!(opening.1, UiProjectionScreen::LevelUp(_)));
        views.push(opening);

        // NoAdvance while LevelUp emits no revision bump and identical projected state.
        let before_no_advance = view_ui(&game);
        let TickOutcome::NoAdvance(no_advance) = game.step_tick().unwrap() else {
            panic!("expected NoAdvance while level-up is open");
        };
        assert_eq!(no_advance.ui_revision.get(), before_no_advance.0);
        assert_eq!(view_ui(&game), before_no_advance);

        // Between-tick pick: LevelUp -> HUD, exactly one checked bump.
        game.apply_commands(vec![pick_command(&game, 1, 1)])
            .unwrap();
        let between = game.apply_between_tick_commands().unwrap();
        assert_eq!(between.ui_revision.get(), before_no_advance.0 + 1);
        let picked_view = view_ui(&game);
        assert_eq!(picked_view.0, between.ui_revision.get());
        assert!(matches!(picked_view.1, UiProjectionScreen::Hud(_)));
        views.push(picked_view);

        // Multiple ordinary successful ticks: HUD elapsed_ticks changes and revision must
        // increase by exactly one each tick; all other projected HUD fields stay unchanged.
        let mut previous_hud = match &views.last().unwrap().1 {
            UiProjectionScreen::Hud(hud) => hud.clone(),
            other => panic!("expected HUD after pick, got {other:?}"),
        };
        for expected_tick in 2..=6u64 {
            let _ = game.step_tick().unwrap();
            let current = view_ui(&game);
            assert_eq!(current.0, views.last().unwrap().0 + 1);
            let UiProjectionScreen::Hud(hud) = &current.1 else {
                panic!("ordinary tick {expected_tick} must remain HUD");
            };
            assert_eq!(hud.elapsed_ticks, expected_tick);
            assert_eq!(hud.life, previous_hud.life);
            assert_eq!(hud.max_life, previous_hud.max_life);
            assert_eq!(hud.mana, previous_hud.mana);
            assert_eq!(hud.max_mana, previous_hud.max_mana);
            assert_eq!(hud.level, previous_hud.level);
            assert_eq!(hud.experience, previous_hud.experience);
            assert_eq!(hud.experience_to_next, previous_hud.experience_to_next);
            assert_eq!(hud.gold, previous_hud.gold);
            assert_eq!(hud.kills, previous_hud.kills);
            assert_eq!(
                hud.elapsed_ticks,
                previous_hud.elapsed_ticks + 1,
                "ordinary tick changes only elapsed_ticks among HUD fields"
            );
            assert_ne!(current.1, views.last().unwrap().1);
            previous_hud = hud.clone();
            views.push(current);
        }

        // Pause: HUD -> Pause exactly one bump; paused NoAdvance emits no bump.
        let paused = game.pause().unwrap();
        let pause_view = view_ui(&game);
        assert_eq!(pause_view.0, paused.ui_revision.get());
        assert_eq!(pause_view.0, views.last().unwrap().0 + 1);
        assert!(matches!(pause_view.1, UiProjectionScreen::Pause));
        views.push(pause_view);
        let paused_before = view_ui(&game);
        let TickOutcome::NoAdvance(no_advance) = game.step_tick().unwrap() else {
            panic!("paused direct tick must be NoAdvance");
        };
        assert_eq!(no_advance.ui_revision.get(), paused_before.0);
        assert_eq!(view_ui(&game), paused_before);

        // Resume: Pause -> HUD exactly one bump, then an ordinary tick bumps once.
        let resumed = game.resume().unwrap();
        let resumed_view = view_ui(&game);
        assert_eq!(resumed_view.0, resumed.ui_revision.get());
        assert_eq!(resumed_view.0, paused_before.0 + 1);
        assert!(matches!(resumed_view.1, UiProjectionScreen::Hud(_)));
        views.push(resumed_view);
        let _ = game.step_tick().unwrap();
        let after_tick = view_ui(&game);
        assert_eq!(after_tick.0, views.last().unwrap().0 + 1);
        assert!(matches!(after_tick.1, UiProjectionScreen::Hud(_)));
        views.push(after_tick);

        // Every adjacent published frame satisfies the real client-api adapter/keyframe rules;
        // changed screens are always accompanied by a strictly greater revision.
        for pair in views.windows(2) {
            let changed = pair[0] != pair[1];
            assert_eq!(
                client_api_adapter_rule(&pair[0], &pair[1]),
                Ok(changed),
                "adapter rule for {pair:?}"
            );
            assert_eq!(
                client_api_keyframe_rule(&pair[0], &pair[1]),
                Ok(()),
                "keyframe/cursor rule for {pair:?}"
            );
            if changed {
                assert!(pair[1].0 > pair[0].0, "revision must increase on change");
                assert_ne!(pair[1].1, pair[0].1, "screen must differ on revision bump");
                assert_eq!(
                    client_api_delta_rule(&pair[0], &pair[1]),
                    Ok(()),
                    "delta rule for {pair:?}"
                );
            }
        }
        assert_eq!(views.len(), 1 + 1 + 1 + 5 + 1 + 1 + 1);
    }
}

#[cfg(test)]
mod projectile_projection_tests {
    use std::sync::OnceLock;

    use d2s_content::normal_runtime::{ValidatedNormalContentBundle, normal_static_content};
    use d2s_model::geometry::UnitVector;

    use super::*;
    use crate::game::{
        Game, GameInit, NormalGameInit, NormalStagedFixture, StepReport, TickOutcome,
    };
    use crate::ids::{FoeId, GenerationId, RunSeed, SessionId};
    use crate::monster::{MonsterId, MonsterKind};
    use crate::normal_world::StagedSpawnRequest;
    use crate::opening::OpeningSkill;
    use crate::projectiles::ProjectileId;

    fn content() -> &'static ValidatedNormalContentBundle {
        static CONTENT: OnceLock<ValidatedNormalContentBundle> = OnceLock::new();
        CONTENT.get_or_init(|| {
            normal_static_content().expect("compiled-in verified normal-runtime bundle")
        })
    }

    fn session() -> SessionId {
        SessionId::new(42).unwrap()
    }

    fn spawn(id: u32, kind: MonsterKind, x: i32, y: i32) -> StagedSpawnRequest {
        StagedSpawnRequest::new(
            MonsterId::new(id),
            kind,
            WorldPoint::from_units(x, y).unwrap(),
            UnitVector::WEST,
        )
    }

    fn staged_game(generation: u32, seed: u32, fixture: NormalStagedFixture) -> Game {
        let content = content();
        Game::new_normal_staged(
            NormalGameInit::new(session(), GenerationId::new(generation), RunSeed::new(seed)),
            content.base_manifest(),
            content.opening_manifest(),
            content.encounter_manifest(),
            fixture,
        )
        .expect("staged Normal game constructs from verified manifests")
    }

    fn step(game: &mut Game) -> StepReport {
        match game.step_tick().unwrap() {
            TickOutcome::Stepped(report) => report,
            TickOutcome::NoAdvance(no) => panic!("expected Stepped, got {no:?}"),
        }
    }

    #[test]
    fn projectile_keys_are_generation_scoped_ordered_and_never_alias_foe_ids() {
        let synthetic = Game::new(GameInit::synthetic(0x1234_5678, session())).unwrap();
        let generation = synthetic.view().generation_id();
        let hero_key = synthetic.view().hero_key();
        let foe_key = synthetic.view().foe_key(FoeId::new(1));
        let projectile_key = synthetic
            .view()
            .projectile_key(ProjectileId::new(1))
            .unwrap();
        assert_eq!(projectile_key.generation(), generation);
        assert_eq!(
            projectile_key.domain(),
            DomainEntityId::Projectile(ProjectileId::new(1))
        );
        assert_ne!(projectile_key, foe_key);
        // Existing Hero/Foe ordering is preserved; Projectile is appended after them.
        assert!(hero_key < foe_key);
        assert!(foe_key < projectile_key);
        assert_eq!(
            synthetic.view().projectile_key(ProjectileId::new(0)),
            Err(ProjectileIdentityError::ZeroProjectileId)
        );
        assert_eq!(
            synthetic
                .view()
                .projectile_key(ProjectileId::new(MAX_SAFE_INTEGER + 1)),
            Err(ProjectileIdentityError::AboveSafeInteger {
                raw: MAX_SAFE_INTEGER + 1
            })
        );
        assert_eq!(
            synthetic
                .view()
                .projectile_key(ProjectileId::new(MAX_SAFE_INTEGER))
                .unwrap()
                .domain(),
            DomainEntityId::Projectile(ProjectileId::new(MAX_SAFE_INTEGER))
        );
        // No active world: the projectile visitor is empty and does not inject into entity keys.
        let mut visited = Vec::new();
        synthetic
            .view()
            .visit_normal_world_projectile_projections(&mut |key, view| {
                visited.push((key, view));
            })
            .unwrap();
        assert!(visited.is_empty());

        // Actual staged Normal world with a non-initial generation: Charged Bolt casts 5 sparks.
        let mut game = staged_game(
            7,
            0x1234_5678,
            NormalStagedFixture::pinned_opening(
                OpeningSkill::ChargedBolt,
                vec![spawn(1, MonsterKind::Fallen1, 300, 0)],
            ),
        );
        assert_eq!(game.view().generation_id(), GenerationId::new(7));
        let _ = step(&mut game);
        let mut visited = Vec::new();
        game.view()
            .visit_normal_world_projectile_projections(&mut |key, view| {
                visited.push((key, view));
            })
            .unwrap();
        let world_view = game.view().normal_world_view().unwrap();
        assert_eq!(visited.len(), 5);
        assert_eq!(visited.len(), world_view.projectiles.len());
        for (index, ((key, view), authoritative)) in visited
            .iter()
            .zip(world_view.projectiles.iter())
            .enumerate()
        {
            assert_eq!(view, authoritative);
            assert_eq!(key.generation(), GenerationId::new(7));
            assert_eq!(key.domain(), DomainEntityId::Projectile(view.id));
            assert_eq!(*key, game.view().projectile_key(view.id).unwrap());
            assert_eq!(view.id.get(), index as u64 + 1);
            assert_ne!(
                *key,
                game.view().foe_key(FoeId::new(view.id.get() as u32)),
                "projectile id must never alias a same-numeric FoeId"
            );
        }
        // Projectiles stay outside the existing entity projection collection.
        let mut entity_keys = Vec::new();
        game.view()
            .visit_entity_projections(&mut |key, _| entity_keys.push(key));
        assert_eq!(
            entity_keys,
            vec![
                game.view().hero_key(),
                game.view().monster_key(MonsterId::new(1))
            ]
        );
        assert!(
            !entity_keys
                .iter()
                .any(|key| matches!(key.domain(), DomainEntityId::Projectile(_)))
        );
    }

    #[test]
    fn projectile_view_visitor_rejects_invalid_or_duplicate_ids_without_partial_visits() {
        let mut game = staged_game(
            3,
            0x1234_5678,
            NormalStagedFixture::pinned_opening(
                OpeningSkill::ChargedBolt,
                vec![spawn(1, MonsterKind::Fallen1, 300, 0)],
            ),
        );
        let _ = step(&mut game);
        let views = game.view().normal_world_view().unwrap().projectiles;
        assert_eq!(views.len(), 5);

        // Reversed input still visits in strictly ascending id/key order.
        let mut reversed = views.clone();
        reversed.reverse();
        let mut visited = Vec::new();
        visit_normal_world_projectile_views(GenerationId::new(3), &reversed, &mut |key, view| {
            visited.push((key, view))
        })
        .unwrap();
        let ids: Vec<u64> = visited.iter().map(|(_, view)| view.id.get()).collect();
        assert_eq!(ids, vec![1, 2, 3, 4, 5]);
        assert!(
            visited
                .windows(2)
                .all(|pair| pair[0].0 < pair[1].0 && pair[0].1.id < pair[1].1.id)
        );

        // Zero id: fails before any partial visit even after a valid entry.
        let mut zero = views[0].clone();
        zero.id = ProjectileId::new(0);
        let mut calls = 0;
        assert_eq!(
            visit_normal_world_projectile_views(
                GenerationId::new(3),
                &[views[1].clone(), zero],
                &mut |_, _| calls += 1,
            ),
            Err(ProjectileIdentityError::ZeroProjectileId)
        );
        assert_eq!(calls, 0);

        // Above safe-integer bound.
        let mut above = views[0].clone();
        above.id = ProjectileId::new(MAX_SAFE_INTEGER + 1);
        assert_eq!(
            visit_normal_world_projectile_views(GenerationId::new(3), &[above], &mut |_, _| {
                calls += 1
            },),
            Err(ProjectileIdentityError::AboveSafeInteger {
                raw: MAX_SAFE_INTEGER + 1
            })
        );
        assert_eq!(calls, 0);

        // Duplicate id would alias one key; rejected before any visit.
        let duplicate = vec![views[0].clone(), views[0].clone()];
        assert_eq!(
            visit_normal_world_projectile_views(GenerationId::new(3), &duplicate, &mut |_, _| {
                calls += 1
            },),
            Err(ProjectileIdentityError::DuplicateProjectileId { id: views[0].id })
        );
        assert_eq!(calls, 0);
    }

    #[test]
    fn projectile_view_identity_is_stable_across_save_load_resume() {
        let content = content();
        let mut game = staged_game(
            5,
            0x1234_5678,
            NormalStagedFixture::pinned_opening(
                OpeningSkill::ChargedBolt,
                vec![spawn(1, MonsterKind::Fallen1, 300, 0)],
            ),
        );
        let _ = step(&mut game);
        let generation = game.view().generation_id();
        let collect = |game: &Game| {
            let mut entries = Vec::new();
            game.view()
                .visit_normal_world_projectile_projections(&mut |key, view| {
                    entries.push((key, view));
                })
                .unwrap();
            entries
        };
        let before = collect(&game);
        assert_eq!(before.len(), 5);
        let save = game.export_save().unwrap();
        let mut loaded = Game::load_normal_staged_save(
            save,
            content.base_manifest(),
            content.opening_manifest(),
            content.encounter_manifest(),
        )
        .expect("staged save resumes");
        assert_eq!(loaded.view().generation_id(), generation);
        assert_eq!(loaded.view().generation_id(), GenerationId::new(5));
        assert_eq!(collect(&loaded), before);
        assert_eq!(
            loaded.view().normal_world_view().unwrap().projectiles,
            game.view().normal_world_view().unwrap().projectiles
        );

        // Continuation preserves stored ids/positions/timers identically after resume.
        let _ = step(&mut game);
        let _ = step(&mut loaded);
        assert_eq!(collect(&loaded), collect(&game));
        assert_eq!(
            loaded.view().normal_world_view().unwrap().projectiles,
            game.view().normal_world_view().unwrap().projectiles
        );
        let next_key = loaded.view().projectile_key(ProjectileId::new(6)).unwrap();
        assert_eq!(next_key.generation(), generation);
        assert_eq!(
            loaded
                .view()
                .normal_world()
                .unwrap()
                .projectiles()
                .next_id(),
            6
        );
    }
}
