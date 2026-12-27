//! Read-only authoritative Normal-world projectile datum boundary.
//!
//! This module maps the actual public read-only simulation views
//! ([`NormalWorldProjectileView`] slices, [`NormalWorldView`] /
//! [`NormalCombatWorld::view()`], and the live [`GameView`] visitor) into an
//! explicit immutable host boundary consumed by the Normal projection/frame
//! factory and its paired resume binding:
//!
//! - the datum boundary itself is presentation data only and never mutates
//!   simulation; the host projection now publishes live projectile keys as
//!   `DomainEntityId::Projectile` presentation entities carrying frame protocol
//!   v5 `ClientAnimation::TimedProjectile` timing, and staged save/checkpoint
//!   binding validates those exact live projectile keys; this remains a
//!   protocol/host boundary, **not** a claim that Classic renders flying or
//!   impacting projectile visuals (Classic live projectile rendering and
//!   Charged Bolt loop/secondary effects stay explicitly unsupported);
//! - no cast, targeting, mana, RNG, movement, combat, cooldown, expiry or
//!   collision rule is evaluated or mutated. Every value is cloned/copied from
//!   the authoritative read-only view at the inspection tick;
//! - no trajectory, time interpolation, re-simulation, cosmetic normalization
//!   or inferred facing is created. The exact raw Q16.16 world position and
//!   authoritative quantized direction [`WorldDirection`] are preserved; the
//!   matching continuous [`Facing`] is checked only from
//!   `UnitVector::from_turn(direction)`, never from position quantization or a
//!   cosmetic normalize, with no zero-direction fallback;
//! - `life_units` includes the post-spawn-step projectile update performed in
//!   the spawn tick, so a freshly visible projectile is already at
//!   `static_lifetime_units - 1_000` (one fixed 1/1000 time tick), not at
//!   full lifetime. `static_lifetime_units` comes from the authoritative
//!   [`d2s_sim::skill_casts::SkillRule::lifetime_units`] accessor and
//!   `age_units = static_lifetime_units - life_units` uses checked subtraction;
//!   invalid/negative/over-lifetime remaining life fails typed;
//! - semantic appearance is a closed host-local enum for the three opening
//!   skills with a visual-id namespace disjoint from the hero, opening-card and
//!   Normal-actor visual-id blocks. It is a semantic mapping only, never a raw
//!   asset path, media filename or fallback; real missile assets/material
//!   profiles are not claimed or copied;
//! - projectile animation/explosion frames are not modelled and are reported
//!   as the explicit typed unavailable [`NormalProjectileAnimation`] rather
//!   than inventing a clip;
//! - the existing simulation projectile guards (element/skill agreement,
//!   positive speed/damage/radius, bounded time units, hit-id order and the
//!   verified pierce/hit-strike totals, jitter rule and motion remainders)
//!   remain owned by `d2s-sim`/`NormalCombatWorld`; this boundary preserves
//!   those authoritative values without re-implementing or relaxing them.

use std::collections::BTreeSet;
use std::fmt;

use d2s_client_api::{
    Appearance, ClientTimedProjectileState, Facing, FacingError, FixedCoord, Position,
    TimedProjectileError, TimedProjectileSkill, VisualId,
};
use d2s_sim::game::{GameModeKind, GameView};
use d2s_sim::ids::{FoeId, GenerationId};
use d2s_sim::normal_world::{NormalCombatWorld, NormalWorldProjectileView, NormalWorldView};
use d2s_sim::projectiles::ProjectileId;
use d2s_sim::projection::{
    DomainEntityId, DomainEntityKey, ProjectileIdentityError, WorldDirection, WorldFacing,
    WorldRadius, visit_normal_world_projectile_views,
};
use d2s_sim::skill_casts::{Element, SkillKind, SkillRule, SkillRules};

/// Version of the host-local bounded Normal projectile semantic appearance
/// mapping. This is a presentation-contract version, not a missile asset id or
/// media path claim.
pub const NORMAL_PROJECTILE_VISUAL_MAPPING_VERSION: u16 = 1;

/// Base of the host-local semantic visual-id block reserved for bounded Normal
/// projectiles (`0x0300..=0x03FF`). `0x0001` is the hero, `0x0100..` is the
/// opening-skill UI block, `0x0200..=0x02FF` is the bounded Normal actor block
/// and this projectile block is disjoint from all of them.
pub const NORMAL_PROJECTILE_VISUAL_BASE: u32 = 0x0300;

/// Host-local semantic visual id for the Fire Bolt projectile. Not a classic or
/// D2R sprite asset identifier, material path or image filename.
pub const FIRE_BOLT_PROJECTILE_VISUAL_ID: VisualId =
    VisualId::new(NORMAL_PROJECTILE_VISUAL_BASE + 0x0001);

/// Host-local semantic visual id for the Charged Bolt projectile spark. Not a
/// classic or D2R sprite asset identifier, material path or image filename.
pub const CHARGED_BOLT_PROJECTILE_VISUAL_ID: VisualId =
    VisualId::new(NORMAL_PROJECTILE_VISUAL_BASE + 0x0002);

/// Host-local semantic visual id for the Ice Bolt projectile. Not a classic or
/// D2R sprite asset identifier, material path or image filename.
pub const ICE_BOLT_PROJECTILE_VISUAL_ID: VisualId =
    VisualId::new(NORMAL_PROJECTILE_VISUAL_BASE + 0x0003);

/// Host-local bounded Normal projectile appearance variant (the mapping
/// version, never asset frame/variant data).
pub const NORMAL_PROJECTILE_VARIANT: u16 = NORMAL_PROJECTILE_VISUAL_MAPPING_VERSION;

/// Closed semantic appearance for the only three authoritative opening
/// projectiles.
///
/// The enum namespace is distinct from the hero/foe presentation visuals and
/// is intentionally closed over the verified [`SkillKind`] variants: there is
/// no unknown/fallback variant, no raw path, and no media claim. A caller that
/// later resolves real missile material/asset profiles must validate those
/// profiles separately.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NormalProjectileAppearance {
    FireBolt,
    ChargedBolt,
    IceBolt,
}

impl NormalProjectileAppearance {
    /// Total closed mapping from the authoritative [`SkillKind`].
    pub const fn from_skill(skill: SkillKind) -> Self {
        match skill {
            SkillKind::FireBolt => Self::FireBolt,
            SkillKind::ChargedBolt => Self::ChargedBolt,
            SkillKind::IceBolt => Self::IceBolt,
        }
    }

    /// Closed inverse mapping back to the authoritative [`SkillKind`].
    pub const fn skill(self) -> SkillKind {
        match self {
            Self::FireBolt => SkillKind::FireBolt,
            Self::ChargedBolt => SkillKind::ChargedBolt,
            Self::IceBolt => SkillKind::IceBolt,
        }
    }

    /// Host-local semantic visual id in the disjoint projectile block.
    pub const fn semantic_visual_id(self) -> VisualId {
        match self {
            Self::FireBolt => FIRE_BOLT_PROJECTILE_VISUAL_ID,
            Self::ChargedBolt => CHARGED_BOLT_PROJECTILE_VISUAL_ID,
            Self::IceBolt => ICE_BOLT_PROJECTILE_VISUAL_ID,
        }
    }

    /// Host-local mapping variant.
    pub const fn variant(self) -> u16 {
        NORMAL_PROJECTILE_VARIANT
    }

    /// Semantic `Appearance` pair for a later presentation/profile stage; the
    /// visual id stays inside the projectile-only block.
    pub const fn appearance(self) -> Appearance {
        Appearance::new(self.semantic_visual_id(), self.variant())
    }
}

/// Map the closed authoritative opening skill to the closed client protocol
/// projectile skill discriminant. One-to-one, total, no fallback.
pub const fn timed_projectile_skill(skill: SkillKind) -> TimedProjectileSkill {
    match skill {
        SkillKind::FireBolt => TimedProjectileSkill::FireBolt,
        SkillKind::ChargedBolt => TimedProjectileSkill::ChargedBolt,
        SkillKind::IceBolt => TimedProjectileSkill::IceBolt,
    }
}

/// Build exact frame protocol v5 source-timed projectile metadata from one
/// mapped boundary item and the authoritative absolute clock (30,000 units per
/// second). Every value is copied from the mapped authoritative datum; the
/// exact raw `Turn`, initial rule lifetime and completed elapsed age are
/// validated by the strict canonical client contract with widened checked
/// arithmetic. No trajectory/jitter/RNG is inferred.
pub fn timed_projectile_state(
    item: &NormalProjectileBoundaryItem,
    absolute_clock_units: i64,
) -> Result<ClientTimedProjectileState, TimedProjectileError> {
    ClientTimedProjectileState::new(
        timed_projectile_skill(item.skill),
        item.direction.raw(),
        absolute_clock_units,
        item.static_lifetime_units,
        item.age_units,
    )
}

/// Explicit typed projectile presentation unavailability.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum NormalProjectileAnimation {
    /// No grounded projectile animation/frame/explosion clip exists in the
    /// current authoritative model or verified content; nothing is fabricated.
    Unavailable {
        reason: NormalProjectileAnimationUnavailable,
    },
}

/// Why a projectile's semantic animation is typed unavailable.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum NormalProjectileAnimationUnavailable {
    /// The current slice has no authoritative projectile animation timeline,
    /// explosion frame or impact clip profile.
    ProjectileAnimationNotModelled,
}

/// Verified jitter rule facts copied from the authoritative [`SkillRule`] when
/// the skill actually has flight jitter (Charged Bolt in this slice).
///
/// The mutable per-projectile countdown/direction remain the raw
/// [`NormalProjectileBoundaryItem::timer_units`] and
/// [`NormalProjectileBoundaryItem::direction`] values; this struct never
/// reconstructs state or advances a timer.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct NormalProjectileJitterBoundary {
    pub draws_per_tick: u32,
    pub timer_reset_units: i64,
    pub veer_half_turn: u32,
}

/// One read-only authoritative Normal projectile mapped into the immutable host
/// boundary (exact raw Q16.16 position, authoritative direction plus checked
/// matching facing, exact raw rule/state values and explicit typed
/// unavailability). Cloned from public read-only simulation views; never
/// mutable world access and never a parallel simulation history.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NormalProjectileBoundaryItem {
    /// Generation-scoped domain key with [`DomainEntityId::Projectile`].
    /// Never aliases a `FoeId` at the same numeric value (domain plus
    /// generation differ).
    pub key: DomainEntityKey,
    pub id: ProjectileId,
    pub skill: SkillKind,
    pub element: Element,
    pub appearance: NormalProjectileAppearance,
    /// Exact authoritative Q16.16 world position transported as the client
    /// `Position` raw integer pair (no float, no interpolation).
    pub position: Position,
    /// Authoritative quantized direction in full-turn positions (`Turn`), for
    /// exact raw-direction preservation and future 16-direction lookup.
    pub direction: WorldDirection,
    /// Checked continuous facing vector matching `direction` only, derived from
    /// `UnitVector::from_turn(direction)` raw components. Never inferred from
    /// position quantization, velocity normalization or a default fallback.
    pub facing: Facing,
    /// Read-only authoritative informational value (not re-simulated).
    pub speed_units_per_second: u32,
    /// Read-only authoritative informational value (not re-simulated).
    pub damage: u32,
    /// Authoritative world radius magnitude in Q16.16 raw units.
    pub radius: WorldRadius,
    /// Static verified lifetime from the authoritative rule accessor (integer
    /// time units).
    pub static_lifetime_units: i64,
    /// Remaining life at inspection, including the spawn tick's post-spawn
    /// step (never reset to full lifetime or timer zero in the view).
    pub life_units: i64,
    /// Checked `static_lifetime_units - life_units` elapsed at inspection.
    pub age_units: i64,
    /// Authoritative raw timer value at inspection (Charged jitter countdown in
    /// the spawn slice; never reconstructed by the renderer).
    pub timer_units: i64,
    /// Remaining distinct-target hits (`1` for an unhit Fire/Charged Bolt,
    /// `2` for an unhit Ice Bolt; after one Ice pierce hit it is `1` with the
    /// hit target in `hit_ids`). Read-only informational data.
    pub hits_remaining: u32,
    /// Authoritative ordered distinct hit-target history copied verbatim.
    pub hit_ids: Vec<FoeId>,
    /// Authoritative exact half-step motion remainders (`0..60` owned by sim).
    pub residual_x: u16,
    pub residual_y: u16,
    /// Authoritative chill time units (`0` for Fire/Charged, Ice Bolt chill).
    pub chill_units: i64,
    /// Verified jitter rule facts when the skill has jitter; `None` otherwise.
    pub jitter: Option<NormalProjectileJitterBoundary>,
    /// Always explicit typed unavailable; no explosion frame/clip is invented.
    pub animation: NormalProjectileAnimation,
}

/// Active bounded Normal projectile boundary at one inspection tick.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NormalActiveProjectileBoundary {
    /// Authoritative generation matching the controller/world keys.
    pub generation: GenerationId,
    /// Live projectiles in strictly ascending [`ProjectileId`] order. Each
    /// entry carries its unique generation-scoped key; no two entries alias.
    pub projectiles: Vec<NormalProjectileBoundaryItem>,
}

/// Explicit boundary for authoritative Normal-world projectile data.
///
/// [`Self::NoActiveWorld`] mirrors the hero-only movement/opening-hand Normal
/// slice (no bounded [`NormalCombatWorld`], hence no projectiles); an active
/// world with no live projectiles reports [`Self::Active`] with an empty list.
/// The host projection consumes this boundary to publish live projectile
/// presentation entities with frame protocol v5 `TimedProjectile` timing; the
/// datum boundary itself still never mutates authoritative state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NormalProjectileBoundary {
    NoActiveWorld,
    Active(NormalActiveProjectileBoundary),
}

impl NormalProjectileBoundary {
    /// The active projectile list when a bounded Normal world is present,
    /// otherwise an empty slice.
    pub fn projectiles(&self) -> &[NormalProjectileBoundaryItem] {
        match self {
            Self::NoActiveWorld => &[],
            Self::Active(active) => &active.projectiles,
        }
    }
}

/// Explicit typed error boundary for read-only projectile datum mapping. No
/// variant guesses a default direction, lifetime, appearance or identity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NormalProjectileProjectionError {
    /// Only the verified Normal mode flow is accepted; synthetic controllers
    /// are never silently converted through it.
    WrongMode {
        found: GameModeKind,
    },
    MissingNormalState,
    /// Projectile id validation / duplicate id failure from the shared
    /// generation-scoped projectile visitor.
    Identity(ProjectileIdentityError),
    /// A visited key was not the expected `Projectile(id)` key for the
    /// authoritative generation.
    EntityKeyMismatch {
        key: DomainEntityKey,
    },
    /// Two entries would alias one domain entity key.
    DuplicateProjectileKey {
        key: DomainEntityKey,
    },
    /// The read-only view's element disagrees with its skill's authoritative
    /// element mapping.
    ElementSkillMismatch {
        id: ProjectileId,
        skill: SkillKind,
        element: Element,
    },
    /// The authoritative rule's static lifetime is not positive (fails closed
    /// rather than emitting a negative age).
    InvalidStaticLifetime {
        id: ProjectileId,
        skill: SkillKind,
        static_lifetime_units: i64,
    },
    /// Remaining life is non-positive or exceeds the static lifetime; no clamp
    /// or zero-time assumption is applied.
    InvalidRemainingLife {
        id: ProjectileId,
        life_units: i64,
        static_lifetime_units: i64,
    },
    /// Checked static lifetime minus remaining life overflowed.
    LifetimeArithmeticOverflow {
        id: ProjectileId,
    },
    /// A live projectile view reported zero remaining hits.
    InvalidHitsRemaining {
        id: ProjectileId,
    },
    /// Checked fixed-point facing conversion from the authoritative direction
    /// failed (no fallback direction is substituted).
    InvalidFacing {
        id: ProjectileId,
        error: FacingError,
    },
}

impl fmt::Display for NormalProjectileProjectionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WrongMode { found } => write!(
                f,
                "projectile host projection requires Normal mode, found {} mode",
                found.name()
            ),
            Self::MissingNormalState => f.write_str("authoritative view has no Normal state"),
            Self::Identity(error) => write!(f, "projectile identity error: {error}"),
            Self::EntityKeyMismatch { key } => write!(
                f,
                "projectile projection key {key:?} does not match its authoritative id/generation"
            ),
            Self::DuplicateProjectileKey { key } => {
                write!(f, "duplicate projectile domain key {key:?}")
            }
            Self::ElementSkillMismatch { id, skill, element } => write!(
                f,
                "projectile {} element {element:?} does not match skill {skill:?}",
                id.get()
            ),
            Self::InvalidStaticLifetime {
                id,
                skill,
                static_lifetime_units,
            } => write!(
                f,
                "projectile {} skill {skill:?} has non-positive static lifetime {static_lifetime_units}",
                id.get()
            ),
            Self::InvalidRemainingLife {
                id,
                life_units,
                static_lifetime_units,
            } => write!(
                f,
                "projectile {} remaining life {life_units} is outside (0, {static_lifetime_units}]",
                id.get()
            ),
            Self::LifetimeArithmeticOverflow { id } => write!(
                f,
                "projectile {} elapsed lifetime subtraction overflowed",
                id.get()
            ),
            Self::InvalidHitsRemaining { id } => write!(
                f,
                "projectile {} live view reports zero remaining hits",
                id.get()
            ),
            Self::InvalidFacing { id, error } => write!(
                f,
                "projectile {} authoritative direction facing is invalid: {error}",
                id.get()
            ),
        }
    }
}

impl std::error::Error for NormalProjectileProjectionError {}

fn jitter_boundary(rule: &SkillRule) -> Option<NormalProjectileJitterBoundary> {
    if rule.flight_draws_per_live_spark() == 0 {
        None
    } else {
        Some(NormalProjectileJitterBoundary {
            draws_per_tick: rule.flight_draws_per_live_spark(),
            timer_reset_units: rule.jitter_timer_reset_units(),
            veer_half_turn: rule.veer_half_turn(),
        })
    }
}

fn convert_projectile(
    generation: GenerationId,
    key: DomainEntityKey,
    rules: &SkillRules,
    view: &NormalWorldProjectileView,
) -> Result<NormalProjectileBoundaryItem, NormalProjectileProjectionError> {
    let expected_key = DomainEntityKey::new(generation, DomainEntityId::Projectile(view.id));
    if key != expected_key {
        return Err(NormalProjectileProjectionError::EntityKeyMismatch { key });
    }
    if view.element != view.skill.element() {
        return Err(NormalProjectileProjectionError::ElementSkillMismatch {
            id: view.id,
            skill: view.skill,
            element: view.element,
        });
    }
    let rule = rules.skill(view.skill);
    let static_lifetime_units = rule.lifetime_units();
    if static_lifetime_units <= 0 {
        return Err(NormalProjectileProjectionError::InvalidStaticLifetime {
            id: view.id,
            skill: view.skill,
            static_lifetime_units,
        });
    }
    if view.life_units <= 0 || view.life_units > static_lifetime_units {
        return Err(NormalProjectileProjectionError::InvalidRemainingLife {
            id: view.id,
            life_units: view.life_units,
            static_lifetime_units,
        });
    }
    let age_units = static_lifetime_units
        .checked_sub(view.life_units)
        .ok_or(NormalProjectileProjectionError::LifetimeArithmeticOverflow { id: view.id })?;
    if view.hits_remaining == 0 {
        return Err(NormalProjectileProjectionError::InvalidHitsRemaining { id: view.id });
    }
    let position = Position::from_raw(view.position.x.raw(), view.position.y.raw());
    let (facing_x, facing_y) = WorldFacing::from_turn(view.direction).raw_components();
    let facing = Facing::from_fixed(
        FixedCoord::from_raw(facing_x),
        FixedCoord::from_raw(facing_y),
    )
    .map_err(|error| NormalProjectileProjectionError::InvalidFacing { id: view.id, error })?;
    Ok(NormalProjectileBoundaryItem {
        key,
        id: view.id,
        skill: view.skill,
        element: view.element,
        appearance: NormalProjectileAppearance::from_skill(view.skill),
        position,
        direction: view.direction,
        facing,
        speed_units_per_second: view.speed_units_per_second,
        damage: view.damage,
        radius: view.radius,
        static_lifetime_units,
        life_units: view.life_units,
        age_units,
        timer_units: view.timer_units,
        hits_remaining: view.hits_remaining,
        hit_ids: view.hit_ids.clone(),
        residual_x: view.residual_x,
        residual_y: view.residual_y,
        chill_units: view.chill_units,
        jitter: jitter_boundary(rule),
        animation: NormalProjectileAnimation::Unavailable {
            reason: NormalProjectileAnimationUnavailable::ProjectileAnimationNotModelled,
        },
    })
}

fn convert_entries(
    generation: GenerationId,
    rules: &SkillRules,
    entries: Vec<(DomainEntityKey, NormalWorldProjectileView)>,
) -> Result<Vec<NormalProjectileBoundaryItem>, NormalProjectileProjectionError> {
    let mut seen = BTreeSet::new();
    let mut projectiles = Vec::with_capacity(entries.len());
    for (key, view) in entries {
        if !seen.insert(key) {
            return Err(NormalProjectileProjectionError::DuplicateProjectileKey { key });
        }
        projectiles.push(convert_projectile(generation, key, rules, &view)?);
    }
    Ok(projectiles)
}

/// Map authoritative [`NormalWorldProjectileView`] values directly into the
/// host datum boundary (for example `world.view().projectiles`).
///
/// The shared simulation visitor validates ids, rejects duplicate ids before
/// visiting and supplies keys in strictly ascending id order for `generation`.
/// `generation` must be the actual authoritative controller/world generation.
/// No simulation state is mutated and no rule/time is simulated.
pub fn project_normal_world_projectiles(
    generation: GenerationId,
    rules: &SkillRules,
    projectiles: &[NormalWorldProjectileView],
) -> Result<Vec<NormalProjectileBoundaryItem>, NormalProjectileProjectionError> {
    let mut entries = Vec::with_capacity(projectiles.len());
    visit_normal_world_projectile_views(generation, projectiles, &mut |key, view| {
        entries.push((key, view));
    })
    .map_err(NormalProjectileProjectionError::Identity)?;
    convert_entries(generation, rules, entries)
}

/// Map the projectiles from an authoritative [`NormalWorldView`] (such as
/// [`NormalCombatWorld::view()`]) into the host boundary.
pub fn project_normal_world_view(
    generation: GenerationId,
    rules: &SkillRules,
    view: &NormalWorldView,
) -> Result<NormalProjectileBoundary, NormalProjectileProjectionError> {
    let projectiles = project_normal_world_projectiles(generation, rules, &view.projectiles)?;
    Ok(NormalProjectileBoundary::Active(
        NormalActiveProjectileBoundary {
            generation,
            projectiles,
        },
    ))
}

/// Map the live projectiles of an authoritative [`NormalCombatWorld`] through
/// its public read-only [`NormalCombatWorld::view`] and [`NormalCombatWorld::rules`].
///
/// `generation` is the controller generation associated with the world (the
/// world itself embeds no generation); host callers should take it from the
/// authoritative [`GameView`] rather than inventing one.
pub fn project_normal_combat_world(
    generation: GenerationId,
    world: &NormalCombatWorld,
) -> Result<NormalProjectileBoundary, NormalProjectileProjectionError> {
    let view = world.view();
    project_normal_world_view(generation, world.rules(), &view)
}

/// Map the live projectiles visible through an authoritative [`GameView`].
///
/// Uses the simulation's deterministic read-only projectile visitor and the
/// actual controller generation. Synthetic views fail typed with
/// [`NormalProjectileProjectionError::WrongMode`]; a verified Normal
/// movement-only controller with no active bounded world reports
/// [`NormalProjectileBoundary::NoActiveWorld`]. This function never touches
/// presentation publishers, frames, RNG, saves or gameplay state.
pub fn project_normal_game_view(
    view: &GameView<'_>,
) -> Result<NormalProjectileBoundary, NormalProjectileProjectionError> {
    if view.mode() != GameModeKind::Normal || !view.is_normal() {
        return Err(NormalProjectileProjectionError::WrongMode { found: view.mode() });
    }
    if view.normal().is_none() {
        return Err(NormalProjectileProjectionError::MissingNormalState);
    }
    let generation = view.generation_id();
    let Some(world) = view.normal_world() else {
        return Ok(NormalProjectileBoundary::NoActiveWorld);
    };
    let rules = world.rules();
    let mut entries = Vec::new();
    view.visit_normal_world_projectile_projections(&mut |key, projectile| {
        entries.push((key, projectile));
    })
    .map_err(NormalProjectileProjectionError::Identity)?;
    let projectiles = convert_entries(generation, rules, entries)?;
    Ok(NormalProjectileBoundary::Active(
        NormalActiveProjectileBoundary {
            generation,
            projectiles,
        },
    ))
}

#[cfg(test)]
mod tests {
    use std::sync::OnceLock;

    use d2s_client_api as api;
    use d2s_content::normal_runtime::{ValidatedNormalContentBundle, normal_static_content};
    use d2s_sim::game::{Game, NormalGameInit, NormalStagedFixture, StepReport, TickOutcome};
    use d2s_sim::ids::{FoeId, GenerationId, RunSeed, SessionId};
    use d2s_sim::monster::{MonsterId, MonsterKind};
    use d2s_sim::normal_world::StagedSpawnRequest;
    use d2s_sim::opening::OpeningSkill;
    use d2s_sim::projectiles::{ExpiryReason, ProjectileEvent, ProjectileId};
    use d2s_sim::projection::{
        DomainEntityId, DomainEntityKey, ProjectileIdentityError, WorldDirection, WorldFacing,
        WorldPosition,
    };
    use d2s_sim::skill_casts::{Element, SkillKind, SkillRules};

    use super::*;
    use crate::normal_projection::HERO_VISUAL_ID;
    use crate::{
        NormalAnimationFacts, NormalController, NormalHostError, NormalSaveBundle,
        normal_actor_appearance, opening_skill_visual_id,
    };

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
            WorldPosition::from_units(x, y).unwrap(),
            WorldFacing::WEST,
        )
    }

    fn staged_game(
        content: &ValidatedNormalContentBundle,
        generation: u32,
        seed: u32,
        fixture: NormalStagedFixture,
    ) -> Game {
        Game::new_normal_staged(
            NormalGameInit::new(session(), GenerationId::new(generation), RunSeed::new(seed)),
            content.base_manifest(),
            content.opening_manifest(),
            content.encounter_manifest(),
            fixture,
        )
        .expect("staged Normal game constructs from verified manifests")
    }

    fn staged_controller(
        content: &ValidatedNormalContentBundle,
        generation: u32,
        seed: u32,
        fixture: NormalStagedFixture,
    ) -> NormalController {
        NormalController::from_game(staged_game(content, generation, seed, fixture))
            .expect("fresh staged Normal host")
    }

    fn step_game(game: &mut Game) -> StepReport {
        match game.step_tick().unwrap() {
            TickOutcome::Stepped(report) => report,
            TickOutcome::NoAdvance(no) => panic!("expected Stepped, got {no:?}"),
        }
    }

    fn step_host(host: &mut NormalController) -> StepReport {
        match host.step_tick().unwrap() {
            TickOutcome::Stepped(report) => report,
            TickOutcome::NoAdvance(no) => panic!("expected Stepped, got {no:?}"),
        }
    }

    fn world_outcome(report: &StepReport) -> d2s_sim::normal_world::NormalWorldStepOutcome {
        report
            .events
            .iter()
            .find_map(|event| match event {
                d2s_sim::SimEvent::NormalWorldStep { outcome, .. } => Some((**outcome).clone()),
                _ => None,
            })
            .expect("NormalWorldStep outcome present")
    }

    fn active_boundary(boundary: &NormalProjectileBoundary) -> &NormalActiveProjectileBoundary {
        match boundary {
            NormalProjectileBoundary::NoActiveWorld => {
                panic!("expected active Normal projectile boundary")
            }
            NormalProjectileBoundary::Active(active) => active,
        }
    }

    #[test]
    fn semantic_projectile_appearance_is_closed_disjoint_and_grounded() {
        assert_eq!(NORMAL_PROJECTILE_VISUAL_MAPPING_VERSION, 1);
        assert_eq!(NORMAL_PROJECTILE_VARIANT, 1);
        let fire = NormalProjectileAppearance::from_skill(SkillKind::FireBolt);
        let charged = NormalProjectileAppearance::from_skill(SkillKind::ChargedBolt);
        let ice = NormalProjectileAppearance::from_skill(SkillKind::IceBolt);
        assert_eq!(fire.skill(), SkillKind::FireBolt);
        assert_eq!(charged.skill(), SkillKind::ChargedBolt);
        assert_eq!(ice.skill(), SkillKind::IceBolt);
        assert_ne!(fire, charged);
        assert_ne!(charged, ice);
        assert_ne!(fire, ice);

        let rows = [
            (fire, FIRE_BOLT_PROJECTILE_VISUAL_ID),
            (charged, CHARGED_BOLT_PROJECTILE_VISUAL_ID),
            (ice, ICE_BOLT_PROJECTILE_VISUAL_ID),
        ];
        for (appearance, expected_id) in rows {
            assert_eq!(appearance.semantic_visual_id(), expected_id);
            assert_eq!(
                appearance.appearance(),
                api::Appearance::new(expected_id, NORMAL_PROJECTILE_VARIANT)
            );
            let visual = appearance.semantic_visual_id();
            assert!(visual.get() >= NORMAL_PROJECTILE_VISUAL_BASE);
            assert!(visual.get() < NORMAL_PROJECTILE_VISUAL_BASE + 0x0100);
            assert_ne!(visual, HERO_VISUAL_ID);
            for skill in [
                OpeningSkill::FireBolt,
                OpeningSkill::ChargedBolt,
                OpeningSkill::IceBolt,
            ] {
                assert_ne!(visual, opening_skill_visual_id(skill));
            }
            for kind in [MonsterKind::Fallen1, MonsterKind::Zombie1] {
                let actor = normal_actor_appearance(kind).unwrap();
                assert!(visual.get() >= NORMAL_PROJECTILE_VISUAL_BASE);
                assert!(actor.visual.get() < NORMAL_PROJECTILE_VISUAL_BASE);
                assert_ne!(visual, actor.visual);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn assert_item_matches_view(
        item: &NormalProjectileBoundaryItem,
        key: DomainEntityKey,
        generation: GenerationId,
        static_lifetime_units: i64,
        view: &NormalWorldProjectileView,
    ) {
        assert_eq!(item.key, key);
        assert_eq!(key.generation(), generation);
        assert_eq!(key.domain(), DomainEntityId::Projectile(view.id));
        assert_eq!(item.id, view.id);
        assert_eq!(item.skill, view.skill);
        assert_eq!(item.element, view.element);
        assert_eq!(
            item.appearance,
            NormalProjectileAppearance::from_skill(view.skill)
        );
        assert_eq!(item.position.x.raw(), view.position.x.raw());
        assert_eq!(item.position.y.raw(), view.position.y.raw());
        assert_eq!(item.direction, view.direction);
        let (x_raw, y_raw) = WorldFacing::from_turn(view.direction).raw_components();
        let expected_facing =
            Facing::from_fixed(FixedCoord::from_raw(x_raw), FixedCoord::from_raw(y_raw))
                .expect("authoritative turn yields a valid unit facing");
        assert_eq!(item.facing, expected_facing);
        assert_eq!(item.speed_units_per_second, view.speed_units_per_second);
        assert_eq!(item.damage, view.damage);
        assert_eq!(item.radius, view.radius);
        assert_eq!(item.static_lifetime_units, static_lifetime_units);
        assert_eq!(item.life_units, view.life_units);
        assert_eq!(item.age_units, static_lifetime_units - view.life_units);
        assert_eq!(item.timer_units, view.timer_units);
        assert_eq!(item.hits_remaining, view.hits_remaining);
        assert_eq!(item.hit_ids, view.hit_ids);
        assert_eq!(item.residual_x, view.residual_x);
        assert_eq!(item.residual_y, view.residual_y);
        assert_eq!(item.chill_units, view.chill_units);
        assert_eq!(
            item.animation,
            NormalProjectileAnimation::Unavailable {
                reason: NormalProjectileAnimationUnavailable::ProjectileAnimationNotModelled,
            }
        );
    }

    #[test]
    fn actual_game_projectiles_map_exactly_for_fire_charged_and_ice() {
        let content = content();

        // Fire Bolt: 1 projectile, Fire element, post-spawn-step life/movement, then hit-expiry.
        let mut fire_game = staged_game(
            content,
            3,
            0x1234_5678,
            NormalStagedFixture::pinned_opening(
                OpeningSkill::FireBolt,
                vec![spawn(1, MonsterKind::Fallen1, 60, 0)],
            ),
        );
        let report = step_game(&mut fire_game);
        let outcome = world_outcome(&report);
        let view = fire_game.view();
        let world = view.normal_world().unwrap();
        let fire_rule = world.rules().fire_bolt();
        let world_view = view.normal_world_view().unwrap();
        assert_eq!(world_view.projectiles.len(), 1);
        let raw_view = &world_view.projectiles[0];
        assert_eq!(raw_view.id, ProjectileId::new(1));
        assert_eq!(raw_view.skill, SkillKind::FireBolt);
        assert_eq!(raw_view.element, Element::Fire);
        let boundary = project_normal_game_view(&view).unwrap();
        let active = active_boundary(&boundary);
        assert_eq!(active.generation, GenerationId::new(3));
        assert_eq!(active.projectiles.len(), 1);
        let item = &active.projectiles[0];
        let key = view.projectile_key(raw_view.id).unwrap();
        assert_eq!(
            key,
            DomainEntityKey::new(
                GenerationId::new(3),
                DomainEntityId::Projectile(ProjectileId::new(1))
            )
        );
        assert_ne!(
            key,
            view.foe_key(FoeId::new(1)),
            "projectile id 1 is not foe id 1"
        );
        assert_item_matches_view(
            item,
            key,
            GenerationId::new(3),
            fire_rule.lifetime_units(),
            raw_view,
        );
        assert_eq!(item.appearance, NormalProjectileAppearance::FireBolt);
        assert_eq!(item.hits_remaining, 1);
        assert!(item.hit_ids.is_empty());
        assert_eq!(item.chill_units, 0);
        assert_eq!(item.jitter, None);
        // Spawn tick already includes the projectile phase: life is not full and timer is not 0.
        assert_eq!(item.life_units, fire_rule.lifetime_units() - 1_000);
        assert_eq!(item.age_units, 1_000);
        assert_eq!(item.timer_units, -1_000);
        assert_ne!(item.position, api::Position::from_raw(0, 0));
        // Last authoritative half-step trace equals the read-only view/boundary position.
        let last_trace = outcome
            .projectile_events
            .iter()
            .filter_map(|event| match event {
                ProjectileEvent::Moved(trace) if trace.projectile_id == raw_view.id => Some(trace),
                _ => None,
            })
            .next_back()
            .expect("Fire Bolt moved this tick");
        assert_eq!(item.position.x.raw(), last_trace.position.x.raw());
        assert_eq!(item.position.y.raw(), last_trace.position.y.raw());

        // Direct world/combat/slice entry points map to the same datum boundary.
        let from_world = project_normal_combat_world(GenerationId::new(3), world).unwrap();
        assert_eq!(from_world, boundary);
        let from_view =
            project_normal_world_view(GenerationId::new(3), world.rules(), &world_view).unwrap();
        assert_eq!(from_view, boundary);
        let from_slice = project_normal_world_projectiles(
            GenerationId::new(3),
            world.rules(),
            &world_view.projectiles,
        )
        .unwrap();
        assert_eq!(from_slice, active.projectiles);

        // Fire Bolt expires on its first hit; the id disappears from the view boundary.
        let mut saw_hit = false;
        let mut saw_expiry = false;
        for _ in 2..=15 {
            if !fire_game.is_playing() {
                break;
            }
            let report = step_game(&mut fire_game);
            let outcome = world_outcome(&report);
            let view = fire_game.view();
            let boundary = project_normal_game_view(&view).unwrap();
            let active = active_boundary(&boundary);
            for hit in &outcome.hits {
                if hit.damage.projectile_id == raw_view.id {
                    assert_eq!(hit.damage.hits_remaining, 0);
                    assert!(hit.damage.projectile_removed);
                    saw_hit = true;
                }
            }
            for event in &outcome.projectile_events {
                if let ProjectileEvent::Expired(expiry) = event
                    && expiry.projectile_id == raw_view.id
                {
                    assert_eq!(expiry.reason, ExpiryReason::HitConsumed);
                    saw_expiry = true;
                }
            }
            if saw_hit && saw_expiry {
                assert!(
                    !active.projectiles.iter().any(|item| item.id == raw_view.id),
                    "expired projectile is retracted from the boundary"
                );
                assert!(!active.projectiles.iter().any(|item| item.key == key));
                break;
            }
        }
        assert!(
            saw_hit && saw_expiry,
            "Fire Bolt hit and expired in the game"
        );

        // Charged Bolt: 5 sparks, Lightning, jitter timer/direction, on-hit expiry.
        let mut charged_game = staged_game(
            content,
            4,
            0x1234_5678,
            NormalStagedFixture::pinned_opening(
                OpeningSkill::ChargedBolt,
                vec![spawn(1, MonsterKind::Fallen1, 300, 0)],
            ),
        );
        let report1 = step_game(&mut charged_game);
        let outcome1 = world_outcome(&report1);
        let view = charged_game.view();
        let world = view.normal_world().unwrap();
        let charged_lifetime = world.rules().charged_bolt().lifetime_units();
        let world_view = view.normal_world_view().unwrap();
        assert_eq!(world_view.projectiles.len(), 5);
        let boundary = project_normal_game_view(&view).unwrap();
        let active = active_boundary(&boundary);
        assert_eq!(active.generation, GenerationId::new(4));
        assert_eq!(active.projectiles.len(), 5);
        let created = &outcome1.skill_phase.created;
        assert_eq!(created.len(), 5);
        let mut tick1_directions = std::collections::BTreeMap::new();
        for (index, item) in active.projectiles.iter().enumerate() {
            let raw_view = &world_view.projectiles[index];
            let key = view.projectile_key(raw_view.id).unwrap();
            assert_eq!(item.id, ProjectileId::new(index as u64 + 1));
            assert_eq!(raw_view.id, item.id);
            assert_eq!(created[index].id, item.id);
            assert_eq!(item.skill, SkillKind::ChargedBolt);
            assert_eq!(item.element, Element::Lightning);
            assert_eq!(item.appearance, NormalProjectileAppearance::ChargedBolt);
            assert_item_matches_view(item, key, GenerationId::new(4), charged_lifetime, raw_view);
            assert_eq!(item.life_units, charged_lifetime - 1_000);
            assert_eq!(item.age_units, 1_000);
            assert_eq!(item.timer_units, 2_400);
            assert_eq!(item.hits_remaining, 1);
            assert!(item.hit_ids.is_empty());
            assert_eq!(item.chill_units, 0);
            assert_eq!(
                item.jitter,
                Some(NormalProjectileJitterBoundary {
                    draws_per_tick: 1,
                    timer_reset_units: 2_400,
                    veer_half_turn: 5_215,
                })
            );
            let jitter = outcome1
                .projectile_events
                .iter()
                .find_map(|event| match event {
                    ProjectileEvent::Jitter(jitter) if jitter.projectile_id == item.id => {
                        Some(jitter)
                    }
                    _ => None,
                })
                .expect("Charged Bolt spark jittered in its spawn tick");
            assert_eq!(item.direction, jitter.direction);
            assert_eq!(item.direction, raw_view.direction);
            tick1_directions.insert(item.id, item.direction);
        }
        // Keys are strictly ascending and unique; no duplicate/alias.
        assert!(
            active
                .projectiles
                .windows(2)
                .all(|pair| pair[0].key < pair[1].key && pair[0].id < pair[1].id)
        );
        assert_eq!(
            active
                .projectiles
                .iter()
                .map(|item| item.key)
                .collect::<std::collections::BTreeSet<_>>()
                .len(),
            5
        );
        // Five distinct skills match the fan-draw/creation order; jittered directions stay
        // exactly the authoritative Turn (a nonzero fan/jitter turn, not all default east).
        assert!(
            tick1_directions
                .values()
                .any(|direction| *direction != WorldDirection::from_raw(0))
        );

        // Tick 4 draws jitter again (2400 -> 1400 -> 400 -> reset 2400); the boundary direction
        // follows the authoritative jitter event and the timer/direction are not renderer state.
        for _ in 2..=3 {
            let _ = step_game(&mut charged_game);
        }
        let report4 = step_game(&mut charged_game);
        let outcome4 = world_outcome(&report4);
        let view = charged_game.view();
        let world_view = view.normal_world_view().unwrap();
        let boundary = project_normal_game_view(&view).unwrap();
        let active = active_boundary(&boundary);
        let mut tick4_directions = std::collections::BTreeMap::new();
        for item in &active.projectiles {
            let raw_view = world_view
                .projectiles
                .iter()
                .find(|raw| raw.id == item.id)
                .expect("boundary item is present in authoritative view");
            assert_item_matches_view(
                item,
                item.key,
                GenerationId::new(4),
                charged_lifetime,
                raw_view,
            );
            let jitter = outcome4
                .projectile_events
                .iter()
                .find_map(|event| match event {
                    ProjectileEvent::Jitter(jitter) if jitter.projectile_id == item.id => {
                        Some(jitter)
                    }
                    _ => None,
                })
                .expect("Charged Bolt spark jittered on tick 4");
            assert_eq!(item.direction, jitter.direction);
            tick4_directions.insert(item.id, item.direction);
        }
        assert_ne!(
            tick4_directions, tick1_directions,
            "Charged jitter changes authoritative directions"
        );

        // Charged Bolt also expires on a hit: observed with a close staged target.
        let mut close_charged = staged_game(
            content,
            4,
            0x1234_5678,
            NormalStagedFixture::pinned_opening(
                OpeningSkill::ChargedBolt,
                vec![spawn(1, MonsterKind::Fallen1, 20, 0)],
            ),
        );
        let mut saw_charged_hit_expiry = false;
        for _ in 1..=12 {
            if !close_charged.is_playing() {
                break;
            }
            let report = step_game(&mut close_charged);
            let outcome = world_outcome(&report);
            let view = close_charged.view();
            let boundary = project_normal_game_view(&view).unwrap();
            let active = active_boundary(&boundary);
            for hit in &outcome.hits {
                if hit.damage.skill == SkillKind::ChargedBolt {
                    assert_eq!(hit.damage.hits_remaining, 0);
                    assert!(hit.damage.projectile_removed);
                }
            }
            for event in &outcome.projectile_events {
                if let ProjectileEvent::Expired(expiry) = event
                    && expiry.reason == ExpiryReason::HitConsumed
                {
                    assert!(
                        !active
                            .projectiles
                            .iter()
                            .any(|item| item.id == expiry.projectile_id),
                        "Charged hit expiry retracts the spark"
                    );
                    saw_charged_hit_expiry = true;
                }
            }
            if saw_charged_hit_expiry {
                break;
            }
        }
        assert!(
            saw_charged_hit_expiry,
            "at least one Charged Bolt spark hit and expired on a close target"
        );

        // Ice Bolt: 1 projectile, Cold element, two remaining hits, chill and later pierce.
        let mut ice_game = staged_game(
            content,
            5,
            0x1234_5678,
            NormalStagedFixture::pinned_opening(
                OpeningSkill::IceBolt,
                vec![
                    spawn(1, MonsterKind::Fallen1, 440, 0),
                    // Off-axis second target keeps a live castable actor after the first is hit.
                    spawn(2, MonsterKind::Fallen1, 430, 100),
                ],
            ),
        );
        let _ = step_game(&mut ice_game);
        let view = ice_game.view();
        let world = view.normal_world().unwrap();
        let ice_rule = world.rules().ice_bolt();
        let world_view = view.normal_world_view().unwrap();
        assert_eq!(world_view.projectiles.len(), 1);
        let raw_view = &world_view.projectiles[0];
        let boundary = project_normal_game_view(&view).unwrap();
        let active = active_boundary(&boundary);
        let item = &active.projectiles[0];
        assert_item_matches_view(
            item,
            view.projectile_key(raw_view.id).unwrap(),
            GenerationId::new(5),
            ice_rule.lifetime_units(),
            raw_view,
        );
        assert_eq!(item.skill, SkillKind::IceBolt);
        assert_eq!(item.element, Element::Cold);
        assert_eq!(item.appearance, NormalProjectileAppearance::IceBolt);
        assert_eq!(item.hits_remaining, 2);
        assert!(item.hit_ids.is_empty());
        assert_eq!(item.chill_units, 36_000);
        assert_eq!(item.jitter, None);
        assert_eq!(item.life_units, ice_rule.lifetime_units() - 1_000);
        assert_eq!(item.age_units, 1_000);

        let first_id = raw_view.id;
        let first_key = item.key;
        let mut saw_pierce_hit = false;
        let mut saw_first_expiry = false;
        let mut saw_second_expiry = false;
        let mut saw_second_cast = false;
        let mut second_id = None;
        let mut second_key = None;
        let mut expired_ids = std::collections::BTreeSet::new();
        let mut last_cast_id = first_id;
        for _ in 2..=150 {
            if !ice_game.is_playing() {
                break;
            }
            let report = step_game(&mut ice_game);
            let outcome = world_outcome(&report);
            let view = ice_game.view();
            let boundary = project_normal_game_view(&view).unwrap();
            let active = active_boundary(&boundary);
            let mut snapshot_keys = std::collections::BTreeSet::new();
            let mut entries = Vec::new();
            for item in &active.projectiles {
                assert!(
                    snapshot_keys.insert(item.key),
                    "one boundary snapshot has unique keys"
                );
                assert_eq!(item.key, view.projectile_key(item.id).unwrap());
                assert!(
                    !expired_ids.contains(&item.id),
                    "expired projectile id is retracted and never reused"
                );
                entries.push((item.id, item.key, item.hits_remaining, item.hit_ids.clone()));
            }
            for hit in &outcome.hits {
                if hit.damage.projectile_id == first_id {
                    assert_eq!(hit.damage.hits_remaining, 1);
                    assert!(!hit.damage.projectile_removed);
                    saw_pierce_hit = true;
                }
            }
            if saw_pierce_hit
                && let Some((_, _, hits_remaining, hit_ids)) =
                    entries.iter().find(|(id, _, _, _)| *id == first_id)
            {
                assert_eq!(*hits_remaining, 1);
                assert_eq!(hit_ids, &vec![FoeId::new(1)]);
            }
            for event in &outcome.projectile_events {
                if let ProjectileEvent::Expired(expiry) = event {
                    assert!(
                        !active
                            .projectiles
                            .iter()
                            .any(|item| item.id == expiry.projectile_id),
                        "expired projectile is retracted from the boundary"
                    );
                    assert!(
                        expired_ids.insert(expiry.projectile_id),
                        "projectile id expires at most once"
                    );
                    if expiry.projectile_id == first_id {
                        saw_first_expiry = true;
                    }
                    if Some(expiry.projectile_id) == second_id {
                        saw_second_expiry = true;
                    }
                }
            }
            if let Some((id, key, _, _)) = entries.iter().find(|(id, _, _, _)| *id != first_id) {
                if !saw_second_cast {
                    saw_second_cast = true;
                    second_id = Some(*id);
                    second_key = Some(*key);
                } else {
                    assert_eq!(
                        second_id,
                        Some(*id),
                        "second projectile identity stays stable"
                    );
                    assert_eq!(second_key, Some(*key));
                }
                assert!(*id > first_id, "second cast allocates a new monotonic id");
                assert_ne!(*key, first_key);
                last_cast_id = (*id).max(last_cast_id);
            }
            if let Some(id) = second_id {
                assert!(id <= last_cast_id);
            }
            if saw_pierce_hit && saw_first_expiry && saw_second_cast && saw_second_expiry {
                break;
            }
        }
        assert!(saw_pierce_hit, "Ice Bolt pierces one target once");
        assert!(
            saw_first_expiry,
            "Ice Bolt leaves the live store on its lifetime expiry"
        );
        assert!(
            saw_second_cast,
            "Ice Bolt recasts after recharge with a fresh monotonic id"
        );
        assert!(
            saw_second_expiry,
            "the second Ice Bolt leaves the live store and is retracted"
        );
        assert_ne!(second_id, Some(first_id));
        assert_ne!(second_key, Some(first_key));

        // Synthetic view is rejected typed; Normal movement-only has no active world.
        let synthetic = Game::new(d2s_sim::GameInit::synthetic(0x1234_5678, session())).unwrap();
        assert_eq!(
            project_normal_game_view(&synthetic.view()).unwrap_err(),
            NormalProjectileProjectionError::WrongMode {
                found: GameModeKind::Synthetic
            }
        );
        let movement_only = Game::new_normal(
            NormalGameInit::new(session(), GenerationId::new(6), RunSeed::new(1)),
            content.base_manifest(),
            content.opening_manifest(),
        )
        .unwrap();
        assert_eq!(
            project_normal_game_view(&movement_only.view()).unwrap(),
            NormalProjectileBoundary::NoActiveWorld
        );
        assert!(
            project_normal_game_view(&movement_only.view())
                .unwrap()
                .projectiles()
                .is_empty()
        );
    }

    #[test]
    fn projection_reads_leave_authoritative_state_save_rng_skills_actors_and_projectiles_unchanged()
    {
        let content = content();
        let mut game = staged_game(
            content,
            7,
            0x1234_5678,
            NormalStagedFixture::pinned_opening(
                OpeningSkill::IceBolt,
                vec![
                    spawn(1, MonsterKind::Fallen1, 30, 0),
                    spawn(2, MonsterKind::Zombie1, 300, 0),
                ],
            ),
        );
        // Advance to a mid-flight state where the Ice Bolt has already pierced one target and
        // carries a non-empty authoritative hit-id history, while a second actor remains alive.
        let mut saw_hit_id_history = false;
        for _ in 1..=20 {
            let _ = step_game(&mut game);
            if game
                .view()
                .normal_world_view()
                .unwrap()
                .projectiles
                .iter()
                .any(|projectile| !projectile.hit_ids.is_empty())
            {
                saw_hit_id_history = true;
                break;
            }
        }
        assert!(
            saw_hit_id_history,
            "live projectile with authoritative hit ids"
        );
        let save_before = game.export_save().unwrap();
        let rng_before = game.view().rng_snapshots();
        let draws_before = game.view().gameplay_draws();
        let revision_before = game.view().ui_revision();
        let tick_before = game.view().tick();
        let world_before = game.view().normal_world_view().unwrap();
        let skills_before = game.view().normal_world().unwrap().skills().clone();
        let actor_views_before = world_before.actors.clone();
        let projectile_views_before = world_before.projectiles.clone();

        let view = game.view();
        let generation = view.generation_id();
        let world = view.normal_world().unwrap();
        let boundary = project_normal_game_view(&view).unwrap();
        assert!(!active_boundary(&boundary).projectiles.is_empty());
        let _ = project_normal_combat_world(generation, world).unwrap();
        let _ = project_normal_world_view(generation, world.rules(), &world_before).unwrap();
        let _ =
            project_normal_world_projectiles(generation, world.rules(), &projectile_views_before)
                .unwrap();
        let mut visited = 0;
        view.visit_normal_world_projectile_projections(&mut |key, projectile| {
            assert_eq!(key, view.projectile_key(projectile.id).unwrap());
            visited += 1;
        })
        .unwrap();
        assert_eq!(visited, projectile_views_before.len());

        assert_eq!(game.export_save().unwrap(), save_before);
        assert_eq!(game.view().rng_snapshots(), rng_before);
        assert_eq!(game.view().gameplay_draws(), draws_before);
        assert_eq!(game.view().ui_revision(), revision_before);
        assert_eq!(game.view().tick(), tick_before);
        let world_after = game.view().normal_world_view().unwrap();
        assert_eq!(world_after, world_before);
        assert_eq!(game.view().normal_world().unwrap().skills(), &skills_before);
        assert_eq!(world_after.actors, actor_views_before);
        assert_eq!(world_after.projectiles, projectile_views_before);
        assert!(
            projectile_views_before
                .iter()
                .any(|projectile| !projectile.hit_ids.is_empty())
        );
        assert_ne!(
            projectile_views_before[0].position,
            WorldPosition::from_units(0, 0).unwrap()
        );
    }

    #[test]
    fn projectile_identity_survives_authoritative_and_host_bundle_save_resume_inspection() {
        let content = content();
        let fixture = NormalStagedFixture::pinned_opening(
            OpeningSkill::ChargedBolt,
            vec![spawn(1, MonsterKind::Fallen1, 300, 0)],
        );

        // Direct authoritative save/load with mid-flight projectiles.
        let mut game = staged_game(content, 9, 0x1234_5678, fixture.clone());
        let _ = step_game(&mut game);
        let before = project_normal_game_view(&game.view()).unwrap();
        assert_eq!(active_boundary(&before).projectiles.len(), 5);
        let save = game.export_save().unwrap();
        let mut resumed = Game::load_normal_staged_save(
            save,
            content.base_manifest(),
            content.opening_manifest(),
            content.encounter_manifest(),
        )
        .unwrap();
        let after = project_normal_game_view(&resumed.view()).unwrap();
        assert_eq!(after, before);
        assert_eq!(active_boundary(&after).generation, GenerationId::new(9));
        let _ = step_game(&mut game);
        let _ = step_game(&mut resumed);
        assert_eq!(
            project_normal_game_view(&resumed.view()).unwrap(),
            project_normal_game_view(&game.view()).unwrap()
        );
        assert_eq!(
            resumed
                .view()
                .normal_world()
                .unwrap()
                .projectiles()
                .next_id(),
            6
        );

        // Host controller save bundle: the authoritative save preserves mid-flight
        // projectiles and the resumed read-only boundary matches exactly. The
        // staged boundary maps the five live projectiles as presentation entities
        // with frame protocol v5 TimedProjectile timing and binds their exact live
        // keys in the paired checkpoint.
        let mut host = staged_controller(content, 9, 0x1234_5678, fixture);
        let _ = step_host(&mut host);
        let host_before = project_normal_game_view(&host.view()).unwrap();
        assert_eq!(active_boundary(&host_before).projectiles.len(), 5);
        let empty = NormalAnimationFacts::new();
        let frame = host.publish_frame(&empty).unwrap();
        assert!(frame.is_keyframe());
        let inspection_before = crate::inspect_view(&host.view()).unwrap();
        let crate::NormalActorBoundary::StagedFixture(staged_before) = &inspection_before.actors
        else {
            panic!("expected staged actor boundary");
        };
        assert_eq!(staged_before.world_projectile_count, 5);
        assert_eq!(staged_before.actors.len(), 1);
        assert!(
            staged_before
                .actors
                .iter()
                .all(|actor| matches!(actor.key.domain(), DomainEntityId::Foe(_)))
        );
        let bundle = host.export_save_bundle().unwrap();
        let mut cursor = api::FrameCursor::new();
        cursor.apply(frame).unwrap();
        let loaded = NormalController::load_normal_staged_save_resuming_cursor(
            bundle,
            &mut cursor,
            content.base_manifest(),
            content.opening_manifest(),
            content.encounter_manifest(),
        )
        .unwrap();
        let host_after = project_normal_game_view(&loaded.view()).unwrap();
        assert_eq!(host_after, host_before);
        let crate::NormalActorBoundary::StagedFixture(staged_after) =
            loaded.actor_boundary().unwrap()
        else {
            panic!("expected staged actor boundary after resume");
        };
        assert_eq!(staged_after.world_projectile_count, 5);
        assert_eq!(staged_after.actors.len(), 1);
        assert!(
            staged_after
                .actors
                .iter()
                .all(|actor| matches!(actor.key.domain(), DomainEntityId::Foe(_)))
        );
    }

    #[test]
    fn forged_live_projectile_key_replacing_actor_is_rejected_before_load() {
        let content = content();
        let fixture = NormalStagedFixture::pinned_opening(
            OpeningSkill::FireBolt,
            vec![spawn(1, MonsterKind::Fallen1, 300, 0)],
        );
        // Tick 0: no live projectile exists yet (no cast has run), while the
        // Fallen actor is authoritative and live.
        let mut host = staged_controller(content, 3, 0x1234_5678, fixture);
        let empty = NormalAnimationFacts::new();
        let _ = host.publish_frame(&empty).unwrap();
        let bundle = host.export_save_bundle().unwrap();
        let save = bundle.save().clone();
        let pair = bundle.presentation().clone();
        let actor_key = host.view().monster_key(MonsterId::new(1));
        let projectile_key = host.view().projectile_key(ProjectileId::new(1)).unwrap();
        assert_ne!(projectile_key, actor_key);
        assert_ne!(
            projectile_key,
            DomainEntityKey::new(GenerationId::new(3), DomainEntityId::Foe(FoeId::new(1)))
        );
        let mut projection = pair.projection.clone();
        let mut replaced = false;
        for (key, _) in &mut projection.live {
            if *key == actor_key {
                *key = projectile_key;
                replaced = true;
            }
        }
        assert!(replaced, "actor live key present in published staged frame");
        projection.live.sort_by_key(|(key, _)| *key);
        let forged_pair =
            api::PresentationResumeCheckpoint::new(pair.publisher.clone(), projection)
                .expect("forged pair remains structurally paired");
        let forged =
            NormalSaveBundle::new(save, forged_pair).expect("metadata-compatible forged bundle");
        // Structural staged validation cannot authenticate projectile/Foe
        // existence; the decoded authoritative binding rejects the forged key.
        assert_eq!(forged.validate(), Ok(()));
        let expected = NormalHostError::UnknownLiveProjectile {
            found: projectile_key,
        };
        assert_eq!(
            NormalController::load_normal_staged_save(
                forged.clone(),
                content.base_manifest(),
                content.opening_manifest(),
                content.encounter_manifest(),
            )
            .unwrap_err(),
            expected
        );
        let mut cursor = api::FrameCursor::new();
        assert_eq!(
            NormalController::load_normal_staged_save_resuming_cursor(
                forged,
                &mut cursor,
                content.base_manifest(),
                content.opening_manifest(),
                content.encounter_manifest(),
            )
            .unwrap_err(),
            expected
        );
    }

    #[test]
    fn crafted_projectile_boundary_validates_typed_failures_and_preserves_raw_directions() {
        let content = content();
        let rules = SkillRules::from_manifest(content.opening_manifest()).unwrap();
        let mut game = staged_game(
            content,
            11,
            0x1234_5678,
            NormalStagedFixture::pinned_opening(
                OpeningSkill::ChargedBolt,
                vec![spawn(1, MonsterKind::Fallen1, 300, 0)],
            ),
        );
        let _ = step_game(&mut game);
        let world_view = game.view().normal_world_view().unwrap();
        let base = world_view.projectiles[0].clone();
        let generation = GenerationId::new(11);
        let charged_lifetime = rules.charged_bolt().lifetime_units();
        assert_eq!(charged_lifetime, 82_320);

        // Exact raw Q16.16 coordinate/remainder/order preservation and unique no-alias keys.
        let boundary =
            project_normal_world_projectiles(generation, &rules, &world_view.projectiles).unwrap();
        assert_eq!(boundary.len(), 5);
        let mut keys = std::collections::BTreeSet::new();
        for item in &boundary {
            let expected_key =
                DomainEntityKey::new(generation, DomainEntityId::Projectile(item.id));
            assert_eq!(item.key, expected_key);
            assert!(keys.insert(item.key));
            let raw = world_view
                .projectiles
                .iter()
                .find(|raw| raw.id == item.id)
                .unwrap();
            assert_eq!(item.position.x.raw(), raw.position.x.raw());
            assert_eq!(item.position.y.raw(), raw.position.y.raw());
            assert_eq!(item.direction, raw.direction);
            assert_eq!(item.residual_x, raw.residual_x);
            assert_eq!(item.residual_y, raw.residual_y);
            assert_ne!(
                item.key,
                DomainEntityKey::new(
                    generation,
                    DomainEntityId::Foe(FoeId::new(item.id.get() as u32))
                )
            );
        }

        // Direction edge values preserve exact raw Turn and checked from_turn facing.
        let mut crafted = base.clone();
        crafted.life_units = 1_000;
        crafted.position = WorldPosition::from_raw(-12_345, 67_890).unwrap();
        for (index, raw_direction) in [0u16, 1, 16_384, 32_768, 49_152, 12_345, 65_535]
            .into_iter()
            .enumerate()
        {
            crafted.id = ProjectileId::new(index as u64 + 1);
            crafted.direction = WorldDirection::from_raw(raw_direction);
            let items =
                project_normal_world_projectiles(generation, &rules, &[crafted.clone()]).unwrap();
            assert_eq!(items.len(), 1);
            let item = &items[0];
            assert_eq!(item.id, crafted.id);
            assert_eq!(item.position.x.raw(), -12_345);
            assert_eq!(item.position.y.raw(), 67_890);
            assert_eq!(item.direction.raw(), raw_direction);
            let (x_raw, y_raw) = WorldFacing::from_turn(crafted.direction).raw_components();
            assert_eq!(
                item.facing,
                Facing::from_fixed(FixedCoord::from_raw(x_raw), FixedCoord::from_raw(y_raw))
                    .unwrap()
            );
            assert_eq!(item.age_units, charged_lifetime - 1_000);
        }
        let east = WorldFacing::from_turn(WorldDirection::from_raw(0)).raw_components();
        assert_eq!(east, (65_536, 0));

        let single = |view: NormalWorldProjectileView| {
            project_normal_world_projectiles(generation, &rules, &[view])
        };
        let mut zero = base.clone();
        zero.id = ProjectileId::new(0);
        assert_eq!(
            single(zero).unwrap_err(),
            NormalProjectileProjectionError::Identity(ProjectileIdentityError::ZeroProjectileId)
        );
        let mut above = base.clone();
        above.id = ProjectileId::new(d2s_sim::MAX_SAFE_INTEGER + 1);
        assert_eq!(
            single(above).unwrap_err(),
            NormalProjectileProjectionError::Identity(ProjectileIdentityError::AboveSafeInteger {
                raw: d2s_sim::MAX_SAFE_INTEGER + 1
            })
        );
        assert_eq!(
            project_normal_world_projectiles(generation, &rules, &[base.clone(), base.clone()])
                .unwrap_err(),
            NormalProjectileProjectionError::Identity(
                ProjectileIdentityError::DuplicateProjectileId { id: base.id }
            )
        );
        for life in [-1, 0, charged_lifetime + 1] {
            let mut view = base.clone();
            view.life_units = life;
            assert_eq!(
                single(view).unwrap_err(),
                NormalProjectileProjectionError::InvalidRemainingLife {
                    id: base.id,
                    life_units: life,
                    static_lifetime_units: charged_lifetime,
                }
            );
        }
        let mut zero_hits = base.clone();
        zero_hits.hits_remaining = 0;
        assert_eq!(
            single(zero_hits).unwrap_err(),
            NormalProjectileProjectionError::InvalidHitsRemaining { id: base.id }
        );
        let mut mismatch = base.clone();
        mismatch.element = Element::Cold;
        assert_eq!(
            single(mismatch).unwrap_err(),
            NormalProjectileProjectionError::ElementSkillMismatch {
                id: base.id,
                skill: base.skill,
                element: Element::Cold
            }
        );
        // A mixed valid/invalid slice fails typed without returning partial output.
        let mut bad = base.clone();
        bad.id = ProjectileId::new(9);
        bad.life_units = -5;
        let mixed = project_normal_world_projectiles(generation, &rules, &[base.clone(), bad]);
        assert_eq!(
            mixed,
            Err(NormalProjectileProjectionError::InvalidRemainingLife {
                id: ProjectileId::new(9),
                life_units: -5,
                static_lifetime_units: charged_lifetime,
            })
        );
    }
}
