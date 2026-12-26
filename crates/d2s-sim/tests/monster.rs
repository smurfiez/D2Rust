//! Source-backed Normal Fallen/Zombie actor phase contract tests.
//!
//! The module is included by path while registration of `monster` in
//! `d2s-sim/src/lib.rs` is integration-owned (the same pending-registration
//! pattern as `tests/movement.rs`). Test scenario positions and custom rows
//! are explicit fixtures, not inferred director/spawner state. Real rows use
//! the pinned `20261224.1` / `b9cdbd537` values from the committed encounter
//! content contract.

#![allow(dead_code)]

extern crate d2s_model as real_d2s_model;
extern crate self as d2s_model;

pub use real_d2s_model::{
    CommandId, GenerationId, MAX_SAFE_INTEGER, NumericError, SessionId, Tick, TickDuration,
};

#[path = "../../d2s-model/src/geometry.rs"]
pub mod geometry;
#[path = "../src/ids.rs"]
pub mod ids;
#[path = "../src/monster.rs"]
mod monster;
#[path = "../src/movement.rs"]
mod movement;
#[path = "../src/rng.rs"]
pub mod rng;

use d2s_content::encounter::{
    DamageRaw, DamageUnits, ExactRational, ModeTiming, MonsterOpeningRow, MonsterTimings,
    TimingEvent, derive_damage_units, derive_radius,
};
use geometry::{
    GeometryError, MAX_WORLD_COORD_RAW, Q16_16_SCALE, UnitVector, WorldCoord, WorldPoint,
};
use monster::{
    ATTACK_REST_UNITS, AttackMissReason, AttackMode, CHASE_RANGE_UNITS, HERO_BASELINE_LIFE_UNITS,
    HeroTarget, ICE_BOLT_CHILL_UNITS, KillNotice, MonsterActor, MonsterDefinition, MonsterError,
    MonsterId, MonsterMode, MonsterTickBlock, MonsterTickEvent, PickupCommand,
    UnsupportedMonsterRule, apply_ordinary_damage, melee_swing_succeeds, pick_index,
    standard_hit_roll_succeeds, tick_monsters,
};
use movement::MotionEligibility;
use rng::{RngError, RngStreams, SimRandom};
use serde_json::{Value, json};

fn rational(num: i64, den: u64) -> ExactRational {
    ExactRational::from_ratio(num, den).expect("valid exact rational")
}

fn mode_timing(frames: u32, fps: (i64, u64), event: Option<u32>) -> ModeTiming {
    ModeTiming {
        frames_per_direction: frames,
        fps: rational(fps.0, fps.1),
        events: event
            .map(|frame| vec![TimingEvent { frame, count: 1 }])
            .unwrap_or_default(),
    }
}

fn fallen_timings() -> MonsterTimings {
    MonsterTimings {
        nu: Some(mode_timing(20, (25, 1), None)),
        wl: Some(mode_timing(10, (25, 1), None)),
        rn: None,
        a1: Some(mode_timing(10, (25, 1), Some(7))),
        a2: Some(mode_timing(15, (25, 1), Some(8))),
        gh: Some(mode_timing(7, (25, 1), None)),
        dt: Some(mode_timing(20, (25, 1), None)),
        unavailable_modes: vec!["RN".to_owned()],
    }
}

fn zombie_timings() -> MonsterTimings {
    MonsterTimings {
        nu: Some(mode_timing(8, (125, 16), None)),
        wl: Some(mode_timing(12, (325, 32), None)),
        rn: Some(mode_timing(8, (25, 2), None)),
        a1: Some(mode_timing(16, (25, 1), Some(9))),
        a2: Some(mode_timing(16, (25, 1), Some(9))),
        gh: Some(mode_timing(5, (475, 32), None)),
        dt: Some(mode_timing(19, (325, 16), None)),
        unavailable_modes: Vec::new(),
    }
}

fn fallen_row() -> MonsterOpeningRow {
    MonsterOpeningRow {
        logical_key: "fallen1".to_owned(),
        ai_name: "Fallen".to_owned(),
        level_normal: 1,
        hp_raw: [1, 4],
        life: 10,
        radius: derive_radius(2).expect("fallen radius"),
        size: 2,
        stationary: false,
        exp_raw: 18,
        xp: 1,
        cold_effect_percent: -50,
        poison_resist_percent: 0,
        aip: [30, 10, 50, 20, 0, 0, 0, 0],
        melee_aip_index: Some(3),
        melee_chance_percent: 50,
        speed_raw: [5, 5],
        walk_speed: 90,
        chase_speed: 90,
        damage_raw: DamageRaw {
            a1: [1, 2],
            a2: [1, 2],
        },
        damage_units: DamageUnits {
            a1: derive_damage_units([1, 2]).expect("a1 damage"),
            a2: derive_damage_units([1, 2]).expect("a2 damage"),
        },
        raw_group: [2, 3],
        group: [1, 1],
        party: [2, 3],
        group_lone_override: true,
        timings: fallen_timings(),
    }
}

fn zombie_row() -> MonsterOpeningRow {
    MonsterOpeningRow {
        logical_key: "zombie1".to_owned(),
        ai_name: "Zombie".to_owned(),
        level_normal: 1,
        hp_raw: [7, 12],
        life: 38,
        radius: derive_radius(2).expect("zombie radius"),
        size: 2,
        stationary: false,
        exp_raw: 33,
        xp: 2,
        cold_effect_percent: -50,
        poison_resist_percent: 50,
        aip: [30, 10, 0, 20, 0, 0, 0, 0],
        melee_aip_index: None,
        melee_chance_percent: 100,
        speed_raw: [1, 3],
        walk_speed: 34,
        chase_speed: 62,
        damage_raw: DamageRaw {
            a1: [1, 3],
            a2: [2, 3],
        },
        damage_units: DamageUnits {
            a1: derive_damage_units([1, 3]).expect("a1 damage"),
            a2: derive_damage_units([2, 3]).expect("a2 damage"),
        },
        raw_group: [1, 2],
        group: [1, 2],
        party: [0, 0],
        group_lone_override: false,
        timings: zombie_timings(),
    }
}

fn fallen_def() -> MonsterDefinition {
    MonsterDefinition::from_opening_row(&fallen_row()).expect("valid Fallen definition")
}

fn zombie_def() -> MonsterDefinition {
    MonsterDefinition::from_opening_row(&zombie_row()).expect("valid Zombie definition")
}

fn point_units(x: i32, y: i32) -> WorldPoint {
    WorldPoint::from_units(x, y).expect("unit point within bound")
}

fn point_raw(x: i32, y: i32) -> WorldPoint {
    WorldPoint::from_raw(x, y).expect("raw point within bound")
}

fn full_hero_health() -> monster::HealthHalf {
    monster::HealthHalf::full_life_units(HERO_BASELINE_LIFE_UNITS).expect("baseline hero health")
}

fn target_at_units(x: i32, y: i32) -> HeroTarget {
    HeroTarget::new(point_units(x, y), full_hero_health())
}

fn spawn(
    id: u32,
    def: MonsterDefinition,
    position: WorldPoint,
    facing: UnitVector,
) -> MonsterActor {
    MonsterActor::spawn(MonsterId::new(id), def, position, facing).expect("valid spawned actor")
}

fn tick(
    actors: &mut [MonsterActor],
    target: &HeroTarget,
    rng: &mut RngStreams,
) -> monster::MonsterTickResult {
    tick_monsters(actors, target, rng, MotionEligibility::Allowed).expect("successful monster tick")
}

fn find_seed(mut predicate: impl FnMut(&mut SimRandom) -> bool) -> u32 {
    for seed in 0..1_000_000_u32 {
        let mut random = SimRandom::new(seed);
        if predicate(&mut random) {
            return seed;
        }
    }
    panic!("no deterministic seed found in bounded search");
}

fn seed_fallen_attack(attack: AttackMode, hit: bool) -> u32 {
    find_seed(|random| {
        let swing = random.next_raw().expect("draw 0");
        let pick = random.next_raw().expect("draw 1");
        let roll = random.next_raw().expect("draw 2");
        if !melee_swing_succeeds(50, swing) {
            return false;
        }
        let picked = if pick_index(pick, 2) == 0 {
            AttackMode::A1
        } else {
            AttackMode::A2
        };
        picked == attack && standard_hit_roll_succeeds(roll) == hit
    })
}

fn seed_zombie_attack(attack: AttackMode, hit: bool) -> u32 {
    find_seed(|random| {
        let pick = random.next_raw().expect("draw 0");
        let roll = random.next_raw().expect("draw 1");
        let picked = if pick_index(pick, 2) == 0 {
            AttackMode::A1
        } else {
            AttackMode::A2
        };
        picked == attack && standard_hit_roll_succeeds(roll) == hit
    })
}

fn has_event(
    result: &monster::MonsterTickResult,
    predicate: impl Fn(&MonsterTickEvent) -> bool,
) -> bool {
    result.events().iter().any(predicate)
}

fn count_events(
    events: &[MonsterTickEvent],
    predicate: impl Fn(&MonsterTickEvent) -> bool,
) -> usize {
    events.iter().filter(|event| predicate(event)).count()
}

#[test]
fn definitions_match_pinned_normal_rows_and_reject_unsupported() {
    let fallen = fallen_def();
    assert_eq!(fallen.kind(), monster::MonsterKind::Fallen1);
    assert_eq!(fallen.content_id(), "fallen1");
    assert_eq!(fallen.life_half(), 20);
    assert_eq!(fallen.radius_raw(), 11 * Q16_16_SCALE);
    assert!(!fallen.stationary());
    assert_eq!(fallen.walk_speed_units_per_second(), 90);
    assert_eq!(fallen.chase_speed_units_per_second(), 90);
    assert_eq!(fallen.melee_chance_percent(), 50);
    assert_eq!(fallen.attack_damage_half(AttackMode::A1), 9);
    assert_eq!(fallen.attack_damage_half(AttackMode::A2), 9);
    assert_eq!(fallen.experience_points(), 1);
    assert_eq!(fallen.cold_effect_percent(), -50);
    let fa1 = fallen.attack_timing(AttackMode::A1);
    assert_eq!(fa1.frames_per_direction(), 10);
    assert_eq!(fa1.fps_numerator(), 25);
    assert_eq!(fa1.fps_denominator(), 1);
    assert_eq!(fa1.event_frame(), 7);
    let fa2 = fallen.attack_timing(AttackMode::A2);
    assert_eq!(fa2.frames_per_direction(), 15);
    assert_eq!(fa2.event_frame(), 8);

    let zombie = zombie_def();
    assert_eq!(zombie.kind(), monster::MonsterKind::Zombie1);
    assert_eq!(zombie.content_id(), "zombie1");
    assert_eq!(zombie.life_half(), 76);
    assert_eq!(zombie.radius_raw(), 11 * Q16_16_SCALE);
    assert_eq!(zombie.walk_speed_units_per_second(), 34);
    assert_eq!(zombie.chase_speed_units_per_second(), 62);
    assert_eq!(zombie.melee_chance_percent(), 100);
    assert_eq!(zombie.attack_damage_half(AttackMode::A1), 12);
    assert_eq!(zombie.attack_damage_half(AttackMode::A2), 15);
    assert_eq!(zombie.experience_points(), 2);
    for attack in AttackMode::ALL {
        let timing = zombie.attack_timing(attack);
        assert_eq!(timing.frames_per_direction(), 16);
        assert_eq!(timing.fps_numerator(), 25);
        assert_eq!(timing.fps_denominator(), 1);
        assert_eq!(timing.event_frame(), 9);
    }

    // Custom fixture (not pinned production content): stationary row has both
    // speeds normalized to zero and is accepted as explicit stationary melee.
    let mut stationary = fallen_row();
    stationary.stationary = true;
    stationary.walk_speed = 0;
    stationary.chase_speed = 0;
    let stationary = MonsterDefinition::from_opening_row(&stationary)
        .expect("stationary custom fixture must be explicit and valid");
    assert!(stationary.stationary());
    assert_eq!(stationary.walk_speed_units_per_second(), 0);
    assert_eq!(stationary.chase_speed_units_per_second(), 0);

    let mut wrong_kind = fallen_row();
    wrong_kind.logical_key = "fallen2".to_owned();
    assert_eq!(
        MonsterDefinition::from_opening_row(&wrong_kind),
        Err(MonsterError::Unsupported(
            UnsupportedMonsterRule::UnsupportedMonsterKind
        ))
    );

    let mut wrong_ai = fallen_row();
    wrong_ai.ai_name = "Zombie".to_owned();
    assert_eq!(
        MonsterDefinition::from_opening_row(&wrong_ai),
        Err(MonsterError::Unsupported(
            UnsupportedMonsterRule::UnsupportedAi
        ))
    );

    let mut missing_timing = fallen_row();
    missing_timing.timings.a1 = None;
    assert_eq!(
        MonsterDefinition::from_opening_row(&missing_timing),
        Err(MonsterError::Unsupported(
            UnsupportedMonsterRule::MissingAttackTiming
        ))
    );

    let mut chance_mismatch = fallen_row();
    chance_mismatch.aip[2] = 40;
    assert!(matches!(
        MonsterDefinition::from_opening_row(&chance_mismatch),
        Err(MonsterError::InvalidDefinition(_))
    ));

    let mut multi_event = fallen_row();
    multi_event
        .timings
        .a1
        .as_mut()
        .expect("a1")
        .events
        .push(TimingEvent { frame: 8, count: 1 });
    assert!(matches!(
        MonsterDefinition::from_opening_row(&multi_event),
        Err(MonsterError::InvalidDefinition(_))
    ));
}

#[test]
fn movement_is_exact_q16_units_and_zombie_switches_34_to_62_at_500() {
    // Fallen moves exactly 90 / 30 = 3 units = 196_608 raw for both walk/chase.
    let mut fallen = [spawn(1, fallen_def(), point_units(0, 0), UnitVector::EAST)];
    let target_far = target_at_units(1000, 0);
    let mut rng = RngStreams::new(7).expect("rng");
    let before_draws = rng.gameplay_draws();
    let result = tick(&mut fallen, &target_far, &mut rng);
    assert!(result.advanced());
    assert!(result.events().is_empty());
    assert_eq!(fallen[0].position().x.raw(), 196_608);
    assert_eq!(fallen[0].position().y.raw(), 0);
    assert_eq!(fallen[0].mode(), MonsterMode::Normal);
    assert_eq!(fallen[0].cooldown_units(), 0);
    assert_eq!(fallen[0].action_clock_units(), 0);
    assert_eq!(rng.gameplay_draws(), before_draws);

    // Within CHASE_RANGE inclusive at exactly 500 units, Fallen still uses 90.
    let target_500 = target_at_units(500, 0);
    let mut fallen_at_500 = [spawn(1, fallen_def(), point_units(0, 0), UnitVector::EAST)];
    tick(&mut fallen_at_500, &target_500, &mut rng);
    assert_eq!(fallen_at_500[0].position().x.raw(), 196_608);

    // Zombie walk/exact rational Q16 step: 34 units/s / 30 Hz = 74_274 raw
    // (exact rational 74_274.133..., nearest-raw error <= 0.5 raw).
    assert_eq!(
        WorldCoord::from_ratio(34, 30).expect("exact ratio").raw(),
        74_274
    );
    assert_eq!(
        WorldCoord::from_ratio(62, 30).expect("exact ratio").raw(),
        135_441
    );
    let exact_34 = i128::from(34) * i128::from(Q16_16_SCALE);
    let rounded_34 = i128::from(74_274);
    assert!((exact_34 / 30 - rounded_34).abs() * 2 < 30);

    // Hero at 502 units: first two ticks are outside 500 (walk 34), then the
    // distance crosses <=500 and the third tick uses chase 62.
    let target_502 = target_at_500_or(502);
    let mut zombie = [spawn(2, zombie_def(), point_units(0, 0), UnitVector::EAST)];
    let mut rng = RngStreams::new(11).expect("rng");
    let expected = [74_274_i32, 2 * 74_274, 2 * 74_274 + 135_441];
    for (index, expected_x) in expected.into_iter().enumerate() {
        tick(&mut zombie, &target_502, &mut rng);
        assert_eq!(
            zombie[0].position().x.raw(),
            expected_x,
            "zombie tick {}",
            index + 1
        );
    }

    // Exact inclusive boundary at 500 units uses chase 62 on the first tick;
    // one raw unit beyond 500 uses walk 34.
    let mut zombie_500 = [spawn(2, zombie_def(), point_units(0, 0), UnitVector::EAST)];
    tick(&mut zombie_500, &target_500, &mut rng);
    assert_eq!(zombie_500[0].position().x.raw(), 135_441);
    let target_over = HeroTarget::new(
        point_raw(CHASE_RANGE_UNITS as i32 * Q16_16_SCALE + 1, 0),
        full_hero_health(),
    );
    let mut zombie_over = [spawn(2, zombie_def(), point_units(0, 0), UnitVector::EAST)];
    tick(&mut zombie_over, &target_over, &mut rng);
    assert_eq!(zombie_over[0].position().x.raw(), 74_274);

    // No sight gate: Fallen still walks/chases toward a target far beyond the
    // 500-unit run switch and well outside any screen radius.
    let mut far = [spawn(
        3,
        fallen_def(),
        point_units(-300, 0),
        UnitVector::EAST,
    )];
    tick(&mut far, &target_at_units(3000, 0), &mut rng);
    assert_eq!(far[0].position().x.raw(), -300 * Q16_16_SCALE + 196_608);
}

fn target_at_500_or(units: i32) -> HeroTarget {
    target_at_units(units, 0)
}

#[test]
fn movement_does_not_snap_and_zero_distance_keeps_prior_facing() {
    // Hero at 24 units (> radius sum 23): Fallen moves exactly 3 units to x=3,
    // not to the hero and not snapped to radius-sum 23. The pre-move distance
    // 24 <= reach 29 also starts an attack in the same tick.
    let target24 = target_at_units(24, 0);
    let mut actors = [spawn(1, fallen_def(), point_units(0, 0), UnitVector::WEST)];
    let mut rng = RngStreams::new(seed_fallen_attack(AttackMode::A1, true)).expect("rng");
    let first = tick(&mut actors, &target24, &mut rng);
    assert_eq!(actors[0].position().x.raw(), 3 * Q16_16_SCALE);
    assert!(actors[0].position().x.raw() < 24 * Q16_16_SCALE);
    assert!(has_event(&first, |event| matches!(
        event,
        MonsterTickEvent::AttackStarted {
            attack: AttackMode::A1,
            ..
        }
    )));

    // Hero at 30 units: tick 1 moves 3 units without attacking (pre 30 > 29);
    // tick 2 pre 27 <= 29 moves 3 and starts the attack, still short of the hero.
    let target30 = target_at_units(30, 0);
    let mut far = [spawn(1, fallen_def(), point_units(0, 0), UnitVector::WEST)];
    let mut rng30 = RngStreams::new(seed_fallen_attack(AttackMode::A1, true)).expect("rng");
    let one = tick(&mut far, &target30, &mut rng30);
    assert!(one.events().is_empty());
    assert_eq!(far[0].position().x.raw(), 3 * Q16_16_SCALE);
    let two = tick(&mut far, &target30, &mut rng30);
    assert_eq!(far[0].position().x.raw(), 6 * Q16_16_SCALE);
    assert!(below_target_x(far[0].position(), target30.position()));
    assert!(has_event(&two, |event| matches!(
        event,
        MonsterTickEvent::AttackStarted { .. }
    )));

    // Distance zero: no movement and the prior facing is preserved. Zombie
    // always swings, so this also proves facing is not reset by attack start.
    let origin = point_units(0, 0);
    let target_zero = HeroTarget::new(origin, full_hero_health());
    let mut same = [spawn(2, zombie_def(), origin, UnitVector::WEST)];
    let mut rng_zero = RngStreams::new(seed_zombie_attack(AttackMode::A1, true)).expect("rng");
    let zero_result = tick(&mut same, &target_zero, &mut rng_zero);
    assert_eq!(same[0].position(), origin);
    assert_eq!(same[0].facing(), UnitVector::WEST);
    assert!(has_event(&zero_result, |event| matches!(
        event,
        MonsterTickEvent::AttackStarted { .. }
    )));
}

fn below_target_x(point: WorldPoint, target: WorldPoint) -> bool {
    point.x.raw() < target.x.raw()
}

#[test]
fn attack_frame_events_and_rest_are_exact_for_all_four_modes() {
    type AttackCase = (
        &'static str,
        MonsterDefinition,
        AttackMode,
        u32,
        u64,
        u64,
        i64,
        u32,
        u64,
    );
    let cases: [AttackCase; 4] = [
        (
            "fallen A1",
            fallen_def(),
            AttackMode::A1,
            seed_fallen_attack(AttackMode::A1, true),
            10,
            13,
            9_000,
            9,
            2,
        ),
        (
            "fallen A2",
            fallen_def(),
            AttackMode::A2,
            seed_fallen_attack(AttackMode::A2, true),
            11,
            19,
            10_000,
            9,
            2,
        ),
        (
            "zombie A1",
            zombie_def(),
            AttackMode::A1,
            seed_zombie_attack(AttackMode::A1, true),
            12,
            21,
            11_000,
            12,
            1,
        ),
        (
            "zombie A2",
            zombie_def(),
            AttackMode::A2,
            seed_zombie_attack(AttackMode::A2, true),
            12,
            21,
            11_000,
            15,
            1,
        ),
    ];
    let target = target_at_units(23, 0);
    for (
        label,
        definition,
        attack,
        seed,
        expected_event_tick,
        expected_end_tick,
        expected_clock_at_event,
        expected_damage,
        start_draws,
    ) in cases
    {
        let mut actors = [spawn(1, definition, point_units(0, 0), UnitVector::EAST)];
        let mut rng = RngStreams::new(seed).expect("rng");
        let mut event_tick = None;
        let mut end_tick = None;
        let mut events = Vec::new();
        for current_tick in 1..=30 {
            let result = tick(&mut actors, &target, &mut rng);
            if current_tick == 1 {
                assert_eq!(result.events().len(), 1, "{label}");
                assert!(matches!(
                    result.events()[0],
                    MonsterTickEvent::AttackStarted { actor, attack: got } if actor == MonsterId::new(1) && got == attack
                ));
                assert_eq!(rng.gameplay_draws(), start_draws, "{label}");
                assert_eq!(actors[0].action_clock_units(), 0, "{label}");
            }
            events.extend_from_slice(result.events());
            if event_tick.is_none()
                && has_event(&result, |event| {
                    matches!(event, MonsterTickEvent::AttackEvent { .. })
                })
            {
                event_tick = Some(current_tick);
                assert_eq!(
                    actors[0].action_clock_units(),
                    expected_clock_at_event,
                    "{label}"
                );
                let hit = result.events().iter().find_map(|event| match event {
                    MonsterTickEvent::HeroHit {
                        attack: got,
                        damage_half,
                        ..
                    } if *got == attack => Some(*damage_half),
                    _ => None,
                });
                assert_eq!(hit, Some(expected_damage), "{label}");
                assert_eq!(rng.gameplay_draws(), start_draws + 1, "{label}");
            }
            if end_tick.is_none()
                && has_event(&result, |event| {
                    matches!(event, MonsterTickEvent::AttackEnded { .. })
                })
            {
                end_tick = Some(current_tick);
                assert_eq!(actors[0].mode(), MonsterMode::Normal, "{label}");
                assert_eq!(actors[0].action_clock_units(), 0, "{label}");
                assert_eq!(actors[0].cooldown_units(), ATTACK_REST_UNITS, "{label}");
                break;
            }
        }
        assert_eq!(event_tick, Some(expected_event_tick), "{label}");
        assert_eq!(end_tick, Some(expected_end_tick), "{label}");
        assert_eq!(
            count_events(&events, |event| matches!(
                event,
                MonsterTickEvent::AttackEvent { .. }
            )),
            1,
            "{label}"
        );
        assert_eq!(
            count_events(&events, |event| matches!(
                event,
                MonsterTickEvent::HeroHit { .. }
            )),
            1,
            "{label}"
        );
        assert_eq!(
            count_events(&events, |event| matches!(
                event,
                MonsterTickEvent::AttackEnded { .. }
            )),
            1,
            "{label}"
        );
    }
}

#[test]
fn melee_engage_boundary_29_and_event_slack_boundary_43() {
    // Exactly reach = 11 + 12 + 6 = 29 starts an attack after the tick's move.
    let target_29 = target_at_units(29, 0);
    let mut at_29 = [spawn(1, fallen_def(), point_units(0, 0), UnitVector::EAST)];
    let mut rng_29 = RngStreams::new(seed_fallen_attack(AttackMode::A1, true)).expect("rng");
    let res_29 = tick(&mut at_29, &target_29, &mut rng_29);
    assert!(has_event(&res_29, |event| matches!(
        event,
        MonsterTickEvent::AttackStarted { .. }
    )));
    assert_eq!(at_29[0].position().x.raw(), 3 * Q16_16_SCALE);
    assert_eq!(rng_29.gameplay_draws(), 2);

    // One raw unit beyond 29 does not attack on that tick (pre-move distance is
    // used), then the next tick's pre-move distance 26.x is within reach.
    let target_29_plus_raw =
        HeroTarget::new(point_raw(29 * Q16_16_SCALE + 1, 0), full_hero_health());
    let mut beyond_29 = [spawn(1, fallen_def(), point_units(0, 0), UnitVector::EAST)];
    let mut rng_beyond = RngStreams::new(seed_fallen_attack(AttackMode::A1, true)).expect("rng");
    let res_beyond = tick(&mut beyond_29, &target_29_plus_raw, &mut rng_beyond);
    assert!(res_beyond.events().is_empty());
    assert_eq!(beyond_29[0].mode(), MonsterMode::Normal);
    assert_eq!(rng_beyond.gameplay_draws(), 0);
    assert_eq!(beyond_29[0].position().x.raw(), 3 * Q16_16_SCALE);
    let res_next = tick(&mut beyond_29, &target_29_plus_raw, &mut rng_beyond);
    assert!(has_event(&res_next, |event| matches!(
        event,
        MonsterTickEvent::AttackStarted { .. }
    )));
    assert_eq!(rng_beyond.gameplay_draws(), 2);

    // Event frame slack: reach + 14 = 43 inclusive allows the single hit roll;
    // one raw beyond 43 consumes no roll and denies damage.
    let seed = seed_fallen_attack(AttackMode::A1, true);
    let target_23 = target_at_units(23, 0);
    let target_43 = target_at_units(43, 0);
    let target_43_plus_raw =
        HeroTarget::new(point_raw(43 * Q16_16_SCALE + 1, 0), full_hero_health());
    let target_60 = target_at_units(60, 0);

    let mut inclusive = [spawn(1, fallen_def(), point_units(0, 0), UnitVector::EAST)];
    let mut rng_inclusive = RngStreams::new(seed).expect("rng");
    tick(&mut inclusive, &target_23, &mut rng_inclusive);
    for _ in 2..=9 {
        let result = tick(&mut inclusive, &target_23, &mut rng_inclusive);
        assert!(result.events().is_empty());
    }
    let inclusive_event = tick(&mut inclusive, &target_43, &mut rng_inclusive);
    assert!(has_event(&inclusive_event, |event| matches!(
        event,
        MonsterTickEvent::AttackEvent { frame: 7, .. }
    )));
    assert!(has_event(&inclusive_event, |event| matches!(
        event,
        MonsterTickEvent::HeroHit { damage_half: 9, .. }
    )));
    assert_eq!(rng_inclusive.gameplay_draws(), 3);

    for (label, far_target) in [("43+raw", target_43_plus_raw), ("moved to 60", target_60)] {
        let mut denied = [spawn(1, fallen_def(), point_units(0, 0), UnitVector::EAST)];
        let mut rng_denied = RngStreams::new(seed).expect("rng");
        tick(&mut denied, &target_23, &mut rng_denied);
        for _ in 2..=9 {
            tick(&mut denied, &target_23, &mut rng_denied);
        }
        assert_eq!(rng_denied.gameplay_draws(), 2, "{label}");
        let denied_event = tick(&mut denied, &far_target, &mut rng_denied);
        assert!(has_event(&denied_event, |event| matches!(
            event,
            MonsterTickEvent::AttackEvent { frame: 7, .. }
        )));
        assert!(has_event(&denied_event, |event| matches!(
            event,
            MonsterTickEvent::AttackMissed {
                reason: AttackMissReason::OutOfReach,
                ..
            }
        )));
        assert!(!has_event(&denied_event, |event| matches!(
            event,
            MonsterTickEvent::HeroHit { .. }
        )));
        assert_eq!(rng_denied.gameplay_draws(), 2, "{label}");
        // Completion timing/cooldown is unchanged by the whiffed event.
        for relative in 11..=13 {
            let result = tick(&mut denied, &far_target, &mut rng_denied);
            if relative == 13 {
                assert!(has_event(&result, |event| matches!(
                    event,
                    MonsterTickEvent::AttackEnded { .. }
                )));
            }
        }
        assert_eq!(denied[0].mode(), MonsterMode::Normal, "{label}");
        assert_eq!(denied[0].cooldown_units(), ATTACK_REST_UNITS, "{label}");
        assert_eq!(rng_denied.gameplay_draws(), 2, "{label}");
    }
}

#[test]
fn fallens_swing_odds_failure_has_no_animation_and_one_draw() {
    let seed = find_seed(|random| {
        let swing = random.next_raw().expect("draw 0");
        !melee_swing_succeeds(50, swing)
    });
    let target = target_at_units(23, 0);
    let mut actors = [spawn(1, fallen_def(), point_units(0, 0), UnitVector::EAST)];
    let mut rng = RngStreams::new(seed).expect("rng");
    let first = tick(&mut actors, &target, &mut rng);
    assert_eq!(
        first.events(),
        &[MonsterTickEvent::SwingDeclined {
            actor: MonsterId::new(1),
            melee_chance_percent: 50,
        }]
    );
    assert_eq!(actors[0].mode(), MonsterMode::Normal);
    assert_eq!(actors[0].cooldown_units(), ATTACK_REST_UNITS);
    assert_eq!(actors[0].action_clock_units(), 0);
    assert_eq!(actors[0].position(), point_units(0, 0));
    assert_eq!(rng.gameplay_draws(), 1);

    // Cooldown 18_000 units decrements by 1_000 each tick; ticks 2..=18 are
    // blocked with no new draw or animation, tick 19 retries.
    for step in 2..=18 {
        let result = tick(&mut actors, &target, &mut rng);
        assert!(result.events().is_empty());
        assert_eq!(actors[0].mode(), MonsterMode::Normal);
        assert_eq!(
            actors[0].cooldown_units(),
            ATTACK_REST_UNITS - (step - 1) * 1_000
        );
        assert_eq!(actors[0].action_clock_units(), 0);
        assert_eq!(rng.gameplay_draws(), 1);
    }
    let retry = tick(&mut actors, &target, &mut rng);
    assert!(!has_event(&retry, |event| matches!(
        event,
        MonsterTickEvent::HeroHit { .. }
    )));
    let first_retry = retry.events()[0];
    match first_retry {
        MonsterTickEvent::SwingDeclined { .. } => assert_eq!(rng.gameplay_draws(), 2),
        MonsterTickEvent::AttackStarted { .. } => assert_eq!(rng.gameplay_draws(), 3),
        other => panic!("unexpected retry event {other:?}"),
    }
}

#[test]
fn zombie_always_swings_and_both_pick_modes_consume_one_draw() {
    let target = target_at_units(23, 0);
    for attack in AttackMode::ALL {
        let seed = seed_zombie_attack(attack, true);
        let mut actors = [spawn(2, zombie_def(), point_units(0, 0), UnitVector::EAST)];
        let mut rng = RngStreams::new(seed).expect("rng");
        let result = tick(&mut actors, &target, &mut rng);
        assert_eq!(
            result.events(),
            &[MonsterTickEvent::AttackStarted {
                actor: MonsterId::new(2),
                attack,
            }]
        );
        assert_eq!(
            actors[0].mode(),
            MonsterMode::Attack {
                attack,
                event_fired: false,
            }
        );
        assert_eq!(rng.gameplay_draws(), 1);
    }
}

#[test]
fn hit_roll_60_percent_exact_fraction_and_half_health_damage() {
    // Exact 3/5 threshold: hit iff raw * 5 < 3 * 2^32.
    let edge = ((3_u64 << 32) - 1) / 5;
    let edge_raw = u32::try_from(edge).expect("edge fits u32");
    assert!(standard_hit_roll_succeeds(0));
    assert!(standard_hit_roll_succeeds(edge_raw));
    assert!(!standard_hit_roll_succeeds(edge_raw + 1));
    assert!(!standard_hit_roll_succeeds(u32::MAX));

    assert!(melee_swing_succeeds(50, (1_u32 << 31) - 1));
    assert!(!melee_swing_succeeds(50, 1_u32 << 31));
    assert!(melee_swing_succeeds(100, u32::MAX));
    assert!(!melee_swing_succeeds(0, 0));
    assert_eq!(pick_index(0, 2), 0);
    assert_eq!(pick_index((1_u32 << 31) - 1, 2), 0);
    assert_eq!(pick_index(1_u32 << 31, 2), 1);
    assert_eq!(pick_index(u32::MAX, 2), 1);

    // Fallen A1 hit: 9 half points = 4.5 life; total hero 160 -> 151 half (75.5).
    let target = target_at_units(23, 0);
    let mut actors = [spawn(1, fallen_def(), point_units(0, 0), UnitVector::EAST)];
    let mut rng = RngStreams::new(seed_fallen_attack(AttackMode::A1, true)).expect("hit seed");
    for _ in 1..10 {
        tick(&mut actors, &target, &mut rng);
    }
    let event_tick = tick(&mut actors, &target, &mut rng);
    assert!(has_event(&event_tick, |event| matches!(
        event,
        MonsterTickEvent::HeroHit {
            attack: AttackMode::A1,
            damage_half: 9,
            ..
        }
    )));
    assert_eq!(event_tick.hero_damage_total_half(), Ok(9));
    let mut hero = full_hero_health();
    assert_eq!(hero.current(), 160);
    assert_eq!(hero.apply_damage(9), 9);
    assert_eq!(hero.current(), 151);
    assert_eq!(hero.max(), 160);
    assert!(hero.is_alive());

    // Fallen A1 hit roll miss: same event tick/cooldown timing, no damage.
    let mut miss_actors = [spawn(1, fallen_def(), point_units(0, 0), UnitVector::EAST)];
    let mut miss_rng =
        RngStreams::new(seed_fallen_attack(AttackMode::A1, false)).expect("miss seed");
    let mut miss_event_seen = false;
    let mut miss_end_tick = None;
    for current_tick in 1..=20 {
        let result = tick(&mut miss_actors, &target, &mut miss_rng);
        if current_tick == 10 {
            assert!(has_event(&result, |event| matches!(
                event,
                MonsterTickEvent::AttackEvent { .. }
            )));
            assert!(has_event(&result, |event| matches!(
                event,
                MonsterTickEvent::AttackMissed {
                    reason: AttackMissReason::HitRoll,
                    ..
                }
            )));
            assert!(!has_event(&result, |event| matches!(
                event,
                MonsterTickEvent::HeroHit { .. }
            )));
            assert_eq!(result.hero_damage_total_half(), Ok(0));
            miss_event_seen = true;
            assert_eq!(miss_rng.gameplay_draws(), 3);
        }
        if has_event(&result, |event| {
            matches!(event, MonsterTickEvent::AttackEnded { .. })
        }) {
            miss_end_tick = Some(current_tick);
            break;
        }
    }
    assert!(miss_event_seen);
    assert_eq!(miss_end_tick, Some(13));
    assert_eq!(miss_actors[0].cooldown_units(), ATTACK_REST_UNITS);
    assert_eq!(miss_rng.gameplay_draws(), 3);

    // Zombie A1 hit 12 half (6 life) and A2 hit 15 half (7.5 life): exact,
    // never truncated to integer life.
    for (attack, damage_half, expected_remaining) in [
        (AttackMode::A1, 12_u32, 148_u32),
        (AttackMode::A2, 15_u32, 145_u32),
    ] {
        let mut actors = [spawn(2, zombie_def(), point_units(0, 0), UnitVector::EAST)];
        let mut rng = RngStreams::new(seed_zombie_attack(attack, true)).expect("hit seed");
        let mut found = None;
        for _ in 1..=15 {
            let result = tick(&mut actors, &target, &mut rng);
            if let Some(hit) = result.events().iter().find_map(|event| match event {
                MonsterTickEvent::HeroHit {
                    attack: got,
                    damage_half,
                    ..
                } if *got == attack => Some(*damage_half),
                _ => None,
            }) {
                found = Some(hit);
                break;
            }
        }
        assert_eq!(found, Some(damage_half));
        let mut hero = full_hero_health();
        hero.apply_damage(damage_half);
        assert_eq!(hero.current(), expected_remaining);
    }
}

#[test]
fn chill_uses_cold_effect_half_speed_and_slowed_action_clock() {
    assert_eq!(ICE_BOLT_CHILL_UNITS, 36_000);

    // Chilled Fallen moves 90 * 0.5 / 30 = 1.5 units = 98_304 raw.
    let target_far = target_at_units(1000, 0);
    let mut chilled = [spawn(1, fallen_def(), point_units(0, 0), UnitVector::EAST)];
    chilled[0].apply_chill(ICE_BOLT_CHILL_UNITS).expect("chill");
    let mut rng = RngStreams::new(5).expect("rng");
    tick(&mut chilled, &target_far, &mut rng);
    assert_eq!(chilled[0].chilled_for_units(), 35_000);
    assert_eq!(chilled[0].position().x.raw(), 98_304);
    assert_eq!(rng.gameplay_draws(), 0);

    // Chill decrements before movement every tick; on the tick it reaches zero
    // the actor already moves at full speed.
    let mut expiry = [spawn(1, fallen_def(), point_units(0, 0), UnitVector::EAST)];
    expiry[0].apply_chill(3_000).expect("chill");
    let mut rng_expiry = RngStreams::new(5).expect("rng");
    tick(&mut expiry, &target_far, &mut rng_expiry);
    assert_eq!(expiry[0].chilled_for_units(), 2_000);
    assert_eq!(expiry[0].position().x.raw(), 98_304);
    tick(&mut expiry, &target_far, &mut rng_expiry);
    assert_eq!(expiry[0].chilled_for_units(), 1_000);
    assert_eq!(expiry[0].position().x.raw(), 196_608);
    tick(&mut expiry, &target_far, &mut rng_expiry);
    assert_eq!(expiry[0].chilled_for_units(), 0);
    assert_eq!(expiry[0].position().x.raw(), 393_216);
    tick(&mut expiry, &target_far, &mut rng_expiry);
    assert_eq!(expiry[0].position().x.raw(), 589_824);

    // max() semantics and typed bounds.
    let mut status = [spawn(1, fallen_def(), point_units(0, 0), UnitVector::EAST)];
    status[0].apply_chill(36_000).expect("chill");
    status[0]
        .apply_chill(1_000)
        .expect("shorter chill keeps max");
    assert_eq!(status[0].chilled_for_units(), 36_000);
    status[0]
        .apply_chill(40_000)
        .expect("longer chill replaces");
    assert_eq!(status[0].chilled_for_units(), 40_000);
    assert_eq!(
        status[0].apply_chill(-1),
        Err(MonsterError::InvalidChillDuration(-1))
    );
    assert_eq!(status[0].chilled_for_units(), 40_000);
    assert_eq!(
        status[0].apply_chill(MAX_SAFE_INTEGER as i64 + 1),
        Err(MonsterError::InvalidChillDuration(
            MAX_SAFE_INTEGER as i64 + 1
        ))
    );
    assert_eq!(status[0].chilled_for_units(), 40_000);
    status[0].apply_chill(0).expect("zero chill no-op");
    assert_eq!(status[0].chilled_for_units(), 40_000);

    // Chilled Fallen A1: 17 play ticks * 500 units = 8_500 clock; frame
    // floor(8500 * 25 / 30000) = 7, so the event is overall tick 18.
    // Completion needs 24 play ticks * 500 = 12_000 -> overall tick 25.
    let target = target_at_units(23, 0);
    let mut actors = [spawn(1, fallen_def(), point_units(0, 0), UnitVector::EAST)];
    actors[0].apply_chill(ICE_BOLT_CHILL_UNITS).expect("chill");
    let mut rng = RngStreams::new(seed_fallen_attack(AttackMode::A1, true)).expect("rng");
    let mut event_tick = None;
    let mut end_tick = None;
    for current_tick in 1..=30 {
        let result = tick(&mut actors, &target, &mut rng);
        if current_tick == 1 {
            assert!(has_event(&result, |event| matches!(
                event,
                MonsterTickEvent::AttackStarted { .. }
            )));
            assert_eq!(rng.gameplay_draws(), 2);
        }
        if event_tick.is_none()
            && has_event(&result, |event| {
                matches!(event, MonsterTickEvent::AttackEvent { .. })
            })
        {
            event_tick = Some(current_tick);
            assert_eq!(actors[0].action_clock_units(), 8_500);
            assert_eq!(actors[0].chilled_for_units(), 18_000);
            assert!(has_event(&result, |event| matches!(
                event,
                MonsterTickEvent::HeroHit { damage_half: 9, .. }
            )));
            assert_eq!(rng.gameplay_draws(), 3);
        }
        if has_event(&result, |event| {
            matches!(event, MonsterTickEvent::AttackEnded { .. })
        }) {
            end_tick = Some(current_tick);
            assert_eq!(actors[0].mode(), MonsterMode::Normal);
            assert_eq!(actors[0].cooldown_units(), ATTACK_REST_UNITS);
            assert_eq!(actors[0].chilled_for_units(), 11_000);
            break;
        }
    }
    assert_eq!(event_tick, Some(18));
    assert_eq!(end_tick, Some(25));
    assert_eq!(rng.gameplay_draws(), 3);
}

#[test]
fn stationary_custom_fixture_never_walks_but_attacks_in_reach() {
    let mut row = fallen_row();
    row.stationary = true;
    row.walk_speed = 0;
    row.chase_speed = 0;
    let def = MonsterDefinition::from_opening_row(&row).expect("stationary Fallen fixture");
    assert!(def.stationary());
    assert_eq!(def.walk_speed_units_per_second(), 0);
    assert_eq!(def.chase_speed_units_per_second(), 0);

    let mut actors = [spawn(1, def, point_units(0, 0), UnitVector::WEST)];
    let mut rng = RngStreams::new(seed_fallen_attack(AttackMode::A1, true)).expect("rng");
    let far = target_at_units(100, 0);
    let first = tick(&mut actors, &far, &mut rng);
    assert!(first.events().is_empty());
    assert_eq!(actors[0].position(), point_units(0, 0));
    assert_eq!(actors[0].facing(), UnitVector::EAST);
    assert_eq!(actors[0].mode(), MonsterMode::Normal);
    assert_eq!(rng.gameplay_draws(), 0);
    tick(&mut actors, &far, &mut rng);
    assert_eq!(actors[0].position(), point_units(0, 0));
    assert_eq!(rng.gameplay_draws(), 0);

    // In reach: source stationary Fallen resolves as ordinary melee (nest
    // without spawns falls back to melee) and attacks without moving.
    let near = target_at_units(23, 0);
    let attack = tick(&mut actors, &near, &mut rng);
    assert!(has_event(&attack, |event| matches!(
        event,
        MonsterTickEvent::AttackStarted { .. }
    )));
    assert_eq!(actors[0].position(), point_units(0, 0));
    assert_eq!(rng.gameplay_draws(), 2);
}

#[test]
fn kill_notice_pickup_once_and_dead_actor_inactive() {
    let spot = point_units(5, 6);
    let mut fallen = spawn(7, fallen_def(), spot, UnitVector::EAST);
    assert_eq!(fallen.health().current(), 20);
    assert_eq!(fallen.health().max(), 20);

    let partial = apply_ordinary_damage(&mut fallen, 12).expect("partial damage");
    assert_eq!(partial.applied_half, 12);
    assert!(!partial.killed);
    assert_eq!(partial.kill_notice, None);
    assert_eq!(partial.pickup, None);
    assert_eq!(fallen.health().current(), 8);
    assert!(fallen.is_targetable());

    fallen
        .apply_chill(ICE_BOLT_CHILL_UNITS)
        .expect("chill alive");
    assert_eq!(fallen.chilled_for_units(), 36_000);
    let lethal = apply_ordinary_damage(&mut fallen, 8).expect("lethal damage");
    assert_eq!(lethal.applied_half, 8);
    assert!(lethal.killed);
    assert_eq!(
        lethal.kill_notice,
        Some(KillNotice {
            foe_id: MonsterId::new(7),
            spot,
            experience_points: 1,
        })
    );
    assert_eq!(
        lethal.pickup,
        Some(PickupCommand::SpawnGem {
            position: spot,
            value_xp: 1,
            worth_xp: 1,
        })
    );
    assert_eq!(fallen.health().current(), 0);
    assert_eq!(fallen.health().max(), 20);
    assert!(!fallen.is_targetable());
    assert_eq!(fallen.mode(), MonsterMode::Normal);
    assert_eq!(fallen.cooldown_units(), 0);
    assert_eq!(fallen.action_clock_units(), 0);
    assert_eq!(fallen.chilled_for_units(), 0);
    fallen.validate().expect("dead canonical state valid");

    // Re-damaging a dead actor never emits XP twice; chill is ignored.
    let again = apply_ordinary_damage(&mut fallen, 100).expect("dead repeat");
    assert_eq!(again.applied_half, 0);
    assert!(!again.killed);
    assert_eq!(again.kill_notice, None);
    assert_eq!(again.pickup, None);
    fallen.apply_chill(36_000).expect("dead chill no-op");
    assert_eq!(fallen.chilled_for_units(), 0);

    // Dead actor is skipped by the tick with no RNG draw or state change.
    let target = target_at_units(23, 0);
    let mut actors = [fallen];
    let mut rng = RngStreams::new(99).expect("rng");
    let before = actors[0].clone();
    let draws = rng.gameplay_draws();
    let result = tick(&mut actors, &target, &mut rng);
    assert!(result.advanced());
    assert!(result.events().is_empty());
    assert_eq!(actors[0], before);
    assert_eq!(rng.gameplay_draws(), draws);

    // Zombie 76 half health, XP 2, gem value/worth 2.
    let mut zombie = spawn(9, zombie_def(), spot, UnitVector::WEST);
    assert_eq!(zombie.health().max(), 76);
    let hit = apply_ordinary_damage(&mut zombie, 60).expect("zombie partial");
    assert!(!hit.killed);
    assert_eq!(zombie.health().current(), 16);
    let kill = apply_ordinary_damage(&mut zombie, 20).expect("zombie kill");
    assert!(kill.killed);
    assert_eq!(kill.kill_notice.expect("notice").experience_points, 2);
    assert_eq!(
        kill.pickup,
        Some(PickupCommand::SpawnGem {
            position: spot,
            value_xp: 2,
            worth_xp: 2,
        })
    );
    assert_eq!(zombie.health().current(), 0);

    // Health invariants reject zero max/current above max.
    assert!(monster::HealthHalf::full_half(0).is_err());
    assert!(monster::HealthHalf::full_life_units(u32::MAX).is_err());
    assert!(monster::HealthHalf::from_parts(2, 1).is_err());
    assert!(monster::HealthHalf::from_parts(0, 0).is_err());
}

#[test]
fn blocked_gates_and_dead_target_do_not_advance_rng_or_actors() {
    let target = target_at_units(23, 0);
    let mut actors = [spawn(1, fallen_def(), point_units(0, 0), UnitVector::EAST)];
    let mut rng = RngStreams::new(42).expect("rng");
    let actor_before = actors[0].clone();
    let rng_before = rng.clone();
    for gate in [
        MotionEligibility::Paused,
        MotionEligibility::LevelUp,
        MotionEligibility::Dead,
    ] {
        let result = tick_monsters(&mut actors, &target, &mut rng, gate).expect("blocked tick");
        assert!(!result.advanced());
        assert_eq!(result.blocked(), Some(MonsterTickBlock::NotAllowed(gate)));
        assert!(result.events().is_empty());
        assert_eq!(actors[0], actor_before);
        assert_eq!(rng, rng_before);
    }

    let dead_health = monster::HealthHalf::from_parts(0, 160).expect("dead health");
    let dead_target = HeroTarget::new(point_units(23, 0), dead_health);
    assert!(dead_target.is_dead());
    assert!(!dead_target.is_targetable());
    let result = tick_monsters(
        &mut actors,
        &dead_target,
        &mut rng,
        MotionEligibility::Allowed,
    )
    .expect("dead target blocked");
    assert!(!result.advanced());
    assert_eq!(
        result.blocked(),
        Some(MonsterTickBlock::TargetNotTargetable)
    );
    assert!(result.events().is_empty());
    assert_eq!(actors[0], actor_before);
    assert_eq!(rng, rng_before);

    assert!(matches!(
        HeroTarget::from_parts(
            point_units(0, 0),
            WorldCoord::from_units(11).expect("coord"),
            full_hero_health(),
            false
        ),
        Err(MonsterError::InvalidHeroTarget(_))
    ));
    assert!(matches!(
        HeroTarget::from_parts(
            point_units(0, 0),
            WorldCoord::from_units(12).expect("coord"),
            full_hero_health(),
            true
        ),
        Err(MonsterError::InvalidHeroTarget(_))
    ));
}

#[test]
fn tick_is_atomic_on_rng_error_geometry_overflow_and_duplicate_ids() {
    // RNG boundary at attack selection: movement must not commit either.
    let target24 = target_at_units(24, 0);
    let mut actors = [spawn(1, fallen_def(), point_units(0, 0), UnitVector::EAST)];
    let mut rng = rng_with_max_gameplay_draws(77);
    let actor_before = actors[0].clone();
    let rng_before = rng.clone();
    assert_eq!(
        tick_monsters(&mut actors, &target24, &mut rng, MotionEligibility::Allowed),
        Err(MonsterError::Rng(RngError::CounterOutOfBounds {
            stream: "gameplay"
        }))
    );
    assert_eq!(actors[0], actor_before);
    assert_eq!(rng, rng_before);

    // RNG boundary at the event-frame hit roll: action clock/event flag also roll back.
    let target23 = target_at_units(23, 0);
    let mut event_actor = [spawn(1, fallen_def(), point_units(0, 0), UnitVector::EAST)];
    let mut event_rng = RngStreams::new(seed_fallen_attack(AttackMode::A1, true)).expect("rng");
    tick(&mut event_actor, &target23, &mut event_rng);
    for _ in 2..=9 {
        tick(&mut event_actor, &target23, &mut event_rng);
    }
    assert_eq!(event_actor[0].action_clock_units(), 8_000);
    let mut exhausted = rng_with_max_gameplay_draws_from(&event_rng);
    let event_actor_before = event_actor[0].clone();
    let exhausted_before = exhausted.clone();
    assert_eq!(
        tick_monsters(
            &mut event_actor,
            &target23,
            &mut exhausted,
            MotionEligibility::Allowed
        ),
        Err(MonsterError::Rng(RngError::CounterOutOfBounds {
            stream: "gameplay"
        }))
    );
    assert_eq!(event_actor[0], event_actor_before);
    assert_eq!(exhausted, exhausted_before);

    // Geometry overflow (facing displacement across opposite world bounds) is atomic.
    let max_point = point_raw(MAX_WORLD_COORD_RAW, 0);
    let min_point = point_raw(-MAX_WORLD_COORD_RAW, 0);
    let mut geo_actor = [spawn(1, fallen_def(), max_point, UnitVector::EAST)];
    let geo_before = geo_actor[0].clone();
    let mut geo_rng = RngStreams::new(123).expect("rng");
    let geo_rng_before = geo_rng.clone();
    let geo_target = HeroTarget::new(min_point, full_hero_health());
    assert_eq!(
        tick_monsters(
            &mut geo_actor,
            &geo_target,
            &mut geo_rng,
            MotionEligibility::Allowed
        ),
        Err(MonsterError::Geometry(GeometryError::Overflow))
    );
    assert_eq!(geo_actor[0], geo_before);
    assert_eq!(geo_rng, geo_rng_before);

    // Duplicate stable identities reject before any actor/RNG mutation.
    let mut duplicate = [
        spawn(1, fallen_def(), point_units(0, 0), UnitVector::EAST),
        spawn(1, zombie_def(), point_units(0, 0), UnitVector::EAST),
    ];
    let duplicate_before = duplicate.clone();
    let mut dup_rng = RngStreams::new(55).expect("rng");
    let dup_rng_before = dup_rng.clone();
    assert_eq!(
        tick_monsters(
            &mut duplicate,
            &target23,
            &mut dup_rng,
            MotionEligibility::Allowed
        ),
        Err(MonsterError::DuplicateIdentity(MonsterId::new(1)))
    );
    assert_eq!(duplicate, duplicate_before);
    assert_eq!(dup_rng, dup_rng_before);
}

fn rng_with_max_gameplay_draws(seed: u32) -> RngStreams {
    let rng = RngStreams::new(seed).expect("rng");
    rng_with_max_gameplay_draws_from(&rng)
}

fn rng_with_max_gameplay_draws_from(rng: &RngStreams) -> RngStreams {
    let mut value = serde_json::to_value(rng).expect("rng json");
    value["gameplay"]["draws"] = json!(MAX_SAFE_INTEGER);
    let exhausted: RngStreams = serde_json::from_value(value).expect("valid boundary rng");
    assert_eq!(exhausted.validate_saved(), Ok(()));
    exhausted
}

#[test]
fn multiple_actors_iterate_explicit_slice_order_without_unordered_collections() {
    let target = target_at_units(23, 0);
    // Seed guarantees Fallen swing succeeds first; Zombie always swings.
    let seed = find_seed(|random| melee_swing_succeeds(50, random.next_raw().expect("draw 0")));

    let mut forward = [
        spawn(1, fallen_def(), point_units(0, 0), UnitVector::EAST),
        spawn(2, zombie_def(), point_units(0, 0), UnitVector::EAST),
    ];
    let mut rng = RngStreams::new(seed).expect("rng");
    let result = tick(&mut forward, &target, &mut rng);
    assert_eq!(
        result.events(),
        &[
            MonsterTickEvent::AttackStarted {
                actor: MonsterId::new(1),
                attack: pick_from_seed_second(seed),
            },
            MonsterTickEvent::AttackStarted {
                actor: MonsterId::new(2),
                attack: pick_from_seed_third(seed),
            },
        ]
    );
    assert_eq!(rng.gameplay_draws(), 3);

    // Reverse explicit slice order with a seed where the Fallen's swing is the
    // second draw (after Zombie's pick) and still succeeds.
    let reverse_seed = find_seed(|random| {
        let _zombie_pick = random.next_raw().expect("draw 0");
        let fallen_swing = random.next_raw().expect("draw 1");
        melee_swing_succeeds(50, fallen_swing)
    });
    let mut reversed = [
        spawn(2, zombie_def(), point_units(0, 0), UnitVector::EAST),
        spawn(1, fallen_def(), point_units(0, 0), UnitVector::EAST),
    ];
    let mut reverse_rng = RngStreams::new(reverse_seed).expect("rng");
    let reverse_result = tick(&mut reversed, &target, &mut reverse_rng);
    assert_eq!(
        reverse_result.events(),
        &[
            MonsterTickEvent::AttackStarted {
                actor: MonsterId::new(2),
                attack: pick_from_seed_first(reverse_seed),
            },
            MonsterTickEvent::AttackStarted {
                actor: MonsterId::new(1),
                attack: pick_from_seed_third(reverse_seed),
            },
        ]
    );
    assert_eq!(reverse_rng.gameplay_draws(), 3);
}

fn pick_from_seed_first(seed: u32) -> AttackMode {
    let mut random = SimRandom::new(seed);
    let raw = random.next_raw().expect("draw");
    if pick_index(raw, 2) == 0 {
        AttackMode::A1
    } else {
        AttackMode::A2
    }
}

fn pick_from_seed_second(seed: u32) -> AttackMode {
    let mut random = SimRandom::new(seed);
    let _ = random.next_raw().expect("draw");
    let raw = random.next_raw().expect("draw");
    if pick_index(raw, 2) == 0 {
        AttackMode::A1
    } else {
        AttackMode::A2
    }
}

fn pick_from_seed_third(seed: u32) -> AttackMode {
    let mut random = SimRandom::new(seed);
    for _ in 0..2 {
        let _ = random.next_raw().expect("draw");
    }
    let raw = random.next_raw().expect("draw");
    if pick_index(raw, 2) == 0 {
        AttackMode::A1
    } else {
        AttackMode::A2
    }
}

#[test]
fn saved_state_validation_and_resume_never_refires_event() {
    let target = target_at_units(23, 0);
    let seed = seed_fallen_attack(AttackMode::A1, true);

    // Resume just after attack start: event fires on the 9th resumed tick.
    let mut actors = [spawn(1, fallen_def(), point_units(0, 0), UnitVector::EAST)];
    let mut rng = RngStreams::new(seed).expect("rng");
    tick(&mut actors, &target, &mut rng);
    assert_eq!(actors[0].action_clock_units(), 0);
    let saved_start = serde_json::to_value(&actors[0]).expect("serialize actor");
    let mut resumed: MonsterActor = serde_json::from_value(saved_start).expect("resume actor");
    assert_eq!(resumed, actors[0]);
    let mut rng_resume = rng.clone();
    let mut resumed_event_tick = None;
    for relative in 1..=12 {
        let mut slice = [resumed];
        let result = tick(&mut slice, &target, &mut rng_resume);
        resumed = slice[0].clone();
        if resumed_event_tick.is_none()
            && has_event(&result, |event| {
                matches!(event, MonsterTickEvent::AttackEvent { .. })
            })
        {
            resumed_event_tick = Some(relative);
            assert!(has_event(&result, |event| matches!(
                event,
                MonsterTickEvent::HeroHit { damage_half: 9, .. }
            )));
        }
        if has_event(&result, |event| {
            matches!(event, MonsterTickEvent::AttackEnded { .. })
        }) {
            break;
        }
    }
    assert_eq!(resumed_event_tick, Some(9));
    assert_eq!(resumed.mode(), MonsterMode::Normal);

    // Resume after the event frame: no duplicate event/hit, completion still works.
    let mut after = [spawn(1, fallen_def(), point_units(0, 0), UnitVector::EAST)];
    let mut rng_after = RngStreams::new(seed).expect("rng");
    for _ in 1..=10 {
        tick(&mut after, &target, &mut rng_after);
    }
    assert_eq!(
        after[0].mode(),
        MonsterMode::Attack {
            attack: AttackMode::A1,
            event_fired: true,
        }
    );
    assert_eq!(after[0].action_clock_units(), 9_000);
    let saved_after_event = serde_json::to_value(&after[0]).expect("serialize actor");
    let mut resumed_after: MonsterActor =
        serde_json::from_value(saved_after_event.clone()).expect("resume after event");
    assert_eq!(resumed_after, after[0]);
    let mut rng_after_resume = rng_after.clone();
    let mut duplicate_events = 0_usize;
    let mut end_seen = false;
    for _ in 0..10 {
        let mut slice = [resumed_after];
        let result = tick(&mut slice, &target, &mut rng_after_resume);
        resumed_after = slice[0].clone();
        duplicate_events += count_events(result.events(), |event| {
            matches!(
                event,
                MonsterTickEvent::AttackEvent { .. } | MonsterTickEvent::HeroHit { .. }
            )
        });
        if count_events(result.events(), |event| {
            matches!(event, MonsterTickEvent::AttackEnded { .. })
        }) == 1
        {
            end_seen = true;
            assert_eq!(resumed_after.mode(), MonsterMode::Normal);
            assert_eq!(resumed_after.cooldown_units(), ATTACK_REST_UNITS);
            break;
        }
    }
    assert_eq!(duplicate_events, 0);
    assert!(end_seen);

    // Saved field validation: negative/out-of-range clocks, health bounds,
    // alive consistency and event-flag consistency.
    let valid_normal = spawn(1, fallen_def(), point_units(0, 0), UnitVector::EAST);
    let base = serde_json::to_value(&valid_normal).expect("base actor json");
    for mutate in [
        Box::new(|value: &mut Value| value["cooldown_units"] = json!(-1))
            as Box<dyn Fn(&mut Value)>,
        Box::new(|value| value["cooldown_units"] = json!(MAX_SAFE_INTEGER as i64 + 1)),
        Box::new(|value| value["chilled_for_units"] = json!(-1)),
        Box::new(|value| value["chilled_for_units"] = json!(MAX_SAFE_INTEGER as i64 + 1)),
        Box::new(|value| value["action_clock_units"] = json!(-1)),
        Box::new(|value| value["action_clock_units"] = json!(MAX_SAFE_INTEGER as i64 + 1)),
        Box::new(|value| value["action_clock_units"] = json!(1)),
        Box::new(|value| value["health"]["current"] = json!(21)),
        Box::new(|value| value["health"]["max"] = json!(0)),
        Box::new(|value| {
            value["health"]["current"] = json!(22);
            value["health"]["max"] = json!(22);
        }),
        Box::new(|value| value["position"]["x"] = json!(i32::MAX)),
    ] {
        let mut value = base.clone();
        mutate(&mut value);
        assert!(
            serde_json::from_value::<MonsterActor>(value).is_err(),
            "tampered actor must be rejected"
        );
    }

    // Dead actor canonical save valid; stale chill or attack mode rejected.
    let mut dead = spawn(1, fallen_def(), point_units(0, 0), UnitVector::EAST);
    apply_ordinary_damage(&mut dead, 20).expect("kill for save");
    let dead_value = serde_json::to_value(&dead).expect("dead json");
    let _: MonsterActor = serde_json::from_value(dead_value.clone()).expect("dead resumes");
    let mut stale_chill = dead_value.clone();
    stale_chill["chilled_for_units"] = json!(1);
    assert!(serde_json::from_value::<MonsterActor>(stale_chill).is_err());
    let mut dead_attack = dead_value;
    dead_attack["mode"] = saved_after_event["mode"].clone();
    assert!(serde_json::from_value::<MonsterActor>(dead_attack).is_err());

    // Attack state consistency: clock past completion rejected; event flag
    // mismatch in either direction rejected; consistent pre/post event accepted.
    let mut past_completion = saved_after_event.clone();
    past_completion["action_clock_units"] = json!(12_000);
    assert!(serde_json::from_value::<MonsterActor>(past_completion).is_err());
    let mut missed_event = saved_after_event.clone();
    missed_event["action_clock_units"] = json!(9_000);
    missed_event["mode"]["attack"]["event_fired"] = json!(false);
    assert!(serde_json::from_value::<MonsterActor>(missed_event).is_err());
    let mut early_event = saved_after_event.clone();
    early_event["action_clock_units"] = json!(1_000);
    early_event["mode"]["attack"]["event_fired"] = json!(true);
    assert!(serde_json::from_value::<MonsterActor>(early_event).is_err());

    // A saved state at the event frame with event_fired=true cannot refire it.
    let mut valid_after_frame = saved_after_event;
    valid_after_frame["action_clock_units"] = json!(9_000);
    let mut loaded: MonsterActor =
        serde_json::from_value(valid_after_frame).expect("valid event-fired state");
    let mut loaded_slice = [loaded];
    let mut loaded_rng = RngStreams::new(seed).expect("rng");
    let draws_before = loaded_rng.gameplay_draws();
    let result = tick(&mut loaded_slice, &target, &mut loaded_rng);
    loaded = loaded_slice[0].clone();
    assert_eq!(
        count_events(result.events(), |event| matches!(
            event,
            MonsterTickEvent::AttackEvent { .. } | MonsterTickEvent::HeroHit { .. }
        )),
        0
    );
    assert_eq!(loaded_rng.gameplay_draws(), draws_before);
    assert!(loaded.is_targetable());
}
