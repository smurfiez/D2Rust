//! Complete Normal level-2 Sorceress upgrade-card catalog for each opening skill.
//!
//! The catalog preserves all ten source pool cards for each of the three opening variants, in
//! the exact source `upgradePool(build, true)` order. No card is filtered out because its
//! mechanic is unsupported in the current ordinary world: every card carries explicit typed
//! effect data (or an explicit `UnsupportedCardEffect`) plus source provenance.

use crate::opening::OpeningSkill;

use super::effects::{
    CardEffect, CatalystBaseSkill, PassiveId, SkillElement, UnsupportedCardEffect, UpgradeSkillId,
    frozen_armor_level_one_effect, passive_effect, projectile_effect,
};
use super::provenance::{RuleProvenance, RuleSource, rule_provenance, rule_source};
use super::roll::OfferWeight;

/// Number of cards in the complete Normal level-2 pool.
pub const LEVEL_TWO_POOL_CARD_COUNT: usize = 10;

/// Canonical source choice key (`choiceKey(c)` -> `skill:<id>` or `passive:<id>`).
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CardKey {
    Skill(UpgradeSkillId),
    Passive(PassiveId),
}

impl CardKey {
    pub const fn canonical(self) -> &'static str {
        match self {
            CardKey::Skill(UpgradeSkillId::FireBolt) => "skill:fireBolt",
            CardKey::Skill(UpgradeSkillId::IceBolt) => "skill:iceBolt",
            CardKey::Skill(UpgradeSkillId::ChargedBolt) => "skill:chargedBolt",
            CardKey::Skill(UpgradeSkillId::FrozenArmor) => "skill:frozenArmor",
            CardKey::Passive(PassiveId::Vitality) => "passive:vitality",
            CardKey::Passive(PassiveId::FasterCastRate) => "passive:fcr",
            CardKey::Passive(PassiveId::FasterRunWalk) => "passive:frw",
            CardKey::Passive(PassiveId::ReplenishLife) => "passive:replenish",
            CardKey::Passive(PassiveId::Telekinesis) => "passive:telekinesis",
            CardKey::Passive(PassiveId::Warmth) => "passive:warmth",
        }
    }

    pub const fn source_id(self) -> &'static str {
        match self {
            CardKey::Skill(skill) => skill.source_id(),
            CardKey::Passive(passive) => passive.source_id(),
        }
    }
}

/// Whether a card offers a new level-1 choice or upgrades a held skill from level 1 to 2.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum CardChange {
    New,
    Upgrade { from_level: u8, to_level: u8 },
}

/// Explicit effect/application status for this foundation increment.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum CardApplication {
    /// The card's identity and numeric data are a foundation record only; this module does not
    /// mutate authoritative world state for it.
    FoundationDataOnly,
    /// Explicitly unsupported effect/application; never a silent fallback.
    Unsupported(UnsupportedCardEffect),
}

/// One complete catalog card for the Normal level-2 pool.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct UpgradeCard {
    pub key: CardKey,
    pub level: u8,
    pub change: CardChange,
    pub required_level: u8,
    pub max_level: u8,
    pub tree: Option<u8>,
    pub element: Option<SkillElement>,
    /// Source `offerWeight(build)` value for this card in its pool variant.
    pub weight: OfferWeight,
    /// Source passive `Choice.evolves` (`catalysed(build, id)`), for passive cards.
    pub evolves: Option<CatalystBaseSkill>,
    pub effect: CardEffect,
    pub application: CardApplication,
    pub provenance: RuleProvenance,
}

// ---------------------------------------------------------------------------
// Per-card source provenance.
// ---------------------------------------------------------------------------

const FIRE_BOLT_L1_SOURCES: &[RuleSource] = &[
    rule_source(
        "/src/game/classes/sorceress.ts",
        "fireBolt",
        "name 'Fire Bolt'; element 'fire'; tree 1; maxLevel 8; evolution { passive: 'warmth', into: 'fireBall' }; fireBoltDamage = linear(21, 4); fireBoltCount = 1 + floor((l - 1) / 2); fireBoltCooldown = decay(0.85, 0.92)",
    ),
    rule_source(
        "/src/game/classes/sorceress.ts",
        "FIRE_BOLT_SPEED / FIRE_BOLT_LIFE / cast",
        "speed 420; life 1.4; projectile radius 5; one bolt at level 1",
    ),
    rule_source(
        "/src/game/classes/reqLevels.ts",
        "REQ_LEVELS.fireBolt",
        "fireBolt: 1",
    ),
    rule_source(
        "/src/game/upgrades.ts",
        "upgradePool / offerWeight",
        "new skill card { type: 'skill', id: 'fireBolt', level: 1 }; level === 1 => offerWeight ?? 1",
    ),
];

const FIRE_BOLT_L2_SOURCES: &[RuleSource] = &[
    rule_source(
        "/src/game/classes/sorceress.ts",
        "fireBolt / fireBoltDamage / fireBoltCount / fireBoltCooldown",
        "linear(21, 4)(2) = 25; count(2) = 1; decay(0.85, 0.92)(2) = 0.85 * 0.92 = 0.782 s = 23_460 integer time units",
    ),
    rule_source(
        "/src/game/classes/sorceress.ts",
        "fireBolt.evolution",
        "evolution { passive: 'warmth', into: 'fireBall' }",
    ),
    rule_source(
        "/src/game/upgrades.ts",
        "upgradePool / offerWeight",
        "held skill upgrade { type: 'skill', id: 'fireBolt', level: 2 }; with evolution not yet held and catalyst absent => EVOLVES_WEIGHT 2",
    ),
];

const ICE_BOLT_L1_SOURCES: &[RuleSource] = &[
    rule_source(
        "/src/game/classes/sorceress.ts",
        "iceBolt",
        "element 'cold'; tree 3; maxLevel 8; evolution { passive: 'coldMastery', into: 'frozenOrb' }; iceBoltDamage = asFireBolt(D2_ICE_BOLT); iceBoltCount = 1 + floor((l - 1) / 3); iceBoltPierce = 1 + floor(l / 4); cooldown = decay(1.2, 0.93); cast chill 1.2",
    ),
    rule_source(
        "/src/game/classes/sorceress.ts",
        "D2_ICE_BOLT / asFireBolt",
        "min 6 + [2,4,6,8,10], max 10 + [3,5,7,9,11], hitShift 7, ratio to D2_FIRE_BOLT at d2Level(min(k,8),8)",
    ),
    rule_source(
        "/src/game/classes/sorceress.ts",
        "iceBolt.cast",
        "speed 320; life 1.4; radius 5; pierce at level 1 = 1; chill = 1.2",
    ),
    rule_source(
        "/src/game/classes/reqLevels.ts",
        "REQ_LEVELS.iceBolt",
        "iceBolt: 1",
    ),
    rule_source(
        "/src/game/upgrades.ts",
        "upgradePool / offerWeight",
        "new skill card level 1; offerWeight ?? 1",
    ),
];

const ICE_BOLT_L2_SOURCES: &[RuleSource] = &[
    rule_source(
        "/src/game/classes/sorceress.ts",
        "iceBolt / iceBoltDamage / iceBoltCount / iceBoltPierce",
        "asFireBolt(D2_ICE_BOLT)(2) = 21; count(2) = 1; pierce(2) = 1; cast chill 1.2 s = 36_000 units; decay(1.2, 0.93)(2) = 1.2 * 0.93 = 1.116 s = 33_480 units",
    ),
    rule_source(
        "/src/game/classes/sorceress.ts",
        "iceBolt.evolution",
        "evolution { passive: 'coldMastery', into: 'frozenOrb' }",
    ),
    rule_source(
        "/src/game/upgrades.ts",
        "upgradePool / offerWeight",
        "held skill upgrade level 2; evolution not held and catalyst absent => EVOLVES_WEIGHT 2",
    ),
];

const CHARGED_BOLT_L1_SOURCES: &[RuleSource] = &[
    rule_source(
        "/src/game/classes/sorceress.ts",
        "chargedBolt",
        "element 'lightning'; tree 2; maxLevel 8; evolution { passive: 'energyShield', into: 'chainLightning' }; chargedBoltDamage = asFireBolt(D2_CHARGED_BOLT); chargedBoltCount = min(24, 3 + (d2Level(l, 8) - 1)); cooldown = manaRecharge(D2_CHARGED_BOLT_MANA)",
    ),
    rule_source(
        "/src/game/classes/sorceress.ts",
        "D2_CHARGED_BOLT_MANA / D2_FIRE_BOLT_MANA / manaRecharge",
        "level 1 = 0.85 * 4 / 2.5 = 1.36 s = 34/25 s = 40_800 units; speed 252; life 1.4 * 98/50 = 2.744 s = 82_320 units; radius 4; pierce 0",
    ),
    rule_source(
        "/src/game/classes/sorceress.ts",
        "CHARGED_BOLT_FAN / chargedBolt.cast",
        "CHARGED_BOLT_FAN = 0.6 rad half-fan around cast aim (lines 697 and 1569-1577); preserved as exact 3/5 rad foundation metadata only, no cast fan/application or per-spark RNG here",
    ),
    rule_source(
        "/src/game/classes/reqLevels.ts",
        "REQ_LEVELS.chargedBolt",
        "chargedBolt: 1",
    ),
    rule_source(
        "/src/game/upgrades.ts",
        "upgradePool / offerWeight",
        "new skill card { type: 'skill', id: 'chargedBolt', level: 1 }; offerWeight ?? 1",
    ),
];

const CHARGED_BOLT_L2_SOURCES: &[RuleSource] = &[
    rule_source(
        "/src/game/classes/sorceress.ts",
        "chargedBolt / chargedBoltDamage / chargedBoltCount / chargedBoltCooldown",
        "damage 12; count min(24, 3 + (d2Level(2,8) - 1)) = 7; recharge = fireBoltCooldown(1) * pow(maxed / first, 1/7) = (34/25) * (3_404_825_447 / 7_812_500_000)^(1/7) s, not exact integral time units",
    ),
    rule_source(
        "/src/game/classes/sorceress.ts",
        "CHARGED_BOLT_LIFE / CHARGED_BOLT_SPEED",
        "life 2.744 s = 82_320 units; speed 252; radius 4; pierce 0",
    ),
    rule_source(
        "/src/game/classes/sorceress.ts",
        "CHARGED_BOLT_FAN / chargedBolt.cast",
        "CHARGED_BOLT_FAN = 0.6 rad half-fan around cast aim (lines 697 and 1569-1577); preserved as exact 3/5 rad foundation metadata only, no cast fan/application or per-spark RNG here",
    ),
    rule_source(
        "/src/game/upgrades.ts",
        "upgradePool / offerWeight",
        "held skill upgrade level 2; evolution not held and catalyst absent => EVOLVES_WEIGHT 2",
    ),
];

const FROZEN_ARMOR_L1_SOURCES: &[RuleSource] = &[
    rule_source(
        "/src/game/classes/sorceress.ts",
        "frozenArmor",
        "element 'cold'; tree 3; maxLevel 8; evolution { passive: 'vitality', into: 'shiverArmor', keeps: true }; cooldown = decay(13, 0.96); cast adds armor { freeze: frozenArmorFreeze(l), miss: frozenArmorMiss(l) }",
    ),
    rule_source(
        "/src/game/classes/sorceress.ts",
        "frozenArmorTime / frozenArmorFreeze / frozenArmorMiss",
        "linear(9, 1)(1) = 9 s = 270_000 units; (30 + 3*(d2Level(1,8)-1))/25 = 36/25 s = 1.44 s = 43_200 units; linear(0.04, 0.01)(1) = 0.04 = 1/25",
    ),
    rule_source(
        "/src/game/classes/reqLevels.ts",
        "REQ_LEVELS.frozenArmor",
        "frozenArmor: 1",
    ),
    rule_source(
        "/src/game/upgrades.ts",
        "upgradePool / offerWeight",
        "new skill card level 1; offerWeight ?? 1",
    ),
];

const VITALITY_SOURCES: &[RuleSource] = &[
    rule_source(
        "/src/game/upgrades.ts",
        "SHARED_PASSIVES.vitality / CARD_LIFE_PERCENT",
        "maxLevel 5; apply +20 maximum life and +3% maximum life per level",
    ),
    rule_source(
        "/src/game/classes/kit.ts",
        "SHARED_PASSIVE_IDS",
        "shared passive order includes 'vitality' first",
    ),
    rule_source(
        "/src/game/classes/reqLevels.ts",
        "REQ_LEVELS.vitality",
        "vitality: 1",
    ),
];

const FCR_SOURCES: &[RuleSource] = &[
    rule_source(
        "/src/game/upgrades.ts",
        "SHARED_PASSIVES.fcr / CARD_FCR",
        "maxLevel 5; CARD_FCR = 10; apply addFcr(p, 10 * (to - from)); card line Math.round((1 - fcrSpeed(10)) * 100)",
    ),
    rule_source(
        "/src/game/fcr.ts",
        "fcrSpeed(fcr)",
        "100 / max(1, 100 + 160 * fcr / (120 + fcr)); fcrSpeed(10) = 65/73",
    ),
    rule_source("/src/game/classes/reqLevels.ts", "REQ_LEVELS.fcr", "fcr: 1"),
];

const FRW_SOURCES: &[RuleSource] = &[
    rule_source(
        "/src/game/upgrades.ts",
        "SHARED_PASSIVES.frw",
        "maxLevel 5; describe '+10% Faster Run/Walk'; apply addFrw(p, 10 * (to - from))",
    ),
    rule_source(
        "/src/game/frw.ts",
        "effectiveFrw(frw)",
        "trunc(frw * 150 / (frw + 150)); effectiveFrw(10) = 9",
    ),
    rule_source("/src/game/classes/reqLevels.ts", "REQ_LEVELS.frw", "frw: 1"),
];

const REPLENISH_SOURCES: &[RuleSource] = &[
    rule_source(
        "/src/game/upgrades.ts",
        "SHARED_PASSIVES.replenish / CARD_REGEN / CARD_REGEN_SHARE",
        "maxLevel 5; CARD_REGEN = 0.5 life/s per level; CARD_REGEN_SHARE = 0.002 of maximum life/s per level; apply p.regen += 0.5 * delta; p.regenShare += 0.002 * delta",
    ),
    rule_source(
        "/src/game/classes/reqLevels.ts",
        "REQ_LEVELS.replenish",
        "replenish: 1",
    ),
];

const TELEKINESIS_SOURCES: &[RuleSource] = &[
    rule_source(
        "/src/game/upgrades.ts",
        "SHARED_PASSIVES.telekinesis / telekinesisReach",
        "maxLevel TELEKINESIS_MAX = 5; reach(level) = pow(1.4, 3 / TELEKINESIS_MAX * min(max(level, 0), TELEKINESIS_MAX)); element 'lightning'; apply p.pickupRadius *= reach(to) / reach(from)",
    ),
    rule_source(
        "/src/game/config.ts",
        "TELEKINESIS_MAX",
        "TELEKINESIS_MAX = 5",
    ),
    rule_source(
        "/src/game/classes/reqLevels.ts",
        "REQ_LEVELS.telekinesis",
        "telekinesis: 1",
    ),
];

const WARMTH_SOURCES: &[RuleSource] = &[
    rule_source(
        "/src/game/classes/sorceress.ts",
        "warmth / diminishing",
        "maxLevel 5; tree 1; element 'fire'; warmth(l) = l > 0 ? 1 + diminishing(0, 43, d2Level(l, 5)) / 100 : 1; at l=1 d2Level=4, diminishing=floor(43*floor(440/10)/100)=18, warmth=59/50, apply castSpeed *= warmth(from)/warmth(to) = 50/59 at first level",
    ),
    rule_source(
        "/src/game/classes/reqLevels.ts",
        "REQ_LEVELS.warmth",
        "warmth: 1",
    ),
    rule_source(
        "/src/game/classes/sorceress.ts",
        "fireBolt.evolution",
        "evolution.passive = 'warmth'",
    ),
    rule_source(
        "/src/game/upgrades.ts",
        "offerWeight / pendingCatalysts / catalysed",
        "passive level 1 in pendingCatalysts => CATALYST_WEIGHT 4, else 1; Catalysed evolves base 'fireBolt'",
    ),
];

const fn skill_provenance(skill: UpgradeSkillId, level: u8) -> RuleProvenance {
    let (rule_id, sources): (&'static str, &'static [RuleSource]) = match (skill, level) {
        (UpgradeSkillId::FireBolt, 1) => {
            ("normal.level2.card.fireBolt.level1", FIRE_BOLT_L1_SOURCES)
        }
        (UpgradeSkillId::FireBolt, 2) => {
            ("normal.level2.card.fireBolt.level2", FIRE_BOLT_L2_SOURCES)
        }
        (UpgradeSkillId::IceBolt, 1) => ("normal.level2.card.iceBolt.level1", ICE_BOLT_L1_SOURCES),
        (UpgradeSkillId::IceBolt, 2) => ("normal.level2.card.iceBolt.level2", ICE_BOLT_L2_SOURCES),
        (UpgradeSkillId::ChargedBolt, 1) => (
            "normal.level2.card.chargedBolt.level1",
            CHARGED_BOLT_L1_SOURCES,
        ),
        (UpgradeSkillId::ChargedBolt, 2) => (
            "normal.level2.card.chargedBolt.level2",
            CHARGED_BOLT_L2_SOURCES,
        ),
        (UpgradeSkillId::FrozenArmor, 1) => (
            "normal.level2.card.frozenArmor.level1",
            FROZEN_ARMOR_L1_SOURCES,
        ),
        _ => panic!("unsupported skill card level"),
    };
    rule_provenance(rule_id, sources)
}

const fn passive_provenance(passive: PassiveId) -> RuleProvenance {
    let (rule_id, sources): (&'static str, &'static [RuleSource]) = match passive {
        PassiveId::Vitality => ("normal.level2.card.vitality.level1", VITALITY_SOURCES),
        PassiveId::FasterCastRate => ("normal.level2.card.fcr.level1", FCR_SOURCES),
        PassiveId::FasterRunWalk => ("normal.level2.card.frw.level1", FRW_SOURCES),
        PassiveId::ReplenishLife => ("normal.level2.card.replenish.level1", REPLENISH_SOURCES),
        PassiveId::Telekinesis => ("normal.level2.card.telekinesis.level1", TELEKINESIS_SOURCES),
        PassiveId::Warmth => ("normal.level2.card.warmth.level1", WARMTH_SOURCES),
    };
    rule_provenance(rule_id, sources)
}

const fn passive_evolves(passive: PassiveId) -> Option<CatalystBaseSkill> {
    match passive {
        PassiveId::Vitality => Some(CatalystBaseSkill::FrozenArmor),
        PassiveId::FasterCastRate => Some(CatalystBaseSkill::IceBlast),
        PassiveId::FasterRunWalk => Some(CatalystBaseSkill::Blaze),
        PassiveId::ReplenishLife => Some(CatalystBaseSkill::GlacialSpike),
        PassiveId::Telekinesis => None,
        PassiveId::Warmth => Some(CatalystBaseSkill::FireBolt),
    }
}

/// Construct one skill card. Supports the three bolts at level 1 or 2 and Frozen Armor at level
/// 1 (the only level-2 pool occurrences).
const fn skill_card(skill: UpgradeSkillId, level: u8) -> UpgradeCard {
    let (change, application) = match (skill, level) {
        (UpgradeSkillId::FireBolt | UpgradeSkillId::IceBolt, 2) => (
            CardChange::Upgrade {
                from_level: 1,
                to_level: 2,
            },
            CardApplication::FoundationDataOnly,
        ),
        (UpgradeSkillId::ChargedBolt, 2) => (
            CardChange::Upgrade {
                from_level: 1,
                to_level: 2,
            },
            CardApplication::Unsupported(
                UnsupportedCardEffect::ChargedBoltLevelTwoRechargeNotExactIntegerTimeUnits,
            ),
        ),
        (UpgradeSkillId::FrozenArmor, 1) => (
            CardChange::New,
            CardApplication::Unsupported(
                UnsupportedCardEffect::FrozenArmorAttackerFreezeAndMissMechanicNotImplemented,
            ),
        ),
        (UpgradeSkillId::FireBolt | UpgradeSkillId::IceBolt | UpgradeSkillId::ChargedBolt, 1) => (
            CardChange::New,
            CardApplication::Unsupported(
                UnsupportedCardEffect::MultiKnownSkillAcquisitionAndCastOrderNotModeled,
            ),
        ),
        _ => panic!("unsupported skill card variant"),
    };
    let weight = if level == 2 {
        OfferWeight::TWO
    } else {
        OfferWeight::ONE
    };
    let effect = match skill {
        UpgradeSkillId::FrozenArmor => CardEffect::FrozenArmor(frozen_armor_level_one_effect()),
        _ => CardEffect::ProjectileSkill(projectile_effect(skill, level)),
    };
    UpgradeCard {
        key: CardKey::Skill(skill),
        level,
        change,
        required_level: 1,
        max_level: skill.max_level(),
        tree: Some(skill.tree()),
        element: Some(skill.element()),
        weight,
        evolves: None,
        effect,
        application,
        provenance: skill_provenance(skill, level),
    }
}

const fn passive_card(passive: PassiveId, weight: OfferWeight) -> UpgradeCard {
    UpgradeCard {
        key: CardKey::Passive(passive),
        level: 1,
        change: CardChange::New,
        required_level: 1,
        max_level: passive.max_level(),
        tree: passive.tree(),
        element: passive.element(),
        weight,
        evolves: passive_evolves(passive),
        effect: CardEffect::Passive(passive_effect(passive)),
        application: CardApplication::Unsupported(
            UnsupportedCardEffect::PassiveEffectApplicationNotImplemented { passive },
        ),
        provenance: passive_provenance(passive),
    }
}

const fn shared_and_class_passive_tail(warmth_weight: OfferWeight) -> [UpgradeCard; 6] {
    [
        passive_card(PassiveId::Vitality, OfferWeight::ONE),
        passive_card(PassiveId::FasterCastRate, OfferWeight::ONE),
        passive_card(PassiveId::FasterRunWalk, OfferWeight::ONE),
        passive_card(PassiveId::ReplenishLife, OfferWeight::ONE),
        passive_card(PassiveId::Telekinesis, OfferWeight::ONE),
        passive_card(PassiveId::Warmth, warmth_weight),
    ]
}

// The opening held skill always comes first (upgrade to level 2, weight 2 because every
// tier-1 Sorceress bolt has an evolution and holds no catalyst passive yet). New base skills
// follow in `baseSkills(sorceress)` order: fireBolt, iceBolt, chargedBolt, ..., frozenArmor.
// The passive tail follows with SHARED_PASSIVE_IDS then classPassives (warmth is the only open
// Sorceress passive at level 2). Warmth has CATALYST_WEIGHT 4 only when Fire Bolt is held,
// because Fire Bolt's evolution passive is warmth; Ice Bolt and Charged Bolt wait on
// coldMastery/energyShield, which are not open at level 2.

static FIRE_OPENING_POOL: [UpgradeCard; LEVEL_TWO_POOL_CARD_COUNT] = {
    let tail = shared_and_class_passive_tail(OfferWeight::FOUR);
    [
        skill_card(UpgradeSkillId::FireBolt, 2),
        skill_card(UpgradeSkillId::IceBolt, 1),
        skill_card(UpgradeSkillId::ChargedBolt, 1),
        skill_card(UpgradeSkillId::FrozenArmor, 1),
        tail[0],
        tail[1],
        tail[2],
        tail[3],
        tail[4],
        tail[5],
    ]
};

static CHARGED_OPENING_POOL: [UpgradeCard; LEVEL_TWO_POOL_CARD_COUNT] = {
    let tail = shared_and_class_passive_tail(OfferWeight::ONE);
    [
        skill_card(UpgradeSkillId::ChargedBolt, 2),
        skill_card(UpgradeSkillId::FireBolt, 1),
        skill_card(UpgradeSkillId::IceBolt, 1),
        skill_card(UpgradeSkillId::FrozenArmor, 1),
        tail[0],
        tail[1],
        tail[2],
        tail[3],
        tail[4],
        tail[5],
    ]
};

static ICE_OPENING_POOL: [UpgradeCard; LEVEL_TWO_POOL_CARD_COUNT] = {
    let tail = shared_and_class_passive_tail(OfferWeight::ONE);
    [
        skill_card(UpgradeSkillId::IceBolt, 2),
        skill_card(UpgradeSkillId::FireBolt, 1),
        skill_card(UpgradeSkillId::ChargedBolt, 1),
        skill_card(UpgradeSkillId::FrozenArmor, 1),
        tail[0],
        tail[1],
        tail[2],
        tail[3],
        tail[4],
        tail[5],
    ]
};

/// Complete Normal level-2 upgrade-card pool for the held opening skill, in source pool order.
pub fn level_two_pool(opener: OpeningSkill) -> &'static [UpgradeCard] {
    match opener {
        OpeningSkill::FireBolt => &FIRE_OPENING_POOL,
        OpeningSkill::ChargedBolt => &CHARGED_OPENING_POOL,
        OpeningSkill::IceBolt => &ICE_OPENING_POOL,
    }
}

/// Held-skill card key for a given opening skill (the card that upgrades it to level 2).
pub const fn held_upgrade_key(opener: OpeningSkill) -> CardKey {
    CardKey::Skill(UpgradeSkillId::from_opening(opener))
}

/// Convenience predicate: whether a pool card is the held skill's level-2 upgrade.
pub const fn is_held_upgrade(opener: OpeningSkill, card: &UpgradeCard) -> bool {
    matches!(
        card.key,
        CardKey::Skill(skill) if skill_is_opening(skill, opener)
    ) && matches!(
        card.change,
        CardChange::Upgrade {
            from_level: 1,
            to_level: 2
        }
    )
}

const fn skill_is_opening(skill: UpgradeSkillId, opener: OpeningSkill) -> bool {
    matches!(
        (skill, opener),
        (UpgradeSkillId::FireBolt, OpeningSkill::FireBolt)
            | (UpgradeSkillId::ChargedBolt, OpeningSkill::ChargedBolt)
            | (UpgradeSkillId::IceBolt, OpeningSkill::IceBolt)
    )
}

/// All three opening variants in source tree order for exhaustive checks.
pub const OPENING_VARIANTS: [OpeningSkill; 3] = [
    OpeningSkill::FireBolt,
    OpeningSkill::ChargedBolt,
    OpeningSkill::IceBolt,
];
