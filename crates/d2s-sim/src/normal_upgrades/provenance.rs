//! Pinned source provenance for the Normal level-2 upgrade-card foundation.
//!
//! The behavioral reference is the read-only D2 Survivors build `20261224.1` at commit
//! `b9cdbd537`. Reference TypeScript is evidence only: this crate implements typed Rust
//! rules from the recorded formulas and does not invoke or port the JavaScript runtime.
//!
//! Reference archive inspected for this catalog:
//! `replay-kit/modules.json.gz`, SHA-256
//! `b317035255d16a886050fce964310a0ff930fe4efed8d4fea0e7f31f2c708d4f`, whose source maps name
//! `/src/game/upgrades.ts`, `/src/game/classes/reqLevels.ts`,
//! `/src/game/classes/sorceress.ts`, `/src/game/classes/index.ts`,
//! `/src/game/classes/kit.ts`, `/src/game/simRandom.ts`, `/src/game/fcr.ts`,
//! `/src/game/frw.ts`, `/src/game/life.ts`, `/src/game/config.ts` and
//! `/src/game/gearHooks.ts`.

/// Build/source pin attached to every rule in this module.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct ReferencePin {
    pub product: &'static str,
    pub build: &'static str,
    pub commit: &'static str,
    pub kit_id: &'static str,
    pub kit_sha256: &'static str,
    pub replay_kit_archive: &'static str,
    pub replay_kit_modules_sha256: &'static str,
}

/// Pinned reference identity from `docs/BUILD-PIN.md` and the inspected replay-kit archive.
pub const REFERENCE_PIN: ReferencePin = ReferencePin {
    product: "D2 Survivors",
    build: "20261224.1",
    commit: "b9cdbd537",
    kit_id: "20261224.1-b9cdbd537-2cb7169d4143",
    kit_sha256: "2cb7169d4143b226bd4b7f2990aecbb0a39fbad4cf5343d2d342413217ac7b98",
    replay_kit_archive: "replay-kit/modules.json.gz",
    replay_kit_modules_sha256: "b317035255d16a886050fce964310a0ff930fe4efed8d4fea0e7f31f2c708d4f",
};

/// One source module/symbol/expression citation.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct RuleSource {
    pub module: &'static str,
    pub symbol: &'static str,
    pub expression: &'static str,
}

/// Descriptive id, pinned reference and ordered source citations for one rule.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct RuleProvenance {
    pub rule_id: &'static str,
    pub reference: ReferencePin,
    pub sources: &'static [RuleSource],
}

/// Build a source citation without hidden defaults.
pub const fn rule_source(
    module: &'static str,
    symbol: &'static str,
    expression: &'static str,
) -> RuleSource {
    RuleSource {
        module,
        symbol,
        expression,
    }
}

/// Build a rule provenance record from the pinned reference.
pub const fn rule_provenance(
    rule_id: &'static str,
    sources: &'static [RuleSource],
) -> RuleProvenance {
    RuleProvenance {
        rule_id,
        reference: REFERENCE_PIN,
        sources,
    }
}

const POOL_ORDER_SOURCES: &[RuleSource] = &[
    rule_source(
        "/src/game/upgrades.ts",
        "upgradePool(build, includeNew)",
        "held skill upgrades first; build.passives entries next; new skills in baseSkills(kit) order; new passives in [...SHARED_PASSIVE_IDS, ...classPassives(kit)] order",
    ),
    rule_source(
        "/src/game/upgrades.ts",
        "rollChoices(build, count = 3, ...)",
        "pool = upgradePool(build, true).filter(open); shuffle(...).slice(0, 3)",
    ),
    rule_source(
        "/src/game/classes/index.ts",
        "baseSkills(kit), classPassives(kit)",
        "baseSkills = Object.keys(kit.skills).filter(!evolved); classPassives = Object.keys(kit.passives)",
    ),
    rule_source(
        "/src/game/classes/kit.ts",
        "SHARED_PASSIVE_IDS",
        "['vitality', 'fcr', 'frw', 'replenish', 'telekinesis']",
    ),
    rule_source(
        "/src/game/classes/reqLevels.ts",
        "REQ_LEVELS",
        "fireBolt=1, iceBolt=1, chargedBolt=1, frozenArmor=1, vitality=1, fcr=1, frw=1, replenish=1, telekinesis=1, warmth=1; other Sorceress skills/passives open later",
    ),
    rule_source(
        "/src/game/classes/sorceress.ts",
        "sorceress.skills / sorceress.passives",
        "skill key order starts fireBolt, iceBolt, chargedBolt, ..., frozenArmor; passive key order starts energyShield, fireMastery, coldMastery, lightningMastery, warmth, enchant",
    ),
];

/// Normal level-2 complete pool order and identity rule.
pub static POOL_ORDER_RULE: RuleProvenance =
    rule_provenance("normal.level2.pool.order", POOL_ORDER_SOURCES);

const OFFER_WEIGHT_SOURCES: &[RuleSource] = &[
    rule_source(
        "/src/game/upgrades.ts",
        "CATALYST_WEIGHT / EVOLVES_WEIGHT / CATALYSED_WEIGHT",
        "CATALYST_WEIGHT = 4; EVOLVES_WEIGHT = 2; CATALYSED_WEIGHT = 4",
    ),
    rule_source(
        "/src/game/upgrades.ts",
        "offerWeight(build)",
        "passive level 1 in pendingCatalysts => 4 else 1; skill with evolution, level > 1 and evolution not held/banished => 1 * (catalyst passive held ? 4 : 2); new level-1 skills => offerWeight ?? 1",
    ),
    rule_source(
        "/src/game/upgrades.ts",
        "pendingCatalysts(build)",
        "held skill evolution.passive not held/banished and usable => pending catalyst",
    ),
    rule_source(
        "/src/game/classes/sorceress.ts",
        "sorceress.skills.*.evolution",
        "fireBolt.evolution.passive = 'warmth'; iceBolt => 'coldMastery'; chargedBolt => 'energyShield'; frozenArmor => 'vitality'",
    ),
];

/// Normal level-2 card offer weight rule (Efraimidis-Spirakis weighting).
pub static OFFER_WEIGHT_RULE: RuleProvenance =
    rule_provenance("normal.level2.pool.offer_weight", OFFER_WEIGHT_SOURCES);

const WEIGHTED_SHUFFLE_SOURCES: &[RuleSource] = &[
    rule_source(
        "/src/game/upgrades.ts",
        "shuffle(list, weight) (lines 1801-1804)",
        "keys = new Map(list.map(item => [item, SimMath.pow(simRandom(), 1 / weight(item))])); list.sort((a,b) => keys.get(b) - keys.get(a)); return list",
    ),
    rule_source(
        "/src/game/upgrades.ts",
        "rollChoices",
        "shuffle(filling.length ? filling : pool, offerWeight(build)).slice(0, count) with count default 3; one simRandom draw per candidate in pool order; stable descending sort; no duplicates",
    ),
    rule_source(
        "/src/game/simRandom.ts",
        "SimRandom.next()",
        "mulberry32 wrapping u32 state; returned u = raw / 4294967296 in [0, 1)",
    ),
    rule_source(
        "/src/game/simMath.ts",
        "SimMath.pow",
        "reference computes u^(1/w) with deterministic fdlibm pow and sorts the resulting f64 keys; D2Rust deliberately compares exact-real weighted keys as u128 instead and orders exact ties by original pool index (deliberate numeric policy, docs/DETERMINISM.md; not source f64 bitwise/order equivalent, e.g. Fire pool draws [65536,0,0,16777216,0,0,0,0,0,1] source keys index0=0.003906250000000001 index3=0.00390625 index9=0.003906250000000001 order [0,9,3] vs D2Rust exact-real order [0,3,9])",
    ),
];

/// Exact-real weighted roll ordering rule: one raw gameplay draw per candidate, descending exact
/// integer score with original-pool tiebreak, then the first three. This is a deliberate D2Rust
/// numeric policy, not an emulation of source fdlibm f64 key ordering.
pub static WEIGHTED_SHUFFLE_RULE: RuleProvenance = rule_provenance(
    "normal.level2.roll.weighted_shuffle",
    WEIGHTED_SHUFFLE_SOURCES,
);

const CHOICE_NO_RNG_SOURCES: &[RuleSource] = &[
    rule_source(
        "/src/game/upgrades.ts",
        "applyChoice(build, world, choice)",
        "picking a choice mutates build/player from the chosen card; no simRandom draw in the choice application",
    ),
    rule_source(
        "/src/game/Game.ts",
        "offerLevelUp (lifecycle evidence only)",
        "offer roll and pending counts are separate authority lifecycle work; D2Rust foundation consumes no pending level here",
    ),
];

/// Recording boundary: picking a card consumes no gameplay RNG and no tick in the source; the
/// lifecycle that consumes pending levels is intentionally outside this foundation.
pub static CARD_CHOICE_NO_RNG_RULE: RuleProvenance =
    rule_provenance("normal.level2.choice.no_rng", CHOICE_NO_RNG_SOURCES);
