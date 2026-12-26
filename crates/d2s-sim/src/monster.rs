//! Bounded Normal Fallen/Zombie melee actor tick for the first live Sorceress encounter.
//!
//! # Scope and source evidence
//!
//! This module implements a typed, deterministic slice of the pinned D2 Survivors
//! `20261224.1` / `b9cdbd537` ordinary Act I melee actor rules. It reads the pinned
//! replay-kit module sources only as behavioral evidence (never executes or imports
//! legacy JavaScript):
//!
//! - `/src/game/enemies.ts`: `ATTACK_REST = .6` (line 204), `REACH = 6` and
//!   `REACH_SLACK = 14` (lines 208-209), `CHASE_RANGE = 500` (line 686), the
//!   per-actor update loop with `chilledFor`/`attackCooldown` decremented before
//!   movement and `chillPace` (lines 1162-1258, especially 1208-1213),
//!   `chase`/`approach`/`walk` (lines 1437-1510), `reach`/`tryMelee` (lines
//!   1539-1566), `startAnim`/`playMode` with `frame = floor(modeTime * fps)` and
//!   event-frame dispatch (lines 1634-1715), `onEvent`/`strike` (lines 1700-1745),
//!   and `pick` (lines 3256-3258).
//! - `/src/game/bestiary.ts`: `MELEE_ODDS.Fallen = 3` (lines 438-443),
//!   `approachVelocity` (lines 558-570), melee list in `["A1", "A2"]` order (lines
//!   877-886), `stationary`/behavior selection and `still ? 0` speed (lines
//!   918-971), and `meleeChance = odds(MELEE_ODDS[m.ai])` (line 1016).
//! - `/src/game/chill.ts`: `coldTakes` / `isChilled` / `chillPace`
//!   (`1 + coldEffect / 100`, lines 9-17).
//! - `/src/game/defense.ts`: `DEFENSE_ROLLS`, `MONSTER_TH = 1.15`,
//!   `heroDefense`, `monsterAttackRating`, `hitChance` and `monsterHits`
//!   (lines 40-110). The no-gear Normal level-1 hero has Defense
//!   `floor(25 / 4) = 6`; `monlvl.txt` Normal level-1 `L-TH = 8`, so monster
//!   attack rating is `8 * 1.15 = 9.2` and the two floor steps give
//!   `floor(100 * 9.2 / (9.2 + 6)) = 60`, then
//!   `floor(60 * 1 * 2 / (1 + 1)) = 60` percent.
//! - `/src/game/combat.ts`: `damageEnemy` / `kill` / `spawnGem` around lines
//!   909-1515; `kill` sets `e.dead = true` before the kill notice, and
//!   `spawnGem(world, e.x, e.y, killExperience(...), e.xp)`. `hurtPlayer` /
//!   `takeHit` (lines 1125-1180) apply the plain physical hit unchanged for the
//!   no-gear baseline.
//! - `/src/game/pickups.ts`: `spawnGem` (lines 704-727) and `updatePickups`
//!   pickup radius / magnet collection (lines 912-1006), which remain later phases.
//! - `/src/game/Game.ts`: phase order hero movement (6851), enemies (6924),
//!   skills (6953), projectiles (6961), timers (6968), pickups (6971).
//!
//! # Numeric decisions
//!
//! - Geometry uses the shared Q16.16 [`d2s_model::geometry`] primitives. Per-tick
//!   movement is the exact integer unit choice `WorldCoord::from_ratio(speed *
//!   slow_percent, 30 * 100)`: nearest raw rounding with ties away from zero, so
//!   the error against the exact source rational `speed * slow * 1/30` is at most
//!   0.5 raw unit (1/131072 world unit). For Fallen 90 units/s that is exactly
//!   `196_608` raw (3 units); Zombie walk 34 is `74_274` raw and chase 62 is
//!   `135_441` raw.
//! - Time uses integer units `30_000` per second and `1_000` per tick. Animation
//!   `modeTime` is stored as `action_clock_units`; each play tick advances it by
//!   `10 * (100 + cold_effect_percent)` while chilled (exactly 500 for -50, which
//!   is source `dt * 0.5`) or 1_000 otherwise. Frame index is the exact rational
//!   floor `floor(action_clock_units * fps_num / (30000 * fps_den))`, matching
//!   source `Math.floor(modeTime * fps)` without host floating point. Completion is
//!   `action_clock_units * fps_num >= frames * 30000 * fps_den`, matching
//!   `modeTime * fps >= frames`. Event frames fire once on the tick the computed
//!   frame reaches `eventFrame`.
//! - Health uses exact half-point units [`HealthHalf`]. Source survivor damage
//!   `4.5` is 9 half points and `7.5` is 15 half points; no `f32`/`f64` is ever
//!   used in authoritative state.
//! - RNG probability comparisons use exact `u32` raw draws from the named
//!   `gameplay` stream: `raw * 100 < percent * 2^32` for a percent chance and
//!   `floor(raw * len / 2^32)` for `pick` of a two-element list. No host `f64`
//!   comparison participates.
//! - `attackCooldown` is tracked in non-negative integer time units; the source
//!   only tests `> 0` and assigns `.6` on a failed swing or restored attack, so
//!   saturating a decrement at zero is behaviorally identical and keeps saved
//!   state bounded. Source decrements cooldown by unscaled `dt`; chill only slows
//!   movement and animation clocks.
//!
//! # Explicitly unsupported boundaries
//!
//! The two accepted definitions are exactly the content-validated `fallen1` and
//! `zombie1` Normal rows. Full director/spawner/pack selection, Nightmare/Hell
//! scaling, champions/bosses, ranged/caster AI, walls/props/scenery collision,
//! monster-monster separation and hero-monster body separation, mercenary/summon
//! targeting, armor/gear/hit-reduction/resistance/immunity modifiers, GH stagger
//! interruption or knockback, verified drop rolls other than the ordinary XP gem
//! (`monsterTick` itself never grants XP directly), and legacy replay/world hash
//! parity are not modeled here. Definition timing must contain the evidenced
//! single attack event; the source no-animation fallback is rejected typed rather
//! than silently turned into contact damage. Missing/unsupported rules surface as
//! [`MonsterError::Unsupported`] or [`MonsterError::InvalidDefinition`], never as
//! guessed defaults.

use std::collections::BTreeSet;
use std::fmt;

use d2s_content::encounter::{
    ExactRational, MonsterOpeningRow, derive_chase_speed, derive_damage_units, derive_life,
    derive_radius, derive_walk_speed, derive_xp,
};
use d2s_model::geometry::{GeometryError, Q16_16_SCALE, UnitVector, WorldCoord, WorldPoint};
use serde::de::Error as DeError;
use serde::{Deserialize, Deserializer, Serialize};

use crate::ids::{MAX_SAFE_INTEGER, TIME_UNITS_PER_SECOND, TIME_UNITS_PER_TICK};
use crate::movement::MotionEligibility;
use crate::rng::{RngError, RngStreams, StreamId};

/// Sorceress body radius in world units (`player.ts` `radius: 12`).
pub const HERO_TARGET_RADIUS_UNITS: u32 = 12;
/// Q16.16 raw Sorceress body radius (`12 * 65_536`).
pub const HERO_TARGET_RADIUS_RAW: i32 = HERO_TARGET_RADIUS_UNITS as i32 * Q16_16_SCALE;
/// Baseline Sorceress starting life in whole survivor life units (verified content `80/80`).
pub const HERO_BASELINE_LIFE_UNITS: u32 = 80;
/// Baseline Sorceress starting life in half-point units (`160` half points).
pub const HERO_BASELINE_LIFE_HALF: u32 = HERO_BASELINE_LIFE_UNITS * 2;

/// Melee reach past touching bodies (`enemies.ts` `REACH = 6`).
pub const MELEE_REACH_UNITS: u32 = 6;
/// Event-time slack past reach (`enemies.ts` `REACH_SLACK = 14`).
pub const MELEE_REACH_SLACK_UNITS: u32 = 14;
/// Chase/walk speed switch distance (`enemies.ts` `CHASE_RANGE = 500`, inclusive `<=`).
pub const CHASE_RANGE_UNITS: u32 = 500;
/// Cooldown after a failed swing or after an attack animation ends:
/// `ATTACK_REST = 0.6` seconds (`enemies.ts:204`).
pub const ATTACK_REST_UNITS: i64 = 18_000;
/// Source fallback no-animation contact cooldown (`ATTACK_COOLDOWN = 0.8`), kept
/// as evidence only: accepted definitions require attack timings, so this path is
/// rejected rather than approximated.
pub const FALLBACK_ATTACK_COOLDOWN_UNITS: i64 = 24_000;
/// Ice Bolt chill duration from the opening slice: `1.2` seconds = `36_000` units.
pub const ICE_BOLT_CHILL_UNITS: i64 = 36_000;

/// Normal level-1 `monlvl.txt` L-TH value (`monlvl.ts` `th[1] = 8`).
pub const MONLVL_NORMAL_LEVEL1_TH: i64 = 8;
/// `MONSTER_TH = 1.15` (`defense.ts`).
pub const MONSTER_TH_NUMERATOR: i64 = 115;
/// Denominator of `MONSTER_TH = 1.15`.
pub const MONSTER_TH_DENOMINATOR: i64 = 100;
/// Sorceress level-1 Dexterity in the fresh no-gear scope.
pub const HERO_BASELINE_DEXTERITY: i64 = 25;
/// `heroDefense` with no armor/charms/defensePercent: `floor(25 / 4) = 6`.
pub const HERO_BASELINE_DEFENSE: i64 = HERO_BASELINE_DEXTERITY / 4;
/// Normal difficulty `/players 1` damage multiplier is exactly `1`.
pub const NORMAL_PLAYERS_DAMAGE_NUMERATOR: i64 = 1;
/// Denominator of the Normal `/players 1` damage multiplier.
pub const NORMAL_PLAYERS_DAMAGE_DENOMINATOR: i64 = 1;
/// Monster level of both opening rows (`level_normal = 1`).
pub const MONSTER_BASELINE_LEVEL: i64 = 1;
/// Hero level in this baseline slice.
pub const HERO_BASELINE_LEVEL: i64 = 1;
/// Final ordinary melee hit chance percent: the two exact floor steps of
/// `hitChance(9.2, 6, 1, 1)` = `60`.
pub const STANDARD_MONSTER_HIT_CHANCE_PERCENT: u32 = 60;

/// Integer denominator for per-tick speed conversion: `30 Hz * 100 percent`.
const SPEED_TICK_DENOMINATOR: i64 = 30 * 100;
/// Maximum saved clock/status value (JSON safe-integer bound).
pub const MAX_MONSTER_CLOCK_UNITS: i64 = MAX_SAFE_INTEGER as i64;
/// Upper bound on attack timing fps components, a documented storage bound.
const MAX_TIMING_FPS_COMPONENT: i64 = 1_000_000;
/// Maximum frames per direction accepted from the content contract.
const MAX_TIMING_FRAMES: u32 = 1_024;

/// Stable ordinary actor identity in the encounter slice.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct MonsterId(u32);

impl MonsterId {
    pub const fn new(raw: u32) -> Self {
        Self(raw)
    }

    pub const fn get(self) -> u32 {
        self.0
    }
}

/// Typed supported content ids: only the two validated Normal opening rows.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MonsterKind {
    Fallen1,
    Zombie1,
}

impl MonsterKind {
    pub const fn content_id(self) -> &'static str {
        match self {
            Self::Fallen1 => "fallen1",
            Self::Zombie1 => "zombie1",
        }
    }
}

/// The source melee list order for both accepted rows: `["A1", "A2"]`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttackMode {
    A1,
    A2,
}

impl AttackMode {
    pub const ALL: [AttackMode; 2] = [AttackMode::A1, AttackMode::A2];

    pub const fn index(self) -> usize {
        match self {
            Self::A1 => 0,
            Self::A2 => 1,
        }
    }
}

/// One validated attack mode's animation timing from the pinned timings JSON.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AttackTiming {
    frames_per_direction: u32,
    fps_numerator: i64,
    fps_denominator: u64,
    event_frame: u32,
}

impl AttackTiming {
    pub const fn frames_per_direction(self) -> u32 {
        self.frames_per_direction
    }

    pub const fn fps_numerator(self) -> i64 {
        self.fps_numerator
    }

    pub const fn fps_denominator(self) -> u64 {
        self.fps_denominator
    }

    pub const fn event_frame(self) -> u32 {
        self.event_frame
    }
}

/// Errors for [`HealthHalf`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InvalidHealth {
    MaxZero,
    CurrentAboveMax,
}

impl fmt::Display for InvalidHealth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MaxZero => f.write_str("health maximum must be positive"),
            Self::CurrentAboveMax => f.write_str("health current exceeds maximum"),
        }
    }
}

/// Exact health in half-point units. Source Fallen/Zombie half-damage values
/// are integer half points; no floating point or u32 truncation is used.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub struct HealthHalf {
    current: u32,
    max: u32,
}

impl HealthHalf {
    /// Full health from a positive half-point maximum.
    pub fn full_half(half: u32) -> Result<Self, MonsterError> {
        if half == 0 {
            return Err(MonsterError::InvalidHealth(InvalidHealth::MaxZero));
        }
        Ok(Self {
            current: half,
            max: half,
        })
    }

    /// Full health from whole life units (life `80` -> `160` half points).
    pub fn full_life_units(life: u32) -> Result<Self, MonsterError> {
        let half = life
            .checked_mul(2)
            .filter(|value| *value > 0)
            .ok_or(MonsterError::InvalidHealth(InvalidHealth::MaxZero))?;
        Self::full_half(half)
    }

    /// Validated save/load construction.
    pub fn from_parts(current: u32, max: u32) -> Result<Self, MonsterError> {
        if max == 0 {
            return Err(MonsterError::InvalidHealth(InvalidHealth::MaxZero));
        }
        if current > max {
            return Err(MonsterError::InvalidHealth(InvalidHealth::CurrentAboveMax));
        }
        Ok(Self { current, max })
    }

    pub const fn current(self) -> u32 {
        self.current
    }

    pub const fn max(self) -> u32 {
        self.max
    }

    pub const fn is_alive(self) -> bool {
        self.current > 0
    }

    /// Apply half-point damage, returning the amount actually removed. Health
    /// clamps at zero (source life may go negative before `kill`, but no
    /// implemented rule reads that negative value once dead).
    pub fn apply_damage(&mut self, damage_half: u32) -> u32 {
        let applied = damage_half.min(self.current);
        self.current -= applied;
        applied
    }

    fn validate(self) -> Result<(), InvalidHealth> {
        if self.max == 0 {
            Err(InvalidHealth::MaxZero)
        } else if self.current > self.max {
            Err(InvalidHealth::CurrentAboveMax)
        } else {
            Ok(())
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawHealthHalf {
    current: u32,
    max: u32,
}

impl<'de> Deserialize<'de> for HealthHalf {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = RawHealthHalf::deserialize(deserializer)?;
        Self::from_parts(raw.current, raw.max).map_err(D::Error::custom)
    }
}

/// Rules that are intentionally not guessed or implemented in this bounded slice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnsupportedMonsterRule {
    UnsupportedMonsterKind,
    UnsupportedAi,
    MissingAttackTiming,
    GearOrArmorDefenseModifiers,
    ElementalResistanceOrImmunity,
    DamageReductionOrAvoidance,
    HitRecoveryGhStaggerOrKnockback,
    WallPropOrActorSeparation,
    DirectorSpawnOrPackSelection,
    RangedOrCasterAi,
    MercenaryOrSummonTargeting,
    DropRollsOtherThanXpGem,
    LegacyReplayParity,
}

impl fmt::Display for UnsupportedMonsterRule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            Self::UnsupportedMonsterKind => {
                "only content-validated fallen1 and zombie1 Normal rows are supported"
            }
            Self::UnsupportedAi => "only Fallen and Zombie ordinary melee AI are supported",
            Self::MissingAttackTiming => {
                "attack timing/event must be verified content; the no-animation contact fallback is unsupported"
            }
            Self::GearOrArmorDefenseModifiers => {
                "gear/armor/Dexterity/Defense modifiers beyond the standard no-gear Sorceress are unsupported"
            }
            Self::ElementalResistanceOrImmunity => {
                "elemental resistances, immunities and elemental damage are unsupported"
            }
            Self::DamageReductionOrAvoidance => {
                "damage reduction, absorb, block and avoidance modifiers are unsupported"
            }
            Self::HitRecoveryGhStaggerOrKnockback => {
                "GH hit recovery interruption and knockback are unsupported"
            }
            Self::WallPropOrActorSeparation => {
                "walls, props, scenery collision and actor separation are unsupported"
            }
            Self::DirectorSpawnOrPackSelection => {
                "director spawning, packs, groups and offscreen relocation are unsupported"
            }
            Self::RangedOrCasterAi => "ranged/caster/special AI and skills are unsupported",
            Self::MercenaryOrSummonTargeting => "mercenary/summon targeting is unsupported",
            Self::DropRollsOtherThanXpGem => {
                "drop rolls for gold/items/potions/chests are unsupported; only the XP gem command is emitted"
            }
            Self::LegacyReplayParity => {
                "legacy JavaScript world-hash/replay parity is not a goal of this engine"
            }
        };
        f.write_str(text)
    }
}

/// Invalid opening-row or stored definition details.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InvalidMonsterDefinition {
    UnsupportedNormalLevel,
    LifeMismatch,
    RadiusMismatch,
    RadiusNotExactQ16,
    SpeedMismatch,
    StationarySpeedNotZero,
    NonStationaryZeroSpeed,
    ChaseSlowerThanWalk,
    MeleeAipIndexMismatch,
    MeleeChanceMismatch,
    DamageMismatch,
    DamageNotExactHalfPoint,
    ExperienceMismatch,
    ColdEffectOutOfRange,
    InvalidAttackEvent,
    AttackTimingOutOfRange,
    StoredDefinitionOutOfRange,
}

impl fmt::Display for InvalidMonsterDefinition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            Self::UnsupportedNormalLevel => "only Normal level-1 opening rows are supported",
            Self::LifeMismatch => "life does not match 4 * average(raw hp)",
            Self::RadiusMismatch => "radius does not match max(8, size * 5.5)",
            Self::RadiusNotExactQ16 => {
                "radius is not exactly representable in Q16.16 without rounding"
            }
            Self::SpeedMismatch => "walk/chase speed does not match 20 + 14 * velocity",
            Self::StationarySpeedNotZero => {
                "stationary rows must have both walk and chase speed zero"
            }
            Self::NonStationaryZeroSpeed => "non-stationary rows must have positive speed",
            Self::ChaseSlowerThanWalk => "chase speed cannot be below walk speed",
            Self::MeleeAipIndexMismatch => {
                "melee aip index does not match the pinned Fallen/Zombie mapping"
            }
            Self::MeleeChanceMismatch => "melee chance does not match the validated aip mapping",
            Self::DamageMismatch => "damage units do not match 3 * average(raw damage)",
            Self::DamageNotExactHalfPoint => "damage is not an exact half-point health amount",
            Self::ExperienceMismatch => "experience does not match max(1, round(exp / 18))",
            Self::ColdEffectOutOfRange => "cold effect percent must be in -100..=0",
            Self::InvalidAttackEvent => {
                "attack mode must carry exactly one valid attack event frame"
            }
            Self::AttackTimingOutOfRange => "attack frames/fps are outside bounded timing limits",
            Self::StoredDefinitionOutOfRange => {
                "stored definition fields are outside bounded limits"
            }
        };
        f.write_str(text)
    }
}

/// Invalid actor state after deserialization/validation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InvalidMonsterState {
    MaxHealthMismatch { actor: u32, definition: u32 },
    CooldownNegative,
    CooldownOutOfRange,
    ActionClockNegative,
    ActionClockOutOfRange,
    ChilledForNegative,
    ChilledForOutOfRange,
    DeadStateInconsistent,
    NormalWithActionClock,
    AttackClockPastCompletion,
    AttackEventFlagInconsistent,
}

impl fmt::Display for InvalidMonsterState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MaxHealthMismatch { actor, definition } => write!(
                f,
                "actor health maximum {actor} does not match definition life {definition}"
            ),
            Self::CooldownNegative => f.write_str("cooldown must be non-negative"),
            Self::CooldownOutOfRange => f.write_str("cooldown exceeds the safe clock bound"),
            Self::ActionClockNegative => f.write_str("action clock must be non-negative"),
            Self::ActionClockOutOfRange => f.write_str("action clock exceeds the safe clock bound"),
            Self::ChilledForNegative => f.write_str("chilled timer must be non-negative"),
            Self::ChilledForOutOfRange => f.write_str("chilled timer exceeds the safe clock bound"),
            Self::DeadStateInconsistent => {
                f.write_str("dead actors must have zero clock/cooldown/chill and Normal mode")
            }
            Self::NormalWithActionClock => f.write_str("Normal mode must have a zero action clock"),
            Self::AttackClockPastCompletion => {
                f.write_str("attack action clock is already at/past animation completion")
            }
            Self::AttackEventFlagInconsistent => {
                f.write_str("attack event-fired flag disagrees with the action clock/event frame")
            }
        }
    }
}

/// Invalid [`HeroTarget`] construction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InvalidHeroTarget {
    RadiusMismatch,
    DeadFlagInconsistent,
}

impl fmt::Display for InvalidHeroTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RadiusMismatch => {
                write!(
                    f,
                    "hero target radius must be exactly {HERO_TARGET_RADIUS_UNITS} units"
                )
            }
            Self::DeadFlagInconsistent => {
                f.write_str("hero target dead flag must agree with zero health")
            }
        }
    }
}

/// Typed failure for monster definition/actor/tick operations. All fallible
/// operations validate before committing state or RNG.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MonsterError {
    Unsupported(UnsupportedMonsterRule),
    InvalidDefinition(InvalidMonsterDefinition),
    InvalidHealth(InvalidHealth),
    InvalidHeroTarget(InvalidHeroTarget),
    InvalidActorState(InvalidMonsterState),
    InvalidChillDuration(i64),
    DuplicateIdentity(MonsterId),
    Rng(RngError),
    Geometry(GeometryError),
    Overflow,
}

impl fmt::Display for MonsterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported(rule) => write!(f, "unsupported monster rule: {rule}"),
            Self::InvalidDefinition(reason) => write!(f, "invalid monster definition: {reason}"),
            Self::InvalidHealth(reason) => write!(f, "invalid health: {reason}"),
            Self::InvalidHeroTarget(reason) => write!(f, "invalid hero target: {reason}"),
            Self::InvalidActorState(reason) => write!(f, "invalid monster actor state: {reason}"),
            Self::InvalidChillDuration(units) => {
                write!(
                    f,
                    "invalid chill duration {units}: must be 0..={MAX_MONSTER_CLOCK_UNITS}"
                )
            }
            Self::DuplicateIdentity(id) => {
                write!(f, "duplicate monster identity {}", id.get())
            }
            Self::Rng(error) => write!(f, "monster tick RNG error: {error}"),
            Self::Geometry(error) => write!(f, "monster tick geometry error: {error}"),
            Self::Overflow => f.write_str("monster tick integer arithmetic overflow"),
        }
    }
}

impl std::error::Error for MonsterError {}

/// Validated Normal Fallen/Zombie definition derived from an actual
/// `d2s_content::encounter::MonsterOpeningRow`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct MonsterDefinition {
    kind: MonsterKind,
    life_half: u32,
    radius_raw: i32,
    stationary: bool,
    walk_speed_units_per_second: u32,
    chase_speed_units_per_second: u32,
    melee_chance_percent: u32,
    damage_a1_half: u32,
    damage_a2_half: u32,
    experience_points: u32,
    cold_effect_percent: i32,
    attacks: [AttackTiming; 2],
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawMonsterDefinition {
    kind: MonsterKind,
    life_half: u32,
    radius_raw: i32,
    stationary: bool,
    walk_speed_units_per_second: u32,
    chase_speed_units_per_second: u32,
    melee_chance_percent: u32,
    damage_a1_half: u32,
    damage_a2_half: u32,
    experience_points: u32,
    cold_effect_percent: i32,
    attacks: [AttackTiming; 2],
}

impl<'de> Deserialize<'de> for MonsterDefinition {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = RawMonsterDefinition::deserialize(deserializer)?;
        let definition = Self {
            kind: raw.kind,
            life_half: raw.life_half,
            radius_raw: raw.radius_raw,
            stationary: raw.stationary,
            walk_speed_units_per_second: raw.walk_speed_units_per_second,
            chase_speed_units_per_second: raw.chase_speed_units_per_second,
            melee_chance_percent: raw.melee_chance_percent,
            damage_a1_half: raw.damage_a1_half,
            damage_a2_half: raw.damage_a2_half,
            experience_points: raw.experience_points,
            cold_effect_percent: raw.cold_effect_percent,
            attacks: raw.attacks,
        };
        definition.validate().map_err(D::Error::custom)?;
        Ok(definition)
    }
}

impl MonsterDefinition {
    /// Build from the actual content row, validating every used source formula
    /// and rejecting unsupported IDs, AIs and missing attack timings.
    pub fn from_opening_row(row: &MonsterOpeningRow) -> Result<Self, MonsterError> {
        let kind = match row.logical_key.as_str() {
            "fallen1" => MonsterKind::Fallen1,
            "zombie1" => MonsterKind::Zombie1,
            _ => {
                return Err(MonsterError::Unsupported(
                    UnsupportedMonsterRule::UnsupportedMonsterKind,
                ));
            }
        };
        let expected_ai = match kind {
            MonsterKind::Fallen1 => "Fallen",
            MonsterKind::Zombie1 => "Zombie",
        };
        if row.ai_name != expected_ai {
            return Err(MonsterError::Unsupported(
                UnsupportedMonsterRule::UnsupportedAi,
            ));
        }
        if row.level_normal != 1 {
            return Err(MonsterError::InvalidDefinition(
                InvalidMonsterDefinition::UnsupportedNormalLevel,
            ));
        }
        let expected_melee_index = match kind {
            MonsterKind::Fallen1 => Some(3),
            MonsterKind::Zombie1 => None,
        };
        if row.melee_aip_index != expected_melee_index {
            return Err(MonsterError::InvalidDefinition(
                InvalidMonsterDefinition::MeleeAipIndexMismatch,
            ));
        }
        if row.aip.iter().any(|value| *value > 100) {
            return Err(MonsterError::InvalidDefinition(
                InvalidMonsterDefinition::MeleeChanceMismatch,
            ));
        }
        let expected_melee = match kind {
            MonsterKind::Fallen1 => row.aip[2].min(100),
            MonsterKind::Zombie1 => 100,
        };
        if row.melee_chance_percent != expected_melee {
            return Err(MonsterError::InvalidDefinition(
                InvalidMonsterDefinition::MeleeChanceMismatch,
            ));
        }
        if row.life == 0 || derive_life(row.hp_raw).ok() != Some(row.life) {
            return Err(MonsterError::InvalidDefinition(
                InvalidMonsterDefinition::LifeMismatch,
            ));
        }
        let life_half = row.life.checked_mul(2).ok_or(MonsterError::Overflow)?;
        let derived_radius = derive_radius(row.size).map_err(|_| {
            MonsterError::InvalidDefinition(InvalidMonsterDefinition::RadiusMismatch)
        })?;
        if row.radius != derived_radius {
            return Err(MonsterError::InvalidDefinition(
                InvalidMonsterDefinition::RadiusMismatch,
            ));
        }
        let radius = rational_world_coord(&row.radius).map_err(|_| {
            MonsterError::InvalidDefinition(InvalidMonsterDefinition::RadiusNotExactQ16)
        })?;
        let derived_walk = derive_walk_speed(row.stationary, row.speed_raw[0]).map_err(|_| {
            MonsterError::InvalidDefinition(InvalidMonsterDefinition::SpeedMismatch)
        })?;
        let derived_chase = derive_chase_speed(row.stationary, row.speed_raw[0], row.speed_raw[1])
            .map_err(|_| {
                MonsterError::InvalidDefinition(InvalidMonsterDefinition::SpeedMismatch)
            })?;
        if row.walk_speed != derived_walk || row.chase_speed != derived_chase {
            return Err(MonsterError::InvalidDefinition(
                InvalidMonsterDefinition::SpeedMismatch,
            ));
        }
        if row.stationary && (row.walk_speed != 0 || row.chase_speed != 0) {
            return Err(MonsterError::InvalidDefinition(
                InvalidMonsterDefinition::StationarySpeedNotZero,
            ));
        }
        if !row.stationary && (row.walk_speed == 0 || row.chase_speed == 0) {
            return Err(MonsterError::InvalidDefinition(
                InvalidMonsterDefinition::NonStationaryZeroSpeed,
            ));
        }
        if !row.stationary && row.chase_speed < row.walk_speed {
            return Err(MonsterError::InvalidDefinition(
                InvalidMonsterDefinition::ChaseSlowerThanWalk,
            ));
        }
        let expected_a1 = derive_damage_units(row.damage_raw.a1).map_err(|_| {
            MonsterError::InvalidDefinition(InvalidMonsterDefinition::DamageMismatch)
        })?;
        let expected_a2 = derive_damage_units(row.damage_raw.a2).map_err(|_| {
            MonsterError::InvalidDefinition(InvalidMonsterDefinition::DamageMismatch)
        })?;
        if row.damage_units.a1 != expected_a1 || row.damage_units.a2 != expected_a2 {
            return Err(MonsterError::InvalidDefinition(
                InvalidMonsterDefinition::DamageMismatch,
            ));
        }
        let damage_a1_half = rational_damage_half(&row.damage_units.a1)?;
        let damage_a2_half = rational_damage_half(&row.damage_units.a2)?;
        if row.exp_raw == 0 || derive_xp(row.exp_raw).ok() != Some(row.xp) || row.xp == 0 {
            return Err(MonsterError::InvalidDefinition(
                InvalidMonsterDefinition::ExperienceMismatch,
            ));
        }
        if !(-100..=0).contains(&row.cold_effect_percent) {
            return Err(MonsterError::InvalidDefinition(
                InvalidMonsterDefinition::ColdEffectOutOfRange,
            ));
        }
        let (a1, a2) = (
            attack_timing_from_row(row, AttackMode::A1)?,
            attack_timing_from_row(row, AttackMode::A2)?,
        );
        let definition = Self {
            kind,
            life_half,
            radius_raw: radius.raw(),
            stationary: row.stationary,
            walk_speed_units_per_second: row.walk_speed,
            chase_speed_units_per_second: row.chase_speed,
            melee_chance_percent: expected_melee,
            damage_a1_half,
            damage_a2_half,
            experience_points: row.xp,
            cold_effect_percent: row.cold_effect_percent,
            attacks: [a1, a2],
        };
        definition.validate()?;
        Ok(definition)
    }

    pub const fn kind(&self) -> MonsterKind {
        self.kind
    }

    pub const fn content_id(&self) -> &'static str {
        self.kind.content_id()
    }

    pub const fn life_half(&self) -> u32 {
        self.life_half
    }

    pub const fn radius_raw(&self) -> i32 {
        self.radius_raw
    }

    pub fn radius(&self) -> WorldCoord {
        // Validated bounded in `validate`.
        WorldCoord::from_raw(self.radius_raw).unwrap_or(WorldCoord::ZERO)
    }

    pub const fn stationary(&self) -> bool {
        self.stationary
    }

    pub const fn walk_speed_units_per_second(&self) -> u32 {
        self.walk_speed_units_per_second
    }

    pub const fn chase_speed_units_per_second(&self) -> u32 {
        self.chase_speed_units_per_second
    }

    pub const fn melee_chance_percent(&self) -> u32 {
        self.melee_chance_percent
    }

    pub const fn attack_damage_half(&self, attack: AttackMode) -> u32 {
        match attack {
            AttackMode::A1 => self.damage_a1_half,
            AttackMode::A2 => self.damage_a2_half,
        }
    }

    pub const fn experience_points(&self) -> u32 {
        self.experience_points
    }

    pub const fn cold_effect_percent(&self) -> i32 {
        self.cold_effect_percent
    }

    pub const fn attack_timing(&self, attack: AttackMode) -> AttackTiming {
        self.attacks[attack.index()]
    }

    fn validate(&self) -> Result<(), MonsterError> {
        let invalid = |reason| Err(MonsterError::InvalidDefinition(reason));
        if self.life_half == 0 || !self.life_half.is_multiple_of(2) {
            return invalid(InvalidMonsterDefinition::StoredDefinitionOutOfRange);
        }
        if self.radius_raw <= 0 || WorldCoord::from_raw(self.radius_raw).is_err() {
            return invalid(InvalidMonsterDefinition::RadiusNotExactQ16);
        }
        if self.stationary {
            if self.walk_speed_units_per_second != 0 || self.chase_speed_units_per_second != 0 {
                return invalid(InvalidMonsterDefinition::StationarySpeedNotZero);
            }
        } else {
            if self.walk_speed_units_per_second == 0 || self.chase_speed_units_per_second == 0 {
                return invalid(InvalidMonsterDefinition::NonStationaryZeroSpeed);
            }
            if self.chase_speed_units_per_second < self.walk_speed_units_per_second {
                return invalid(InvalidMonsterDefinition::ChaseSlowerThanWalk);
            }
            if WorldCoord::from_ratio(i64::from(self.walk_speed_units_per_second), 30).is_err()
                || WorldCoord::from_ratio(i64::from(self.chase_speed_units_per_second), 30).is_err()
            {
                return invalid(InvalidMonsterDefinition::StoredDefinitionOutOfRange);
            }
        }
        let melee_ok = match self.kind {
            MonsterKind::Fallen1 => self.melee_chance_percent <= 100,
            MonsterKind::Zombie1 => self.melee_chance_percent == 100,
        };
        if !melee_ok {
            return invalid(InvalidMonsterDefinition::MeleeChanceMismatch);
        }
        if self.damage_a1_half == 0 || self.damage_a2_half == 0 {
            return invalid(InvalidMonsterDefinition::DamageNotExactHalfPoint);
        }
        if self.experience_points == 0 {
            return invalid(InvalidMonsterDefinition::ExperienceMismatch);
        }
        if !(-100..=0).contains(&self.cold_effect_percent) {
            return invalid(InvalidMonsterDefinition::ColdEffectOutOfRange);
        }
        for timing in self.attacks {
            if timing.frames_per_direction == 0
                || timing.frames_per_direction > MAX_TIMING_FRAMES
                || timing.fps_numerator <= 0
                || timing.fps_numerator > MAX_TIMING_FPS_COMPONENT
                || timing.fps_denominator == 0
                || timing.fps_denominator > MAX_TIMING_FPS_COMPONENT as u64
            {
                return invalid(InvalidMonsterDefinition::AttackTimingOutOfRange);
            }
            if timing.event_frame >= timing.frames_per_direction {
                return invalid(InvalidMonsterDefinition::InvalidAttackEvent);
            }
        }
        Ok(())
    }
}

fn attack_timing_from_row(
    row: &MonsterOpeningRow,
    attack: AttackMode,
) -> Result<AttackTiming, MonsterError> {
    let timing = match attack {
        AttackMode::A1 => row.timings.a1.as_ref(),
        AttackMode::A2 => row.timings.a2.as_ref(),
    }
    .ok_or(MonsterError::Unsupported(
        UnsupportedMonsterRule::MissingAttackTiming,
    ))?;
    if timing.events.len() != 1 {
        return Err(MonsterError::InvalidDefinition(
            InvalidMonsterDefinition::InvalidAttackEvent,
        ));
    }
    let event = timing.events[0];
    // Source `eventFrames` accepts animdata event kinds 1, 2 and 4; the pinned
    // attack timings carry count 1. Reject any other event kind instead of
    // guessing the 60%-through fallback.
    if !matches!(event.count, 1 | 2 | 4) || event.frame >= timing.frames_per_direction {
        return Err(MonsterError::InvalidDefinition(
            InvalidMonsterDefinition::InvalidAttackEvent,
        ));
    }
    if timing.fps.numerator() <= 0 || timing.fps.denominator() == 0 {
        return Err(MonsterError::InvalidDefinition(
            InvalidMonsterDefinition::AttackTimingOutOfRange,
        ));
    }
    Ok(AttackTiming {
        frames_per_direction: timing.frames_per_direction,
        fps_numerator: timing.fps.numerator(),
        fps_denominator: timing.fps.denominator(),
        event_frame: event.frame,
    })
}

fn rational_world_coord(value: &ExactRational) -> Result<WorldCoord, MonsterError> {
    let numerator = i128::from(value.numerator());
    let denominator = i128::from(value.denominator());
    if numerator <= 0 || denominator <= 0 {
        return Err(MonsterError::Overflow);
    }
    let scaled = numerator
        .checked_mul(i128::from(Q16_16_SCALE))
        .ok_or(MonsterError::Overflow)?;
    if scaled % denominator != 0 {
        return Err(MonsterError::Overflow);
    }
    let raw = scaled / denominator;
    let raw = i32::try_from(raw).map_err(|_| MonsterError::Overflow)?;
    WorldCoord::from_raw(raw).map_err(MonsterError::Geometry)
}

fn rational_damage_half(value: &ExactRational) -> Result<u32, MonsterError> {
    let numerator = i128::from(value.numerator());
    let denominator = i128::from(value.denominator());
    if numerator <= 0 || denominator <= 0 {
        return Err(MonsterError::InvalidDefinition(
            InvalidMonsterDefinition::DamageNotExactHalfPoint,
        ));
    }
    let doubled = numerator
        .checked_mul(2)
        .ok_or(MonsterError::InvalidDefinition(
            InvalidMonsterDefinition::DamageNotExactHalfPoint,
        ))?;
    if doubled % denominator != 0 {
        return Err(MonsterError::InvalidDefinition(
            InvalidMonsterDefinition::DamageNotExactHalfPoint,
        ));
    }
    let half = u32::try_from(doubled / denominator).map_err(|_| {
        MonsterError::InvalidDefinition(InvalidMonsterDefinition::DamageNotExactHalfPoint)
    })?;
    if half == 0 {
        return Err(MonsterError::InvalidDefinition(
            InvalidMonsterDefinition::DamageNotExactHalfPoint,
        ));
    }
    Ok(half)
}

/// Actor behavior mode. Source `mode` is `"walk"` while no attack animation is
/// active and `"attack"` while an A1/A2 animation runs. `Normal` here is the
/// stable no-animation state through chase/stand/attack selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum MonsterMode {
    Normal,
    Attack {
        attack: AttackMode,
        event_fired: bool,
    },
}

impl MonsterMode {
    pub const fn is_normal(self) -> bool {
        matches!(self, Self::Normal)
    }

    pub const fn attack(self) -> Option<(AttackMode, bool)> {
        match self {
            Self::Normal => None,
            Self::Attack {
                attack,
                event_fired,
            } => Some((attack, event_fired)),
        }
    }
}

/// Complete authoritative state of one bounded melee actor.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct MonsterActor {
    identity: MonsterId,
    definition: MonsterDefinition,
    position: WorldPoint,
    facing: UnitVector,
    health: HealthHalf,
    mode: MonsterMode,
    cooldown_units: i64,
    action_clock_units: i64,
    chilled_for_units: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawMonsterActor {
    identity: MonsterId,
    definition: MonsterDefinition,
    position: WorldPoint,
    facing: UnitVector,
    health: HealthHalf,
    mode: MonsterMode,
    cooldown_units: i64,
    action_clock_units: i64,
    chilled_for_units: i64,
}

impl<'de> Deserialize<'de> for MonsterActor {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = RawMonsterActor::deserialize(deserializer)?;
        let actor = Self {
            identity: raw.identity,
            definition: raw.definition,
            position: raw.position,
            facing: raw.facing,
            health: raw.health,
            mode: raw.mode,
            cooldown_units: raw.cooldown_units,
            action_clock_units: raw.action_clock_units,
            chilled_for_units: raw.chilled_for_units,
        };
        actor.validate().map_err(D::Error::custom)?;
        Ok(actor)
    }
}

impl MonsterActor {
    /// Spawn a full-health Normal actor. There is deliberately no `Default`
    /// actor: production must supply a validated definition, position and
    /// continuous initial facing.
    pub fn spawn(
        identity: MonsterId,
        definition: MonsterDefinition,
        position: WorldPoint,
        facing: UnitVector,
    ) -> Result<Self, MonsterError> {
        definition.validate()?;
        let health = HealthHalf::full_half(definition.life_half)?;
        let actor = Self {
            identity,
            definition,
            position,
            facing,
            health,
            mode: MonsterMode::Normal,
            cooldown_units: 0,
            action_clock_units: 0,
            chilled_for_units: 0,
        };
        actor.validate()?;
        Ok(actor)
    }

    pub const fn identity(&self) -> MonsterId {
        self.identity
    }

    pub const fn definition(&self) -> &MonsterDefinition {
        &self.definition
    }

    pub const fn content_id(&self) -> &'static str {
        self.definition.content_id()
    }

    pub const fn position(&self) -> WorldPoint {
        self.position
    }

    pub const fn facing(&self) -> UnitVector {
        self.facing
    }

    pub const fn health(&self) -> HealthHalf {
        self.health
    }

    pub const fn mode(&self) -> MonsterMode {
        self.mode
    }

    pub const fn cooldown_units(&self) -> i64 {
        self.cooldown_units
    }

    pub const fn action_clock_units(&self) -> i64 {
        self.action_clock_units
    }

    pub const fn chilled_for_units(&self) -> i64 {
        self.chilled_for_units
    }

    /// Whether this actor can still be targeted/act: source dead actors are
    /// skipped by `updateEnemies` and rejected by damaging helpers.
    pub const fn is_targetable(&self) -> bool {
        self.health.is_alive()
    }

    /// Typed chill application (`damageEnemy` sets `chilledFor = max(current,
    /// chill duration)` on living actors). Duration is integer time units;
    /// Ice Bolt's verified `1.2` s is [`ICE_BOLT_CHILL_UNITS`]. Dead actors
    /// ignore chill and never retain a meaningful chill timer.
    pub fn apply_chill(&mut self, duration_units: i64) -> Result<(), MonsterError> {
        self.validate()?;
        if !(0..=MAX_MONSTER_CLOCK_UNITS).contains(&duration_units) {
            return Err(MonsterError::InvalidChillDuration(duration_units));
        }
        if !self.health.is_alive() || duration_units == 0 {
            return Ok(());
        }
        self.chilled_for_units = self.chilled_for_units.max(duration_units);
        Ok(())
    }

    /// Validate every stored invariant, including the save-boundary event
    /// exactly-once consistency.
    pub fn validate(&self) -> Result<(), MonsterError> {
        self.definition.validate()?;
        self.health
            .validate()
            .map_err(MonsterError::InvalidHealth)?;
        if self.health.max != self.definition.life_half {
            return Err(MonsterError::InvalidActorState(
                InvalidMonsterState::MaxHealthMismatch {
                    actor: self.health.max,
                    definition: self.definition.life_half,
                },
            ));
        }
        if self.cooldown_units < 0 {
            return Err(MonsterError::InvalidActorState(
                InvalidMonsterState::CooldownNegative,
            ));
        }
        if self.cooldown_units > MAX_MONSTER_CLOCK_UNITS {
            return Err(MonsterError::InvalidActorState(
                InvalidMonsterState::CooldownOutOfRange,
            ));
        }
        if self.action_clock_units < 0 {
            return Err(MonsterError::InvalidActorState(
                InvalidMonsterState::ActionClockNegative,
            ));
        }
        if self.action_clock_units > MAX_MONSTER_CLOCK_UNITS {
            return Err(MonsterError::InvalidActorState(
                InvalidMonsterState::ActionClockOutOfRange,
            ));
        }
        if self.chilled_for_units < 0 {
            return Err(MonsterError::InvalidActorState(
                InvalidMonsterState::ChilledForNegative,
            ));
        }
        if self.chilled_for_units > MAX_MONSTER_CLOCK_UNITS {
            return Err(MonsterError::InvalidActorState(
                InvalidMonsterState::ChilledForOutOfRange,
            ));
        }
        if !self.health.is_alive() {
            if self.mode != MonsterMode::Normal
                || self.action_clock_units != 0
                || self.cooldown_units != 0
                || self.chilled_for_units != 0
            {
                return Err(MonsterError::InvalidActorState(
                    InvalidMonsterState::DeadStateInconsistent,
                ));
            }
            return Ok(());
        }
        match self.mode {
            MonsterMode::Normal => {
                if self.action_clock_units != 0 {
                    return Err(MonsterError::InvalidActorState(
                        InvalidMonsterState::NormalWithActionClock,
                    ));
                }
            }
            MonsterMode::Attack {
                attack,
                event_fired,
            } => {
                let timing = self.definition.attack_timing(attack);
                if action_complete(self.action_clock_units, timing) {
                    return Err(MonsterError::InvalidActorState(
                        InvalidMonsterState::AttackClockPastCompletion,
                    ));
                }
                let frame = frame_at(self.action_clock_units, timing);
                let should_have_fired = frame >= i64::from(timing.event_frame);
                if event_fired != should_have_fired {
                    return Err(MonsterError::InvalidActorState(
                        InvalidMonsterState::AttackEventFlagInconsistent,
                    ));
                }
            }
        }
        Ok(())
    }

    /// Apply ordinary unmodified half-point damage (the supported skills
    /// helper boundary). Marks the actor dead on reaching zero before returning
    /// a [`KillNotice`] and the XP-gem [`PickupCommand`]. Re-damaging a dead
    /// actor is a no-op and never emits experience twice. No RNG or drop rolls
    /// are performed here.
    pub fn apply_ordinary_damage(
        &mut self,
        damage_half: u32,
    ) -> Result<DamageOutcome, MonsterError> {
        self.validate()?;
        if !self.health.is_alive() || damage_half == 0 {
            return Ok(DamageOutcome {
                applied_half: 0,
                killed: false,
                kill_notice: None,
                pickup: None,
            });
        }
        let mut next = (*self).clone();
        let applied = next.health.apply_damage(damage_half);
        if next.health.is_alive() {
            *self = next;
            return Ok(DamageOutcome {
                applied_half: applied,
                killed: false,
                kill_notice: None,
                pickup: None,
            });
        }
        // Source `kill` sets `dead = true` before the kill/XP path. Canonicalize
        // dead state so no stale clock/chill remains meaningful.
        next.mode = MonsterMode::Normal;
        next.action_clock_units = 0;
        next.cooldown_units = 0;
        next.chilled_for_units = 0;
        next.validate()?;
        let xp = next.definition.experience_points;
        let kill_notice = KillNotice {
            foe_id: next.identity,
            spot: next.position,
            experience_points: xp,
        };
        let pickup = PickupCommand::SpawnGem {
            position: next.position,
            value_xp: xp,
            worth_xp: xp,
        };
        *self = next;
        Ok(DamageOutcome {
            applied_half: applied,
            killed: true,
            kill_notice: Some(kill_notice),
            pickup: Some(pickup),
        })
    }
}

/// Free function form of the ordinary damage helper for callers routing skill
/// damage into an actor's half-point health.
pub fn apply_ordinary_damage(
    actor: &mut MonsterActor,
    damage_half: u32,
) -> Result<DamageOutcome, MonsterError> {
    actor.apply_ordinary_damage(damage_half)
}

/// Immutable hero target snapshot for one monster phase. `dead` is cleared when
/// health reaches zero; a dead target is never targetable before subsequent
/// actions and the tick returns a typed blocked result with no mutation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeroTarget {
    position: WorldPoint,
    radius: WorldCoord,
    health: HealthHalf,
    dead: bool,
}

impl HeroTarget {
    const fn radius_coord() -> WorldCoord {
        match WorldCoord::from_raw(HERO_TARGET_RADIUS_RAW) {
            Ok(coord) => coord,
            Err(_) => WorldCoord::ZERO,
        }
    }

    /// Standard no-gear radius-12 target; `dead` follows health zero.
    pub fn new(position: WorldPoint, health: HealthHalf) -> Self {
        Self {
            position,
            radius: Self::radius_coord(),
            health,
            dead: !health.is_alive(),
        }
    }

    /// Construct from explicit fields with radius/dead validation.
    pub fn from_parts(
        position: WorldPoint,
        radius: WorldCoord,
        health: HealthHalf,
        dead: bool,
    ) -> Result<Self, MonsterError> {
        if radius.raw() != HERO_TARGET_RADIUS_RAW {
            return Err(MonsterError::InvalidHeroTarget(
                InvalidHeroTarget::RadiusMismatch,
            ));
        }
        if dead != !health.is_alive() {
            return Err(MonsterError::InvalidHeroTarget(
                InvalidHeroTarget::DeadFlagInconsistent,
            ));
        }
        Ok(Self {
            position,
            radius,
            health,
            dead,
        })
    }

    pub const fn position(self) -> WorldPoint {
        self.position
    }

    pub const fn radius(self) -> WorldCoord {
        self.radius
    }

    pub const fn health(self) -> HealthHalf {
        self.health
    }

    pub const fn is_dead(self) -> bool {
        self.dead
    }

    pub const fn is_targetable(self) -> bool {
        !self.dead && self.health.is_alive()
    }

    fn validate(self) -> Result<(), MonsterError> {
        if self.radius.raw() != HERO_TARGET_RADIUS_RAW {
            return Err(MonsterError::InvalidHeroTarget(
                InvalidHeroTarget::RadiusMismatch,
            ));
        }
        if self.dead != !self.health.is_alive() {
            return Err(MonsterError::InvalidHeroTarget(
                InvalidHeroTarget::DeadFlagInconsistent,
            ));
        }
        self.health.validate().map_err(MonsterError::InvalidHealth)
    }
}

/// Stable kill notice: `foe_id`, death spot and ordinary experience point value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KillNotice {
    pub foe_id: MonsterId,
    pub spot: WorldPoint,
    pub experience_points: u32,
}

/// Output command for a later pickup phase; never grants XP directly.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PickupCommand {
    /// Source `spawnGem(world, e.x, e.y, value, worth)`. The caller applies
    /// pickup radius `70` / `radius + 4` magnet collection in a later phase.
    SpawnGem {
        position: WorldPoint,
        value_xp: u32,
        worth_xp: u32,
    },
}

/// Outcome of ordinary damage routing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DamageOutcome {
    pub applied_half: u32,
    pub killed: bool,
    pub kill_notice: Option<KillNotice>,
    pub pickup: Option<PickupCommand>,
}

/// Reason an attack event frame produced no hero damage.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttackMissReason {
    /// Hero was beyond `reach + REACH_SLACK` at the event frame; no hit roll is drawn.
    OutOfReach,
    /// The single deterministic 60% hit roll failed.
    HitRoll,
}

/// Source-ordered events emitted by one monster phase.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MonsterTickEvent {
    /// `tryMelee` started an attack animation after its odds/pick draws succeeded.
    AttackStarted {
        actor: MonsterId,
        attack: AttackMode,
    },
    /// Fallen swing odds failed: cooldown is `ATTACK_REST = 0.6` s and no pick draw occurs.
    SwingDeclined {
        actor: MonsterId,
        melee_chance_percent: u32,
    },
    /// Attack event frame reached while the animation is active (emitted once).
    AttackEvent {
        actor: MonsterId,
        attack: AttackMode,
        frame: u32,
    },
    /// Event frame reached but no damage landed (out of slack or hit roll miss).
    AttackMissed {
        actor: MonsterId,
        attack: AttackMode,
        reason: AttackMissReason,
    },
    /// Hero hit for exact half-point damage; caller applies this to hero health.
    HeroHit {
        actor: MonsterId,
        attack: AttackMode,
        damage_half: u32,
    },
    /// Attack animation completed; cooldown was set to `ATTACK_REST = 0.6` s.
    AttackEnded {
        actor: MonsterId,
        attack: AttackMode,
    },
}

/// Why a tick made no advance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MonsterTickBlock {
    NotAllowed(MotionEligibility),
    TargetNotTargetable,
}

/// Result of one atomic monster phase.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MonsterTickResult {
    advanced: bool,
    blocked: Option<MonsterTickBlock>,
    events: Vec<MonsterTickEvent>,
}

impl MonsterTickResult {
    pub const fn advanced(&self) -> bool {
        self.advanced
    }

    pub const fn blocked(&self) -> Option<MonsterTickBlock> {
        self.blocked
    }

    pub fn events(&self) -> &[MonsterTickEvent] {
        &self.events
    }

    /// Sum of all [`MonsterTickEvent::HeroHit`] half-point damage in event order.
    pub fn hero_damage_total_half(&self) -> Result<u32, MonsterError> {
        let mut total: u32 = 0;
        for event in &self.events {
            if let MonsterTickEvent::HeroHit { damage_half, .. } = event {
                total = total
                    .checked_add(*damage_half)
                    .ok_or(MonsterError::Overflow)?;
            }
        }
        Ok(total)
    }
}

/// Exact raw comparison: `raw / 2^32 < percent / 100` without host floats.
pub fn chance_percent_succeeds(percent: u32, raw: u32) -> bool {
    u64::from(raw) * 100 < u64::from(percent) * (1_u64 << 32)
}

/// Exact `floor(raw / 2^32 * len)` for the small source `pick` list.
pub fn pick_index(raw: u32, len: u32) -> u32 {
    if len == 0 {
        return 0;
    }
    ((u64::from(raw) * u64::from(len)) >> 32) as u32
}

/// Exact standard 60% hit roll test (`simRandom() < 0.60`).
pub fn standard_hit_roll_succeeds(raw: u32) -> bool {
    chance_percent_succeeds(STANDARD_MONSTER_HIT_CHANCE_PERCENT, raw)
}

/// Melee swing-odds test (`simRandom() >= meleeChance` fails).
pub fn melee_swing_succeeds(melee_chance_percent: u32, raw: u32) -> bool {
    chance_percent_succeeds(melee_chance_percent, raw)
}

fn slow_percent(definition: &MonsterDefinition, chilled_for_units: i64) -> u32 {
    if chilled_for_units > 0 && definition.cold_effect_percent < 0 {
        (100 + definition.cold_effect_percent) as u32
    } else {
        100
    }
}

fn per_tick_step_raw(
    speed_units_per_second: u32,
    slow_percent: u32,
) -> Result<WorldCoord, MonsterError> {
    let numerator = i64::from(speed_units_per_second)
        .checked_mul(i64::from(slow_percent))
        .ok_or(MonsterError::Overflow)?;
    WorldCoord::from_ratio(numerator, SPEED_TICK_DENOMINATOR).map_err(MonsterError::Geometry)
}

fn frame_at(action_clock_units: i64, timing: AttackTiming) -> i64 {
    if action_clock_units <= 0 {
        return -1;
    }
    let numerator = i128::from(action_clock_units) * i128::from(timing.fps_numerator);
    let denominator = i128::from(TIME_UNITS_PER_SECOND) * i128::from(timing.fps_denominator);
    let frame = numerator / denominator;
    let last = i128::from(timing.frames_per_direction) - 1;
    frame.min(last) as i64
}

fn action_complete(action_clock_units: i64, timing: AttackTiming) -> bool {
    let lhs = i128::from(action_clock_units) * i128::from(timing.fps_numerator);
    let rhs = i128::from(timing.frames_per_direction)
        * i128::from(TIME_UNITS_PER_SECOND)
        * i128::from(timing.fps_denominator);
    lhs >= rhs
}

fn squared_distance_le_raw(a: WorldPoint, b: WorldPoint, threshold_raw: i64) -> bool {
    let threshold = i128::from(threshold_raw);
    let threshold_squared = threshold * threshold;
    a.squared_distance(b) <= threshold_squared as u128
}

fn radius_sum_raw(definition: &MonsterDefinition, target: HeroTarget) -> i64 {
    i64::from(definition.radius_raw) + i64::from(target.radius.raw())
}

fn reach_raw(definition: &MonsterDefinition, target: HeroTarget) -> i64 {
    radius_sum_raw(definition, target) + i64::from(MELEE_REACH_UNITS) * i64::from(Q16_16_SCALE)
}

fn reach_slack_raw(definition: &MonsterDefinition, target: HeroTarget) -> i64 {
    reach_raw(definition, target) + i64::from(MELEE_REACH_SLACK_UNITS) * i64::from(Q16_16_SCALE)
}

fn chase_range_raw() -> i64 {
    i64::from(CHASE_RANGE_UNITS) * i64::from(Q16_16_SCALE)
}

/// Advance one bounded melee-actor phase in stable slice order.
///
/// Atomicity: actors and the named RNG streams are cloned before evaluation and
/// committed only after every actor and every fallible draw/geometry operation
/// succeeds. Any `RngError`, geometry overflow, invalid definition/state or
/// arithmetic overflow returns typed with caller actors and RNG unchanged.
/// A non-`Allowed` play-state gate or a dead/untargetable hero returns a blocked
/// result with no actor/RNG mutation and no events.
pub fn tick_monsters(
    actors: &mut [MonsterActor],
    target: &HeroTarget,
    rng: &mut RngStreams,
    eligibility: MotionEligibility,
) -> Result<MonsterTickResult, MonsterError> {
    target.validate()?;
    if !eligibility.allows_motion() {
        return Ok(MonsterTickResult {
            advanced: false,
            blocked: Some(MonsterTickBlock::NotAllowed(eligibility)),
            events: Vec::new(),
        });
    }
    if !target.is_targetable() {
        return Ok(MonsterTickResult {
            advanced: false,
            blocked: Some(MonsterTickBlock::TargetNotTargetable),
            events: Vec::new(),
        });
    }

    let mut staged: Vec<MonsterActor> = actors.to_vec();
    let mut seen = BTreeSet::new();
    for actor in &staged {
        actor.validate()?;
        if !seen.insert(actor.identity) {
            return Err(MonsterError::DuplicateIdentity(actor.identity));
        }
    }
    let mut staged_rng = rng.clone();
    let mut events = Vec::new();
    for actor in &mut staged {
        tick_actor(actor, *target, &mut staged_rng, &mut events)?;
    }
    actors.clone_from_slice(&staged);
    *rng = staged_rng;
    Ok(MonsterTickResult {
        advanced: true,
        blocked: None,
        events,
    })
}

fn draw_gameplay_raw(rng: &mut RngStreams) -> Result<u32, MonsterError> {
    rng.gameplay_mut()
        .next_raw_named(StreamId::Gameplay.name())
        .map_err(MonsterError::Rng)
}

fn tick_actor(
    actor: &mut MonsterActor,
    target: HeroTarget,
    rng: &mut RngStreams,
    events: &mut Vec<MonsterTickEvent>,
) -> Result<(), MonsterError> {
    if !actor.health.is_alive() {
        return Ok(());
    }

    // Update order from enemies.ts updateEnemies: timers tick before slow is read
    // and before movement/think/playMode.
    actor.chilled_for_units = (actor.chilled_for_units - TIME_UNITS_PER_TICK).max(0);
    actor.cooldown_units = (actor.cooldown_units - TIME_UNITS_PER_TICK).max(0);

    let slow = slow_percent(&actor.definition, actor.chilled_for_units);
    let pre_distance_squared = actor.position.squared_distance(target.position);

    if let MonsterMode::Attack {
        attack,
        event_fired,
    } = actor.mode
    {
        let timing = actor.definition.attack_timing(attack);
        // dt * chillPace in integer time units: 1000 * slow / 100 = 10 * slow.
        let scaled_tick_units = i64::from(slow) * (TIME_UNITS_PER_TICK / 100);
        actor.action_clock_units = actor
            .action_clock_units
            .checked_add(scaled_tick_units)
            .ok_or(MonsterError::Overflow)?;
        if actor.action_clock_units > MAX_MONSTER_CLOCK_UNITS {
            return Err(MonsterError::Overflow);
        }
        let frame = frame_at(actor.action_clock_units, timing);
        if !event_fired && frame >= i64::from(timing.event_frame) {
            actor.mode = MonsterMode::Attack {
                attack,
                event_fired: true,
            };
            events.push(MonsterTickEvent::AttackEvent {
                actor: actor.identity,
                attack,
                frame: timing.event_frame,
            });
            // onEvent checks fresh positions at the event frame, before any hit
            // roll is drawn: out of slack consumes no RNG.
            if squared_distance_le_raw(
                actor.position,
                target.position,
                reach_slack_raw(&actor.definition, target),
            ) {
                let raw = draw_gameplay_raw(rng)?;
                if standard_hit_roll_succeeds(raw) {
                    events.push(MonsterTickEvent::HeroHit {
                        actor: actor.identity,
                        attack,
                        damage_half: actor.definition.attack_damage_half(attack),
                    });
                } else {
                    events.push(MonsterTickEvent::AttackMissed {
                        actor: actor.identity,
                        attack,
                        reason: AttackMissReason::HitRoll,
                    });
                }
            } else {
                events.push(MonsterTickEvent::AttackMissed {
                    actor: actor.identity,
                    attack,
                    reason: AttackMissReason::OutOfReach,
                });
            }
        }
        if action_complete(actor.action_clock_units, timing) {
            actor.mode = MonsterMode::Normal;
            actor.action_clock_units = 0;
            actor.cooldown_units = ATTACK_REST_UNITS;
            events.push(MonsterTickEvent::AttackEnded {
                actor: actor.identity,
                attack,
            });
        }
        return Ok(());
    }

    // Normal mode: chase/stand, then tryMelee using the pre-move distance d
    // computed before chase (source think() keeps the earlier d parameter).
    let radius_sum = radius_sum_raw(&actor.definition, target);
    if pre_distance_squared > (i128::from(radius_sum) * i128::from(radius_sum)) as u128 {
        let within_chase_range =
            squared_distance_le_raw(actor.position, target.position, chase_range_raw());
        let base_speed = if within_chase_range && actor.definition.walk_speed_units_per_second > 0 {
            actor.definition.chase_speed_units_per_second
        } else {
            actor.definition.walk_speed_units_per_second
        };
        let step = per_tick_step_raw(base_speed, slow)?;
        // Heading toward the target from the pre-move position; a zero-distance
        // target cannot enter this branch because radius sum > 0.
        let displacement = actor
            .position
            .checked_displacement_to(target.position)
            .map_err(MonsterError::Geometry)?;
        let facing = displacement.normalized().map_err(MonsterError::Geometry)?;
        let advance = actor
            .position
            .advance_towards_point(target.position, step)
            .map_err(MonsterError::Geometry)?;
        actor.position = advance.position;
        actor.facing = facing;
    } else if pre_distance_squared != 0 {
        // stand(): faces the hero; at distance zero the prior facing is kept.
        let displacement = actor
            .position
            .checked_displacement_to(target.position)
            .map_err(MonsterError::Geometry)?;
        actor.facing = displacement.normalized().map_err(MonsterError::Geometry)?;
    }

    // tryMelee: cooldown ready, source melee non-empty (validated) and the
    // pre-move distance d computed at the start of the actor tick <= reach
    // inclusive (source think() passes the old d after chase moved the actor).
    let reach = reach_raw(&actor.definition, target);
    let reach_squared = (i128::from(reach) * i128::from(reach)) as u128;
    if actor.cooldown_units == 0 && pre_distance_squared <= reach_squared {
        if actor.definition.melee_chance_percent < 100 {
            let raw = draw_gameplay_raw(rng)?;
            if !melee_swing_succeeds(actor.definition.melee_chance_percent, raw) {
                actor.cooldown_units = ATTACK_REST_UNITS;
                events.push(MonsterTickEvent::SwingDeclined {
                    actor: actor.identity,
                    melee_chance_percent: actor.definition.melee_chance_percent,
                });
                return Ok(());
            }
        }
        let raw = draw_gameplay_raw(rng)?;
        let attack = match pick_index(raw, AttackMode::ALL.len() as u32) {
            0 => AttackMode::A1,
            _ => AttackMode::A2,
        };
        if actor.position != target.position {
            let displacement = actor
                .position
                .checked_displacement_to(target.position)
                .map_err(MonsterError::Geometry)?;
            actor.facing = displacement.normalized().map_err(MonsterError::Geometry)?;
        }
        actor.mode = MonsterMode::Attack {
            attack,
            event_fired: false,
        };
        actor.action_clock_units = 0;
        events.push(MonsterTickEvent::AttackStarted {
            actor: actor.identity,
            attack,
        });
    }
    Ok(())
}
