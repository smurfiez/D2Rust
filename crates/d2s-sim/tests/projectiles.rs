#![allow(dead_code)]
//! Source-backed Sorceress opening-skill projectile tests.
//!
//! The owned modules are included by path while `d2s-sim/src/lib.rs`
//! registration is integration-owned; the production files themselves are
//! exercised, using the embedded real verified Sorceress opening manifest
//! (real pinned wiki import, content hash
//! `f189192d17d6aff5661216117fee023bf3e364be2a944d1c582cb9fe41ba1738`).

#[path = "../src/cooldown.rs"]
mod cooldown;
#[path = "../src/ids.rs"]
mod ids;
#[path = "../src/projectiles.rs"]
mod projectiles;
#[path = "../src/rng.rs"]
mod rng;
#[path = "../src/skill_casts.rs"]
mod skill_casts;

use d2s_content::ContentManifest;
use d2s_model::geometry::{
    GeometryError, MAX_WORLD_COORD_RAW, Turn, UnitVector, WorldCoord, WorldPoint,
};
use serde_json::{Value, json};

use crate::ids::{FoeId, MAX_SAFE_INTEGER, TIME_UNITS_PER_TICK, Tick};
use crate::projectiles::*;
use crate::rng::{RngStreams, SimRandom};
use crate::skill_casts::*;

const REAL_SORCERESS_OPENING_MANIFEST: &str = r#"{"content_hash":"f189192d17d6aff5661216117fee023bf3e364be2a944d1c582cb9fe41ba1738","records":[{"data":{"class_id":"sorceress","globe_behavior":"stays_full","mana_at_level_1":35,"mana_per_energy_past_start":2,"mana_per_level":2,"regular_cast_mana_cost":0,"starting_energy":35},"id":"sorceress.initial_mana","record_hash":"e6c699c80a98704dad593161ec97653db4155d8056401d429a63f4f202c5a7c7","source_refs":["wiki.attributes","wiki.stats"],"type":"class.initial_mana"},{"data":{"cast_requires_target":true,"class_id":"sorceress","collision_rule":"less_or_equal_sum_radii","skills":[{"cast_rng":{"kind":"none"},"damage_per_projectile_at_level_1":21,"element":"fire","lifetime_seconds":{"decimal":"1.4","evidence":"source_literal","source_double_matches_shortest_decimal":true},"max_level":8,"name":"Fire Bolt","pierce_count":0,"projectile_count_at_level_1":1,"radius_units":5,"recharge_seconds":{"decimal":"0.85","evidence":"wiki_level_row","source_double_matches_shortest_decimal":true},"required_level":1,"skill":"fire_bolt","speed_units_per_second":420,"tree":"fire"},{"cast_rng":{"fan_draws_at_level_1":5,"fan_draws_per_spark":1,"fan_half_angle_radians":{"decimal":"0.6","evidence":"source_literal","source_double_matches_shortest_decimal":true},"flight_approx_ticks_between_draws_at_30hz":3,"flight_draws_per_live_spark":1,"flight_initial_draws_same_tick_at_level_1":5,"flight_timer_reset_seconds":{"decimal":"0.08","evidence":"source_literal","source_double_matches_shortest_decimal":true},"flight_veer_half_angle_radians":{"decimal":"0.5","evidence":"source_literal","source_double_matches_shortest_decimal":true},"kind":"charged_bolt_fan_and_jitter","stream":"sim.world"},"damage_per_projectile_at_level_1":11,"element":"lightning","lifetime_seconds":{"decimal":"2.744","evidence":"source_ratio_expression","source_double_matches_shortest_decimal":false},"max_level":8,"name":"Charged Bolt","pierce_count":0,"projectile_count_at_level_1":5,"radius_units":4,"recharge_seconds":{"decimal":"1.36","evidence":"wiki_level_row","source_double_matches_shortest_decimal":false},"required_level":1,"skill":"charged_bolt","speed_units_per_second":252,"tree":"lightning"},{"cast_rng":{"kind":"none"},"chill_seconds":{"decimal":"1.2","evidence":"source_literal","source_double_matches_shortest_decimal":true},"damage_per_projectile_at_level_1":18,"element":"cold","lifetime_seconds":{"decimal":"1.4","evidence":"source_literal","source_double_matches_shortest_decimal":true},"max_level":8,"name":"Ice Bolt","pierce_count":1,"projectile_count_at_level_1":1,"radius_units":5,"recharge_seconds":{"decimal":"1.2","evidence":"wiki_level_row","source_double_matches_shortest_decimal":true},"required_level":1,"skill":"ice_bolt","speed_units_per_second":320,"tree":"cold"}],"target_range_comparison":"strictly_less_than","target_range_units":450},"id":"sorceress.opening_skills","record_hash":"68b7d0b973b28b521318ea1e61f948ed27c649f56d45111dce2df789cb85d6f1","source_refs":["wiki.charged-bolt","wiki.fire-bolt","wiki.ice-bolt","wiki.sorceress-skills"],"type":"class.opening_skills"}],"reference":{"build":"20261224.1","commit":"b9cdbd537","kit_id":"20261224.1-b9cdbd537-2cb7169d4143","kit_sha256":"2cb7169d4143b226bd4b7f2990aecbb0a39fbad4cf5343d2d342413217ac7b98","product":"D2 Survivors"},"schema":"d2rust.content/1","sources":[{"build":{"commit":"b9cdbd537","game_build":"20261224.1","match":true,"namespace":"game_build","version":"20261224.1"},"build_match":true,"bytes":84299,"id":"wiki.attributes","kind":"wiki-html","sha256":"363331ae49aa848e967d9ed50fd3657a1e1237ab51386beb88527e66dfffc9db","uri":"d2-survivors-web/extracted/desktop/dist/web/wiki/attributes/index.html"},{"build":{"commit":"b9cdbd537","game_build":"20261224.1","match":true,"namespace":"game_build","version":"20261224.1"},"build_match":true,"bytes":74256,"id":"wiki.charged-bolt","kind":"wiki-html","sha256":"b5d066c7d6014c2a14d4a793a9d84f1fb284ed7ee92c1dc55b1c2ba2c7887c56","uri":"d2-survivors-web/extracted/desktop/dist/web/wiki/skills/sorceress/charged-bolt/index.html"},{"build":{"commit":"b9cdbd537","game_build":"20261224.1","match":true,"namespace":"game_build","version":"20261224.1"},"build_match":true,"bytes":73861,"id":"wiki.fire-bolt","kind":"wiki-html","sha256":"f56142a511c86c0f4938cc73513efbc31eb19adbdb09462528a11a6ba055b4b2","uri":"d2-survivors-web/extracted/desktop/dist/web/wiki/skills/sorceress/fire-bolt/index.html"},{"build":{"commit":"b9cdbd537","game_build":"20261224.1","match":true,"namespace":"game_build","version":"20261224.1"},"build_match":true,"bytes":74704,"id":"wiki.ice-bolt","kind":"wiki-html","sha256":"4597d7d281abf1712ec1f96b69a57e6048604bb89621736ed328a135f0584c4e","uri":"d2-survivors-web/extracted/desktop/dist/web/wiki/skills/sorceress/ice-bolt/index.html"},{"build":{"commit":"b9cdbd537","game_build":"20261224.1","match":true,"namespace":"game_build","version":"20261224.1"},"build_match":true,"bytes":93743,"id":"wiki.sorceress-skills","kind":"wiki-html","sha256":"038cf72c722a912d8fcf8e281af5e1502d65fad8ab91bc8b4b1e6a65beec18a3","uri":"d2-survivors-web/extracted/desktop/dist/web/wiki/skills/sorceress/index.html"},{"build":{"commit":"b9cdbd537","game_build":"20261224.1","match":true,"namespace":"game_build","version":"20261224.1"},"build_match":true,"bytes":107229,"id":"wiki.stats","kind":"wiki-html","sha256":"d2c3ce31091471ff9f71d36423d8eb79ba7f945b06faae0192d24c1007d4c332","uri":"d2-survivors-web/extracted/desktop/dist/web/wiki/stats/index.html"}]}"#;

fn rules() -> SkillRules {
    let manifest = ContentManifest::parse_json(REAL_SORCERESS_OPENING_MANIFEST).unwrap();
    SkillRules::from_manifest(&manifest).unwrap()
}

fn rng(seed: u32) -> RngStreams {
    RngStreams::new(seed).unwrap()
}

fn tick(raw: u64) -> Tick {
    Tick::new(raw).unwrap()
}

fn point_units(x: i32, y: i32) -> WorldPoint {
    WorldPoint::from_units(x, y).unwrap()
}

fn coord_units(units: i32) -> WorldCoord {
    WorldCoord::from_units(units).unwrap()
}

fn foe(raw: u32) -> FoeId {
    FoeId::new(raw)
}

fn target_at(raw_id: u32, x: i32, y: i32, radius: i32) -> TargetActor {
    TargetActor::new(foe(raw_id), point_units(x, y), coord_units(radius))
}

fn known_only(kind: SkillKind) -> SkillCastState {
    let mut known = [false; 3];
    known[kind.index()] = true;
    SkillCastState::new(known)
}

fn spawn_for(rule: &SkillRule, origin: WorldPoint, direction: Turn) -> ProjectileSpawn {
    ProjectileSpawn {
        skill: rule.kind(),
        element: rule.element(),
        origin,
        direction,
        speed_units_per_second: rule.speed_units_per_second(),
        damage: rule.damage(),
        radius: rule.radius(),
        lifetime_units: rule.lifetime_units(),
        pierce_count: rule.pierce_count(),
        chill_units: rule.chill_units().unwrap_or(0),
        jitter: match rule.kind() {
            SkillKind::ChargedBolt => Some(JitterSpec {
                draws_per_tick: 1,
                timer_reset_units: rule.jitter_timer_reset_units(),
                veer_half_turn: rule.veer_half_turn(),
            }),
            _ => None,
        },
    }
}

fn step(
    store: &mut ProjectileStore,
    rng: &mut RngStreams,
    tick_raw: u64,
    targets: &[TargetActor],
) -> Result<ProjectileStepResult, ProjectileError> {
    step_projectiles(
        store,
        rng,
        ProjectileUpdateContext {
            tick: tick(tick_raw),
            targets,
        },
    )
}

fn store_with_timer(
    store: &ProjectileStore,
    id: ProjectileId,
    timer_units: i64,
) -> ProjectileStore {
    let mut value = serde_json::to_value(store).unwrap();
    let projectiles = value["projectiles"].as_array_mut().unwrap();
    let mut found = false;
    for projectile in projectiles {
        if projectile["id"] == json!(id.get()) {
            projectile["timer_units"] = json!(timer_units);
            found = true;
        }
    }
    assert!(found, "projectile {id:?} present in snapshot");
    serde_json::from_value(value).expect("timer-only fixture remains a valid snapshot")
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
fn spawn_is_at_hero_point_with_stable_ordered_ids_and_validates_bounds() {
    let rules = rules();
    let mut store = ProjectileStore::new();
    assert_eq!(store, ProjectileStore::default());
    let origin = point_units(3, -4);
    let spawn = spawn_for(rules.fire_bolt(), origin, Turn::ZERO);
    let first = store.spawn(spawn.clone()).unwrap();
    let second = store.spawn(spawn.clone()).unwrap();
    assert_eq!(first.id, ProjectileId::new(1));
    assert_eq!(second.id, ProjectileId::new(2));
    assert_eq!(store.next_id(), 3);
    assert_eq!(store.len(), 2);
    assert_eq!(
        store
            .projectiles()
            .iter()
            .map(|p| p.id())
            .collect::<Vec<_>>(),
        vec![ProjectileId::new(1), ProjectileId::new(2)]
    );
    let live = store.get_required(ProjectileId::new(1)).unwrap();
    assert_eq!(live.position(), origin);
    assert_eq!(live.direction(), Turn::ZERO);
    assert_eq!(live.timer_units(), 0);
    assert_eq!(live.residual_x(), 0);
    assert_eq!(live.residual_y(), 0);
    assert!(live.hit_ids().is_empty());
    assert_eq!(live.hits_remaining(), 1);
    assert_eq!(first.position, origin);
    assert_eq!(first.damage, 21);
    assert_eq!(first.radius, coord_units(5));
    assert_eq!(first.lifetime_units, 42_000);
    assert_eq!(first.chill_units, 0);
    assert_eq!(
        store.get_required(ProjectileId::new(99)),
        Err(ProjectileError::Missing {
            field: "projectile"
        })
    );

    let bad_cases: Vec<(ProjectileSpawn, &'static str)> = vec![
        (
            ProjectileSpawn {
                damage: 0,
                ..spawn.clone()
            },
            "spawn.damage",
        ),
        (
            ProjectileSpawn {
                speed_units_per_second: 0,
                ..spawn.clone()
            },
            "spawn.speed_units_per_second",
        ),
        (
            ProjectileSpawn {
                radius: WorldCoord::from_raw(-1).unwrap(),
                ..spawn.clone()
            },
            "spawn.radius",
        ),
        (
            ProjectileSpawn {
                lifetime_units: 0,
                ..spawn.clone()
            },
            "spawn.lifetime_units",
        ),
        (
            ProjectileSpawn {
                lifetime_units: -1,
                ..spawn.clone()
            },
            "spawn.lifetime_units",
        ),
        (
            ProjectileSpawn {
                lifetime_units: MAX_PROJECTILE_TIME_UNITS + 1,
                ..spawn.clone()
            },
            "spawn.lifetime_units",
        ),
        (
            ProjectileSpawn {
                chill_units: -1,
                ..spawn.clone()
            },
            "spawn.chill_units",
        ),
        (
            ProjectileSpawn {
                element: Element::Lightning,
                ..spawn.clone()
            },
            "spawn.element",
        ),
        (
            ProjectileSpawn {
                pierce_count: u32::MAX,
                ..spawn.clone()
            },
            "spawn.pierce_count",
        ),
        (
            ProjectileSpawn {
                jitter: Some(JitterSpec {
                    draws_per_tick: 2,
                    timer_reset_units: 2400,
                    veer_half_turn: 5215,
                }),
                ..spawn.clone()
            },
            "jitter.draws_per_tick",
        ),
        (
            ProjectileSpawn {
                jitter: Some(JitterSpec {
                    draws_per_tick: 1,
                    timer_reset_units: 0,
                    veer_half_turn: 5215,
                }),
                ..spawn.clone()
            },
            "jitter.timer_reset_units",
        ),
        (
            ProjectileSpawn {
                jitter: Some(JitterSpec {
                    draws_per_tick: 1,
                    timer_reset_units: 2400,
                    veer_half_turn: 32_769,
                }),
                ..spawn.clone()
            },
            "jitter.veer_half_turn",
        ),
    ];
    let mut empty = ProjectileStore::new();
    for (bad, field) in bad_cases {
        let error = empty.spawn(bad).unwrap_err();
        assert!(
            matches!(error, ProjectileError::Bounds { field: found, .. } if found == field),
            "expected bounds error for {field}, got {error:?}"
        );
        assert!(empty.is_empty());
        assert_eq!(empty.next_id(), 1);
    }
}

#[test]
fn fire_first_collision_uses_halfstep_sweeps_inclusive_radius_and_expires() {
    let rules = rules();
    let origin = point_units(0, 0);

    // Halfstep 0 at 7 units, halfstep 1 at 14 units. Target radius 1 plus
    // Fire Bolt radius 5 = 6 units: first hit is within halfstep 1 only.
    let mut store = ProjectileStore::new();
    store
        .spawn(spawn_for(rules.fire_bolt(), origin, Turn::ZERO))
        .unwrap();
    let mut streams = rng(7);
    let targets = [target_at(1, 14, 0, 1)];
    let result = step(&mut store, &mut streams, 0, &targets).unwrap();
    assert_eq!(result.phase, PipelinePhase::Projectiles);
    assert_eq!(result.tick, tick(0));
    assert_eq!(result.events.len(), 4);
    match &result.events[0] {
        ProjectileEvent::Moved(trace) => {
            assert_eq!(trace.projectile_id, ProjectileId::new(1));
            assert_eq!(trace.half_step, 0);
            assert_eq!(trace.position, point_units(7, 0));
            assert_eq!(trace.life_remaining_units, 41_000);
        }
        other => panic!("expected moved halfstep 0, got {other:?}"),
    }
    match &result.events[1] {
        ProjectileEvent::Moved(trace) => {
            assert_eq!(trace.half_step, 1);
            assert_eq!(trace.position, point_units(14, 0));
        }
        other => panic!("expected moved halfstep 1, got {other:?}"),
    }
    match &result.events[2] {
        ProjectileEvent::Hit(record) => {
            assert_eq!(record.projectile_id, ProjectileId::new(1));
            assert_eq!(record.target, foe(1));
            assert_eq!(record.skill, SkillKind::FireBolt);
            assert_eq!(record.element, Element::Fire);
            assert_eq!(record.damage, DamageResult::Ordinary { amount: 21 });
            assert_eq!(record.damage.amount(), 21);
            assert_eq!(record.chill, None);
            assert!(!record.target_immune);
            assert_eq!(record.hits_remaining, 0);
            assert!(record.projectile_removed);
            assert_eq!(record.half_step, 1);
            assert_eq!(record.projectile_position, point_units(14, 0));
            assert_eq!(record.target_position, point_units(14, 0));
            assert_eq!(record.life_remaining_units, 41_000);
        }
        other => panic!("expected hit, got {other:?}"),
    }
    match &result.events[3] {
        ProjectileEvent::Expired(expiry) => {
            assert_eq!(expiry.projectile_id, ProjectileId::new(1));
            assert_eq!(expiry.reason, ExpiryReason::HitConsumed);
            assert_eq!(expiry.position, point_units(14, 0));
        }
        other => panic!("expected expiry, got {other:?}"),
    }
    assert_eq!(result.hits.len(), 1);
    assert_eq!(
        result.hits[0],
        match &result.events[2] {
            ProjectileEvent::Hit(record) => record.clone(),
            _ => unreachable!(),
        }
    );
    assert!(result.alive.is_empty());
    assert!(store.is_empty());

    // Inclusive collision: distance exactly 6 units at halfstep 0 (x = 7,
    // target x = 13, radii 1 + 5) hits on halfstep 0.
    let mut store = ProjectileStore::new();
    store
        .spawn(spawn_for(rules.fire_bolt(), origin, Turn::ZERO))
        .unwrap();
    let mut streams = rng(7);
    let exact = [target_at(2, 13, 0, 1)];
    let result = step(&mut store, &mut streams, 0, &exact).unwrap();
    let hit = result
        .hits
        .first()
        .expect("distance exactly radius sum collides");
    assert_eq!(hit.half_step, 0);
    assert_eq!(hit.projectile_position, point_units(7, 0));

    // One raw unit beyond the radius sum at halfstep 0 must wait for
    // halfstep 1, proving the inclusive <= comparison at raw precision.
    let mut store = ProjectileStore::new();
    store
        .spawn(spawn_for(rules.fire_bolt(), origin, Turn::ZERO))
        .unwrap();
    let mut streams = rng(7);
    let just_outside = [TargetActor::new(
        foe(3),
        WorldPoint::from_raw(13 * 65_536 + 1, 0).unwrap(),
        coord_units(1),
    )];
    let result = step(&mut store, &mut streams, 0, &just_outside).unwrap();
    assert_eq!(result.hits.len(), 1);
    assert_eq!(result.hits[0].half_step, 1);

    // Dead and breakable targets are not hit; explicit target order decides
    // an overlapping collision, and Fire Bolt expires on the first hit.
    let mut store = ProjectileStore::new();
    store
        .spawn(spawn_for(rules.fire_bolt(), origin, Turn::ZERO))
        .unwrap();
    let mut dead = target_at(4, 7, 0, 1);
    dead.alive = false;
    let mut breakable = target_at(5, 14, 0, 1);
    breakable.breakable = true;
    let alive = target_at(6, 14, 0, 1);
    let mut streams = rng(7);
    let targets = [dead, breakable, alive];
    let result = step(&mut store, &mut streams, 0, &targets).unwrap();
    assert_eq!(result.hits.len(), 1);
    assert_eq!(result.hits[0].target, foe(6));
    assert!(store.is_empty());

    for order in [[foe(9), foe(2)], [foe(2), foe(9)]] {
        let mut store = ProjectileStore::new();
        store
            .spawn(spawn_for(rules.fire_bolt(), origin, Turn::ZERO))
            .unwrap();
        let mut streams = rng(7);
        let first = TargetActor::new(order[0], point_units(14, 0), coord_units(1));
        let second = TargetActor::new(order[1], point_units(14, 0), coord_units(1));
        let result = step(&mut store, &mut streams, 0, &[first, second]).unwrap();
        assert_eq!(result.hits.len(), 1);
        assert_eq!(result.hits[0].target, order[0]);
        assert!(store.is_empty());
    }
}

#[test]
fn ice_pierces_first_hit_dedupes_same_target_and_expires_on_second_distinct() {
    let rules = rules();
    let origin = point_units(0, 0);
    let mut store = ProjectileStore::new();
    store
        .spawn(spawn_for(rules.ice_bolt(), origin, Turn::ZERO))
        .unwrap();
    let mut streams = rng(9);

    // Raw Ice half-step rate: 65_536 * 320 / 60 = 349_525.333...
    // Halfstep 0 raw = 349_525, halfstep 1 cumulative raw = 699_050,
    // residual numerator 2 * 20_971_520 mod 60 = 40.
    let first_targets = [target_at(1, 0, 0, 11)];
    let result = step(&mut store, &mut streams, 0, &first_targets).unwrap();
    assert_eq!(result.hits.len(), 1);
    let first_hit = &result.hits[0];
    assert_eq!(first_hit.projectile_id, ProjectileId::new(1));
    assert_eq!(first_hit.target, foe(1));
    assert_eq!(first_hit.element, Element::Cold);
    assert_eq!(first_hit.damage, DamageResult::Ordinary { amount: 18 });
    assert_eq!(
        first_hit.chill,
        Some(ChillMetadata {
            duration_units: 36_000,
            target_cold_immune: false,
        })
    );
    assert!(!first_hit.target_immune);
    assert_eq!(first_hit.hits_remaining, 1);
    assert!(!first_hit.projectile_removed);
    assert_eq!(first_hit.half_step, 0);
    assert_eq!(
        first_hit.projectile_position,
        WorldPoint::from_raw(349_525, 0).unwrap()
    );
    assert_eq!(result.events.len(), 3); // Moved0, Hit, Moved1 (dedupe)
    assert_eq!(result.alive.len(), 1);
    let live = &result.alive[0];
    assert_eq!(live.hit_ids(), &[foe(1)]);
    assert_eq!(live.hits_remaining(), 1);
    assert_eq!(live.position(), WorldPoint::from_raw(699_050, 0).unwrap());
    assert_eq!(live.residual_x(), 40);
    assert_eq!(live.residual_y(), 0);
    assert_eq!(live.life_units(), 41_000);
    assert_eq!(store.len(), 1);

    // Halfstep 0 of the next tick lands exactly at x = 16 units (raw
    // 1_048_576). Target 1 overlaps at exactly the radius sum (11 + 5 = 16)
    // but is already in hit_ids and is never hit twice. Target 2 is a
    // distinct second hit (expires Ice Bolt); target 3 at the same point is
    // not hit after removal.
    let second_targets = [
        target_at(1, 0, 0, 11),
        target_at(2, 16, 0, 11),
        target_at(3, 16, 0, 11),
    ];
    let result = step(&mut store, &mut streams, 1, &second_targets).unwrap();
    assert_eq!(result.hits.len(), 1);
    let second_hit = &result.hits[0];
    assert_eq!(second_hit.target, foe(2));
    assert_eq!(second_hit.half_step, 0);
    assert_eq!(second_hit.projectile_position, point_units(16, 0));
    assert_eq!(second_hit.hits_remaining, 0);
    assert!(second_hit.projectile_removed);
    assert_eq!(second_hit.damage.amount(), 18);
    assert_eq!(result.events.len(), 3); // Moved0, Hit, Expired
    match &result.events[2] {
        ProjectileEvent::Expired(expiry) => {
            assert_eq!(expiry.reason, ExpiryReason::HitConsumed);
            assert_eq!(expiry.position, point_units(16, 0));
        }
        other => panic!("expected second-hit expiry, got {other:?}"),
    }
    assert!(result.alive.is_empty());
    assert!(store.is_empty());

    // Cold immunity is reported to the actor phase, but source hitEnemy still
    // collides and consumes an immune body lying in the path.
    let mut store = ProjectileStore::new();
    store
        .spawn(spawn_for(rules.ice_bolt(), origin, Turn::ZERO))
        .unwrap();
    let mut streams = rng(9);
    let mut immune = target_at(7, 0, 0, 11);
    immune.immunities.cold = true;
    let result = step(&mut store, &mut streams, 0, &[immune]).unwrap();
    assert_eq!(result.hits.len(), 1);
    assert!(result.hits[0].target_immune);
    assert_eq!(
        result.hits[0].chill,
        Some(ChillMetadata {
            duration_units: 36_000,
            target_cold_immune: true,
        })
    );
}

#[test]
fn charged_sparks_hit_same_actor_and_jitter_is_before_motion_every_three_ticks() {
    let rules = rules();
    let seed = 0x1234_5678;
    let origin = point_units(0, 0);

    // Cast at a target on the hero point (zero aim = east, source atan2(0,0)).
    // Every fan/jittered spark moves only ~4.2 units in halfstep 0 and stays
    // within radius sum 4 + 15 = 19, so all five distinct sparks hit the same
    // actor at halfstep 0 in the same cast tick.
    let mut state = known_only(SkillKind::ChargedBolt);
    let mut store = ProjectileStore::new();
    let mut streams = rng(seed);
    let overlapping = [target_at(1, 0, 0, 15)];
    let cast = step_skill_casts(
        &rules,
        &mut state,
        &mut store,
        &mut streams,
        origin,
        &overlapping,
    )
    .unwrap();
    assert_eq!(cast.created.len(), 5);
    let result = step(&mut store, &mut streams, 0, &overlapping).unwrap();
    assert_eq!(streams.gameplay().draw_count(), 10);
    assert_eq!(result.hits.len(), 5);
    assert!(result.alive.is_empty());
    assert!(store.is_empty());
    let mut hit_projectiles: Vec<u64> = result
        .hits
        .iter()
        .map(|hit| hit.projectile_id.get())
        .collect();
    assert_eq!(hit_projectiles, vec![1, 2, 3, 4, 5]);
    hit_projectiles.sort_unstable();
    assert_eq!(hit_projectiles, vec![1, 2, 3, 4, 5]);
    for hit in &result.hits {
        assert_eq!(hit.target, foe(1));
        assert_eq!(hit.skill, SkillKind::ChargedBolt);
        assert_eq!(hit.element, Element::Lightning);
        assert_eq!(hit.damage, DamageResult::Ordinary { amount: 11 });
        assert_eq!(hit.chill, None);
        assert_eq!(hit.hits_remaining, 0);
        assert!(hit.projectile_removed);
        assert_eq!(hit.half_step, 0);
    }

    // Jitter cadence and exact raw payload ordering through the known
    // mulberry32 stream: 5 fan draws at cast, then 5 immediate jitter draws
    // on update 0, none on 1/2, five again on 3/6 (reset discards overshoot).
    let mut state = known_only(SkillKind::ChargedBolt);
    let mut store = ProjectileStore::new();
    let mut streams = rng(seed);
    let far = [target_at(1, 400, 0, 11)];
    let cast =
        step_skill_casts(&rules, &mut state, &mut store, &mut streams, origin, &far).unwrap();
    assert_eq!(cast.created.len(), 5);
    let mut reference = SimRandom::new(seed);
    for _ in 0..5 {
        let _ = reference.next_raw().unwrap();
    }
    for update in 0..=6u64 {
        let before = streams.gameplay().draw_count();
        let result = step(&mut store, &mut streams, update, &far).unwrap();
        let expected_jitter = if update % 3 == 0 { 5 } else { 0 };
        let jitter_events: Vec<&JitterEvent> = result
            .events
            .iter()
            .filter_map(|event| match event {
                ProjectileEvent::Jitter(jitter) => Some(jitter),
                _ => None,
            })
            .collect();
        assert_eq!(jitter_events.len(), expected_jitter, "update {update}");
        assert_eq!(
            streams.gameplay().draw_count(),
            before + expected_jitter as u64,
            "update {update}"
        );
        for jitter in &jitter_events {
            let raw = reference.next_raw().unwrap();
            assert_eq!(jitter.raw_draw, raw);
            let offset = centered_u32_to_turn_offset(raw, 5215).unwrap();
            assert_eq!(jitter.turn_offset, offset);
            assert_eq!(jitter.timer_reset_units, 2400);
            let live = store
                .get_required(jitter.projectile_id)
                .expect("jittered spark alive");
            assert_eq!(live.direction(), jitter.direction);
        }
        // The three-tick phase: reset 2400 at update 0, then 1400, 400.
        for live in store.projectiles() {
            assert_eq!(
                live.timer_units(),
                2400 - 1000 * (update % 3) as i64,
                "update {update} timer"
            );
        }
        if update == 0 {
            // Tick 0 positions: jitter direction is applied before motion;
            // halfstep 0 raw is floor(A / 60), halfstep 1 is floor(2A / 60).
            let directions: std::collections::BTreeMap<u64, Turn> = jitter_events
                .iter()
                .map(|jitter| (jitter.projectile_id.get(), jitter.direction))
                .collect();
            let moved: Vec<&MovementTrace> = result
                .events
                .iter()
                .filter_map(|event| match event {
                    ProjectileEvent::Moved(trace) => Some(trace),
                    _ => None,
                })
                .collect();
            assert_eq!(moved.len(), 10);
            for trace in moved {
                let direction = directions[&trace.projectile_id.get()];
                let (ux, uy) = UnitVector::from_turn(direction).raw_components();
                let ax = i64::from(ux) * 252;
                let ay = i64::from(uy) * 252;
                let half = i64::from(trace.half_step) + 1;
                let expected_x = ((ax * half).div_euclid(60)) as i32;
                let expected_y = ((ay * half).div_euclid(60)) as i32;
                assert_eq!(
                    trace.position,
                    WorldPoint::from_raw(expected_x, expected_y).unwrap(),
                    "update 0 halfstep {}",
                    trace.half_step
                );
            }
        }
    }
    assert_eq!(store.len(), 5);

    // Expiry tick: source runs onFly before the life <= 0 check, so a
    // Charged Bolt spark whose timer is due still draws jitter and expires
    // before any motion or collision.
    let mut store = ProjectileStore::new();
    let mut spawn = spawn_for(rules.charged_bolt(), origin, Turn::ZERO);
    spawn.lifetime_units = 1000;
    store.spawn(spawn).unwrap();
    let mut streams = rng(seed);
    let result = step(&mut store, &mut streams, 0, &[target_at(1, 0, 0, 15)]).unwrap();
    assert_eq!(result.events.len(), 2);
    assert!(matches!(result.events[0], ProjectileEvent::Jitter(_)));
    match &result.events[1] {
        ProjectileEvent::Expired(expiry) => {
            assert_eq!(expiry.reason, ExpiryReason::Lifetime);
            assert_eq!(expiry.position, origin);
        }
        other => panic!("expected lifetime expiry, got {other:?}"),
    }
    assert!(result.hits.is_empty());
    assert!(store.is_empty());
    assert_eq!(streams.gameplay().draw_count(), 1);
}

#[test]
fn fractional_halfsteps_preserve_exact_long_term_rate_and_remainders() {
    let rules = rules();
    let origin = point_units(0, 0);
    let mut store = ProjectileStore::new();
    store
        .spawn(spawn_for(rules.fire_bolt(), origin, Turn::ZERO))
        .unwrap();
    store
        .spawn(spawn_for(rules.charged_bolt(), origin, Turn::ZERO))
        .unwrap();
    store
        .spawn(spawn_for(rules.ice_bolt(), origin, Turn::ZERO))
        .unwrap();
    // Straight-line rate proof for Charged Bolt without discarding its
    // verified jitter rule: a test-only JSON snapshot fixture sets only the
    // bounded timer high enough that no jitter reset fires during 30 ticks.
    // Charged jitter's own cadence and directions are covered separately.
    let mut store = store_with_timer(&store, ProjectileId::new(2), 1_000_000);
    let mut streams = rng(11);
    let empty: [TargetActor; 0] = [];

    for tick_raw in 0..5 {
        let result = step(&mut store, &mut streams, tick_raw, &empty).unwrap();
        assert_eq!(result.alive.len(), 3);
    }
    // After 5 ticks = 10 halfsteps: Fire 10 * 7 = 70 units exact;
    // Charged 10 * 4.2 = 42 units exact (no .2 remainder lost);
    // Ice 10 * 5.333... = floor(10 * 20_971_520 / 60) raw with remainder 20.
    let fire_p = store.get_required(ProjectileId::new(1)).unwrap();
    assert_eq!(fire_p.position(), point_units(70, 0));
    assert_eq!(fire_p.residual_x(), 0);
    let charged_p = store.get_required(ProjectileId::new(2)).unwrap();
    assert_eq!(charged_p.position(), point_units(42, 0));
    assert_eq!(charged_p.residual_x(), 0);
    let ice_p = store.get_required(ProjectileId::new(3)).unwrap();
    assert_eq!(
        ice_p.position(),
        WorldPoint::from_raw(3_495_253, 0).unwrap()
    );
    assert_eq!(ice_p.residual_x(), 20);

    for tick_raw in 5..30 {
        let result = step(&mut store, &mut streams, tick_raw, &empty).unwrap();
        assert_eq!(result.alive.len(), 3);
    }
    // After 30 ticks = 60 halfsteps each projectile advances exactly its
    // speed in world units and all rational remainders return to zero.
    let fire_p = store.get_required(ProjectileId::new(1)).unwrap();
    assert_eq!(fire_p.position(), point_units(420, 0));
    assert_eq!(fire_p.residual_x(), 0);
    assert_eq!(fire_p.timer_units(), -30_000);
    let charged_p = store.get_required(ProjectileId::new(2)).unwrap();
    assert_eq!(charged_p.position(), point_units(252, 0));
    assert_eq!(charged_p.residual_x(), 0);
    assert_eq!(charged_p.timer_units(), 970_000);
    let ice_p = store.get_required(ProjectileId::new(3)).unwrap();
    assert_eq!(ice_p.position(), point_units(320, 0));
    assert_eq!(ice_p.residual_x(), 0);
    assert_eq!(ice_p.timer_units(), -30_000);
    for live in store.projectiles() {
        assert_eq!(live.residual_y(), 0);
    }
    assert_eq!(streams.gameplay().draw_count(), 0);
    // The updated store stays a valid, serializable snapshot.
    let roundtrip: ProjectileStore =
        serde_json::from_str(&serde_json::to_string(&store).unwrap()).unwrap();
    assert_eq!(roundtrip, store);

    // Arbitrary quantized diagonal angle with fractional components: after
    // 60 halfsteps each axis advances exactly unit_component_raw * speed.
    let mut store = ProjectileStore::new();
    let turn = Turn::from_raw(8192);
    store
        .spawn(spawn_for(rules.charged_bolt(), origin, turn))
        .unwrap();
    let mut store = store_with_timer(&store, ProjectileId::new(1), 1_000_000);
    let mut streams = rng(11);
    for tick_raw in 0..30 {
        let result = step(&mut store, &mut streams, tick_raw, &empty).unwrap();
        assert_eq!(result.alive.len(), 1);
    }
    let (ux, uy) = UnitVector::from_turn(turn).raw_components();
    let expected = WorldPoint::from_raw(
        i32::try_from(i64::from(ux) * 252).unwrap(),
        i32::try_from(i64::from(uy) * 252).unwrap(),
    )
    .unwrap();
    let live = store.get_required(ProjectileId::new(1)).unwrap();
    assert_eq!(live.position(), expected);
    assert_eq!(live.residual_x(), 0);
    assert_eq!(live.residual_y(), 0);
    assert_eq!(streams.gameplay().draw_count(), 0);
}

#[test]
fn lifetime_expires_before_motion_on_exact_time_units() {
    let rules = rules();
    let origin = point_units(0, 0);

    // Fire Bolt life 1.4 s = 42_000 units: moves on updates 1..=41 (last
    // tick with life 1000 > 0), expires before motion on update 42 (life 0).
    let mut store = ProjectileStore::new();
    store
        .spawn(spawn_for(rules.fire_bolt(), origin, Turn::ZERO))
        .unwrap();
    let mut streams = rng(13);
    let empty: [TargetActor; 0] = [];
    for update in 0..41u64 {
        let result = step(&mut store, &mut streams, update, &empty).unwrap();
        assert_eq!(result.alive.len(), 1);
        let moved = result
            .events
            .iter()
            .filter(|event| matches!(event, ProjectileEvent::Moved(_)))
            .count();
        assert_eq!(moved, 2, "update {update}");
    }
    let live = store.get_required(ProjectileId::new(1)).unwrap();
    assert_eq!(live.life_units(), 1000);
    assert_eq!(live.position(), point_units(574, 0));
    let last_position = live.position();
    let result = step(&mut store, &mut streams, 41, &empty).unwrap();
    assert_eq!(result.events.len(), 1);
    match &result.events[0] {
        ProjectileEvent::Expired(expiry) => {
            assert_eq!(expiry.reason, ExpiryReason::Lifetime);
            assert_eq!(expiry.position, last_position);
        }
        other => panic!("expected lifetime expiry, got {other:?}"),
    }
    assert!(result.alive.is_empty());
    assert!(result.hits.is_empty());
    assert!(store.is_empty());

    // Charged Bolt life 2.744 s = 82_320 units: moves on updates 1..=82
    // (life 320 > 0), expires before motion on update 83. Its verified
    // jitter rule stays attached and draws at its 3-tick cadence before the
    // expiry check, but the lifetime boundary itself is unchanged.
    let mut store = ProjectileStore::new();
    store
        .spawn(spawn_for(rules.charged_bolt(), origin, Turn::ZERO))
        .unwrap();
    let mut streams = rng(13);
    for update in 0..82u64 {
        let result = step(&mut store, &mut streams, update, &empty).unwrap();
        assert_eq!(result.alive.len(), 1);
    }
    let live = store.get_required(ProjectileId::new(1)).unwrap();
    assert_eq!(live.life_units(), 320);
    let result = step(&mut store, &mut streams, 82, &empty).unwrap();
    assert_eq!(result.events.len(), 1);
    assert!(matches!(
        result.events[0],
        ProjectileEvent::Expired(ProjectileExpiry {
            reason: ExpiryReason::Lifetime,
            ..
        })
    ));
    assert!(result.hits.is_empty());
    assert!(store.is_empty());
}

#[test]
fn snapshot_roundtrip_continues_identically_and_rejects_tampering() {
    let rules = rules();
    let origin = point_units(0, 0);

    // Ice Bolt mid-flight after one distinct hit: preserves hit id, residual,
    // remaining hits, life and position across JSON roundtrip.
    let mut store = ProjectileStore::new();
    store
        .spawn(spawn_for(rules.ice_bolt(), origin, Turn::ZERO))
        .unwrap();
    let mut streams = rng(17);
    let first_targets = [target_at(1, 0, 0, 11)];
    step(&mut store, &mut streams, 0, &first_targets).unwrap();
    let value = serde_json::to_value(&store).unwrap();
    assert_json_integer_only(&value);
    assert_eq!(value["schema_version"], 1);
    assert_eq!(value["projectiles"][0]["hit_ids"], json!([1]));
    let text = serde_json::to_string(&store).unwrap();
    let mut restored: ProjectileStore = serde_json::from_str(&text).unwrap();
    assert_eq!(restored, store);
    restored.validate_snapshot().unwrap();

    let second_targets = [
        target_at(1, 0, 0, 11),
        target_at(2, 16, 0, 11),
        target_at(3, 16, 0, 11),
    ];
    let mut restored_streams = streams.clone();
    let mut original = store;
    let left = step(&mut original, &mut streams, 1, &second_targets).unwrap();
    let right = step(&mut restored, &mut restored_streams, 1, &second_targets).unwrap();
    assert_eq!(left, right);
    assert_eq!(
        serde_json::to_string(&original).unwrap(),
        serde_json::to_string(&restored).unwrap()
    );
    assert_eq!(streams, restored_streams);
    assert_eq!(left.hits.len(), 1);
    assert_eq!(left.hits[0].target, foe(2));
    assert!(original.is_empty());

    // Charged Bolt continuation mid-flight with jitter timer and residual.
    let mut state = known_only(SkillKind::ChargedBolt);
    let mut charged_store = ProjectileStore::new();
    let mut charged_rng = rng(0x1234_5678);
    let far = [target_at(1, 400, 0, 11)];
    step_skill_casts(
        &rules,
        &mut state,
        &mut charged_store,
        &mut charged_rng,
        origin,
        &far,
    )
    .unwrap();
    step(&mut charged_store, &mut charged_rng, 0, &far).unwrap();
    step(&mut charged_store, &mut charged_rng, 1, &far).unwrap();
    let charged_value = serde_json::to_value(&charged_store).unwrap();
    assert_json_integer_only(&charged_value);
    assert!(charged_value["projectiles"][0]["residual_x"].is_number());
    assert_eq!(charged_value["projectiles"][0]["timer_units"], 1400);
    let restored_charged: ProjectileStore =
        serde_json::from_str(&serde_json::to_string(&charged_store).unwrap()).unwrap();
    assert_eq!(restored_charged, charged_store);
    let mut original_store = restored_charged.clone();
    let mut restored_store = restored_charged;
    let mut original_rng = charged_rng.clone();
    let mut restored_rng = charged_rng;
    for update in 2..=8u64 {
        let left = step(&mut original_store, &mut original_rng, update, &far).unwrap();
        let right = step(&mut restored_store, &mut restored_rng, update, &far).unwrap();
        assert_eq!(left, right, "update {update}");
        assert_eq!(
            serde_json::to_string(&original_store).unwrap(),
            serde_json::to_string(&restored_store).unwrap(),
            "update {update} store bytes"
        );
        assert_eq!(original_rng, restored_rng, "update {update} rng");
    }
}

#[test]
fn snapshot_tampering_is_rejected_explicitly() {
    let rules = rules();
    let origin = point_units(0, 0);
    let mut store = ProjectileStore::new();
    store
        .spawn(spawn_for(rules.ice_bolt(), origin, Turn::ZERO))
        .unwrap();
    let mut streams = rng(19);
    step(&mut store, &mut streams, 0, &[target_at(1, 0, 0, 11)]).unwrap();
    let good = serde_json::to_value(&store).unwrap();
    assert!(serde_json::from_value::<ProjectileStore>(good.clone()).is_ok());

    let mut bad_values = Vec::new();
    let mut wrong_schema = good.clone();
    wrong_schema["schema_version"] = json!(2);
    bad_values.push(("wrong schema", wrong_schema));
    let mut unknown = good.clone();
    unknown["extra"] = json!(1);
    bad_values.push(("unknown field", unknown));
    let mut missing = good.clone();
    missing.as_object_mut().unwrap().remove("next_id");
    bad_values.push(("missing field", missing));
    let mut zero_next = good.clone();
    zero_next["next_id"] = json!(0);
    bad_values.push(("zero next_id", zero_next));
    let mut too_large_next = good.clone();
    too_large_next["next_id"] = json!(MAX_SAFE_INTEGER + 1);
    bad_values.push(("unsafe next_id", too_large_next));
    let mut id_not_below_next = good.clone();
    id_not_below_next["next_id"] = json!(1);
    bad_values.push(("id not below next_id", id_not_below_next));
    let mut zero_life = good.clone();
    zero_life["projectiles"][0]["life_units"] = json!(0);
    bad_values.push(("zero life", zero_life));
    let mut too_large_life = good.clone();
    too_large_life["projectiles"][0]["life_units"] = json!(MAX_PROJECTILE_TIME_UNITS + 1);
    bad_values.push(("unsafe life", too_large_life));
    let mut too_large_timer = good.clone();
    too_large_timer["projectiles"][0]["timer_units"] = json!(MAX_PROJECTILE_TIME_UNITS + 1);
    bad_values.push(("unsafe timer", too_large_timer));
    let mut zero_hits = good.clone();
    zero_hits["projectiles"][0]["hits_remaining"] = json!(0);
    bad_values.push(("zero hits remaining", zero_hits));
    let mut residual_x = good.clone();
    residual_x["projectiles"][0]["residual_x"] = json!(60);
    bad_values.push(("residual x 60", residual_x));
    let mut residual_y = good.clone();
    residual_y["projectiles"][0]["residual_y"] = json!(60);
    bad_values.push(("residual y 60", residual_y));
    let mut negative_chill = good.clone();
    negative_chill["projectiles"][0]["chill_units"] = json!(-1);
    bad_values.push(("negative chill", negative_chill));
    let mut negative_radius = good.clone();
    negative_radius["projectiles"][0]["radius"] = json!(-1);
    bad_values.push(("negative radius", negative_radius));
    let mut unsorted_hits = good.clone();
    unsorted_hits["projectiles"][0]["hit_ids"] = json!([2, 1]);
    bad_values.push(("unsorted hit ids", unsorted_hits));
    let mut duplicate_hits = good.clone();
    duplicate_hits["projectiles"][0]["hit_ids"] = json!([1, 1]);
    bad_values.push(("duplicate hit ids", duplicate_hits));
    let mut wrong_element = good.clone();
    wrong_element["projectiles"][0]["element"] = json!("Fire");
    bad_values.push(("element mismatch", wrong_element));
    let mut float_life = good.clone();
    float_life["projectiles"][0]["life_units"] = json!(41_000.5);
    bad_values.push(("float life", float_life));
    let mut bad_jitter = good.clone();
    bad_jitter["projectiles"][0]["jitter"] = json!({
        "draws_per_tick": 2,
        "timer_reset_units": 2400,
        "veer_half_turn": 5215
    });
    bad_values.push(("bad jitter draws", bad_jitter));
    let mut bad_jitter_veer = good.clone();
    bad_jitter_veer["projectiles"][0]["jitter"] = json!({
        "draws_per_tick": 1,
        "timer_reset_units": 2400,
        "veer_half_turn": 32769
    });
    bad_values.push(("bad jitter veer", bad_jitter_veer));
    let mut missing_field = good.clone();
    missing_field["projectiles"][0]
        .as_object_mut()
        .unwrap()
        .remove("residual_x");
    bad_values.push(("missing projectile field", missing_field));
    let mut duplicate_ids = good.clone();
    let projectile = duplicate_ids["projectiles"][0].clone();
    duplicate_ids["projectiles"] = json!([projectile.clone(), projectile]);
    duplicate_ids["next_id"] = json!(3);
    bad_values.push(("duplicate projectile ids", duplicate_ids));
    let mut unsorted_ids = good.clone();
    let mut second = unsorted_ids["projectiles"][0].clone();
    second["id"] = json!(2);
    unsorted_ids["projectiles"] = json!([second, unsorted_ids["projectiles"][0].clone()]);
    unsorted_ids["next_id"] = json!(3);
    bad_values.push(("unsorted projectile ids", unsorted_ids));

    for (label, value) in bad_values {
        assert!(
            serde_json::from_value::<ProjectileStore>(value).is_err(),
            "{label} must be rejected"
        );
    }
}

#[test]
fn update_rolls_back_atomically_on_world_bounds_target_and_radius_errors() {
    let rules = rules();
    let empty: [TargetActor; 0] = [];

    // Moving beyond the bounded Q16.16 world coordinate range fails typed and
    // leaves the live projectile and RNG exactly unchanged. A Fire Bolt
    // starting 400_000 raw below MAX_WORLD_COORD_RAW steps 458_752 raw into
    // the i32 headroom above the gameplay bound, so `WorldCoord::from_raw`
    // fails OutOfRange; a step from MAX_WORLD_COORD_RAW itself crosses i32
    // and fails explicit Bounds.
    let slow_edge = WorldPoint::from_raw(MAX_WORLD_COORD_RAW - 400_000, 0).unwrap();
    let mut store = ProjectileStore::new();
    store
        .spawn(spawn_for(rules.fire_bolt(), slow_edge, Turn::ZERO))
        .unwrap();
    let mut streams = rng(23);
    let store_before = store.clone();
    let rng_before = streams.clone();
    let error = step(&mut store, &mut streams, 0, &empty).unwrap_err();
    assert_eq!(error, ProjectileError::Math(GeometryError::OutOfRange));
    assert_eq!(store, store_before);
    assert_eq!(streams, rng_before);

    let edge = WorldPoint::from_raw(MAX_WORLD_COORD_RAW, 0).unwrap();
    let mut store = ProjectileStore::new();
    store
        .spawn(spawn_for(rules.fire_bolt(), edge, Turn::ZERO))
        .unwrap();
    let mut streams = rng(23);
    let store_before = store.clone();
    let rng_before = streams.clone();
    let error = step(&mut store, &mut streams, 0, &empty).unwrap_err();
    assert!(matches!(
        error,
        ProjectileError::Bounds {
            field: "position.x",
            ..
        }
    ));
    assert_eq!(store, store_before);
    assert_eq!(streams, rng_before);

    // Negative target radius is a typed bounds error.
    let mut store = ProjectileStore::new();
    store
        .spawn(spawn_for(rules.fire_bolt(), point_units(0, 0), Turn::ZERO))
        .unwrap();
    let mut streams = rng(23);
    let store_before = store.clone();
    let rng_before = streams.clone();
    let mut negative = target_at(1, 10, 0, 1);
    negative.radius = WorldCoord::from_raw(-1).unwrap();
    let error = step(&mut store, &mut streams, 0, &[negative]).unwrap_err();
    assert!(matches!(
        error,
        ProjectileError::Bounds {
            field: "target.radius",
            ..
        }
    ));
    assert_eq!(store, store_before);
    assert_eq!(streams, rng_before);

    // Duplicate target identities are rejected instead of producing
    // nondeterministic duplicate collision records.
    let mut streams = rng(23);
    let duplicated = [target_at(1, 10, 0, 1), target_at(1, 20, 0, 1)];
    let error = step(&mut store, &mut streams, 0, &duplicated).unwrap_err();
    assert!(matches!(
        error,
        ProjectileError::Bounds {
            field: "targets",
            ..
        }
    ));
    assert_eq!(store, store_before);
    assert_eq!(streams, rng_before);

    // Radius sum overflow while colliding with a huge target fails typed and
    // rolls back the half-step movement/residual/life.
    let huge = coord_units(MAX_WORLD_COORD_RAW / 65_536);
    let mut store = ProjectileStore::new();
    let mut spawn = spawn_for(rules.fire_bolt(), point_units(0, 0), Turn::ZERO);
    spawn.radius = WorldCoord::from_raw(MAX_WORLD_COORD_RAW).unwrap();
    store.spawn(spawn).unwrap();
    let mut streams = rng(23);
    let store_before = store.clone();
    let rng_before = streams.clone();
    let big_target = TargetActor::new(foe(1), point_units(0, 0), coord_units(32_000));
    let _ = huge;
    let error = step(&mut store, &mut streams, 0, &[big_target]).unwrap_err();
    assert_eq!(error, ProjectileError::Math(GeometryError::Overflow));
    assert_eq!(store, store_before);
    assert_eq!(streams, rng_before);
}

#[test]
fn fire_cast_and_projectile_phase_hit_same_tick_for_21_at_7_units() {
    let rules = rules();
    let origin = point_units(0, 0);
    let mut state = known_only(SkillKind::FireBolt);
    let mut store = ProjectileStore::new();
    let mut streams = rng(0x1234_5678);
    let rng_before = streams.clone();
    let targets = [target_at(1, 7, 0, 1)];
    let cast = step_skill_casts(
        &rules,
        &mut state,
        &mut store,
        &mut streams,
        origin,
        &targets,
    )
    .unwrap();
    assert_eq!(cast.created.len(), 1);
    assert_eq!(cast.created[0].position, origin);
    // Same tick's projectile phase: Fire Bolt moves 7 units in halfstep 0
    // and collides, dealing 21 once and expiring.
    let result = step(&mut store, &mut streams, 0, &targets).unwrap();
    assert_eq!(streams, rng_before);
    assert_eq!(result.hits.len(), 1);
    let hit = &result.hits[0];
    assert_eq!(hit.target, foe(1));
    assert_eq!(hit.damage, DamageResult::Ordinary { amount: 21 });
    assert_eq!(hit.element, Element::Fire);
    assert_eq!(hit.half_step, 0);
    assert_eq!(hit.projectile_position, point_units(7, 0));
    assert_eq!(hit.hits_remaining, 0);
    assert!(hit.projectile_removed);
    assert_eq!(result.events.len(), 3); // Moved0, Hit, Expired
    assert!(matches!(
        result.events[2],
        ProjectileEvent::Expired(ProjectileExpiry {
            reason: ExpiryReason::HitConsumed,
            ..
        })
    ));
    assert!(result.alive.is_empty());
    assert!(store.is_empty());
}

#[test]
fn collision_math_failure_rolls_back_earlier_projectile_hits_in_same_update() {
    let rules = rules();
    let origin = point_units(0, 0);
    let mut store = ProjectileStore::new();
    store
        .spawn(spawn_for(rules.fire_bolt(), origin, Turn::ZERO))
        .unwrap();
    let mut huge = spawn_for(rules.ice_bolt(), origin, Turn::ZERO);
    huge.radius = WorldCoord::from_raw(MAX_WORLD_COORD_RAW).unwrap();
    store.spawn(huge).unwrap();
    let mut streams = rng(0x1234_5678);
    let store_before = store.clone();
    let rng_before = streams.clone();
    // Target radius 100 units: Fire Bolt (radius 5) hits it on halfstep 0,
    // while Ice Bolt's MAX_WORLD_COORD_RAW radius overflows the checked radius
    // sum on its collision test. The whole update must roll back, including
    // the first projectile's staged hit/removal and movement.
    let targets = [TargetActor::new(foe(1), origin, coord_units(100))];
    let error = step(&mut store, &mut streams, 0, &targets).unwrap_err();
    assert_eq!(error, ProjectileError::Math(GeometryError::Overflow));
    assert_eq!(store, store_before);
    assert_eq!(streams, rng_before);
    assert_eq!(store.len(), 2);
}

#[test]
fn quantization_helpers_have_explicit_bounded_semantics() {
    assert_eq!(centered_u32_to_turn_offset(0, 6258).unwrap(), -6258);
    assert_eq!(centered_u32_to_turn_offset(1 << 31, 6258).unwrap(), 0);
    assert_eq!(centered_u32_to_turn_offset(u32::MAX, 6258).unwrap(), 6258);
    assert_eq!(
        centered_u32_to_turn_offset(0xC000_0000, 6258).unwrap(),
        3129
    );
    assert_eq!(
        centered_u32_to_turn_offset(0x4000_0000, 6258).unwrap(),
        -3129
    );
    assert_eq!(centered_u32_to_turn_offset(u32::MAX, 0).unwrap(), 0);
    assert!(centered_u32_to_turn_offset(0, 32_769).is_err());
    assert_eq!(apply_turn_delta(Turn::ZERO, -1).raw(), 65_535);
    assert_eq!(apply_turn_delta(Turn::ZERO, 1).raw(), 1);
    assert_eq!(apply_turn_delta(Turn::THREE_QUARTERS, 16_384), Turn::ZERO);
    assert_eq!(half_steps_per_tick(), 2);
    assert_eq!(half_step_denominator(), 60);
}

fn valid_store(rule: &SkillRule) -> ProjectileStore {
    let mut store = ProjectileStore::new();
    store
        .spawn(spawn_for(rule, point_units(0, 0), Turn::ZERO))
        .unwrap();
    store
}

fn snapshot_deserialize_error(value: Value) -> String {
    let text = serde_json::to_string(&value).expect("tampered value serializes for parse test");
    serde_json::from_str::<ProjectileStore>(&text)
        .expect_err("tampered snapshot must be rejected")
        .to_string()
}

#[test]
fn per_skill_spawn_invariants_reject_typed_before_allocation_and_rng() {
    let rules = rules();
    let origin = point_units(0, 0);
    let fire = spawn_for(rules.fire_bolt(), origin, Turn::ZERO);
    let charged = spawn_for(rules.charged_bolt(), origin, Turn::ZERO);
    let ice = spawn_for(rules.ice_bolt(), origin, Turn::ZERO);
    let wrong_veer = JitterSpec {
        veer_half_turn: CHARGED_BOLT_VEER_HALF_TURN - 1,
        ..CHARGED_BOLT_JITTER
    };
    let invalid_cases: Vec<(&str, ProjectileSpawn, &'static str)> = vec![
        (
            "Fire Bolt must reject the Charged jitter rule",
            ProjectileSpawn {
                jitter: Some(CHARGED_BOLT_JITTER),
                ..fire.clone()
            },
            "spawn.jitter",
        ),
        (
            "Fire Bolt must reject jitter even with mismatched veer",
            ProjectileSpawn {
                jitter: Some(wrong_veer),
                ..fire.clone()
            },
            "spawn.jitter",
        ),
        (
            "Fire Bolt must reject chill units",
            ProjectileSpawn {
                chill_units: 36_000,
                ..fire.clone()
            },
            "spawn.chill_units",
        ),
        (
            "Fire Bolt must reject pierce 1",
            ProjectileSpawn {
                pierce_count: 1,
                ..fire.clone()
            },
            "spawn.pierce_count",
        ),
        (
            "Charged Bolt requires its verified jitter rule",
            ProjectileSpawn {
                jitter: None,
                ..charged.clone()
            },
            "spawn.jitter",
        ),
        (
            "Charged Bolt rejects a different veer half-turn",
            ProjectileSpawn {
                jitter: Some(JitterSpec {
                    veer_half_turn: CHARGED_BOLT_VEER_HALF_TURN - 1,
                    ..CHARGED_BOLT_JITTER
                }),
                ..charged.clone()
            },
            "spawn.jitter",
        ),
        (
            "Charged Bolt rejects a different reset timer",
            ProjectileSpawn {
                jitter: Some(JitterSpec {
                    timer_reset_units: 2_401,
                    ..CHARGED_BOLT_JITTER
                }),
                ..charged.clone()
            },
            "spawn.jitter",
        ),
        (
            "Charged Bolt must reject chill units",
            ProjectileSpawn {
                chill_units: 36_000,
                ..charged.clone()
            },
            "spawn.chill_units",
        ),
        (
            "Charged Bolt must reject pierce 1",
            ProjectileSpawn {
                pierce_count: 1,
                ..charged.clone()
            },
            "spawn.pierce_count",
        ),
        (
            "Ice Bolt must reject jitter",
            ProjectileSpawn {
                jitter: Some(CHARGED_BOLT_JITTER),
                ..ice.clone()
            },
            "spawn.jitter",
        ),
        (
            "Ice Bolt must reject zero chill",
            ProjectileSpawn {
                chill_units: 0,
                ..ice.clone()
            },
            "spawn.chill_units",
        ),
        (
            "Ice Bolt must reject chill off by one unit",
            ProjectileSpawn {
                chill_units: 35_999,
                ..ice.clone()
            },
            "spawn.chill_units",
        ),
        (
            "Ice Bolt must reject pierce 0",
            ProjectileSpawn {
                pierce_count: 0,
                ..ice.clone()
            },
            "spawn.pierce_count",
        ),
        (
            "Ice Bolt must reject pierce 2",
            ProjectileSpawn {
                pierce_count: 2,
                ..ice.clone()
            },
            "spawn.pierce_count",
        ),
    ];

    let mut store = ProjectileStore::new();
    let streams = rng(0x1234_5678);
    let rng_before = streams.clone();
    for (label, bad, expected_field) in invalid_cases {
        let error = store.spawn(bad).unwrap_err();
        assert!(
            matches!(error, ProjectileError::Bounds { field, .. } if field == expected_field),
            "{label}: expected {expected_field}, got {error:?}"
        );
        assert!(store.is_empty(), "{label}: no projectile allocated");
        assert_eq!(store.next_id(), 1, "{label}: id not consumed");
        assert_eq!(streams, rng_before, "{label}: rng untouched");
    }

    // Repeating an invalid spawn and then a valid one allocates the exact
    // same first id/position as a fresh store with no RNG drift.
    let error = store
        .spawn(ProjectileSpawn {
            jitter: Some(CHARGED_BOLT_JITTER),
            chill_units: 36_000,
            ..fire.clone()
        })
        .unwrap_err();
    assert!(matches!(
        error,
        ProjectileError::Bounds {
            field: "spawn.jitter",
            ..
        }
    ));
    let created_fire = store.spawn(fire.clone()).unwrap();
    assert_eq!(created_fire.id, ProjectileId::new(1));
    assert_eq!(created_fire.position, origin);
    assert_eq!(created_fire.hits_remaining, 1);
    assert_eq!(created_fire.chill_units, 0);
    assert_eq!(created_fire.jitter, None);
    assert_eq!(store.next_id(), 2);
    let created_charged = store.spawn(charged.clone()).unwrap();
    assert_eq!(created_charged.id, ProjectileId::new(2));
    assert_eq!(created_charged.hits_remaining, 1);
    assert_eq!(created_charged.chill_units, 0);
    assert_eq!(created_charged.jitter, Some(CHARGED_BOLT_JITTER));
    let created_ice = store.spawn(ice.clone()).unwrap();
    assert_eq!(created_ice.id, ProjectileId::new(3));
    assert_eq!(created_ice.hits_remaining, 2);
    assert_eq!(created_ice.chill_units, ICE_BOLT_CHILL_UNITS);
    assert_eq!(created_ice.jitter, None);
    assert_eq!(streams, rng_before);
    assert_eq!(store.len(), 3);
}

#[test]
fn per_skill_snapshot_invariants_reject_tampering_and_min_timer_is_typed() {
    let rules = rules();
    let fire = serde_json::to_value(valid_store(rules.fire_bolt())).unwrap();
    let charged = serde_json::to_value(valid_store(rules.charged_bolt())).unwrap();
    let ice = serde_json::to_value(valid_store(rules.ice_bolt())).unwrap();
    let jitter_json = json!(CHARGED_BOLT_JITTER);

    let invalid: Vec<(&str, Value)> = vec![
        ("Fire with valid jitter", {
            let mut v = fire.clone();
            v["projectiles"][0]["jitter"] = jitter_json.clone();
            v
        }),
        ("Fire with chill", {
            let mut v = fire.clone();
            v["projectiles"][0]["chill_units"] = json!(36_000);
            v
        }),
        ("Fire with hits_remaining 2", {
            let mut v = fire.clone();
            v["projectiles"][0]["hits_remaining"] = json!(2);
            v
        }),
        ("Fire with hit history", {
            let mut v = fire.clone();
            v["projectiles"][0]["hit_ids"] = json!([7]);
            v
        }),
        ("Charged without jitter", {
            let mut v = charged.clone();
            v["projectiles"][0]["jitter"] = json!(null);
            v
        }),
        ("Charged with chill", {
            let mut v = charged.clone();
            v["projectiles"][0]["chill_units"] = json!(36_000);
            v
        }),
        ("Charged with hits_remaining 2", {
            let mut v = charged.clone();
            v["projectiles"][0]["hits_remaining"] = json!(2);
            v
        }),
        ("Charged with hit history", {
            let mut v = charged.clone();
            v["projectiles"][0]["hit_ids"] = json!([7]);
            v
        }),
        ("Ice with jitter", {
            let mut v = ice.clone();
            v["projectiles"][0]["jitter"] = jitter_json.clone();
            v
        }),
        ("Ice with zero chill", {
            let mut v = ice.clone();
            v["projectiles"][0]["chill_units"] = json!(0);
            v
        }),
        ("Ice with chill off by one", {
            let mut v = ice.clone();
            v["projectiles"][0]["chill_units"] = json!(35_999);
            v
        }),
        ("Ice with two remaining hits and one history id", {
            let mut v = ice.clone();
            v["projectiles"][0]["hits_remaining"] = json!(2);
            v["projectiles"][0]["hit_ids"] = json!([7]);
            v
        }),
        ("Ice with one remaining hit and empty history", {
            let mut v = ice.clone();
            v["projectiles"][0]["hits_remaining"] = json!(1);
            v["projectiles"][0]["hit_ids"] = json!([]);
            v
        }),
        ("Ice with one remaining hit and two history ids", {
            let mut v = ice.clone();
            v["projectiles"][0]["hits_remaining"] = json!(1);
            v["projectiles"][0]["hit_ids"] = json!([7, 8]);
            v
        }),
        ("Fire with i64::MIN timer", {
            let mut v = fire.clone();
            v["projectiles"][0]["timer_units"] = json!(i64::MIN);
            v
        }),
        ("Fire with i64::MAX timer", {
            let mut v = fire.clone();
            v["projectiles"][0]["timer_units"] = json!(i64::MAX);
            v
        }),
        ("Fire with timer below -MAX", {
            let mut v = fire.clone();
            v["projectiles"][0]["timer_units"] = json!(-MAX_PROJECTILE_TIME_UNITS - 1);
            v
        }),
        ("Fire with timer above MAX", {
            let mut v = fire.clone();
            v["projectiles"][0]["timer_units"] = json!(MAX_PROJECTILE_TIME_UNITS + 1);
            v
        }),
        ("Fire with i64::MIN chill", {
            let mut v = fire.clone();
            v["projectiles"][0]["chill_units"] = json!(i64::MIN);
            v
        }),
        ("Fire with i64::MIN life", {
            let mut v = fire.clone();
            v["projectiles"][0]["life_units"] = json!(i64::MIN);
            v
        }),
        ("Ice with i64::MIN timer", {
            let mut v = ice.clone();
            v["projectiles"][0]["timer_units"] = json!(i64::MIN);
            v
        }),
        ("Charged with i64::MIN timer", {
            let mut v = charged.clone();
            v["projectiles"][0]["timer_units"] = json!(i64::MIN);
            v
        }),
    ];
    // Boundary values that remain valid snapshots: timer exactly -MAX and
    // -MAX+1000 are accepted; Ice middle history states are exact.
    let mut valid = Vec::new();
    let mut min_timer = fire.clone();
    min_timer["projectiles"][0]["timer_units"] = json!(-MAX_PROJECTILE_TIME_UNITS);
    valid.push(("Fire with timer -MAX", min_timer));
    let mut near_min = fire.clone();
    near_min["projectiles"][0]["timer_units"] = json!(-MAX_PROJECTILE_TIME_UNITS + 1000);
    valid.push(("Fire with timer -MAX+1000", near_min));
    let mut ice_mid = ice.clone();
    ice_mid["projectiles"][0]["hits_remaining"] = json!(1);
    ice_mid["projectiles"][0]["hit_ids"] = json!([7]);
    valid.push(("Ice with one remaining hit and one history id", ice_mid));
    let mut ice_fresh = ice.clone();
    ice_fresh["projectiles"][0]["hits_remaining"] = json!(2);
    ice_fresh["projectiles"][0]["hit_ids"] = json!([]);
    valid.push(("Ice with two remaining hits and empty history", ice_fresh));

    for (label, value) in invalid {
        let message = snapshot_deserialize_error(value);
        assert!(
            message.contains("invalid projectile snapshot"),
            "{label}: expected typed InvalidSnapshot, got {message}"
        );
        if label.contains("timer") {
            assert!(
                message.contains("timer units"),
                "{label}: expected typed timer bound detail, got {message}"
            );
        }
        if label.contains("life") {
            assert!(
                message.contains("life units"),
                "{label}: expected typed life bound detail, got {message}"
            );
        }
    }
    for (label, value) in valid {
        let text = serde_json::to_string(&value).unwrap();
        let restored: ProjectileStore = serde_json::from_str(&text)
            .unwrap_or_else(|error| panic!("{label} must stay valid: {error}"));
        restored.validate_snapshot().unwrap();
    }
}

#[test]
fn tampered_fire_jitter_chill_is_rejected_without_rotation_or_rng_change() {
    let rules = rules();
    let fire_store = valid_store(rules.fire_bolt());
    let fire_text = serde_json::to_string(&fire_store).unwrap();
    let mut streams = rng(0x1234_5678);
    let rng_before = streams.clone();
    let mut tampered = serde_json::to_value(&fire_store).unwrap();
    tampered["projectiles"][0]["jitter"] = json!(CHARGED_BOLT_JITTER);
    tampered["projectiles"][0]["chill_units"] = json!(36_000);
    let error = snapshot_deserialize_error(tampered);
    assert!(error.contains("invalid projectile snapshot"), "got {error}");
    // Rejection did not touch the original store, its bytes or RNG.
    assert_eq!(serde_json::to_string(&fire_store).unwrap(), fire_text);
    assert_eq!(streams, rng_before);
    assert_eq!(
        fire_store
            .get_required(ProjectileId::new(1))
            .unwrap()
            .direction(),
        Turn::ZERO
    );
    // Stepping the valid Fire projectile neither rotates it nor draws RNG.
    let mut store = fire_store;
    let empty: [TargetActor; 0] = [];
    let result = step(&mut store, &mut streams, 0, &empty).unwrap();
    assert_eq!(streams, rng_before);
    assert_eq!(result.alive.len(), 1);
    assert_eq!(result.alive[0].direction(), Turn::ZERO);
    assert_eq!(result.alive[0].position(), point_units(14, 0));
    assert_eq!(
        result
            .events
            .iter()
            .filter(|event| matches!(event, ProjectileEvent::Jitter(_)))
            .count(),
        0
    );
}

#[test]
fn timer_units_decrement_is_bounds_checked_before_assignment_with_rollback() {
    let rules = rules();
    let empty: [TargetActor; 0] = [];
    let fire_store = valid_store(rules.fire_bolt());
    let fire_id = ProjectileId::new(1);

    for (label, timer) in [
        ("exact -MAX", -MAX_PROJECTILE_TIME_UNITS),
        ("-MAX + 999", -MAX_PROJECTILE_TIME_UNITS + 999),
    ] {
        let mut store = store_with_timer(&fire_store, fire_id, timer);
        assert_eq!(
            store.get_required(fire_id).unwrap().timer_units(),
            timer,
            "{label}: pre-decrement valid snapshot"
        );
        let bytes_before = serde_json::to_string(&store).unwrap();
        let store_before = store.clone();
        let mut streams = rng(0x1234_5678);
        let rng_before = streams.clone();
        let error = step(&mut store, &mut streams, 0, &empty).unwrap_err();
        assert!(
            matches!(
                error,
                ProjectileError::Bounds {
                    field: "timer_units",
                    ..
                }
            ),
            "{label}: expected typed timer bounds error, got {error:?}"
        );
        assert_eq!(store, store_before, "{label}: store rolled back");
        assert_eq!(
            serde_json::to_string(&store).unwrap(),
            bytes_before,
            "{label}: snapshot bytes identical after rejected update"
        );
        assert_eq!(streams, rng_before, "{label}: RNG untouched/rolled back");
    }

    // -MAX + 1000 decrements to exactly -MAX, stays serializable and moves.
    let mut store = store_with_timer(
        &fire_store,
        fire_id,
        -MAX_PROJECTILE_TIME_UNITS + TIME_UNITS_PER_TICK,
    );
    let mut streams = rng(0x1234_5678);
    let result = step(&mut store, &mut streams, 0, &empty).unwrap();
    assert_eq!(result.alive.len(), 1);
    assert_eq!(result.alive[0].timer_units(), -MAX_PROJECTILE_TIME_UNITS);
    assert_eq!(result.alive[0].position(), point_units(14, 0));
    assert_eq!(streams.gameplay().draw_count(), 0);
    let roundtrip: ProjectileStore =
        serde_json::from_str(&serde_json::to_string(&store).unwrap()).unwrap();
    assert_eq!(roundtrip, store);

    // Charged Bolt at exact -MAX fails before any jitter draw/rotation.
    let charged_store = valid_store(rules.charged_bolt());
    let mut charged_min = store_with_timer(&charged_store, fire_id, -MAX_PROJECTILE_TIME_UNITS);
    let bytes_before = serde_json::to_string(&charged_min).unwrap();
    let store_before = charged_min.clone();
    let mut streams = rng(0x1234_5678);
    let rng_before = streams.clone();
    let error = step(&mut charged_min, &mut streams, 0, &empty).unwrap_err();
    assert!(matches!(
        error,
        ProjectileError::Bounds {
            field: "timer_units",
            ..
        }
    ));
    assert_eq!(charged_min, store_before);
    assert_eq!(serde_json::to_string(&charged_min).unwrap(), bytes_before);
    assert_eq!(streams, rng_before);
    assert_eq!(
        charged_min.get_required(fire_id).unwrap().direction(),
        Turn::ZERO
    );

    // A Charged -MAX + 1000 snapshot decrements to -MAX (valid) and then its
    // normal jitter reset still replaces the timer with 2400 and draws once.
    let mut charged_ready = store_with_timer(
        &charged_store,
        fire_id,
        -MAX_PROJECTILE_TIME_UNITS + TIME_UNITS_PER_TICK,
    );
    let mut streams = rng(0x1234_5678);
    let result = step(&mut charged_ready, &mut streams, 0, &empty).unwrap();
    assert_eq!(result.alive.len(), 1);
    assert_eq!(
        result.alive[0].timer_units(),
        CHARGED_BOLT_JITTER_RESET_UNITS
    );
    assert_eq!(streams.gameplay().draw_count(), 1);
    assert!(matches!(
        result.events.first(),
        Some(ProjectileEvent::Jitter(_))
    ));
    let roundtrip: ProjectileStore =
        serde_json::from_str(&serde_json::to_string(&charged_ready).unwrap()).unwrap();
    assert_eq!(roundtrip, charged_ready);
}

#[test]
fn physical_fan_and_jitter_radian_quantization_matches_600_500_mrad() {
    // Independent test-side float check (not authoritative simulation
    // arithmetic) of the integer turn quantization against physical radians.
    fn physical_radians(turns: i32) -> f64 {
        f64::from(turns) * std::f64::consts::TAU / 65_536.0
    }
    fn assert_radians(actual: f64, expected: f64, label: &str) {
        assert!(
            (actual - expected).abs() <= 0.001,
            "{label}: actual {actual} expected {expected}"
        );
    }
    let expected_fan: u32 = (0.6_f64 / std::f64::consts::TAU * 65_536.0).round() as u32;
    let expected_veer: u32 = (0.5_f64 / std::f64::consts::TAU * 65_536.0).round() as u32;
    assert_eq!(expected_fan, 6_258);
    assert_eq!(expected_veer, 5_215);
    assert_eq!(radians_decimal_to_turns("0.6").unwrap(), 6_258);
    assert_eq!(radians_decimal_to_turns("0.5").unwrap(), 5_215);
    assert_eq!(CHARGED_BOLT_FAN_HALF_TURN, 6_258);
    assert_eq!(CHARGED_BOLT_VEER_HALF_TURN, 5_215);

    assert_radians(physical_radians(6_258), 0.6, "fan +0.6 rad");
    assert_radians(physical_radians(-6_258), -0.6, "fan -0.6 rad");
    assert_radians(physical_radians(5_215), 0.5, "jitter veer +0.5 rad");
    assert_radians(physical_radians(-5_215), -0.5, "jitter veer -0.5 rad");
    assert_radians(physical_radians(3_129), 0.3, "fan midpoint +0.3 rad");
    assert_radians(physical_radians(-3_129), -0.3, "fan midpoint -0.3 rad");

    // 1.2 rad is a distinct turn count and fails the 0.6-rad threshold:
    // the helper must not over-accept a doubled fan.
    let double_fan = radians_decimal_to_turns("1.2").unwrap();
    assert_eq!(double_fan, 12_516);
    assert_ne!(double_fan, CHARGED_BOLT_FAN_HALF_TURN);
    assert_radians(physical_radians(12_516), 1.2, "unexpected 1.2 rad");
    assert!(physical_radians(12_516).abs() > 0.6 + 0.001);
    assert!(physical_radians(10_430).abs() > 0.6 + 0.001); // 1.0 rad

    // Raw gameplay u32 payload mapping spans exactly [-6258, +6258] turns
    // and matches the independent centered-radian formula within 1 mrad.
    assert_eq!(
        centered_u32_to_turn_offset(0, CHARGED_BOLT_FAN_HALF_TURN).unwrap(),
        -6_258
    );
    assert_eq!(
        centered_u32_to_turn_offset(1 << 31, CHARGED_BOLT_FAN_HALF_TURN).unwrap(),
        0
    );
    assert_eq!(
        centered_u32_to_turn_offset(u32::MAX, CHARGED_BOLT_FAN_HALF_TURN).unwrap(),
        6_258
    );
    assert_eq!(
        centered_u32_to_turn_offset(0xC000_0000, CHARGED_BOLT_FAN_HALF_TURN).unwrap(),
        3_129
    );
    assert_eq!(
        centered_u32_to_turn_offset(0x4000_0000, CHARGED_BOLT_FAN_HALF_TURN).unwrap(),
        -3_129
    );
    for raw in [
        0,
        1,
        1 << 20,
        0x4000_0000,
        1 << 31,
        0xC000_0000,
        u32::MAX - 1,
        u32::MAX,
    ] {
        let offset = centered_u32_to_turn_offset(raw, CHARGED_BOLT_FAN_HALF_TURN).unwrap();
        let actual = physical_radians(offset);
        let centered = (f64::from(raw) - 2_147_483_648.0) / 2_147_483_648.0;
        assert_radians(actual, centered * 0.6, &format!("raw {raw} fan map"));
        assert!(
            actual.abs() <= 0.6 + 0.001,
            "raw {raw} produced {actual} rad outside the 0.6-rad fan"
        );
    }
    for raw in [0, 1 << 31, u32::MAX] {
        let offset = centered_u32_to_turn_offset(raw, CHARGED_BOLT_VEER_HALF_TURN).unwrap();
        let centered = (f64::from(raw) - 2_147_483_648.0) / 2_147_483_648.0;
        assert_radians(
            physical_radians(offset),
            centered * 0.5,
            &format!("raw {raw} veer map"),
        );
    }
}

#[test]
fn angle_scenario_json_golden_is_byte_equal_native_and_wasm() {
    let rules = rules();
    let origin = point_units(0, 0);
    let mut state = known_only(SkillKind::ChargedBolt);
    let mut store = ProjectileStore::new();
    let mut streams = rng(0x1234_5678);
    let targets = [target_at(1, 400, 0, 11)];
    let cast = step_skill_casts(
        &rules,
        &mut state,
        &mut store,
        &mut streams,
        origin,
        &targets,
    )
    .unwrap();
    let step0 = step(&mut store, &mut streams, 0, &targets).unwrap();
    let step1 = step(&mut store, &mut streams, 1, &targets).unwrap();
    #[derive(serde::Serialize)]
    struct GoldenScenario<'a> {
        cast: &'a SkillPhaseResult,
        step0: &'a ProjectileStepResult,
        step1: &'a ProjectileStepResult,
        store: &'a ProjectileStore,
        rng: &'a RngStreams,
    }
    let combined = GoldenScenario {
        cast: &cast,
        step0: &step0,
        step1: &step1,
        store: &store,
        rng: &streams,
    };
    let actual = serde_json::to_string(&combined).unwrap();
    let value: Value = serde_json::from_str(&actual).unwrap();
    assert_json_integer_only(&value);
    assert_eq!(actual.len(), 10_524, "reviewed golden byte length");
    assert_eq!(
        actual,
        r##"{"cast":{"phase":"Skills","casts":[{"skill":"ChargedBolt","target":{"id":1,"position":{"x":26214400,"y":0},"radius":720896,"aim":0},"projectile_ids":[1,2,3,4,5],"phase":"Skills","cooldown_remaining_units":39800,"cast_share":1,"mana_spent":0,"rng_draws":[{"raw_draw":455919406,"turn_offset":-4929},{"raw_draw":4042750857,"turn_offset":5523},{"raw_draw":4036713555,"turn_offset":5505},{"raw_draw":1004527575,"turn_offset":-3331},{"raw_draw":3885174651,"turn_offset":5064}]}],"created":[{"id":1,"skill":"ChargedBolt","element":"Lightning","position":{"x":0,"y":0},"direction":60607,"speed_units_per_second":252,"damage":11,"radius":262144,"lifetime_units":82320,"hits_remaining":1,"chill_units":0,"jitter":{"draws_per_tick":1,"timer_reset_units":2400,"veer_half_turn":5215}},{"id":2,"skill":"ChargedBolt","element":"Lightning","position":{"x":0,"y":0},"direction":5523,"speed_units_per_second":252,"damage":11,"radius":262144,"lifetime_units":82320,"hits_remaining":1,"chill_units":0,"jitter":{"draws_per_tick":1,"timer_reset_units":2400,"veer_half_turn":5215}},{"id":3,"skill":"ChargedBolt","element":"Lightning","position":{"x":0,"y":0},"direction":5505,"speed_units_per_second":252,"damage":11,"radius":262144,"lifetime_units":82320,"hits_remaining":1,"chill_units":0,"jitter":{"draws_per_tick":1,"timer_reset_units":2400,"veer_half_turn":5215}},{"id":4,"skill":"ChargedBolt","element":"Lightning","position":{"x":0,"y":0},"direction":62205,"speed_units_per_second":252,"damage":11,"radius":262144,"lifetime_units":82320,"hits_remaining":1,"chill_units":0,"jitter":{"draws_per_tick":1,"timer_reset_units":2400,"veer_half_turn":5215}},{"id":5,"skill":"ChargedBolt","element":"Lightning","position":{"x":0,"y":0},"direction":5064,"speed_units_per_second":252,"damage":11,"radius":262144,"lifetime_units":82320,"hits_remaining":1,"chill_units":0,"jitter":{"draws_per_tick":1,"timer_reset_units":2400,"veer_half_turn":5215}}]},"step0":{"phase":"Projectiles","tick":0,"events":[{"Jitter":{"projectile_id":1,"raw_draw":3342903291,"turn_offset":2903,"timer_reset_units":2400,"direction":63510}},{"Moved":{"projectile_id":1,"half_step":0,"position":{"x":270072,"y":-53130},"life_remaining_units":81320}},{"Moved":{"projectile_id":1,"half_step":1,"position":{"x":540145,"y":-106260},"life_remaining_units":81320}},{"Jitter":{"projectile_id":2,"raw_draw":1200158424,"turn_offset":-2301,"timer_reset_units":2400,"direction":3222}},{"Moved":{"projectile_id":2,"half_step":0,"position":{"x":262222,"y":83680},"life_remaining_units":81320}},{"Moved":{"projectile_id":2,"half_step":1,"position":{"x":524445,"y":167361},"life_remaining_units":81320}},{"Jitter":{"projectile_id":3,"raw_draw":1464636653,"turn_offset":-1658,"timer_reset_units":2400,"direction":3847}},{"Moved":{"projectile_id":3,"half_step":0,"position":{"x":256741,"y":99233},"life_remaining_units":81320}},{"Moved":{"projectile_id":3,"half_step":1,"position":{"x":513483,"y":198466},"life_remaining_units":81320}},{"Jitter":{"projectile_id":4,"raw_draw":858599751,"turn_offset":-3130,"timer_reset_units":2400,"direction":59075}},{"Moved":{"projectile_id":4,"half_step":0,"position":{"x":224112,"y":-159806},"life_remaining_units":81320}},{"Moved":{"projectile_id":4,"half_step":1,"position":{"x":448224,"y":-319612},"life_remaining_units":81320}},{"Jitter":{"projectile_id":5,"raw_draw":1533772857,"turn_offset":-1490,"timer_reset_units":2400,"direction":3574}},{"Moved":{"projectile_id":5,"half_step":0,"position":{"x":259249,"y":92479},"life_remaining_units":81320}},{"Moved":{"projectile_id":5,"half_step":1,"position":{"x":518498,"y":184959},"life_remaining_units":81320}}],"alive":[{"id":1,"skill":"ChargedBolt","element":"Lightning","position":{"x":540145,"y":-106260},"direction":63510,"speed_units_per_second":252,"damage":11,"radius":262144,"life_units":81320,"timer_units":2400,"hits_remaining":1,"chill_units":0,"hit_ids":[],"residual_x":12,"residual_y":0,"jitter":{"draws_per_tick":1,"timer_reset_units":2400,"veer_half_turn":5215}},{"id":2,"skill":"ChargedBolt","element":"Lightning","position":{"x":524445,"y":167361},"direction":3222,"speed_units_per_second":252,"damage":11,"radius":262144,"life_units":81320,"timer_units":2400,"hits_remaining":1,"chill_units":0,"hit_ids":[],"residual_x":36,"residual_y":36,"jitter":{"draws_per_tick":1,"timer_reset_units":2400,"veer_half_turn":5215}},{"id":3,"skill":"ChargedBolt","element":"Lightning","position":{"x":513483,"y":198466},"direction":3847,"speed_units_per_second":252,"damage":11,"radius":262144,"life_units":81320,"timer_units":2400,"hits_remaining":1,"chill_units":0,"hit_ids":[],"residual_x":36,"residual_y":48,"jitter":{"draws_per_tick":1,"timer_reset_units":2400,"veer_half_turn":5215}},{"id":4,"skill":"ChargedBolt","element":"Lightning","position":{"x":448224,"y":-319612},"direction":59075,"speed_units_per_second":252,"damage":11,"radius":262144,"life_units":81320,"timer_units":2400,"hits_remaining":1,"chill_units":0,"hit_ids":[],"residual_x":0,"residual_y":24,"jitter":{"draws_per_tick":1,"timer_reset_units":2400,"veer_half_turn":5215}},{"id":5,"skill":"ChargedBolt","element":"Lightning","position":{"x":518498,"y":184959},"direction":3574,"speed_units_per_second":252,"damage":11,"radius":262144,"life_units":81320,"timer_units":2400,"hits_remaining":1,"chill_units":0,"hit_ids":[],"residual_x":24,"residual_y":36,"jitter":{"draws_per_tick":1,"timer_reset_units":2400,"veer_half_turn":5215}}],"hits":[]},"step1":{"phase":"Projectiles","tick":1,"events":[{"Moved":{"projectile_id":1,"half_step":0,"position":{"x":810217,"y":-159390},"life_remaining_units":80320}},{"Moved":{"projectile_id":1,"half_step":1,"position":{"x":1080290,"y":-212520},"life_remaining_units":80320}},{"Moved":{"projectile_id":2,"half_step":0,"position":{"x":786668,"y":251042},"life_remaining_units":80320}},{"Moved":{"projectile_id":2,"half_step":1,"position":{"x":1048891,"y":334723},"life_remaining_units":80320}},{"Moved":{"projectile_id":3,"half_step":0,"position":{"x":770225,"y":297700},"life_remaining_units":80320}},{"Moved":{"projectile_id":3,"half_step":1,"position":{"x":1026967,"y":396933},"life_remaining_units":80320}},{"Moved":{"projectile_id":4,"half_step":0,"position":{"x":672336,"y":-479418},"life_remaining_units":80320}},{"Moved":{"projectile_id":4,"half_step":1,"position":{"x":896448,"y":-639224},"life_remaining_units":80320}},{"Moved":{"projectile_id":5,"half_step":0,"position":{"x":777747,"y":277439},"life_remaining_units":80320}},{"Moved":{"projectile_id":5,"half_step":1,"position":{"x":1036996,"y":369919},"life_remaining_units":80320}}],"alive":[{"id":1,"skill":"ChargedBolt","element":"Lightning","position":{"x":1080290,"y":-212520},"direction":63510,"speed_units_per_second":252,"damage":11,"radius":262144,"life_units":80320,"timer_units":1400,"hits_remaining":1,"chill_units":0,"hit_ids":[],"residual_x":24,"residual_y":0,"jitter":{"draws_per_tick":1,"timer_reset_units":2400,"veer_half_turn":5215}},{"id":2,"skill":"ChargedBolt","element":"Lightning","position":{"x":1048891,"y":334723},"direction":3222,"speed_units_per_second":252,"damage":11,"radius":262144,"life_units":80320,"timer_units":1400,"hits_remaining":1,"chill_units":0,"hit_ids":[],"residual_x":12,"residual_y":12,"jitter":{"draws_per_tick":1,"timer_reset_units":2400,"veer_half_turn":5215}},{"id":3,"skill":"ChargedBolt","element":"Lightning","position":{"x":1026967,"y":396933},"direction":3847,"speed_units_per_second":252,"damage":11,"radius":262144,"life_units":80320,"timer_units":1400,"hits_remaining":1,"chill_units":0,"hit_ids":[],"residual_x":12,"residual_y":36,"jitter":{"draws_per_tick":1,"timer_reset_units":2400,"veer_half_turn":5215}},{"id":4,"skill":"ChargedBolt","element":"Lightning","position":{"x":896448,"y":-639224},"direction":59075,"speed_units_per_second":252,"damage":11,"radius":262144,"life_units":80320,"timer_units":1400,"hits_remaining":1,"chill_units":0,"hit_ids":[],"residual_x":0,"residual_y":48,"jitter":{"draws_per_tick":1,"timer_reset_units":2400,"veer_half_turn":5215}},{"id":5,"skill":"ChargedBolt","element":"Lightning","position":{"x":1036996,"y":369919},"direction":3574,"speed_units_per_second":252,"damage":11,"radius":262144,"life_units":80320,"timer_units":1400,"hits_remaining":1,"chill_units":0,"hit_ids":[],"residual_x":48,"residual_y":12,"jitter":{"draws_per_tick":1,"timer_reset_units":2400,"veer_half_turn":5215}}],"hits":[]},"store":{"schema_version":1,"next_id":6,"projectiles":[{"id":1,"skill":"ChargedBolt","element":"Lightning","position":{"x":1080290,"y":-212520},"direction":63510,"speed_units_per_second":252,"damage":11,"radius":262144,"life_units":80320,"timer_units":1400,"hits_remaining":1,"chill_units":0,"hit_ids":[],"residual_x":24,"residual_y":0,"jitter":{"draws_per_tick":1,"timer_reset_units":2400,"veer_half_turn":5215}},{"id":2,"skill":"ChargedBolt","element":"Lightning","position":{"x":1048891,"y":334723},"direction":3222,"speed_units_per_second":252,"damage":11,"radius":262144,"life_units":80320,"timer_units":1400,"hits_remaining":1,"chill_units":0,"hit_ids":[],"residual_x":12,"residual_y":12,"jitter":{"draws_per_tick":1,"timer_reset_units":2400,"veer_half_turn":5215}},{"id":3,"skill":"ChargedBolt","element":"Lightning","position":{"x":1026967,"y":396933},"direction":3847,"speed_units_per_second":252,"damage":11,"radius":262144,"life_units":80320,"timer_units":1400,"hits_remaining":1,"chill_units":0,"hit_ids":[],"residual_x":12,"residual_y":36,"jitter":{"draws_per_tick":1,"timer_reset_units":2400,"veer_half_turn":5215}},{"id":4,"skill":"ChargedBolt","element":"Lightning","position":{"x":896448,"y":-639224},"direction":59075,"speed_units_per_second":252,"damage":11,"radius":262144,"life_units":80320,"timer_units":1400,"hits_remaining":1,"chill_units":0,"hit_ids":[],"residual_x":0,"residual_y":48,"jitter":{"draws_per_tick":1,"timer_reset_units":2400,"veer_half_turn":5215}},{"id":5,"skill":"ChargedBolt","element":"Lightning","position":{"x":1036996,"y":369919},"direction":3574,"speed_units_per_second":252,"damage":11,"radius":262144,"life_units":80320,"timer_units":1400,"hits_remaining":1,"chill_units":0,"hit_ids":[],"residual_x":48,"residual_y":12,"jitter":{"draws_per_tick":1,"timer_reset_units":2400,"veer_half_turn":5215}}]},"rng":{"run_seed":305419896,"gameplay":{"seed":305419896,"state":1441208842,"begun":{},"draws":10},"item_ids":{"seed":3838027315,"state":3838027315,"begun":{},"draws":0},"shattered_light":{"seed":3819830434,"state":1356428951,"begun":{},"draws":1},"shattered_light_plan_seed":3511862796}}"##
    );
}
