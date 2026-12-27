//! Source-backed Sorceress opening-skill cast tests.
//!
//! Integration uses the registered public simulation API with the embedded real verified
//! Sorceress opening/skills and mana manifest (content hash
//! `f189192d17d6aff5661216117fee023bf3e364be2a944d1c582cb9fe41ba1738`).

use d2s_content::ContentManifest;
use d2s_model::geometry::{Turn, WorldCoord, WorldPoint};
use serde_json::{Value, json};

use d2s_sim::cooldown::Cooldown;
use d2s_sim::ids::{FoeId, MAX_SAFE_INTEGER, Tick};
use d2s_sim::projectiles::{
    JitterSpec, ProjectileError, ProjectileStore, ProjectileUpdateContext, step_projectiles,
};
use d2s_sim::rng::{RngError, RngStreams, SimRandom, StreamId};
use d2s_sim::skill_casts::*;

const REAL_SORCERESS_OPENING_MANIFEST: &str = r#"{"content_hash":"f189192d17d6aff5661216117fee023bf3e364be2a944d1c582cb9fe41ba1738","records":[{"data":{"class_id":"sorceress","globe_behavior":"stays_full","mana_at_level_1":35,"mana_per_energy_past_start":2,"mana_per_level":2,"regular_cast_mana_cost":0,"starting_energy":35},"id":"sorceress.initial_mana","record_hash":"e6c699c80a98704dad593161ec97653db4155d8056401d429a63f4f202c5a7c7","source_refs":["wiki.attributes","wiki.stats"],"type":"class.initial_mana"},{"data":{"cast_requires_target":true,"class_id":"sorceress","collision_rule":"less_or_equal_sum_radii","skills":[{"cast_rng":{"kind":"none"},"damage_per_projectile_at_level_1":21,"element":"fire","lifetime_seconds":{"decimal":"1.4","evidence":"source_literal","source_double_matches_shortest_decimal":true},"max_level":8,"name":"Fire Bolt","pierce_count":0,"projectile_count_at_level_1":1,"radius_units":5,"recharge_seconds":{"decimal":"0.85","evidence":"wiki_level_row","source_double_matches_shortest_decimal":true},"required_level":1,"skill":"fire_bolt","speed_units_per_second":420,"tree":"fire"},{"cast_rng":{"fan_draws_at_level_1":5,"fan_draws_per_spark":1,"fan_half_angle_radians":{"decimal":"0.6","evidence":"source_literal","source_double_matches_shortest_decimal":true},"flight_approx_ticks_between_draws_at_30hz":3,"flight_draws_per_live_spark":1,"flight_initial_draws_same_tick_at_level_1":5,"flight_timer_reset_seconds":{"decimal":"0.08","evidence":"source_literal","source_double_matches_shortest_decimal":true},"flight_veer_half_angle_radians":{"decimal":"0.5","evidence":"source_literal","source_double_matches_shortest_decimal":true},"kind":"charged_bolt_fan_and_jitter","stream":"sim.world"},"damage_per_projectile_at_level_1":11,"element":"lightning","lifetime_seconds":{"decimal":"2.744","evidence":"source_ratio_expression","source_double_matches_shortest_decimal":false},"max_level":8,"name":"Charged Bolt","pierce_count":0,"projectile_count_at_level_1":5,"radius_units":4,"recharge_seconds":{"decimal":"1.36","evidence":"wiki_level_row","source_double_matches_shortest_decimal":false},"required_level":1,"skill":"charged_bolt","speed_units_per_second":252,"tree":"lightning"},{"cast_rng":{"kind":"none"},"chill_seconds":{"decimal":"1.2","evidence":"source_literal","source_double_matches_shortest_decimal":true},"damage_per_projectile_at_level_1":18,"element":"cold","lifetime_seconds":{"decimal":"1.4","evidence":"source_literal","source_double_matches_shortest_decimal":true},"max_level":8,"name":"Ice Bolt","pierce_count":1,"projectile_count_at_level_1":1,"radius_units":5,"recharge_seconds":{"decimal":"1.2","evidence":"wiki_level_row","source_double_matches_shortest_decimal":true},"required_level":1,"skill":"ice_bolt","speed_units_per_second":320,"tree":"cold"}],"target_range_comparison":"strictly_less_than","target_range_units":450},"id":"sorceress.opening_skills","record_hash":"68b7d0b973b28b521318ea1e61f948ed27c649f56d45111dce2df789cb85d6f1","source_refs":["wiki.charged-bolt","wiki.fire-bolt","wiki.ice-bolt","wiki.sorceress-skills"],"type":"class.opening_skills"}],"reference":{"build":"20261224.1","commit":"b9cdbd537","kit_id":"20261224.1-b9cdbd537-2cb7169d4143","kit_sha256":"2cb7169d4143b226bd4b7f2990aecbb0a39fbad4cf5343d2d342413217ac7b98","product":"D2 Survivors"},"schema":"d2rust.content/1","sources":[{"build":{"commit":"b9cdbd537","game_build":"20261224.1","match":true,"namespace":"game_build","version":"20261224.1"},"build_match":true,"bytes":84299,"id":"wiki.attributes","kind":"wiki-html","sha256":"363331ae49aa848e967d9ed50fd3657a1e1237ab51386beb88527e66dfffc9db","uri":"d2-survivors-web/extracted/desktop/dist/web/wiki/attributes/index.html"},{"build":{"commit":"b9cdbd537","game_build":"20261224.1","match":true,"namespace":"game_build","version":"20261224.1"},"build_match":true,"bytes":74256,"id":"wiki.charged-bolt","kind":"wiki-html","sha256":"b5d066c7d6014c2a14d4a793a9d84f1fb284ed7ee92c1dc55b1c2ba2c7887c56","uri":"d2-survivors-web/extracted/desktop/dist/web/wiki/skills/sorceress/charged-bolt/index.html"},{"build":{"commit":"b9cdbd537","game_build":"20261224.1","match":true,"namespace":"game_build","version":"20261224.1"},"build_match":true,"bytes":73861,"id":"wiki.fire-bolt","kind":"wiki-html","sha256":"f56142a511c86c0f4938cc73513efbc31eb19adbdb09462528a11a6ba055b4b2","uri":"d2-survivors-web/extracted/desktop/dist/web/wiki/skills/sorceress/fire-bolt/index.html"},{"build":{"commit":"b9cdbd537","game_build":"20261224.1","match":true,"namespace":"game_build","version":"20261224.1"},"build_match":true,"bytes":74704,"id":"wiki.ice-bolt","kind":"wiki-html","sha256":"4597d7d281abf1712ec1f96b69a57e6048604bb89621736ed328a135f0584c4e","uri":"d2-survivors-web/extracted/desktop/dist/web/wiki/skills/sorceress/ice-bolt/index.html"},{"build":{"commit":"b9cdbd537","game_build":"20261224.1","match":true,"namespace":"game_build","version":"20261224.1"},"build_match":true,"bytes":93743,"id":"wiki.sorceress-skills","kind":"wiki-html","sha256":"038cf72c722a912d8fcf8e281af5e1502d65fad8ab91bc8b4b1e6a65beec18a3","uri":"d2-survivors-web/extracted/desktop/dist/web/wiki/skills/sorceress/index.html"},{"build":{"commit":"b9cdbd537","game_build":"20261224.1","match":true,"namespace":"game_build","version":"20261224.1"},"build_match":true,"bytes":107229,"id":"wiki.stats","kind":"wiki-html","sha256":"d2c3ce31091471ff9f71d36423d8eb79ba7f945b06faae0192d24c1007d4c332","uri":"d2-survivors-web/extracted/desktop/dist/web/wiki/stats/index.html"}]}"#;

fn manifest() -> ContentManifest {
    ContentManifest::parse_json(REAL_SORCERESS_OPENING_MANIFEST)
        .expect("embedded real manifest parses")
}

fn rules() -> SkillRules {
    SkillRules::from_manifest(&manifest()).expect("verified opening rules convert")
}

fn rng(seed: u32) -> RngStreams {
    RngStreams::new(seed).expect("fresh rng streams")
}

fn rng_near_gameplay_limit(rng: RngStreams) -> RngStreams {
    let mut value = serde_json::to_value(rng).expect("serializable RNG");
    value["gameplay"]["draws"] = json!(MAX_SAFE_INTEGER - 2);
    serde_json::from_value(value).expect("public RNG boundary accepts near-limit snapshot")
}

fn point_units(x: i32, y: i32) -> WorldPoint {
    WorldPoint::from_units(x, y).expect("unit point")
}

fn coord_units(units: i32) -> WorldCoord {
    WorldCoord::from_units(units).expect("unit coord")
}

fn foe(raw: u32) -> FoeId {
    FoeId::new(raw)
}

fn target_at(raw_id: u32, x: i32, y: i32) -> TargetActor {
    TargetActor::new(foe(raw_id), point_units(x, y), coord_units(11))
}

fn known_only(kind: SkillKind) -> SkillCastState {
    let mut known = [false; 3];
    known[kind.index()] = true;
    SkillCastState::new(known)
}

fn assert_json_integer_only(value: &Value) {
    match value {
        Value::Number(number) => {
            assert!(number.is_i64() || number.is_u64());
            assert!(!number.is_f64());
        }
        Value::Object(map) => map.values().for_each(assert_json_integer_only),
        Value::Array(items) => items.iter().for_each(assert_json_integer_only),
        _ => {}
    }
}

#[test]
fn rules_come_from_verified_content_records_with_exact_conversions() {
    let manifest = manifest();
    assert_eq!(
        manifest.content_hash().as_str(),
        "f189192d17d6aff5661216117fee023bf3e364be2a944d1c582cb9fe41ba1738"
    );
    manifest.require_verified().unwrap();
    assert_eq!(manifest.records().len(), 2);
    let content = manifest.sorceress_opening().unwrap();
    assert_eq!(content.mana().mana_at_level_1(), 35);
    assert_eq!(content.mana().regular_cast_mana_cost(), 0);
    assert_eq!(content.mana().globe_behavior().as_str(), "stays_full");
    // Pinned source `asFireBolt(D2_ICE_BOLT)` and the verified record give
    // Ice Bolt 18 at level 1 (the prompt's "9" is not the pinned record).
    assert_eq!(content.fire_bolt().damage_per_projectile_at_level_1(), 21);
    assert_eq!(
        content.charged_bolt().damage_per_projectile_at_level_1(),
        11
    );
    assert_eq!(content.charged_bolt().projectile_count_at_level_1(), 5);
    assert_eq!(content.ice_bolt().damage_per_projectile_at_level_1(), 18);
    assert_eq!(content.ice_bolt().pierce_count(), 1);

    let rules = rules();
    assert_eq!(rules, SkillRules::from_sorceress_opening(content).unwrap());
    assert_eq!(rules.target_range_units(), 450);
    assert_eq!(rules.target_range(), coord_units(450));
    assert_eq!(rules.cast_share(), 1);
    assert_eq!(rules.mana_cost(), 0);
    assert_eq!(NORMAL_CAST_SHARE, 1);
    assert_eq!(NORMAL_MANA_COST, 0);

    let fire = rules.fire_bolt();
    assert_eq!(fire.kind(), SkillKind::FireBolt);
    assert_eq!(fire.element(), Element::Fire);
    assert_eq!(fire.damage(), 21);
    assert_eq!(
        fire.projectile_count(),
        d2s_sim::projectiles::FIRE_BOLT_PROJECTILE_COUNT
    );
    assert_eq!(fire.projectile_count(), 1);
    assert_eq!(fire.speed_units_per_second(), 420);
    assert_eq!(fire.radius(), coord_units(5));
    assert_eq!(fire.lifetime_units(), 42_000);
    assert_eq!(fire.pierce_count(), 0);
    assert_eq!(fire.chill_units(), None);
    assert_eq!(fire.recharge_units(), 25_500);
    assert_eq!(fire.fan_half_turn(), 0);
    assert_eq!(fire.fan_draws_per_spark(), 0);
    assert_eq!(fire.flight_draws_per_live_spark(), 0);

    let charged = rules.charged_bolt();
    assert_eq!(charged.kind(), SkillKind::ChargedBolt);
    assert_eq!(charged.element(), Element::Lightning);
    assert_eq!(charged.damage(), 11);
    assert_eq!(charged.projectile_count(), 5);
    assert_eq!(charged.speed_units_per_second(), 252);
    assert_eq!(charged.radius(), coord_units(4));
    assert_eq!(charged.lifetime_units(), 82_320);
    assert_eq!(charged.pierce_count(), 0);
    assert_eq!(charged.chill_units(), None);
    assert_eq!(charged.recharge_units(), 40_800);
    assert_eq!(charged.fan_half_turn(), 6258);
    assert_eq!(charged.fan_draws_per_spark(), 1);
    assert_eq!(charged.flight_draws_per_live_spark(), 1);
    assert_eq!(charged.veer_half_turn(), 5215);
    assert_eq!(
        charged.jitter_timer_reset_units(),
        d2s_sim::projectiles::CHARGED_BOLT_JITTER_RESET_UNITS
    );
    assert_eq!(charged.jitter_timer_reset_units(), 2400);

    let ice = rules.ice_bolt();
    assert_eq!(ice.kind(), SkillKind::IceBolt);
    assert_eq!(ice.element(), Element::Cold);
    assert_eq!(ice.damage(), 18);
    assert_eq!(ice.projectile_count(), 1);
    assert_eq!(ice.speed_units_per_second(), 320);
    assert_eq!(ice.radius(), coord_units(5));
    assert_eq!(ice.lifetime_units(), 42_000);
    assert_eq!(ice.pierce_count(), 1);
    assert_eq!(
        ice.chill_units(),
        Some(d2s_sim::projectiles::ICE_BOLT_CHILL_UNITS)
    );
    assert_eq!(ice.chill_units(), Some(36_000));
    assert_eq!(ice.recharge_units(), 36_000);
    assert_eq!(ice.fan_half_turn(), 0);
    assert_eq!(ice.flight_draws_per_live_spark(), 0);

    // Exact decimal -> integer time-unit conversion, no rounding/clamping.
    for (decimal, units) in [
        ("0.85", 25_500),
        ("1.36", 40_800),
        ("1.2", 36_000),
        ("1.4", 42_000),
        ("2.744", 82_320),
        ("0.08", 2400),
    ] {
        assert_eq!(seconds_decimal_to_time_units(decimal).unwrap(), units);
    }
    for bad in ["0.00001", "NaN", "-1", "1e2", "1.", "", "1.2.3"] {
        assert!(
            matches!(
                seconds_decimal_to_time_units(bad),
                Err(SkillCastError::UnsupportedDecimal { .. })
            ),
            "{bad:?} must fail explicitly"
        );
    }
    assert_eq!(radians_decimal_to_turns("0.6").unwrap(), 6258);
    assert_eq!(radians_decimal_to_turns("0.5").unwrap(), 5215);
    assert!(matches!(
        radians_decimal_to_turns("4"),
        Err(SkillCastError::UnsupportedDecimal { .. })
    ));
}

#[test]
fn nearest_target_is_strictly_under_450_and_radius_does_not_synthesize_distance() {
    let origin = point_units(0, 0);
    let range = coord_units(450);
    let exact = TargetActor::new(foe(1), point_units(450, 0), coord_units(1000));
    assert_eq!(
        cast_eligible_nearest(origin, std::slice::from_ref(&exact), range, Element::Fire).unwrap(),
        None
    );
    assert_eq!(
        cast_eligible_nearest(origin, &[target_at(2, 0, 450)], range, Element::Lightning).unwrap(),
        None
    );
    // One raw unit strictly inside the 450^2 boundary is eligible even with a
    // huge collision radius; the radius is never used in acquisition.
    let just_inside_raw = 450 * 65_536 - 1;
    let inside = TargetActor::new(
        foe(3),
        WorldPoint::from_raw(just_inside_raw, 0).unwrap(),
        coord_units(1000),
    );
    let picked = cast_eligible_nearest(origin, &[exact, inside], range, Element::Fire)
        .unwrap()
        .expect("strictly inside 450^2");
    assert_eq!(picked.id, foe(3));
    assert_eq!(picked.aim, Turn::ZERO);
    assert_eq!(
        cast_eligible_nearest(origin, &[], coord_units(-1), Element::Fire),
        Err(SkillCastError::Math(
            d2s_model::geometry::GeometryError::NegativeValue
        ))
    );
}

#[test]
fn acquisition_filters_by_element_flags_order_and_keeps_first_tie() {
    let origin = point_units(0, 0);
    let range = coord_units(450);
    let mut dead = target_at(1, 10, 0);
    dead.alive = false;
    let mut breakable = target_at(2, 11, 0);
    breakable.breakable = true;
    let mut skipped = target_at(3, 12, 0);
    skipped.skipped = true;
    let mut invisible = target_at(4, 13, 0);
    invisible.invisible = true;
    let mut fire_immune = target_at(5, 14, 0);
    fire_immune.immunities.fire = true;
    let far = target_at(6, 100, 0);
    let tie_first = target_at(7, 50, 0);
    let tie_second = target_at(8, 50, 0);
    let targets = vec![
        dead,
        breakable,
        skipped,
        invisible,
        fire_immune,
        far,
        tie_first,
        tie_second,
    ];
    let fire_pick = cast_eligible_nearest(origin, &targets, range, Element::Fire)
        .unwrap()
        .unwrap();
    assert_eq!(fire_pick.id, foe(7));
    // Fire-immune id 5 is acquirable for Lightning and is nearest there.
    let lightning_pick = cast_eligible_nearest(origin, &targets, range, Element::Lightning)
        .unwrap()
        .unwrap();
    assert_eq!(lightning_pick.id, foe(5));

    let mut reordered = targets;
    reordered.swap(6, 7);
    let fire_pick_second = cast_eligible_nearest(origin, &reordered, range, Element::Fire)
        .unwrap()
        .unwrap();
    assert_eq!(fire_pick_second.id, foe(8));

    // Explicit world order, not id or coordinate sorting: equal distances
    // retain whichever actor appears first in the caller's ordered sequence.
    let a = target_at(20, 0, 10);
    let b = target_at(10, 10, 0);
    assert_eq!(
        cast_eligible_nearest(origin, &[a.clone(), b.clone()], range, Element::Fire)
            .unwrap()
            .unwrap()
            .id,
        foe(20)
    );
    assert_eq!(
        cast_eligible_nearest(origin, &[b, a], range, Element::Fire)
            .unwrap()
            .unwrap()
            .id,
        foe(10)
    );
}

#[test]
fn aim_is_cast_time_continuous_turn_with_source_zero_aim_east() {
    let origin = point_units(0, 0);
    assert_eq!(aim_turn(origin, origin).unwrap(), Turn::ZERO);
    assert_eq!(aim_turn(origin, point_units(100, 0)).unwrap(), Turn::ZERO);
    assert_eq!(
        aim_turn(origin, point_units(0, 100)).unwrap(),
        Turn::QUARTER
    );
    assert_eq!(aim_turn(origin, point_units(-100, 0)).unwrap(), Turn::HALF);
    assert_eq!(
        aim_turn(origin, point_units(0, -100)).unwrap(),
        Turn::THREE_QUARTERS
    );
    assert_eq!(aim_turn(origin, point_units(100, 100)).unwrap().raw(), 8192);

    let rules = rules();
    let mut state = known_only(SkillKind::FireBolt);
    let mut store = ProjectileStore::new();
    let mut streams = rng(0x1234_5678);
    let targets = [target_at(9, 0, 0)];
    let result = step_skill_casts(
        &rules,
        &mut state,
        &mut store,
        &mut streams,
        origin,
        &targets,
    )
    .unwrap();
    assert_eq!(result.casts.len(), 1);
    let cast = &result.casts[0];
    assert_eq!(cast.target.id, foe(9));
    assert_eq!(cast.target.aim, Turn::ZERO);
    assert_eq!(result.created.len(), 1);
    assert_eq!(result.created[0].position, origin);
    assert_eq!(result.created[0].direction, Turn::ZERO);
    assert_eq!(result.created[0].damage, 21);
}

#[test]
fn no_target_or_all_invalid_keeps_cooldown_negative_and_consumes_no_rng() {
    let rules = rules();
    let mut state = SkillCastState::opening_three();
    let mut store = ProjectileStore::new();
    let mut streams = rng(0x1234_5678);
    let draws_before = streams.gameplay().draw_count();
    let snapshots_before = streams.snapshots();
    let origin = point_units(0, 0);
    let empty: [TargetActor; 0] = [];

    for _ in 0..5 {
        let result =
            step_skill_casts(&rules, &mut state, &mut store, &mut streams, origin, &empty).unwrap();
        assert!(result.casts.is_empty());
        assert!(result.created.is_empty());
        assert_eq!(result.phase, PipelinePhase::Skills);
        assert!(store.is_empty());
    }
    for kind in SkillKind::ALL {
        assert_eq!(state.cooldown(kind).remaining_units(), -5000);
        assert!(state.cooldown(kind).is_ready());
    }
    assert_eq!(streams.gameplay().draw_count(), draws_before);
    assert_eq!(streams.snapshots(), snapshots_before);

    // Every target invalid for every element: dead, breakable, skipped,
    // invisible, or immune to the active element.
    let mut dead = target_at(1, 10, 0);
    dead.alive = false;
    let mut breakable = target_at(2, 11, 0);
    breakable.breakable = true;
    let mut skipped = target_at(3, 12, 0);
    skipped.skipped = true;
    let mut invisible = target_at(4, 13, 0);
    invisible.invisible = true;
    let mut immune = target_at(5, 14, 0);
    immune.immunities = ElementImmunities {
        fire: true,
        lightning: true,
        cold: true,
    };
    let invalid = [dead, breakable, skipped, invisible, immune];
    let result = step_skill_casts(
        &rules,
        &mut state,
        &mut store,
        &mut streams,
        origin,
        &invalid,
    )
    .unwrap();
    assert!(result.casts.is_empty());
    for kind in SkillKind::ALL {
        assert_eq!(state.cooldown(kind).remaining_units(), -6000);
    }
    assert_eq!(streams.gameplay().draw_count(), draws_before);
    assert_eq!(streams.snapshots(), snapshots_before);

    // A ready miss keeps its negative remaining; the later success carries
    // only one tick's overshoot: base - min(1000, max(0, -after)).
    let valid = [target_at(6, 100, 0)];
    let result =
        step_skill_casts(&rules, &mut state, &mut store, &mut streams, origin, &valid).unwrap();
    assert_eq!(result.casts.len(), 3);
    assert_eq!(
        state.cooldown(SkillKind::FireBolt).remaining_units(),
        24_500
    );
    assert_eq!(
        state.cooldown(SkillKind::ChargedBolt).remaining_units(),
        39_800
    );
    assert_eq!(state.cooldown(SkillKind::IceBolt).remaining_units(), 35_000);
    assert_eq!(streams.gameplay().draw_count(), draws_before + 5);
    assert_eq!(store.len(), 7);
    for (index, cast) in result.casts.iter().enumerate() {
        assert_eq!(cast.target.id, foe(6));
        assert_eq!(cast.phase, PipelinePhase::Skills);
        assert_eq!(cast.cast_share, 1);
        assert_eq!(cast.mana_spent, 0);
        assert_eq!(cast.target.aim, Turn::ZERO);
        let _ = index;
    }
    assert_eq!(result.casts[0].projectile_ids.len(), 1);
    assert_eq!(result.casts[1].projectile_ids.len(), 5);
    assert_eq!(result.casts[2].projectile_ids.len(), 1);
    assert_eq!(result.created.len(), 7);
    for (idx, created) in result.created.iter().enumerate() {
        assert_eq!(created.id.get(), idx as u64 + 1);
    }
}

#[test]
fn fire_and_ice_casts_consume_no_rng_and_charged_draws_five_fan_payloads() {
    let rules = rules();
    let seed = 0x1234_5678;
    let origin = point_units(0, 0);
    let targets = [target_at(1, 400, 0)];

    // Fire: one bolt, no RNG, share 1, zero mana.
    let mut state = known_only(SkillKind::FireBolt);
    let mut store = ProjectileStore::new();
    let mut streams = rng(seed);
    let rng_before = streams.clone();
    let result = step_skill_casts(
        &rules,
        &mut state,
        &mut store,
        &mut streams,
        origin,
        &targets,
    )
    .unwrap();
    assert_eq!(streams, rng_before);
    let fire = &result.casts[0];
    assert!(fire.rng_draws.is_empty());
    assert_eq!(fire.cooldown_remaining_units, 24_500);
    let created_fire = &result.created[0];
    assert_eq!(created_fire.skill, SkillKind::FireBolt);
    assert_eq!(created_fire.element, Element::Fire);
    assert_eq!(created_fire.speed_units_per_second, 420);
    assert_eq!(created_fire.damage, 21);
    assert_eq!(created_fire.radius, coord_units(5));
    assert_eq!(created_fire.lifetime_units, 42_000);
    assert_eq!(created_fire.hits_remaining, 1);
    assert_eq!(created_fire.chill_units, 0);
    assert_eq!(created_fire.jitter, None);
    assert_eq!(created_fire.direction, Turn::ZERO);

    // Ice: one bolt, no RNG, pierce 1 => 2 total remaining hits, chill 1.2 s.
    let mut state = known_only(SkillKind::IceBolt);
    let mut store = ProjectileStore::new();
    let mut streams = rng(seed);
    let rng_before = streams.clone();
    let result = step_skill_casts(
        &rules,
        &mut state,
        &mut store,
        &mut streams,
        origin,
        &targets,
    )
    .unwrap();
    assert_eq!(streams, rng_before);
    assert!(result.casts[0].rng_draws.is_empty());
    assert_eq!(result.casts[0].cooldown_remaining_units, 35_000);
    let created_ice = &result.created[0];
    assert_eq!(created_ice.skill, SkillKind::IceBolt);
    assert_eq!(created_ice.element, Element::Cold);
    assert_eq!(created_ice.speed_units_per_second, 320);
    assert_eq!(created_ice.damage, 18);
    assert_eq!(created_ice.radius, coord_units(5));
    assert_eq!(created_ice.lifetime_units, 42_000);
    assert_eq!(created_ice.hits_remaining, 2);
    assert_eq!(created_ice.chill_units, 36_000);
    assert_eq!(created_ice.jitter, None);
    assert_eq!(created_ice.direction, Turn::ZERO);

    // Charged: 5 fan draws from the named gameplay stream, integer payloads
    // only, directions aim + mapped turn offset, jitter rule embedded.
    let mut state = known_only(SkillKind::ChargedBolt);
    let mut store = ProjectileStore::new();
    let mut streams = rng(seed);
    let other_before = rng(seed);
    let result = step_skill_casts(
        &rules,
        &mut state,
        &mut store,
        &mut streams,
        origin,
        &targets,
    )
    .unwrap();
    assert_eq!(result.casts.len(), 1);
    assert_eq!(result.created.len(), 5);
    assert_eq!(result.casts[0].projectile_ids.len(), 5);
    assert_eq!(result.casts[0].cooldown_remaining_units, 39_800);
    assert_eq!(streams.gameplay().draw_count(), 5);
    assert_eq!(
        streams.snapshot(StreamId::ItemIds),
        other_before.snapshot(StreamId::ItemIds)
    );
    assert_eq!(
        streams.snapshot(StreamId::ShatteredLight),
        other_before.snapshot(StreamId::ShatteredLight)
    );
    let mut reference = SimRandom::new(seed);
    for index in 0..5 {
        let raw = reference.next_raw().unwrap();
        let draw = &result.casts[0].rng_draws[index];
        assert_eq!(draw.raw_draw, raw);
        let offset = centered_u32_to_turn_offset(raw, 6258).unwrap();
        assert_eq!(draw.turn_offset, offset);
        let created = &result.created[index];
        assert_eq!(created.skill, SkillKind::ChargedBolt);
        assert_eq!(created.element, Element::Lightning);
        assert_eq!(created.speed_units_per_second, 252);
        assert_eq!(created.damage, 11);
        assert_eq!(created.radius, coord_units(4));
        assert_eq!(created.lifetime_units, 82_320);
        assert_eq!(created.hits_remaining, 1);
        assert_eq!(created.chill_units, 0);
        assert_eq!(created.direction, apply_turn_delta(Turn::ZERO, offset));
        assert_eq!(
            created.jitter,
            Some(JitterSpec {
                draws_per_tick: 1,
                timer_reset_units: 2400,
                veer_half_turn: 5215,
            })
        );
    }
    assert_eq!(streams.gameplay().state(), reference.state());
    assert_eq!(streams.gameplay().draw_count(), reference.draw_count());

    // Same-tick projectile phase: five immediate jitter draws, no extras.
    let proj = step_projectiles(
        &mut store,
        &mut streams,
        ProjectileUpdateContext {
            tick: Tick::INITIAL,
            targets: &targets,
        },
    )
    .unwrap();
    assert_eq!(streams.gameplay().draw_count(), 10);
    let jitter_events = proj
        .events
        .iter()
        .filter(|event| matches!(event, d2s_sim::projectiles::ProjectileEvent::Jitter(_)))
        .count();
    assert_eq!(jitter_events, 5);
    assert_eq!(proj.alive.len(), 5);
}

#[test]
fn cooldown_carry_cadence_is_exact_for_each_skill() {
    let rules = rules();
    let origin = point_units(0, 0);
    let targets = [target_at(1, 400, 0)];
    let cast_ticks = |kind: SkillKind, ticks: u64| -> Vec<u64> {
        let mut state = known_only(kind);
        let mut store = ProjectileStore::new();
        let mut streams = rng(0x1234_5678);
        let mut out = Vec::new();
        for tick in 0..ticks {
            let result = step_skill_casts(
                &rules,
                &mut state,
                &mut store,
                &mut streams,
                origin,
                &targets,
            )
            .unwrap();
            if !result.casts.is_empty() {
                assert_eq!(result.casts.len(), 1);
                assert_eq!(result.casts[0].skill, kind);
                out.push(tick);
            }
        }
        out
    };
    // 0.85 s = 25.5 ticks => overshoot carry alternates 25/25/26...
    assert_eq!(cast_ticks(SkillKind::FireBolt, 80), vec![0, 25, 50, 76]);
    // 1.2 s = 36 ticks => 35 then 36 (no ceil(seconds * 30)).
    assert_eq!(cast_ticks(SkillKind::IceBolt, 80), vec![0, 35, 71]);
    // 1.36 s = 40.8 ticks => 40 then 41...
    assert_eq!(cast_ticks(SkillKind::ChargedBolt, 100), vec![0, 40, 81]);
}

#[test]
fn failed_fan_rng_rolls_back_state_store_and_streams() {
    let rules = rules();
    let mut state = SkillCastState::opening_three();
    let mut store = ProjectileStore::new();
    let mut streams = rng(0x1234_5678);
    streams = rng_near_gameplay_limit(streams);
    let state_before = state.clone();
    let store_before = store.clone();
    let rng_before = streams.clone();
    let snapshots_before = streams.snapshots();
    let targets = [target_at(1, 100, 0)];
    let error = step_skill_casts(
        &rules,
        &mut state,
        &mut store,
        &mut streams,
        point_units(0, 0),
        &targets,
    )
    .unwrap_err();
    assert_eq!(
        error,
        SkillCastError::Rng(RngError::CounterOutOfBounds { stream: "gameplay" })
    );
    // Fire would have spawned first, then Charged fails on its third draw.
    assert_eq!(state, state_before);
    assert_eq!(store, store_before);
    assert_eq!(streams, rng_before);
    assert_eq!(streams.snapshots(), snapshots_before);
    assert_eq!(state.cooldown(SkillKind::FireBolt), Cooldown::ZERO);
    assert!(store.is_empty());
}

#[test]
fn failed_spawn_rolls_back_skill_phase_everything() {
    let rules = rules();
    let mut state = known_only(SkillKind::FireBolt);
    let mut store: ProjectileStore = serde_json::from_str(&format!(
        r#"{{"schema_version":1,"next_id":{MAX_SAFE_INTEGER},"projectiles":[]}}"#
    ))
    .unwrap();
    assert_eq!(store.next_id(), MAX_SAFE_INTEGER);
    let mut streams = rng(0x1234_5678);
    let state_before = state.clone();
    let store_before = store.clone();
    let rng_before = streams.clone();
    let targets = [target_at(1, 100, 0)];
    let error = step_skill_casts(
        &rules,
        &mut state,
        &mut store,
        &mut streams,
        point_units(0, 0),
        &targets,
    )
    .unwrap_err();
    assert!(matches!(
        error,
        SkillCastError::Projectile(ProjectileError::Bounds {
            field: "next_projectile_id",
            ..
        })
    ));
    assert_eq!(state, state_before);
    assert_eq!(store, store_before);
    assert_eq!(streams, rng_before);
}

#[test]
fn jitter_rng_failure_rolls_back_partial_projectile_update() {
    let rules = rules();
    let mut state = known_only(SkillKind::ChargedBolt);
    let mut store = ProjectileStore::new();
    let mut streams = rng(0x1234_5678);
    let origin = point_units(0, 0);
    let targets = [target_at(1, 400, 0)];
    let cast = step_skill_casts(
        &rules,
        &mut state,
        &mut store,
        &mut streams,
        origin,
        &targets,
    )
    .unwrap();
    assert_eq!(cast.created.len(), 5);
    streams = rng_near_gameplay_limit(streams);
    let store_before = store.clone();
    let rng_before = streams.clone();
    let error = step_projectiles(
        &mut store,
        &mut streams,
        ProjectileUpdateContext {
            tick: Tick::INITIAL,
            targets: &targets,
        },
    )
    .unwrap_err();
    assert_eq!(
        error,
        ProjectileError::Rng(RngError::CounterOutOfBounds { stream: "gameplay" })
    );
    assert_eq!(store, store_before);
    assert_eq!(streams, rng_before);
}

#[test]
fn skill_cast_state_snapshot_is_strict_and_roundtrips() {
    let rules = rules();
    let mut state = SkillCastState::opening_three();
    let mut store = ProjectileStore::new();
    let mut streams = rng(0x1234_5678);
    let targets = [target_at(1, 100, 0)];
    step_skill_casts(
        &rules,
        &mut state,
        &mut store,
        &mut streams,
        point_units(0, 0),
        &targets,
    )
    .unwrap();
    state.set_known(SkillKind::IceBolt, false);
    state.validate_saved().unwrap();
    let value = serde_json::to_value(&state).unwrap();
    assert_json_integer_only(&value);
    assert_eq!(value["schema_version"], 2);
    assert_eq!(value["ranks"], json!([1, 1, 0]));
    let restored: SkillCastState = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(restored, state);
    let text = serde_json::to_string(&state).unwrap();
    assert_eq!(
        serde_json::from_str::<SkillCastState>(&text).unwrap(),
        state
    );

    // Legacy schema v1 (known/cooldowns) migrates deterministically: known -> rank 1.
    let legacy_v1: SkillCastState = serde_json::from_value(json!({
        "schema_version": 1,
        "known": [true, false, true],
        "cooldowns": [0, 0, 0],
    }))
    .unwrap();
    assert_eq!(
        legacy_v1.rank_of_skill(SkillKind::FireBolt),
        Some(SkillRank::LEVEL_ONE)
    );
    assert_eq!(legacy_v1.rank_of_skill(SkillKind::ChargedBolt), None);
    assert_eq!(
        legacy_v1.rank_of_skill(SkillKind::IceBolt),
        Some(SkillRank::LEVEL_ONE)
    );
    // Schema v1 must not smuggle the v2 ranks field.
    assert!(
        serde_json::from_value::<SkillCastState>(json!({
            "schema_version": 1,
            "known": [true, false, false],
            "ranks": [1, 0, 0],
            "cooldowns": [0, 0, 0],
        }))
        .is_err()
    );
    // Schema v2 requires consistent known/ranks and rejects unknown/out-of-range ranks or
    // unsupported Charged Bolt rank 2.
    assert!(
        serde_json::from_value::<SkillCastState>(json!({
            "schema_version": 2,
            "known": [true, false, false],
            "ranks": [0, 0, 0],
            "cooldowns": [0, 0, 0],
        }))
        .is_err()
    );
    let fire_rank_two: SkillCastState = serde_json::from_value(json!({
        "schema_version": 2,
        "known": [true, false, false],
        "ranks": [2, 0, 0],
        "cooldowns": [0, 0, 0],
    }))
    .unwrap();
    assert_eq!(
        fire_rank_two.rank_of_skill(SkillKind::FireBolt),
        Some(SkillRank::LEVEL_TWO)
    );
    assert!(
        serde_json::from_value::<SkillCastState>(json!({
            "schema_version": 2,
            "known": [false, true, false],
            "ranks": [0, 2, 0],
            "cooldowns": [0, 0, 0],
        }))
        .is_err()
    );
    assert!(
        serde_json::from_value::<SkillCastState>(json!({
            "schema_version": 2,
            "known": [true, false, false],
            "ranks": [3, 0, 0],
            "cooldowns": [0, 0, 0],
        }))
        .is_err()
    );
    assert!(
        serde_json::from_value::<SkillCastState>(json!({
            "schema_version": 2,
            "known": [true, false, false],
            "ranks": [1, 0, 0],
            "cooldowns": [0, 0, 0],
        }))
        .is_ok()
    );
    let mut wrong_schema = value.clone();
    wrong_schema["schema_version"] = json!(3);
    let error = serde_json::from_value::<SkillCastState>(wrong_schema).unwrap_err();
    assert!(error.to_string().contains("schema"));
    let mut unknown = value.clone();
    unknown["extra"] = json!(1);
    assert!(serde_json::from_value::<SkillCastState>(unknown).is_err());
    let mut missing = value.clone();
    missing.as_object_mut().unwrap().remove("known");
    assert!(serde_json::from_value::<SkillCastState>(missing).is_err());
    let mut fractional = value.clone();
    fractional["cooldowns"][0] = json!(1.5);
    assert!(serde_json::from_value::<SkillCastState>(fractional).is_err());
    let mut too_large = value;
    too_large["cooldowns"][0] = json!(9_007_199_254_740_992_u64);
    assert!(serde_json::from_value::<SkillCastState>(too_large).is_err());
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn optional_real_reference_fixture_reimport_matches_embedded_manifest() {
    let Some(root) = std::env::var_os("D2S_REFERENCE_ROOT") else {
        eprintln!("D2S_REFERENCE_ROOT is not set; skipping real fixture re-import");
        return;
    };
    let root_path = std::path::PathBuf::from(&root);
    let provider = d2s_content::NativeFsProvider::new(Some(&root_path), None).unwrap();
    let fixture = include_str!("../../../fixtures/content/sorceress-opening.input.json");
    let imported = d2s_content::import_content_text(
        fixture,
        &provider,
        d2s_content::ImportOptions {
            require_build_match: true,
        },
    )
    .unwrap();
    let real = imported.content_manifest().unwrap();
    let embedded = manifest();
    assert_eq!(real.content_hash(), embedded.content_hash());
    assert_eq!(real.records().len(), embedded.records().len());
    for (left, right) in real.records().iter().zip(embedded.records().iter()) {
        assert_eq!(left.id(), right.id());
        assert_eq!(left.record_hash(), right.record_hash());
    }
}

#[test]
fn near_tie_and_cooldown_bound_failures_are_exact_and_atomic() {
    let origin = point_units(0, 0);
    let range = coord_units(450);
    let slightly_farther = TargetActor::new(
        foe(10),
        WorldPoint::from_raw(50 * 65_536 + 1, 0).unwrap(),
        coord_units(11),
    );
    let nearer = target_at(9, 50, 0);
    assert_eq!(
        cast_eligible_nearest(origin, &[slightly_farther, nearer], range, Element::Fire)
            .unwrap()
            .unwrap()
            .id,
        foe(9)
    );

    // A failed repeat must not saturate at zero; a cooldown at the bounded
    // minimum fails explicitly and rolls back the whole skill phase.
    let rules = rules();
    let mut state: SkillCastState = serde_json::from_value(json!({
        "schema_version": 1,
        "known": [true, false, false],
        "cooldowns": [-9_007_199_254_740_991i64, 0, 0],
    }))
    .unwrap();
    let state_before = state.clone();
    let mut store = ProjectileStore::new();
    let mut streams = rng(0x1234_5678);
    let rng_before = streams.clone();
    let targets = [target_at(1, 100, 0)];
    let error = step_skill_casts(
        &rules,
        &mut state,
        &mut store,
        &mut streams,
        origin,
        &targets,
    )
    .unwrap_err();
    assert!(matches!(
        error,
        SkillCastError::Cooldown(d2s_sim::cooldown::CooldownError::Overflow)
    ));
    assert_eq!(state, state_before);
    assert!(store.is_empty());
    assert_eq!(streams, rng_before);
}
