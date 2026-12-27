//! Tests for the Normal level-2 upgrade-card catalog and pure weighted roll foundation.
//!
//! The module under test is registered by the integration parent as `pub mod normal_upgrades;`.
//! These tests use only the public interface and never mutate authoritative world state.

use d2s_sim::ids::RunSeed;
use d2s_sim::normal_upgrades::*;
use d2s_sim::opening::OpeningSkill;
use d2s_sim::rng::SimRandom;

const FIRE_POOL_KEYS: [&str; 10] = [
    "skill:fireBolt",
    "skill:iceBolt",
    "skill:chargedBolt",
    "skill:frozenArmor",
    "passive:vitality",
    "passive:fcr",
    "passive:frw",
    "passive:replenish",
    "passive:telekinesis",
    "passive:warmth",
];

const CHARGED_POOL_KEYS: [&str; 10] = [
    "skill:chargedBolt",
    "skill:fireBolt",
    "skill:iceBolt",
    "skill:frozenArmor",
    "passive:vitality",
    "passive:fcr",
    "passive:frw",
    "passive:replenish",
    "passive:telekinesis",
    "passive:warmth",
];

const ICE_POOL_KEYS: [&str; 10] = [
    "skill:iceBolt",
    "skill:fireBolt",
    "skill:chargedBolt",
    "skill:frozenArmor",
    "passive:vitality",
    "passive:fcr",
    "passive:frw",
    "passive:replenish",
    "passive:telekinesis",
    "passive:warmth",
];

fn pool_keys(opener: OpeningSkill) -> Vec<&'static str> {
    level_two_pool(opener)
        .iter()
        .map(|card| card.key.canonical())
        .collect()
}

fn fixed_draws(raws: &[u32]) -> Vec<RawDraw> {
    raws.iter().copied().map(RawDraw::from_raw).collect()
}

#[test]
fn complete_ten_card_pool_is_preserved_for_each_opening_variant() {
    assert_eq!(LEVEL_TWO_POOL_CARD_COUNT, 10);
    assert_eq!(pool_keys(OpeningSkill::FireBolt), FIRE_POOL_KEYS.to_vec());
    assert_eq!(
        pool_keys(OpeningSkill::ChargedBolt),
        CHARGED_POOL_KEYS.to_vec()
    );
    assert_eq!(pool_keys(OpeningSkill::IceBolt), ICE_POOL_KEYS.to_vec());

    for opener in OPENING_VARIANTS {
        let pool = level_two_pool(opener);
        assert_eq!(pool.len(), 10);
        let mut keys: Vec<&str> = pool.iter().map(|card| card.key.canonical()).collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), 10, "card identities must be unique");
        assert_eq!(
            held_upgrade_key(opener).canonical(),
            pool[0].key.canonical()
        );

        for (index, card) in pool.iter().enumerate() {
            assert_eq!(card.required_level, 1);
            let expected_weight = if index == 0 {
                2
            } else if index == 9 && opener == OpeningSkill::FireBolt {
                4
            } else {
                1
            };
            assert_eq!(card.weight.get(), expected_weight);
            if index == 0 {
                assert!(is_held_upgrade(opener, card));
                assert_eq!(card.level, 2);
                assert_eq!(
                    card.change,
                    CardChange::Upgrade {
                        from_level: 1,
                        to_level: 2
                    }
                );
            } else {
                assert_eq!(card.level, 1);
                assert_eq!(card.change, CardChange::New);
            }
        }

        // Warmth is the only weighted card besides the held upgrade, and is CATALYST_WEIGHT=4
        // only for Fire Bolt's held evolution catalyst.
        let warmth = &pool[9];
        assert_eq!(warmth.key.canonical(), "passive:warmth");
        assert_eq!(
            warmth.weight.get(),
            if opener == OpeningSkill::FireBolt {
                4
            } else {
                1
            }
        );
        assert_eq!(warmth.max_level, 5);
        assert_eq!(warmth.tree, Some(1));
        assert_eq!(warmth.element, Some(SkillElement::Fire));

        // Every card is explicit about unsupported/foundation application; no silent fallback.
        for card in pool {
            match card.application {
                CardApplication::FoundationDataOnly => {
                    assert!(matches!(
                        card.key,
                        CardKey::Skill(
                            UpgradeSkillId::FireBolt | UpgradeSkillId::IceBolt
                        ) if card.level == 2
                    ));
                }
                CardApplication::Unsupported(_) => {}
            }
        }
    }
}

#[test]
fn passive_cards_keep_source_evolves_metadata_and_grounded_parameters() {
    for opener in OPENING_VARIANTS {
        let pool = level_two_pool(opener);
        let passive_by_key = |key: &str| {
            pool.iter()
                .find(|card| card.key.canonical() == key)
                .expect("pool passive present")
        };

        let vitality = passive_by_key("passive:vitality");
        assert_eq!(
            vitality.evolves.map(CatalystBaseSkill::source_id),
            Some("frozenArmor")
        );
        assert_eq!(
            vitality.effect,
            CardEffect::Passive(PassiveEffect::Vitality {
                life_per_level: 20,
                life_percent_per_level: 3,
            })
        );

        let fcr = passive_by_key("passive:fcr");
        assert_eq!(
            fcr.evolves.map(CatalystBaseSkill::source_id),
            Some("iceBlast")
        );
        match fcr.effect {
            CardEffect::Passive(PassiveEffect::FasterCastRate {
                fcr_percent_per_level,
                cast_speed_ratio_level_one,
            }) => {
                assert_eq!(fcr_percent_per_level, 10);
                assert_eq!(cast_speed_ratio_level_one.numerator(), 65);
                assert_eq!(cast_speed_ratio_level_one.denominator(), 73);
            }
            other => panic!("unexpected FCR effect: {other:?}"),
        }

        let frw = passive_by_key("passive:frw");
        assert_eq!(frw.evolves.map(CatalystBaseSkill::source_id), Some("blaze"));
        match frw.effect {
            CardEffect::Passive(PassiveEffect::FasterRunWalk {
                frw_percent_per_level,
                effective_frw_percent_level_one,
            }) => {
                assert_eq!(frw_percent_per_level, 10);
                assert_eq!(effective_frw_percent_level_one, 9);
            }
            other => panic!("unexpected FRW effect: {other:?}"),
        }

        let replenish = passive_by_key("passive:replenish");
        assert_eq!(
            replenish.evolves.map(CatalystBaseSkill::source_id),
            Some("glacialSpike")
        );
        match replenish.effect {
            CardEffect::Passive(PassiveEffect::ReplenishLife {
                flat_life_per_second,
                max_life_share_per_second,
            }) => {
                assert_eq!(flat_life_per_second.numerator(), 1);
                assert_eq!(flat_life_per_second.denominator(), 2);
                assert_eq!(max_life_share_per_second.numerator(), 1);
                assert_eq!(max_life_share_per_second.denominator(), 500);
            }
            other => panic!("unexpected Replenish effect: {other:?}"),
        }

        let telekinesis = passive_by_key("passive:telekinesis");
        assert_eq!(telekinesis.evolves, None);
        assert_eq!(telekinesis.tree, Some(2));
        assert_eq!(telekinesis.element, Some(SkillElement::Lightning));
        match telekinesis.effect {
            CardEffect::Passive(PassiveEffect::Telekinesis {
                reach_base,
                exponent_numerator,
                exponent_denominator,
                level_one_reach_ratio,
            }) => {
                assert_eq!(reach_base.numerator(), 7);
                assert_eq!(reach_base.denominator(), 5);
                assert_eq!(exponent_numerator, 3);
                assert_eq!(exponent_denominator, 5);
                assert_eq!(
                    level_one_reach_ratio,
                    ComputedRatio::UnsupportedExact(
                        UnsupportedCardEffect::TelekinesisReachRequiresTranscendentalPower
                    )
                );
            }
            other => panic!("unexpected Telekinesis effect: {other:?}"),
        }

        let warmth = passive_by_key("passive:warmth");
        assert_eq!(
            warmth.evolves.map(CatalystBaseSkill::source_id),
            Some("fireBolt")
        );
        match warmth.effect {
            CardEffect::Passive(PassiveEffect::Warmth {
                diminishing_max_percent,
                d2_max_level,
                diminishing_percent_level_one,
                warmth_multiplier_level_one,
                cast_speed_multiplier_level_one,
            }) => {
                assert_eq!(diminishing_max_percent, 43);
                assert_eq!(d2_max_level, 5);
                assert_eq!(diminishing_percent_level_one, 18);
                assert_eq!(warmth_multiplier_level_one.numerator(), 59);
                assert_eq!(warmth_multiplier_level_one.denominator(), 50);
                assert_eq!(cast_speed_multiplier_level_one.numerator(), 50);
                assert_eq!(cast_speed_multiplier_level_one.denominator(), 59);
            }
            other => panic!("unexpected Warmth effect: {other:?}"),
        }

        for passive in pool
            .iter()
            .filter(|card| matches!(card.key, CardKey::Passive(_)))
        {
            match passive.application {
                CardApplication::Unsupported(
                    UnsupportedCardEffect::PassiveEffectApplicationNotImplemented { .. },
                ) => {}
                other => panic!("passive must be explicitly unsupported: {other:?}"),
            }
        }
    }
}

#[test]
fn skill_effects_match_source_formulas_and_explicitly_preserve_unsupported_cases() {
    // Fire opener: held Fire Bolt level 2.
    let fire_pool = level_two_pool(OpeningSkill::FireBolt);
    let fire_l2 = fire_pool[0];
    assert_eq!(fire_l2.level, 2);
    assert_eq!(fire_l2.application, CardApplication::FoundationDataOnly);
    assert_eq!(
        fire_l2.effect,
        CardEffect::ProjectileSkill(ProjectileSkillEffect {
            damage_per_projectile: 25,
            projectile_count: 1,
            recharge: RechargeEffect::ExactUnits(23_460),
            pierce_count: 0,
            chill_units: None,
            lifetime_units: 42_000,
            radius_units: 5,
            speed_units_per_second: 420,
            fan_half_angle_radians: None,
        })
    );

    // New level-1 Fire Bolt for the other openers.
    for opener in [OpeningSkill::ChargedBolt, OpeningSkill::IceBolt] {
        let card = level_two_pool(opener)
            .iter()
            .find(|card| card.key == CardKey::Skill(UpgradeSkillId::FireBolt))
            .copied()
            .unwrap();
        assert_eq!(card.level, 1);
        assert_eq!(
            card.application,
            CardApplication::Unsupported(
                UnsupportedCardEffect::MultiKnownSkillAcquisitionAndCastOrderNotModeled
            )
        );
        assert_eq!(
            card.effect,
            CardEffect::ProjectileSkill(ProjectileSkillEffect {
                damage_per_projectile: 21,
                projectile_count: 1,
                recharge: RechargeEffect::ExactUnits(25_500),
                pierce_count: 0,
                chill_units: None,
                lifetime_units: 42_000,
                radius_units: 5,
                speed_units_per_second: 420,
                fan_half_angle_radians: None,
            })
        );
    }

    // Ice opener: held Ice Bolt level 2.
    let ice_pool = level_two_pool(OpeningSkill::IceBolt);
    let ice_l2 = ice_pool[0];
    assert_eq!(ice_l2.level, 2);
    assert_eq!(ice_l2.application, CardApplication::FoundationDataOnly);
    assert_eq!(
        ice_l2.effect,
        CardEffect::ProjectileSkill(ProjectileSkillEffect {
            damage_per_projectile: 21,
            projectile_count: 1,
            recharge: RechargeEffect::ExactUnits(33_480),
            pierce_count: 1,
            chill_units: Some(36_000),
            lifetime_units: 42_000,
            radius_units: 5,
            speed_units_per_second: 320,
            fan_half_angle_radians: None,
        })
    );
    let ice_l1 = fire_pool
        .iter()
        .find(|card| card.key == CardKey::Skill(UpgradeSkillId::IceBolt))
        .copied()
        .unwrap();
    assert_eq!(
        ice_l1.effect,
        CardEffect::ProjectileSkill(ProjectileSkillEffect {
            damage_per_projectile: 18,
            projectile_count: 1,
            recharge: RechargeEffect::ExactUnits(36_000),
            pierce_count: 1,
            chill_units: Some(36_000),
            lifetime_units: 42_000,
            radius_units: 5,
            speed_units_per_second: 320,
            fan_half_angle_radians: None,
        })
    );

    // Charged opener: held Charged Bolt level 2 has exact damage/count/lifetime/speed and
    // explicitly unsupported non-integral recharge formula evidence.
    let charged_pool = level_two_pool(OpeningSkill::ChargedBolt);
    let charged_l2 = charged_pool[0];
    assert_eq!(charged_l2.level, 2);
    assert_eq!(
        charged_l2.application,
        CardApplication::Unsupported(
            UnsupportedCardEffect::ChargedBoltLevelTwoRechargeNotExactIntegerTimeUnits
        )
    );
    match charged_l2.effect {
        CardEffect::ProjectileSkill(ProjectileSkillEffect {
            damage_per_projectile,
            projectile_count,
            recharge,
            pierce_count,
            chill_units,
            lifetime_units,
            radius_units,
            speed_units_per_second,
            fan_half_angle_radians,
        }) => {
            assert_eq!(damage_per_projectile, 12);
            assert_eq!(projectile_count, 7); // 5 -> 7 sparks
            assert_eq!(pierce_count, 0);
            assert_eq!(chill_units, None);
            assert_eq!(lifetime_units, 82_320);
            assert_eq!(radius_units, 4);
            assert_eq!(speed_units_per_second, 252);
            assert_eq!(fan_half_angle_radians, Some(ExactRatio::new(3, 5)));
            match recharge {
                RechargeEffect::UnsupportedExactFormula(formula) => {
                    assert_eq!(formula.level_one_base_seconds.numerator(), 34);
                    assert_eq!(formula.level_one_base_seconds.denominator(), 25);
                    assert_eq!(formula.maxed_over_base_ratio.numerator(), 3_404_825_447);
                    assert_eq!(formula.maxed_over_base_ratio.denominator(), 7_812_500_000);
                    assert_eq!(formula.root_degree, 7);
                    assert_eq!(
                        formula.reason,
                        UnsupportedCardEffect::ChargedBoltLevelTwoRechargeNotExactIntegerTimeUnits
                    );
                }
                other => {
                    panic!("Charged Bolt L2 recharge must stay explicitly unsupported: {other:?}")
                }
            }
        }
        other => panic!("unexpected Charged Bolt effect: {other:?}"),
    }
    let charged_l1 = fire_pool
        .iter()
        .find(|card| card.key == CardKey::Skill(UpgradeSkillId::ChargedBolt))
        .copied()
        .unwrap();
    assert_eq!(
        charged_l1.effect,
        CardEffect::ProjectileSkill(ProjectileSkillEffect {
            damage_per_projectile: 11,
            projectile_count: 5,
            recharge: RechargeEffect::ExactUnits(40_800),
            pierce_count: 0,
            chill_units: None,
            lifetime_units: 82_320,
            radius_units: 4,
            speed_units_per_second: 252,
            fan_half_angle_radians: Some(ExactRatio::new(3, 5)),
        })
    );

    // Frozen Armor is never discarded despite the missing frozen-attacker mechanic; its grounded
    // source parameters and explicit unsupported application are present in every pool variant.
    for opener in OPENING_VARIANTS {
        let card = level_two_pool(opener)[3];
        assert_eq!(card.key.canonical(), "skill:frozenArmor");
        assert_eq!(
            card.application,
            CardApplication::Unsupported(
                UnsupportedCardEffect::FrozenArmorAttackerFreezeAndMissMechanicNotImplemented
            )
        );
        match card.effect {
            CardEffect::FrozenArmor(FrozenArmorEffect {
                duration_units,
                cooldown_units,
                freeze_units,
                miss_chance,
            }) => {
                assert_eq!(duration_units, 270_000);
                assert_eq!(cooldown_units, 390_000);
                assert_eq!(freeze_units, 43_200);
                assert_eq!(miss_chance.numerator(), 1);
                assert_eq!(miss_chance.denominator(), 25);
            }
            other => panic!("unexpected Frozen Armor effect: {other:?}"),
        }
        assert_eq!(card.tree, Some(3));
        assert_eq!(card.element, Some(SkillElement::Cold));
        assert_eq!(card.max_level, 8);
    }
}

#[test]
fn charged_bolt_fan_is_exact_foundation_metadata_and_not_applied() {
    // Source `CHARGED_BOLT_FAN = 0.6` (`/src/game/classes/sorceress.ts` line 697, cast fan lines
    // 1569-1577) is preserved as the exact half-angle `3/5` radians on Charged Bolt cards only.
    // It is foundation metadata: application remains explicitly unsupported and no cast/fan RNG
    // is performed here.
    for opener in OPENING_VARIANTS {
        let pool = level_two_pool(opener);
        let mut charged_cards = 0usize;
        for card in pool {
            let CardEffect::ProjectileSkill(effect) = card.effect else {
                continue;
            };
            match card.key {
                CardKey::Skill(UpgradeSkillId::ChargedBolt) => {
                    charged_cards += 1;
                    assert_eq!(
                        card.application,
                        if card.level == 2 {
                            CardApplication::Unsupported(
                                UnsupportedCardEffect::ChargedBoltLevelTwoRechargeNotExactIntegerTimeUnits
                            )
                        } else {
                            CardApplication::Unsupported(
                                UnsupportedCardEffect::MultiKnownSkillAcquisitionAndCastOrderNotModeled
                            )
                        },
                        "Charged Bolt card must remain unsupported/foundation metadata"
                    );
                    let fan = effect
                        .fan_half_angle_radians
                        .expect("Charged Bolt carries source CHARGED_BOLT_FAN");
                    assert_eq!(fan, ExactRatio::new(3, 5));
                    assert_eq!(fan.numerator(), 3);
                    assert_eq!(fan.denominator(), 5);
                    let fan_source = card
                        .provenance
                        .sources
                        .iter()
                        .find(|source| source.symbol.contains("CHARGED_BOLT_FAN"))
                        .expect("fan source citation present in card provenance");
                    assert_eq!(fan_source.module, "/src/game/classes/sorceress.ts");
                    assert!(fan_source.expression.contains("0.6"));
                    assert!(fan_source.expression.contains("3/5"));
                    assert_eq!(card.provenance.reference, REFERENCE_PIN);
                }
                CardKey::Skill(UpgradeSkillId::FireBolt | UpgradeSkillId::IceBolt) => {
                    assert_eq!(
                        effect.fan_half_angle_radians, None,
                        "Fire/Ice Bolt must not inherit a fan half-angle"
                    );
                }
                CardKey::Passive(_) | CardKey::Skill(UpgradeSkillId::FrozenArmor) => {
                    panic!("non-projectile card carried ProjectileSkillEffect")
                }
            }
        }
        assert_eq!(
            charged_cards, 1,
            "exactly one Charged Bolt card per opening pool variant"
        );
    }
    // The fan is metadata only: it adds no roll or choice RNG consumption.
    assert_eq!(LEVEL_UP_ROLL_COUNT, 3);
    assert_eq!(CARD_CHOICE_RNG_DRAW_COUNT, 0);
    for opener in OPENING_VARIANTS {
        let zero_draws = [RawDraw::ZERO; 10];
        let outcome = roll_level_two_cards(opener, RollInputs::new(&zero_draws, None)).unwrap();
        assert_eq!(outcome.draw_count, 10);
        assert_eq!(outcome.draws.len(), 10);
    }
}

#[test]
fn fixed_raw_draws_produce_expected_ordered_three_and_record_draw_metadata() {
    // Raw draws are deliberately ordered so the weight-4 Warmth and weight-2 held upgrade
    // outrank the highest weight-1 draw, proving weights are applied rather than raw order.
    let raws: [u32; 10] = [100, 200, 300, 400, 500, 600, 700, 800, 900, 1000];
    let draws = fixed_draws(&raws);
    let seed = RunSeed::new(0x1234_5678);

    for opener in OPENING_VARIANTS {
        let outcome = roll_level_two_cards(opener, RollInputs::new(&draws, Some(seed))).unwrap();
        assert_eq!(outcome.draw_count, 10);
        assert_eq!(outcome.draws.len(), 10);
        assert_eq!(outcome.offered.len(), 3);
        assert_eq!(outcome.ranked.len(), 10);
        assert_eq!(
            outcome.draw_purpose,
            RollDrawPurpose::LevelUpWeightedShuffleKey
        );
        assert_eq!(outcome.caller_run_seed, Some(seed));
        assert_eq!(outcome.rule_provenance, WEIGHTED_SHUFFLE_RULE);

        let held_key = held_upgrade_key(opener).canonical();
        let (expected_keys, expected_indices): (Vec<&str>, Vec<usize>) =
            if opener == OpeningSkill::FireBolt {
                (
                    vec!["passive:warmth", held_key, "passive:telekinesis"],
                    vec![9, 0, 8],
                )
            } else {
                (
                    vec![held_key, "passive:warmth", "passive:telekinesis"],
                    vec![0, 9, 8],
                )
            };
        assert_eq!(
            outcome
                .offered
                .iter()
                .map(|offer| offer.card_key.canonical())
                .collect::<Vec<_>>(),
            expected_keys
        );
        assert_eq!(
            outcome
                .offered
                .iter()
                .map(|offer| offer.pool_index)
                .collect::<Vec<_>>(),
            expected_indices
        );
        assert_eq!(
            outcome
                .offered
                .iter()
                .map(|offer| offer.rank)
                .collect::<Vec<_>>(),
            vec![0, 1, 2]
        );

        // Every recorded draw is in pool evaluation order with its exact identity/weight/purpose.
        let pool = level_two_pool(opener);
        for (index, draw) in outcome.draws.iter().enumerate() {
            assert_eq!(draw.purpose, RollDrawPurpose::LevelUpWeightedShuffleKey);
            assert_eq!(draw.pool_index, index);
            assert_eq!(draw.card_key, pool[index].key);
            assert_eq!(draw.weight, pool[index].weight);
            assert_eq!(draw.raw, draws[index]);
            assert_eq!(
                draw.sort_score,
                weighted_sort_score(draw.raw, draw.weight).unwrap()
            );
        }
        assert_eq!(
            outcome.draws[9].weight.get(),
            if opener == OpeningSkill::FireBolt {
                4
            } else {
                1
            }
        );
        assert_eq!(
            outcome.draws[0].sort_score,
            weighted_sort_score(RawDraw::from_raw(100), OfferWeight::TWO).unwrap()
        );

        // No duplicate identities in the offer.
        let mut offer_keys: Vec<&str> = outcome
            .offered
            .iter()
            .map(|offer| offer.card_key.canonical())
            .collect();
        offer_keys.sort_unstable();
        offer_keys.dedup();
        assert_eq!(offer_keys.len(), 3);
    }
}

/// Pinned source-side float-key ordering for the frozen weighted-tie divergence fixture.
///
/// This is a literal fixture carrying pinned source-key evidence for `/src/game/upgrades.ts`
/// `shuffle(list, weight)` (lines 1801-1804, deterministic fdlibm `SimMath.pow`). No JavaScript
/// and no floating-point `pow` runs in this test or in authority; `source_fp_order` is the
/// pinned source-side literal, while `d2rust_exact_real_order` is what the exact-real integer
/// policy in `roll` produces from the same raw draws.
struct SourceFpOrderFixture {
    /// Fire pool weights `[2,1,1,1,1,1,1,1,1,4]` candidate raw draws.
    raw_draws: [u32; 10],
    /// Pinned source `SimMath.pow(raw / 2^32, 1 / weight)` key decimal literals for pool
    /// indices 0, 3 and 9 (recorded source-key evidence, not computed here).
    source_fp_keys: [(usize, &'static str); 3],
    /// Stable descending source float order for indices 0, 3 and 9.
    source_fp_order: [usize; 3],
    source_fp_key_order: [&'static str; 3],
    /// Deliberate D2Rust exact-real integer policy order for the same draws.
    d2rust_exact_real_order: [usize; 3],
    d2rust_exact_real_key_order: [&'static str; 3],
}

const WEIGHTED_TIE_DIVERGENCE_FIXTURE: SourceFpOrderFixture = SourceFpOrderFixture {
    raw_draws: [65536, 0, 0, 16_777_216, 0, 0, 0, 0, 0, 1],
    source_fp_keys: [
        (0, "0.003906250000000001"),
        (3, "0.00390625"),
        (9, "0.003906250000000001"),
    ],
    source_fp_order: [0, 9, 3],
    source_fp_key_order: ["skill:fireBolt", "passive:warmth", "skill:frozenArmor"],
    d2rust_exact_real_order: [0, 3, 9],
    d2rust_exact_real_key_order: ["skill:fireBolt", "skill:frozenArmor", "passive:warmth"],
};

#[test]
fn exact_real_ties_use_deliberate_d2rust_policy_order_not_source_fp_order() {
    // Exact-real score at 2^96 across all three supported weights:
    //   weight 1 raw = 2^24 (index 3, Frozen Armor), weight 2 raw = 2^16 (index 0, Fire Bolt
    //   L2), weight 4 raw = 1 (index 9, Warmth). Other draws are zero (score 0).
    // The pinned source's fdlibm f64 keys split this exact tie (0.003906250000000001 for
    // indices 0 and 9 versus 0.00390625 for index 3), so the source's stable descending sort
    // yields [0, 9, 3]. D2Rust's deliberate exact-real integer policy keeps the tie exact and
    // breaks it by original pool order, yielding [0, 3, 9]. This is an expected numeric-policy
    // exception under docs/DETERMINISM.md, not a legacy bug fix and not a legacy JS replay
    // compatibility claim.
    let fixture = &WEIGHTED_TIE_DIVERGENCE_FIXTURE;
    let pool = level_two_pool(OpeningSkill::FireBolt);
    assert_eq!(pool[0].weight.get(), 2);
    assert_eq!(pool[3].weight.get(), 1);
    assert_eq!(pool[9].weight.get(), 4);
    assert_eq!(pool[0].key.canonical(), "skill:fireBolt");
    assert_eq!(pool[3].key.canonical(), "skill:frozenArmor");
    assert_eq!(pool[9].key.canonical(), "passive:warmth");

    // The pinned source-key evidence splits the exact tie and is consistent with the pool ids.
    let source_key_0 = fixture.source_fp_keys[0];
    let source_key_3 = fixture.source_fp_keys[1];
    let source_key_9 = fixture.source_fp_keys[2];
    assert_eq!(source_key_0.0, 0);
    assert_eq!(source_key_3.0, 3);
    assert_eq!(source_key_9.0, 9);
    assert_eq!(source_key_0.1, "0.003906250000000001");
    assert_eq!(source_key_3.1, "0.00390625");
    assert_eq!(source_key_9.1, "0.003906250000000001");
    assert_eq!(source_key_0.1, source_key_9.1);
    assert_ne!(source_key_0.1, source_key_3.1);
    assert_eq!(fixture.source_fp_order, [0, 9, 3]);
    let source_keys_in_source_order: [&str; 3] = fixture.source_fp_order.map(|index| {
        fixture
            .source_fp_keys
            .iter()
            .find(|(candidate, _)| *candidate == index)
            .unwrap()
            .1
    });
    assert_eq!(
        source_keys_in_source_order,
        ["0.003906250000000001", "0.003906250000000001", "0.00390625"]
    );
    assert_eq!(
        fixture
            .source_fp_order
            .map(|index| pool[index].key.canonical()),
        fixture.source_fp_key_order
    );
    assert_ne!(
        fixture.source_fp_order, fixture.d2rust_exact_real_order,
        "source float-key order and D2Rust exact-real policy intentionally diverge on this tie"
    );

    let draws = fixed_draws(&fixture.raw_draws);
    let outcome = roll_level_two_cards(
        OpeningSkill::FireBolt,
        RollInputs::new(&draws, Some(RunSeed::new(1))),
    )
    .unwrap();
    // All three exact scores truly tie at 2^96 under exact integer arithmetic.
    for index in [0usize, 3, 9] {
        assert_eq!(
            outcome
                .draws
                .iter()
                .find(|draw| draw.pool_index == index)
                .unwrap()
                .sort_score,
            1u128 << 96
        );
    }
    // Deliberate D2Rust order: original pool order among exact-real ties.
    assert_eq!(
        outcome
            .offered
            .iter()
            .map(|offer| offer.pool_index)
            .collect::<Vec<_>>(),
        fixture.d2rust_exact_real_order.to_vec()
    );
    assert_eq!(
        outcome
            .offered
            .iter()
            .map(|offer| offer.card_key.canonical())
            .collect::<Vec<_>>(),
        fixture.d2rust_exact_real_key_order.to_vec()
    );
    // Explicitly evaluated mismatch against the pinned source float order.
    assert_ne!(
        outcome
            .offered
            .iter()
            .map(|offer| offer.pool_index)
            .collect::<Vec<_>>(),
        fixture.source_fp_order.to_vec()
    );
    assert_eq!(outcome.draw_count, 10);
    assert_eq!(outcome.rule_provenance, WEIGHTED_SHUFFLE_RULE);
    // The exported provenance records this as a deliberate D2Rust numeric policy, not source
    // fdlibm float-key emulation.
    assert!(WEIGHTED_SHUFFLE_RULE.sources.iter().any(|source| {
        source.symbol == "SimMath.pow"
            && source.expression.contains("deliberate numeric policy")
            && source.expression.contains("[0,9,3]")
            && source.expression.contains("[0,3,9]")
    }));
}

#[test]
fn all_zero_draws_are_true_ties_and_preserve_original_pool_order() {
    // All-zero draws are all true ties at zero; stable exact-real sort preserves the first three
    // pool slots for every opener variant.
    let zero_draws = [RawDraw::ZERO; 10];
    for opener in OPENING_VARIANTS {
        let outcome = roll_level_two_cards(opener, RollInputs::new(&zero_draws, None)).unwrap();
        assert_eq!(
            outcome
                .offered
                .iter()
                .map(|offer| offer.pool_index)
                .collect::<Vec<_>>(),
            vec![0, 1, 2]
        );
        assert!(outcome.offered.iter().all(|offer| offer.rank < 3));
    }
}

#[test]
fn bad_weights_raw_bounds_duplicates_and_draw_count_fail_typed() {
    // Weight validation accepts only source-supported weights {1, 2, 4}.
    assert_eq!(OfferWeight::try_new(1), Ok(OfferWeight::ONE));
    assert_eq!(OfferWeight::try_new(2), Ok(OfferWeight::TWO));
    assert_eq!(OfferWeight::try_new(4), Ok(OfferWeight::FOUR));
    assert_eq!(MAX_OFFER_WEIGHT, 4);
    for invalid in [0u8, 3, 5, 255] {
        assert_eq!(
            OfferWeight::try_new(invalid),
            Err(RollError::InvalidOfferWeight(invalid))
        );
    }

    // Raw draw canonical u32 bounds.
    assert_eq!(
        RawDraw::try_from_i128(-1),
        Err(RollError::RawOutOfBounds(-1))
    );
    let over = u64::from(u32::MAX) + 1;
    assert_eq!(
        RawDraw::try_from_u64(over),
        Err(RollError::RawOutOfBounds(over as i128))
    );
    assert_eq!(RawDraw::try_from_i128(u32::MAX as i128), Ok(RawDraw::MAX));

    // Boundary weight/raw scores fit exactly in u128 with no overflow.
    assert_eq!(
        weighted_sort_score(RawDraw::MAX, OfferWeight::ONE),
        Ok((u64::from(u32::MAX) as u128)
            * (u64::from(u32::MAX) as u128)
            * (u64::from(u32::MAX) as u128)
            * (u64::from(u32::MAX) as u128))
    );
    assert_eq!(
        weighted_sort_score(RawDraw::MAX, OfferWeight::TWO),
        Ok(u128::from(u32::MAX).pow(2) << 64)
    );
    assert_eq!(
        weighted_sort_score(RawDraw::MAX, OfferWeight::FOUR),
        Ok(u128::from(u32::MAX) << 96)
    );
    assert!(weighted_sort_score(RawDraw::MAX, OfferWeight::ONE).unwrap() < u128::MAX);
    assert!(weighted_sort_score(RawDraw::MAX, OfferWeight::TWO).unwrap() < u128::MAX);
    assert!(weighted_sort_score(RawDraw::MAX, OfferWeight::FOUR).unwrap() < u128::MAX);

    // Empty pool.
    assert_eq!(
        roll_cards(&[], RollInputs::new(&[], None)),
        Err(RollError::EmptyPool)
    );

    // Exact draw length is required (10 for the preserved level-2 pool).
    let pool = level_two_pool(OpeningSkill::FireBolt);
    let nine = [RawDraw::ZERO; 9];
    assert_eq!(
        roll_cards(pool, RollInputs::new(&nine, None)),
        Err(RollError::DrawCountMismatch {
            expected: 10,
            provided: 9
        })
    );
    let eleven = [RawDraw::ZERO; 11];
    assert_eq!(
        roll_cards(pool, RollInputs::new(&eleven, None)),
        Err(RollError::DrawCountMismatch {
            expected: 10,
            provided: 11
        })
    );

    // Pool with fewer than the offer count cannot produce a full offer; no sink-card fallback is
    // implemented by this foundation.
    let two = &pool[..2];
    let two_draws = [RawDraw::ZERO; 2];
    assert_eq!(
        roll_cards(two, RollInputs::new(&two_draws, None)),
        Err(RollError::InsufficientPool {
            available: 2,
            required: 3
        })
    );

    // Duplicate card key is invalid.
    let mut duplicated: Vec<UpgradeCard> = pool.to_vec();
    duplicated.push(pool[0]);
    assert_eq!(duplicated.len(), 11);
    let eleven_draws = [RawDraw::ZERO; 11];
    let duplicated_before = duplicated.clone();
    assert_eq!(
        roll_cards(&duplicated, RollInputs::new(&eleven_draws, None)),
        Err(RollError::DuplicateCardKey(pool[0].key))
    );
    assert_eq!(duplicated, duplicated_before);
}

#[test]
fn roll_is_pure_records_caller_seed_without_reading_seed_or_clock_and_never_mutates_input() {
    let pool: Vec<UpgradeCard> = level_two_pool(OpeningSkill::FireBolt).to_vec();
    let pool_before = pool.clone();
    let raws: Vec<u32> = (0..10).map(|i| 17 + i * 1_000_003).collect();
    let draws = fixed_draws(&raws);
    let seed_a = Some(RunSeed::new(0xdead_beef));
    let seed_b = Some(RunSeed::new(0x0bad_f00d));

    let first = roll_cards(&pool, RollInputs::new(&draws, seed_a)).unwrap();
    let second = roll_cards(&pool, RollInputs::new(&draws, seed_a)).unwrap();
    assert_eq!(first, second, "pure roll is deterministic");
    assert_eq!(
        pool, pool_before,
        "input pool must not be mutated or reordered"
    );

    // Same raw draws with a different recorded caller seed produce the same offered cards and
    // draws; only the echoed seed metadata changes.
    let other_seed = roll_cards(&pool, RollInputs::new(&draws, seed_b)).unwrap();
    assert_eq!(other_seed.offered, first.offered);
    assert_eq!(other_seed.ranked, first.ranked);
    assert_eq!(other_seed.draws, first.draws);
    assert_eq!(other_seed.draw_count, first.draw_count);
    assert_eq!(other_seed.caller_run_seed, seed_b);
    assert_ne!(other_seed.caller_run_seed, first.caller_run_seed);

    // No seed is recorded as None unchanged.
    let no_seed = roll_cards(&pool, RollInputs::new(&draws, None)).unwrap();
    assert_eq!(no_seed.caller_run_seed, None);
    assert_eq!(no_seed.offered, first.offered);
    assert_eq!(CARD_CHOICE_RNG_DRAW_COUNT, 0);
    assert_eq!(LEVEL_UP_ROLL_COUNT, 3);
}

#[test]
fn exported_provenance_pins_build_commit_sha_and_sources_for_every_rule_and_card() {
    assert_eq!(REFERENCE_PIN.product, "D2 Survivors");
    assert_eq!(REFERENCE_PIN.build, "20261224.1");
    assert_eq!(REFERENCE_PIN.commit, "b9cdbd537");
    assert_eq!(REFERENCE_PIN.kit_id, "20261224.1-b9cdbd537-2cb7169d4143");
    assert_eq!(
        REFERENCE_PIN.kit_sha256,
        "2cb7169d4143b226bd4b7f2990aecbb0a39fbad4cf5343d2d342413217ac7b98"
    );
    assert_eq!(
        REFERENCE_PIN.replay_kit_archive,
        "replay-kit/modules.json.gz"
    );
    assert_eq!(
        REFERENCE_PIN.replay_kit_modules_sha256,
        "b317035255d16a886050fce964310a0ff930fe4efed8d4fea0e7f31f2c708d4f"
    );

    for rule in [
        &POOL_ORDER_RULE,
        &OFFER_WEIGHT_RULE,
        &WEIGHTED_SHUFFLE_RULE,
        &CARD_CHOICE_NO_RNG_RULE,
    ] {
        assert!(!rule.rule_id.is_empty());
        assert_eq!(rule.reference, REFERENCE_PIN);
        assert!(!rule.sources.is_empty());
        assert!(
            rule.sources
                .iter()
                .all(|source| source.module.starts_with("/src/game/")
                    && !source.symbol.is_empty()
                    && !source.expression.is_empty())
        );
    }
    assert_eq!(POOL_ORDER_RULE.rule_id, "normal.level2.pool.order");
    assert_eq!(OFFER_WEIGHT_RULE.rule_id, "normal.level2.pool.offer_weight");
    assert_eq!(
        WEIGHTED_SHUFFLE_RULE.rule_id,
        "normal.level2.roll.weighted_shuffle"
    );

    let mut seen_rule_ids = Vec::new();
    for opener in OPENING_VARIANTS {
        for card in level_two_pool(opener) {
            assert_eq!(card.provenance.reference, REFERENCE_PIN);
            assert!(card.provenance.rule_id.starts_with("normal.level2.card."));
            assert!(!card.provenance.sources.is_empty());
            if !seen_rule_ids.contains(&card.provenance.rule_id) {
                seen_rule_ids.push(card.provenance.rule_id);
            }
        }
    }
    // 3 skills x 2 levels + Frozen Armor level 1 + 6 passives = 13 distinct card rules.
    assert_eq!(seen_rule_ids.len(), 13);
}

#[test]
fn canonical_gameplay_raw_stream_feeds_the_pure_roll_without_hidden_rng() {
    // The pure roll never owns a generator: this caller draws the canonical mulberry32 u32 raw
    // stream externally, one draw per pool card in pool order, and passes those exact values in.
    let seed = 0x1234_5678u32;
    let mut rng = SimRandom::new(seed);
    let mut draws = Vec::new();
    for _ in 0..10 {
        draws.push(RawDraw::from_raw(rng.next_raw().unwrap()));
    }
    assert_eq!(rng.draw_count(), 10);
    assert_eq!(
        draws.iter().map(|draw| draw.get()).collect::<Vec<u32>>(),
        vec![
            455_919_406,
            4_042_750_857,
            4_036_713_555,
            1_004_527_575,
            3_885_174_651,
            3_342_903_291,
            1_200_158_424,
            1_464_636_653,
            858_599_751,
            1_533_772_857,
        ]
    );

    let outcome = roll_level_two_cards(
        OpeningSkill::FireBolt,
        RollInputs::new(&draws, Some(RunSeed::new(seed))),
    )
    .unwrap();
    assert_eq!(outcome.draw_count, 10);
    assert_eq!(
        outcome
            .draws
            .iter()
            .map(|record| record.raw)
            .collect::<Vec<_>>(),
        draws
    );
    assert_eq!(
        outcome
            .offered
            .iter()
            .map(|offer| offer.card_key.canonical())
            .collect::<Vec<_>>(),
        vec!["skill:iceBolt", "skill:chargedBolt", "passive:vitality"]
    );
    assert_eq!(outcome.caller_run_seed, Some(RunSeed::new(seed)));
}
