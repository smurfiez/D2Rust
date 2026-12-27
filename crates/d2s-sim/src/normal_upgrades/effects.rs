//! Typed level-2 upgrade-card identities, validated effect data and unsupported-effect markers.
//!
//! All numeric rules in this module are derived from pinned reference source expressions with
//! exact integer/rational arithmetic. No `f64` transcendental call, wall clock or random
//! sampling is used here. Values that cannot be exactly represented under the repository's
//! integer time-unit policy (`1 s = 30_000` units, `1 tick = 1_000` units) are represented by an
//! explicit typed `UnsupportedCardEffect` or `RechargeEffect::UnsupportedExactFormula`, never by
//! a guessed rounding.

/// One of the four Sorceress skills that can appear as a level-2 pool card.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum UpgradeSkillId {
    FireBolt,
    IceBolt,
    ChargedBolt,
    FrozenArmor,
}

impl UpgradeSkillId {
    /// Source camelCase skill id (the key in `sorceress.skills`).
    pub const fn source_id(self) -> &'static str {
        match self {
            UpgradeSkillId::FireBolt => "fireBolt",
            UpgradeSkillId::IceBolt => "iceBolt",
            UpgradeSkillId::ChargedBolt => "chargedBolt",
            UpgradeSkillId::FrozenArmor => "frozenArmor",
        }
    }

    /// `SkillDef.tree` (1 Fire, 2 Lightning, 3 Cold).
    pub const fn tree(self) -> u8 {
        match self {
            UpgradeSkillId::FireBolt => 1,
            UpgradeSkillId::IceBolt => 3,
            UpgradeSkillId::ChargedBolt => 2,
            UpgradeSkillId::FrozenArmor => 3,
        }
    }

    /// `SkillDef.element`.
    pub const fn element(self) -> SkillElement {
        match self {
            UpgradeSkillId::FireBolt => SkillElement::Fire,
            UpgradeSkillId::IceBolt => SkillElement::Cold,
            UpgradeSkillId::ChargedBolt => SkillElement::Lightning,
            UpgradeSkillId::FrozenArmor => SkillElement::Cold,
        }
    }

    /// `SkillDef.maxLevel` for every pool Sorceress skill.
    pub const fn max_level(self) -> u8 {
        8
    }

    /// Map a tier-1 opening bolt into the card skill id domain.
    pub const fn from_opening(opening: crate::opening::OpeningSkill) -> UpgradeSkillId {
        match opening {
            crate::opening::OpeningSkill::FireBolt => UpgradeSkillId::FireBolt,
            crate::opening::OpeningSkill::ChargedBolt => UpgradeSkillId::ChargedBolt,
            crate::opening::OpeningSkill::IceBolt => UpgradeSkillId::IceBolt,
        }
    }

    /// Whether this skill is one of the three tier-1 opening bolts.
    pub const fn is_opening_bolt(self) -> bool {
        matches!(
            self,
            UpgradeSkillId::FireBolt | UpgradeSkillId::IceBolt | UpgradeSkillId::ChargedBolt
        )
    }
}

/// Base skill named by a pool passive card's source `Choice.evolves` field (`catalysed`).
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CatalystBaseSkill {
    FireBolt,
    Blaze,
    GlacialSpike,
    IceBlast,
    FrozenArmor,
}

impl CatalystBaseSkill {
    pub const fn source_id(self) -> &'static str {
        match self {
            CatalystBaseSkill::FireBolt => "fireBolt",
            CatalystBaseSkill::Blaze => "blaze",
            CatalystBaseSkill::GlacialSpike => "glacialSpike",
            CatalystBaseSkill::IceBlast => "iceBlast",
            CatalystBaseSkill::FrozenArmor => "frozenArmor",
        }
    }
}

/// The six passive cards reachable in the level-2 pool.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PassiveId {
    Vitality,
    FasterCastRate,
    FasterRunWalk,
    ReplenishLife,
    Telekinesis,
    Warmth,
}

impl PassiveId {
    /// Source passive id used by `choiceKey` (`passive:<id>`).
    pub const fn source_id(self) -> &'static str {
        match self {
            PassiveId::Vitality => "vitality",
            PassiveId::FasterCastRate => "fcr",
            PassiveId::FasterRunWalk => "frw",
            PassiveId::ReplenishLife => "replenish",
            PassiveId::Telekinesis => "telekinesis",
            PassiveId::Warmth => "warmth",
        }
    }

    /// `PassiveDef.tree` / `passiveTree('sorceress', id)` where the source has one.
    pub const fn tree(self) -> Option<u8> {
        match self {
            PassiveId::Vitality
            | PassiveId::FasterCastRate
            | PassiveId::FasterRunWalk
            | PassiveId::ReplenishLife => None,
            PassiveId::Telekinesis => Some(2),
            PassiveId::Warmth => Some(1),
        }
    }

    /// `PassiveDef.element` where the source declares one.
    pub const fn element(self) -> Option<SkillElement> {
        match self {
            PassiveId::Telekinesis => Some(SkillElement::Lightning),
            PassiveId::Warmth => Some(SkillElement::Fire),
            _ => None,
        }
    }

    /// `PassiveDef.maxLevel` for the six pool passives.
    pub const fn max_level(self) -> u8 {
        5
    }
}

/// Skill/passive element tag from the source definitions.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SkillElement {
    Fire,
    Lightning,
    Cold,
}

/// Exact non-negative rational number in lowest terms, for source constants and derived ratios.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct ExactRatio {
    numerator: i64,
    denominator: i64,
}

impl ExactRatio {
    /// Construct a reduced non-negative rational. Panics only on a caller bug (negative numerator
    /// or zero/negative denominator); catalog constants are checked at compile time and tests
    /// cover the exported values.
    pub const fn new(numerator: i64, denominator: i64) -> ExactRatio {
        assert!(numerator >= 0, "exact ratio numerator must be non-negative");
        assert!(denominator > 0, "exact ratio denominator must be positive");
        let mut a = numerator;
        let mut b = denominator;
        while b != 0 {
            let remainder = a % b;
            a = b;
            b = remainder;
        }
        let gcd = if a == 0 { 1 } else { a };
        ExactRatio {
            numerator: numerator / gcd,
            denominator: denominator / gcd,
        }
    }

    pub const fn numerator(self) -> i64 {
        self.numerator
    }

    pub const fn denominator(self) -> i64 {
        self.denominator
    }
}

/// A source ratio that can be materialized exactly, or an explicit typed reason it cannot.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum ComputedRatio {
    Exact(ExactRatio),
    UnsupportedExact(UnsupportedCardEffect),
}

/// Explicitly unsupported effect/application reasons for this foundation increment.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum UnsupportedCardEffect {
    /// Frozen Armor's freeze-on-melee-attacker and miss-chance armor state is not implemented in
    /// the current ordinary world; its source-grounded data is still preserved.
    FrozenArmorAttackerFreezeAndMissMechanicNotImplemented,
    /// Passive stat/effect application is not part of the current ordinary world.
    PassiveEffectApplicationNotImplemented { passive: PassiveId },
    /// Charged Bolt's level-2 recharge uses `pow(maxed / first, 1 / 7)` in the source, whose exact
    /// value is not an exact rational multiple of the integer time units.
    ChargedBoltLevelTwoRechargeNotExactIntegerTimeUnits,
    /// Telekinesis reach is `(7/5)^(3/5)` at level 1, a transcendental value not exactly
    /// representable as a rational or integer time unit.
    TelekinesisReachRequiresTranscendentalPower,
    /// The current authoritative world supports one selected opening skill only; acquiring a new
    /// skill alongside the opener requires a future multi-known acquisition/cast-order rule.
    MultiKnownSkillAcquisitionAndCastOrderNotModeled,
}

/// Recharge/recharge-time data for an upgraded skill effect.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum RechargeEffect {
    /// Exact integer time units (`1 s = 30_000` units).
    ExactUnits(i64),
    /// Source formula's exact value is not representable as integral time units; typed details
    /// are preserved instead of rounding.
    UnsupportedExactFormula(UnsupportedRechargeFormula),
}

/// Exact source evidence for an unsupported non-integral recharge formula.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct UnsupportedRechargeFormula {
    pub source_rule: &'static str,
    pub level_one_base_seconds: ExactRatio,
    pub maxed_over_base_ratio: ExactRatio,
    pub root_degree: u8,
    pub reason: UnsupportedCardEffect,
}

/// Source-grounded projectile skill parameters at the card's level.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct ProjectileSkillEffect {
    pub damage_per_projectile: u32,
    pub projectile_count: u32,
    pub recharge: RechargeEffect,
    pub pierce_count: u32,
    pub chill_units: Option<i64>,
    pub lifetime_units: i64,
    pub radius_units: u32,
    pub speed_units_per_second: u32,
    /// Cast fan half-angle in radians when the source spreads a multi-projectile cast around the
    /// aim direction: Charged Bolt `CHARGED_BOLT_FAN = 0.6` (`/src/game/classes/sorceress.ts`
    /// `CHARGED_BOLT_FAN` line 697, cast fan lines 1569-1577), represented as the exact rational
    /// `3/5` under the repository's numeric policy rather than a binary f64 constant. `None` for
    /// Fire Bolt and Ice Bolt, which do not fan. This is card foundation metadata only: the cast
    /// itself, per-spark fan RNG and projectile jitter are intentionally not applied here.
    pub fan_half_angle_radians: Option<ExactRatio>,
}

/// Source-grounded Frozen Armor level-1 parameters, retained even though its mechanic is unsupported.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct FrozenArmorEffect {
    pub duration_units: i64,
    pub cooldown_units: i64,
    pub freeze_units: i64,
    pub miss_chance: ExactRatio,
}

/// Source-grounded passive level-1 parameters for the six reachable passives.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum PassiveEffect {
    Vitality {
        life_per_level: i64,
        life_percent_per_level: i64,
    },
    FasterCastRate {
        fcr_percent_per_level: i64,
        /// Exact `fcrSpeed(10)` multiplier (`65/73`), before any cast-speed application.
        cast_speed_ratio_level_one: ExactRatio,
    },
    FasterRunWalk {
        frw_percent_per_level: i64,
        /// Exact `effectiveFrw(10)` integer percent from `frw.ts`.
        effective_frw_percent_level_one: i64,
    },
    ReplenishLife {
        /// `CARD_REGEN = 0.5` life per second per level.
        flat_life_per_second: ExactRatio,
        /// `CARD_REGEN_SHARE = 0.002` of maximum life per second per level.
        max_life_share_per_second: ExactRatio,
    },
    Telekinesis {
        /// `telekinesisReach = pow(1.4, 3 / TELEKINESIS_MAX * min(max(level, 0), TELEKINESIS_MAX))`.
        reach_base: ExactRatio,
        exponent_numerator: u8,
        exponent_denominator: u8,
        level_one_reach_ratio: ComputedRatio,
    },
    Warmth {
        diminishing_max_percent: i64,
        d2_max_level: u8,
        diminishing_percent_level_one: i64,
        /// `warmth(1) = 1 + 18/100 = 59/50`.
        warmth_multiplier_level_one: ExactRatio,
        /// `warmth(0) / warmth(1) = 50/59`, the applied cast-speed multiplier at passive level 1.
        cast_speed_multiplier_level_one: ExactRatio,
    },
}

/// Typed card effect data. This foundation exports data only; it never mutates a world.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum CardEffect {
    ProjectileSkill(ProjectileSkillEffect),
    FrozenArmor(FrozenArmorEffect),
    Passive(PassiveEffect),
}

// ---------------------------------------------------------------------------
// Exact integer/rational formula derivation (compiled into the static catalog).
// ---------------------------------------------------------------------------

const SKILL_LEVELS: i128 = 8;
const D2_LEVELS: i128 = 20;
const TIME_UNITS_PER_SECOND: i128 = 30_000;

/// `Math.round(level * 20 / maxLevel)` for positive integers (ties round toward +infinity).
const fn d2_level(level: i128, max_level: i128) -> i128 {
    assert!(level >= 0 && max_level > 0);
    (level * D2_LEVELS * 2 + max_level) / (max_level * 2)
}

/// `Math.round(numerator / denominator)` for non-negative integers (ties up).
const fn round_positive_ratio(numerator: i128, denominator: i128) -> i128 {
    assert!(numerator >= 0 && denominator > 0);
    (numerator * 2 + denominator) / (denominator * 2)
}

/// Source `linear(base, perLevel)(level)` with integer inputs.
const fn linear_integer(base: i64, per_level: i64, level: u8) -> i64 {
    base + per_level * (level as i64 - 1)
}

/// Source `d2SkillDamage` raw column before the common `2^hitShift / 256` factor.
const fn d2_column_raw(base: i64, per_level: [i64; 5], level: i128) -> i128 {
    let brackets: [i128; 4] = [8, 16, 22, 28];
    let mut damage = base as i128;
    let mut from = 1i128;
    let mut index = 0usize;
    while index < 4 {
        let to = brackets[index];
        let upper = if level < to { level } else { to };
        let span = upper - from;
        if span > 0 {
            damage += per_level[index] as i128 * span;
        }
        from = to;
        index += 1;
    }
    if level > 28 {
        damage += per_level[4] as i128 * (level - 28);
    }
    damage
}

/// `d2Average(min, minLev, max, maxLev, hitShift=7)` numerator before the shared `/4` factor.
/// All bolt formulas use `hitShift = 7` and `256 = 2^8`, so `d2SkillDamage = raw / 2` and the
/// average is `(minRaw + maxRaw) / 4`; the common `/4` cancels in the `asFireBolt` ratio.
const fn d2_average_raw_sum(
    min_base: i64,
    min_lev: [i64; 5],
    max_base: i64,
    max_lev: [i64; 5],
    level: i128,
) -> i128 {
    d2_column_raw(min_base, min_lev, level) + d2_column_raw(max_base, max_lev, level)
}

const D2_FIRE_BOLT_MIN: [i64; 5] = [3, 4, 8, 18, 54];
const D2_FIRE_BOLT_MAX: [i64; 5] = [3, 6, 10, 20, 56];
const D2_ICE_BOLT_MIN: [i64; 5] = [2, 4, 6, 8, 10];
const D2_ICE_BOLT_MAX: [i64; 5] = [3, 5, 7, 9, 11];
const D2_CHARGED_BOLT_MIN: [i64; 5] = [1, 1, 2, 3, 4];
const D2_CHARGED_BOLT_MAX: [i64; 5] = [1, 1, 2, 3, 4];

/// `fireBoltDamage = linear(21, 4)`.
const fn fire_bolt_damage(level: u8) -> u32 {
    linear_integer(21, 4, level) as u32
}

/// `fireBoltCount = 1 + floor((l - 1) / 2)`.
const fn fire_bolt_count(level: u8) -> u32 {
    1 + (level as u32 - 1) / 2
}

/// `iceBoltCount = 1 + floor((l - 1) / 3)`.
const fn ice_bolt_count(level: u8) -> u32 {
    1 + (level as u32 - 1) / 3
}

/// `iceBoltPierce = 1 + floor(l / 4)`.
const fn ice_bolt_pierce(level: u8) -> u32 {
    1 + level as u32 / 4
}

/// `chargedBoltCount = min(24, 3 + (d2Level(l, 8) - 1))`.
const fn charged_bolt_count(level: u8) -> u32 {
    let d2 = d2_level(level as i128, SKILL_LEVELS);
    let count = 3 + d2 - 1;
    if count > 24 { 24 } else { count as u32 }
}

/// Source `asFireBolt(skill)(l)`: max over k=1..=l of
/// `round(fireBoltDamage(k) * skill(d2Level(min(k, 8), 8)) / D2_FIRE_BOLT(same d2))`.
const fn as_fire_bolt_damage(
    level: u8,
    skill_min_base: i64,
    skill_min_lev: [i64; 5],
    skill_max_base: i64,
    skill_max_lev: [i64; 5],
) -> u32 {
    let mut hit: i128 = 0;
    let mut k: u8 = 1;
    while k <= level {
        let clamped = if (k as i128) < SKILL_LEVELS {
            k as i128
        } else {
            SKILL_LEVELS
        };
        let d2 = d2_level(clamped, SKILL_LEVELS);
        let fire_damage = fire_bolt_damage(k) as i128;
        let skill_sum = d2_average_raw_sum(
            skill_min_base,
            skill_min_lev,
            skill_max_base,
            skill_max_lev,
            d2,
        );
        let fire_sum = d2_average_raw_sum(6, D2_FIRE_BOLT_MIN, 12, D2_FIRE_BOLT_MAX, d2);
        let candidate = round_positive_ratio(fire_damage * skill_sum, fire_sum);
        if candidate > hit {
            hit = candidate;
        }
        k += 1;
    }
    hit as u32
}

/// `iceBoltDamage = asFireBolt(D2_ICE_BOLT)`.
const fn ice_bolt_damage(level: u8) -> u32 {
    as_fire_bolt_damage(level, 6, D2_ICE_BOLT_MIN, 10, D2_ICE_BOLT_MAX)
}

/// `chargedBoltDamage = asFireBolt(D2_CHARGED_BOLT)`.
const fn charged_bolt_damage(level: u8) -> u32 {
    as_fire_bolt_damage(level, 4, D2_CHARGED_BOLT_MIN, 8, D2_CHARGED_BOLT_MAX)
}

/// Exact `decay(base, rate)(level) * 30_000` for level 1 or 2, failing at compile time if the
/// result is not integral time units. No rounding is performed.
const fn decay_time_units(
    base_numerator: i64,
    base_denominator: i64,
    rate_numerator: i64,
    rate_denominator: i64,
    level: u8,
) -> i64 {
    assert!(level == 1 || level == 2);
    let mut numerator = base_numerator as i128;
    let mut denominator = base_denominator as i128;
    if level == 2 {
        numerator *= rate_numerator as i128;
        denominator *= rate_denominator as i128;
    }
    let scaled = numerator * TIME_UNITS_PER_SECOND;
    assert!(scaled % denominator == 0);
    let units = scaled / denominator;
    assert!(units >= 0 && units <= i64::MAX as i128);
    units as i64
}

/// `fireBoltCooldown = decay(0.85, 0.92)`.
const fn fire_bolt_recharge_units(level: u8) -> i64 {
    decay_time_units(85, 100, 92, 100, level)
}

/// `iceBoltCooldown = decay(1.2, 0.93)`.
const fn ice_bolt_recharge_units(level: u8) -> i64 {
    decay_time_units(120, 100, 93, 100, level)
}

/// Exact source Charged Bolt cast fan half-angle `CHARGED_BOLT_FAN = 0.6` radians, held as the
/// exact ratio `3/5` (D2Rust exact-ratio policy; not the source's binary f64 literal bits).
const CHARGED_BOLT_FAN_HALF_RADIANS: ExactRatio = ExactRatio::new(3, 5);

/// Exact level-1 Charged Bolt recharge: `fireBoltCooldown(1) * D2_CHARGED_BOLT_MANA(d2Level(1,8)) / D2_FIRE_BOLT_MANA = 0.85 * 4 / 2.5 = 34/25 s`.
const CHARGED_BOLT_LEVEL_ONE_RECHARGE_SECONDS: ExactRatio = ExactRatio::new(34, 25);

/// Exact `maxed / first` ratio in `manaRecharge(D2_CHARGED_BOLT_MANA)`, before the seventh root.
const CHARGED_BOLT_MAXED_OVER_FIRST_RATIO: ExactRatio =
    ExactRatio::new(3_404_825_447, 7_812_500_000);

const fn ratio_time_units(ratio: ExactRatio) -> i64 {
    let scaled = ratio.numerator() as i128 * TIME_UNITS_PER_SECOND;
    assert!(scaled % ratio.denominator() as i128 == 0);
    let units = scaled / ratio.denominator() as i128;
    assert!(units >= 0 && units <= i64::MAX as i128);
    units as i64
}

const fn seconds_ratio_units(numerator: i64, denominator: i64) -> i64 {
    let scaled = numerator as i128 * TIME_UNITS_PER_SECOND;
    assert!(scaled % denominator as i128 == 0);
    let units = scaled / denominator as i128;
    assert!(units >= 0 && units <= i64::MAX as i128);
    units as i64
}

/// Build exact projectile effect data for one of the three bolt skills at level 1 or 2.
pub const fn projectile_effect(skill: UpgradeSkillId, level: u8) -> ProjectileSkillEffect {
    match skill {
        UpgradeSkillId::FireBolt => ProjectileSkillEffect {
            damage_per_projectile: fire_bolt_damage(level),
            projectile_count: fire_bolt_count(level),
            recharge: RechargeEffect::ExactUnits(fire_bolt_recharge_units(level)),
            pierce_count: 0,
            chill_units: None,
            lifetime_units: seconds_ratio_units(14, 10),
            radius_units: 5,
            speed_units_per_second: 420,
            fan_half_angle_radians: None,
        },
        UpgradeSkillId::IceBolt => ProjectileSkillEffect {
            damage_per_projectile: ice_bolt_damage(level),
            projectile_count: ice_bolt_count(level),
            recharge: RechargeEffect::ExactUnits(ice_bolt_recharge_units(level)),
            pierce_count: ice_bolt_pierce(level),
            chill_units: Some(seconds_ratio_units(12, 10)),
            lifetime_units: seconds_ratio_units(14, 10),
            radius_units: 5,
            speed_units_per_second: 320,
            fan_half_angle_radians: None,
        },
        UpgradeSkillId::ChargedBolt => {
            let recharge = if level == 1 {
                RechargeEffect::ExactUnits(ratio_time_units(
                    CHARGED_BOLT_LEVEL_ONE_RECHARGE_SECONDS,
                ))
            } else {
                // Source manaRecharge: decay(first, pow(maxed / first, 1 / (SKILL_LEVELS - 1)))
                // at level 2 is first * pow(maxed / first, 1 / 7). No exact integral time-unit
                // value exists under the repository's no-rounding numeric policy.
                RechargeEffect::UnsupportedExactFormula(UnsupportedRechargeFormula {
                    source_rule: "manaRecharge(D2_CHARGED_BOLT_MANA): first * pow(maxed / first, 1 / 7)",
                    level_one_base_seconds: CHARGED_BOLT_LEVEL_ONE_RECHARGE_SECONDS,
                    maxed_over_base_ratio: CHARGED_BOLT_MAXED_OVER_FIRST_RATIO,
                    root_degree: 7,
                    reason:
                        UnsupportedCardEffect::ChargedBoltLevelTwoRechargeNotExactIntegerTimeUnits,
                })
            };
            ProjectileSkillEffect {
                damage_per_projectile: charged_bolt_damage(level),
                projectile_count: charged_bolt_count(level),
                recharge,
                pierce_count: 0,
                chill_units: None,
                // CHARGED_BOLT_LIFE = FIRE_BOLT_LIFE * 98 / 50 = 1.4 * 98 / 50 = 2.744 s.
                lifetime_units: seconds_ratio_units(14 * 98, 10 * 50),
                radius_units: 4,
                speed_units_per_second: 252,
                // Cast fans sparks over [aim - CHARGED_BOLT_FAN, aim + CHARGED_BOLT_FAN];
                // preserved as foundation metadata, not applied as a cast here.
                fan_half_angle_radians: Some(CHARGED_BOLT_FAN_HALF_RADIANS),
            }
        }
        UpgradeSkillId::FrozenArmor => {
            panic!("projectile_effect called for non-projectile Frozen Armor")
        }
    }
}

/// Exact level-1 Frozen Armor effect data from `sorceress.ts`: `frozenArmorTime = linear(9, 1)`,
/// `frozenArmorFreeze = (30 + 3 * (d2Level(l, 8) - 1)) / 25`, `frozenArmorMiss = linear(0.04, 0.01)`,
/// cooldown `decay(13, 0.96)`.
pub const fn frozen_armor_level_one_effect() -> FrozenArmorEffect {
    let d2 = d2_level(1, SKILL_LEVELS);
    let freeze_seconds_numerator = 30 + 3 * (d2 - 1) as i64;
    let freeze_units = seconds_ratio_units(freeze_seconds_numerator, 25);
    let duration_seconds = linear_integer(9, 1, 1);
    let cooldown_seconds = 13; // decay(13, 0.96)(1) = 13
    let miss_chance = ExactRatio::new(4, 100); // linear(0.04, 0.01)(1) = 0.04 = 1/25
    FrozenArmorEffect {
        duration_units: duration_seconds * TIME_UNITS_PER_SECOND as i64,
        cooldown_units: cooldown_seconds as i64 * TIME_UNITS_PER_SECOND as i64,
        freeze_units,
        miss_chance,
    }
}

/// Exact level-1 passive effects for the six pool passives.
pub const fn passive_effect(passive: PassiveId) -> PassiveEffect {
    match passive {
        PassiveId::Vitality => PassiveEffect::Vitality {
            life_per_level: 20,
            life_percent_per_level: 3, // CARD_LIFE_PERCENT
        },
        PassiveId::FasterCastRate => {
            // fcrSpeed(fcr=10) = 100 / (100 + 160*10/(120+10)) = 65/73.
            let ratio = ExactRatio::new(100 * (120 + 10), 100 * (120 + 10) + 160 * 10);
            PassiveEffect::FasterCastRate {
                fcr_percent_per_level: 10, // CARD_FCR
                cast_speed_ratio_level_one: ratio,
            }
        }
        PassiveId::FasterRunWalk => {
            // effectiveFrw(10) = trunc(10 * 150 / (10 + 150)) = 9.
            let effective = (10 * 150) / (10 + 150);
            PassiveEffect::FasterRunWalk {
                frw_percent_per_level: 10,
                effective_frw_percent_level_one: effective,
            }
        }
        PassiveId::ReplenishLife => PassiveEffect::ReplenishLife {
            flat_life_per_second: ExactRatio::new(5, 10), // CARD_REGEN = 0.5
            max_life_share_per_second: ExactRatio::new(2, 1000), // CARD_REGEN_SHARE = 0.002
        },
        PassiveId::Telekinesis => PassiveEffect::Telekinesis {
            reach_base: ExactRatio::new(14, 10), // 1.4
            exponent_numerator: 3,
            exponent_denominator: 5, // TELEKINESIS_MAX = 5
            level_one_reach_ratio: ComputedRatio::UnsupportedExact(
                UnsupportedCardEffect::TelekinesisReachRequiresTranscendentalPower,
            ),
        },
        PassiveId::Warmth => {
            // warmth(l) = l > 0 ? 1 + diminishing(0, 43, d2Level(l, 5)) / 100 : 1.
            // Level 1: d2Level(1,5)=4; diminishing(0,43,4)=floor(43*floor(110*4/(4+6))/100)=18.
            let d2 = d2_level(1, 5);
            let step = (110 * d2) / (d2 + 6);
            let percent = ((43 * step) / 100) as i64;
            let warmth_multiplier = ExactRatio::new(100 + percent, 100);
            // warmth(0) / warmth(1) = 1 / warmth(1).
            let cast_multiplier = ExactRatio::new(100, 100 + percent);
            PassiveEffect::Warmth {
                diminishing_max_percent: 43,
                d2_max_level: 5,
                diminishing_percent_level_one: percent,
                warmth_multiplier_level_one: warmth_multiplier,
                cast_speed_multiplier_level_one: cast_multiplier,
            }
        }
    }
}

// Keep unused consts checked by the compiler as part of the catalog derivation.
const _: () = {
    assert!(linear_integer(9, 1, 1) == 9);
};
