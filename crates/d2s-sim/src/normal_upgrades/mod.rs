//! Normal level-2 Sorceress upgrade-card catalog and deterministic roll-order foundation.
//!
//! This is an **ordinary foundational logic module**, not playable level-up integration. It
//! intentionally does not touch `NormalCombatWorld`, `Game`, pending level-up state, offer
//! lifecycle, tick flow, save formats or client/UI presentation. The integration parent owns
//! wiring, debug/release validation and the separate authority checkpoint for applying these
//! rules to `NormalCombatWorld`/`Game`.
//!
//! # Preserved source pool
//!
//! From pinned D2 Survivors build `20261224.1`, commit `b9cdbd537` (evidence archive inspected:
//! `replay-kit/modules.json.gz`, SHA-256
//! `b317035255d16a886050fce964310a0ff930fe4efed8d4fea0e7f31f2c708d4f`), [`level_two_pool`]
//! exposes the complete **10-card** source pool for each held opening skill:
//!
//! 1. held opening skill upgrade to level 2 (weight 2; `EVOLVES_WEIGHT` because every tier-1
//!    Sorceress bolt has an evolution and no catalyst passive is held);
//! 2. new base skills in `baseSkills(sorceress)` order (`fireBolt`, `iceBolt`, `chargedBolt`,
//!    `frozenArmor`; the held skill is skipped, remaining three are level 1);
//! 3. shared passives in `SHARED_PASSIVE_IDS` order (`vitality`, `fcr`, `frw`, `replenish`,
//!    `telekinesis`);
//! 4. class passive `warmth` (the only Sorceress class passive open at level 2).
//!
//! Every card's required level is 1. Warmth has weight 4 (`CATALYST_WEIGHT`) only when Fire Bolt
//! is held (Fire Bolt's evolution passive is Warmth); for Ice Bolt or Charged Bolt, Warmth is
//! weight 1 because coldMastery/energyShield are its pending catalysts and are not open at level 2.
//! No rarity weighting or card-key sort substitutes for source pool order.
//!
//! # Effects and unsupported work
//!
//! Every card keeps typed identity, level, source weights, `Choice.evolves` where applicable and
//! source-grounded numeric data (including Frozen Armor, all six passives and Charged Bolt).
//! Effect application is explicitly [`CardApplication::FoundationDataOnly`] or
//! [`CardApplication::Unsupported`] with a typed [`UnsupportedCardEffect`]; there is no silent
//! fallback:
//!
//! - Frozen Armor's freeze-on-attacker/miss mechanic is absent from the ordinary world, but its
//!   grounded level-1 duration/cooldown/freeze/miss data is preserved.
//! - All passive stat applications are unsupported here; grounded passive parameters are kept.
//! - Charged Bolt level-2 recharge comes from a seventh-root source expression and is not an
//!   exact integral time-unit value under the repository's no-rounding numeric policy; its
//!   damage/count/lifetime/speed/radius are still validated and the recharge carries typed
//!   unsupported formula evidence.
//! - Telekinesis reach is transcendental at level 1 and is represented as an explicit
//!   unsupported exact ratio rather than a guessed percentage.
//! - New Fire/Ice/Charged Bolt cards keep their level-1 effects (already mechanically
//!   representable in isolation), but multi-known skill acquisition/cast order is not modeled.
//!   The current world's `SkillKind::ALL` order is not claimed as source build acquisition order.
//!
//! # Roll and RNG boundary
//!
//! [`roll_cards`] is a pure function over an explicit card slice and caller-supplied raw `u32`
//! gameplay draws, one per candidate in pool order (10 for the level-2 pool). It never reads a
//! clock, seed state or mutable RNG; the optional caller run seed is echoed only as metadata.
//! The weighted shuffle uses exact integer common-scaled `u128` comparison for weights `{1,2,4}`
//! (see `roll` module docs), with stable original-pool tie ordering. Selecting a card consumes
//! no gameplay RNG draws ([`CARD_CHOICE_RNG_DRAW_COUNT`]).
//!
//! Out of scope and deliberately not implemented (separate authority work):
//!
//! - pending-level counts and offer lifecycle: the source consumes one pending level at
//!   display/roll (not at pick), rolls three cards, keeps a full tick between multiple pending
//!   levels and offers one hand at tick end; reroll/skip/banish counts are `2/2/2` per run. This
//!   module decrements no pending mirror, triggers no offer and advances no tick.
//! - pick/equipment-choice application: a card pick consumes no tick and no gameplay RNG draw
//!   (`CARD_CHOICE_RNG_DRAW_COUNT = 0`), and no pick command is implemented here.
//! - multi-pending offers, reroll/banish pool reduction, save schema changes, actual world
//!   cooldown/timer mutation, multi-known skill cast order and UI/graphics/descriptions/icons.
//!
//! This module is a new-engine typed foundation and makes no legacy JS replay byte/hash
//! compatibility claim.

mod catalog;
mod effects;
mod provenance;
mod roll;

pub use catalog::{
    CardApplication, CardChange, CardKey, LEVEL_TWO_POOL_CARD_COUNT, OPENING_VARIANTS, UpgradeCard,
    held_upgrade_key, is_held_upgrade, level_two_pool,
};
pub use effects::{
    CardEffect, CatalystBaseSkill, ComputedRatio, ExactRatio, FrozenArmorEffect, PassiveEffect,
    PassiveId, ProjectileSkillEffect, RechargeEffect, SkillElement, UnsupportedCardEffect,
    UnsupportedRechargeFormula, UpgradeSkillId,
};
pub use provenance::{
    CARD_CHOICE_NO_RNG_RULE, OFFER_WEIGHT_RULE, POOL_ORDER_RULE, REFERENCE_PIN, ReferencePin,
    RuleProvenance, RuleSource, WEIGHTED_SHUFFLE_RULE, rule_provenance, rule_source,
};
pub use roll::{
    CARD_CHOICE_RNG_DRAW_COUNT, LEVEL_UP_ROLL_COUNT, MAX_OFFER_WEIGHT, OfferWeight, OfferedCard,
    RawDraw, RecordedDraw, RollDrawPurpose, RollError, RollInputs, RollOutcome, roll_cards,
    roll_level_two_cards, weighted_sort_score,
};
