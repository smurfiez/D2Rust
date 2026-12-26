//! Source-backed XP gem, pull, collection and bounded level-progress tests.
//!
//! The module is included by path while registration of `pickups` (and
//! `monster`) in `d2s-sim/src/lib.rs` is integration-owned; this mirrors the
//! existing `tests/monster.rs` and `tests/movement.rs` pattern. Behavior is
//! verified against pinned build `20261224.1` / `b9cdbd537` source evidence:
//! `player.ts` radius 12/pickupRadius 70, `pickups.ts` strict `<70` magnet,
//! strict `<16` collection, pull speed 380 / `d*2.5` at 1/30 s, `MAX_GEMS`
//! 250 / `MERGE_REACH` 160 folding, and `experience.ts` exact per-level
//! thresholds 5 then 9 (cumulative totals 5 and 14). All positions are Q16.16
//! model world points; no f64, JS runtime, renderer identity or replay hash
//! participates.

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
#[path = "../src/pickups.rs"]
mod pickups;
#[path = "../src/rng.rs"]
pub mod rng;

use d2s_content::encounter::{
    DamageRaw, DamageUnits, ExactRational, ModeTiming, MonsterOpeningRow, MonsterTimings,
    TimingEvent, derive_damage_units, derive_radius,
};
use geometry::{MAX_WORLD_COORD_RAW, Q16_16_SCALE, UnitVector, WorldPoint};
use monster::{
    KillNotice, MonsterActor, MonsterDefinition, MonsterId, PickupCommand, apply_ordinary_damage,
};
use movement::{HeroMovement, MotionEligibility, MoveIntent, advance_tick};
use pickups::{
    BASE_PULL_STEP_RAW, ExperienceGemStore, ExperienceProgress, GEM_COLLECT_RADIUS_UNITS, GemId,
    HERO_BODY_RADIUS_UNITS, HERO_PICKUP_RADIUS_UNITS, LEVEL_2_CUMULATIVE_XP, LEVEL_3_CUMULATIVE_XP,
    Levelled, MAX_GEMS, MAX_SUPPORTED_LEVEL, MERGE_REACH_UNITS, PICKUP_SPEED_UNITS,
    PICKUPS_SCHEMA_VERSION, PickupError, PickupStepResult, XP_FOR_LEVEL_1, XP_FOR_LEVEL_2,
    step_pickups,
};
use rng::RngStreams;
use serde_json::{Value, json};

type ValueMutation = Box<dyn Fn(&mut Value)>;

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

fn raw_units(units: i32) -> i32 {
    units
        .checked_mul(Q16_16_SCALE)
        .expect("unit conversion within i32")
}

fn gem_id(raw: u64) -> GemId {
    serde_json::from_value(Value::from(raw)).expect("valid strict GemId")
}

fn spawn_fallen(id: u32, spot: WorldPoint) -> MonsterActor {
    MonsterActor::spawn(MonsterId::new(id), fallen_def(), spot, UnitVector::EAST)
        .expect("valid Fallen actor")
}

fn spawn_zombie(id: u32, spot: WorldPoint) -> MonsterActor {
    MonsterActor::spawn(MonsterId::new(id), zombie_def(), spot, UnitVector::EAST)
        .expect("valid Zombie actor")
}

fn kill_command(id: u32, spot: WorldPoint) -> PickupCommand {
    let mut actor = spawn_fallen(id, spot);
    let outcome = apply_ordinary_damage(&mut actor, 20).expect("fallen kill");
    assert!(outcome.killed);
    outcome.pickup.expect("ordinary kill XP pickup command")
}

fn allowed() -> MotionEligibility {
    MotionEligibility::Allowed
}

fn step(
    store: &mut ExperienceGemStore,
    progress: &mut ExperienceProgress,
    hero: WorldPoint,
) -> PickupStepResult {
    step_pickups(store, progress, hero, allowed()).expect("pickup step succeeds")
}

fn assert_unchanged(
    store: &ExperienceGemStore,
    progress: &ExperienceProgress,
    before_store: &ExperienceGemStore,
    before_progress: &ExperienceProgress,
) {
    assert_eq!(store, before_store, "store must be unchanged");
    assert_eq!(progress, before_progress, "progress must be unchanged");
}

#[test]
fn constants_match_pinned_source_evidence() {
    assert_eq!(HERO_BODY_RADIUS_UNITS, 12);
    assert_eq!(HERO_PICKUP_RADIUS_UNITS, 70);
    assert_eq!(GEM_COLLECT_RADIUS_UNITS, 16);
    assert_eq!(PICKUP_SPEED_UNITS, 380);
    assert_eq!(MAX_GEMS, 250);
    assert_eq!(MERGE_REACH_UNITS, 160);
    assert_eq!(XP_FOR_LEVEL_1, 5);
    assert_eq!(XP_FOR_LEVEL_2, 9);
    assert_eq!(LEVEL_2_CUMULATIVE_XP, 5);
    assert_eq!(LEVEL_3_CUMULATIVE_XP, 14);
    assert_eq!(MAX_SUPPORTED_LEVEL, 3);
    assert_eq!(PICKUPS_SCHEMA_VERSION, 1);
    // round(380 * 65_536 / 30) = round(830_122.666...) = 830_123 raw.
    assert_eq!(BASE_PULL_STEP_RAW, 830_123);
    assert_eq!(raw_units(70), 4_587_520);
    assert_eq!(raw_units(16), 1_048_576);
}

#[test]
fn fallen_and_zombie_deaths_map_exact_xp_gem_commands_without_direct_xp() {
    let spot = point_units(5, 6);
    let mut fallen = spawn_fallen(7, spot);
    let partial = apply_ordinary_damage(&mut fallen, 19).expect("partial damage");
    assert!(!partial.killed);
    assert_eq!(partial.kill_notice, None);
    assert_eq!(partial.pickup, None);
    assert_eq!(fallen.health().current(), 1);

    let lethal = apply_ordinary_damage(&mut fallen, 1).expect("lethal damage");
    assert_eq!(lethal.applied_half, 1);
    assert!(lethal.killed);
    assert_eq!(
        lethal.kill_notice,
        Some(KillNotice {
            foe_id: MonsterId::new(7),
            spot,
            experience_points: 1,
        })
    );
    let fallen_command = lethal.pickup.expect("fallen pickup command");
    assert_eq!(
        fallen_command,
        PickupCommand::SpawnGem {
            position: spot,
            value_xp: 1,
            worth_xp: 1,
        }
    );
    // Re-damaging a dead Fallen never emits a duplicate command.
    let repeat = apply_ordinary_damage(&mut fallen, 100).expect("dead repeat");
    assert!(!repeat.killed);
    assert_eq!(repeat.kill_notice, None);
    assert_eq!(repeat.pickup, None);

    let hero = point_units(80, 0);
    let mut store = ExperienceGemStore::new();
    let progress = ExperienceProgress::new();
    let id = store
        .spawn_from_pickup_command(hero, fallen_command)
        .expect("spawn Fallen gem");
    assert_eq!(id, gem_id(1));
    let gem = store.get(id).expect("spawned gem");
    assert_eq!(gem.position(), spot);
    assert_eq!(gem.value_xp(), 1);
    assert_eq!(gem.worth_xp(), 1);
    assert!(!gem.is_magnet());
    // Spawning from the kill command does not award XP directly.
    assert_eq!(progress, ExperienceProgress::new());
    assert_eq!(progress.level(), 1);
    assert_eq!(progress.total_xp(), 0);
    assert_eq!(progress.pending_level_ups(), 0);

    // Public KillNotice mapping produces the identical source spawnGem row.
    let mut notice_store = ExperienceGemStore::new();
    let notice_id = notice_store
        .spawn_from_kill_notice(hero, &lethal.kill_notice.expect("notice"))
        .expect("spawn from notice");
    assert_eq!(notice_id, gem_id(1));
    assert_eq!(
        notice_store.get(notice_id),
        store.get(id),
        "PickupCommand and KillNotice rows match source spawnGem(world,x,y,xp,xp)"
    );

    // Zombie is the other ordinary row: XP 2 maps value_xp=worth_xp=2.
    let zombie_spot = point_units(-3, 9);
    let mut zombie = spawn_zombie(11, zombie_spot);
    let zombie_kill = apply_ordinary_damage(&mut zombie, 76).expect("zombie kill");
    assert!(zombie_kill.killed);
    assert_eq!(
        zombie_kill.kill_notice,
        Some(KillNotice {
            foe_id: MonsterId::new(11),
            spot: zombie_spot,
            experience_points: 2,
        })
    );
    assert_eq!(
        zombie_kill.pickup,
        Some(PickupCommand::SpawnGem {
            position: zombie_spot,
            value_xp: 2,
            worth_xp: 2,
        })
    );
    let zombie_id = store
        .spawn_from_pickup_command(hero, zombie_kill.pickup.expect("zombie pickup"))
        .expect("spawn zombie gem");
    let zombie_gem = store.get(zombie_id).expect("zombie gem");
    assert_eq!(zombie_gem.position(), zombie_spot);
    assert_eq!(zombie_gem.value_xp(), 2);
    assert_eq!(zombie_gem.worth_xp(), 2);
    assert_eq!(progress, ExperienceProgress::new());
}

#[test]
fn spawn_validation_and_id_overflow_are_atomic() {
    let mut store = ExperienceGemStore::new();
    let mut progress = ExperienceProgress::new();
    let hero = point_units(0, 0);
    let position = point_units(10, 0);
    let before_store = store.clone();

    for (value_xp, worth_xp, expected) in [
        (0, 1, PickupError::InvalidAmount { field: "value_xp" }),
        (1, 0, PickupError::InvalidAmount { field: "worth_xp" }),
        (MAX_SAFE_INTEGER + 1, 1, PickupError::AmountOutOfBounds),
        (1, MAX_SAFE_INTEGER + 1, PickupError::AmountOutOfBounds),
    ] {
        let error = store
            .spawn_gem(hero, position, value_xp, worth_xp)
            .expect_err("invalid amount rejected");
        assert_eq!(error, expected);
        assert_unchanged(&store, &progress, &before_store, &progress);
        assert_eq!(store.next_id(), 1);
    }

    // The public PickupCommand JSON boundary cannot smuggle negative/float
    // values through the integer command fields either.
    for bad in [
        r#"{"spawn_gem":{"position":{"x":0,"y":0},"value_xp":-1,"worth_xp":1}}"#,
        r#"{"spawn_gem":{"position":{"x":0,"y":0},"value_xp":1.0,"worth_xp":1}}"#,
        r#"{"spawn_gem":{"position":{"x":0,"y":0},"value_xp":1,"worth_xp":null}}"#,
    ] {
        assert!(
            serde_json::from_str::<PickupCommand>(bad).is_err(),
            "bad command must fail: {bad}"
        );
    }

    // Counter exhaustion: next_id at MAX_SAFE_INTEGER is valid saved state
    // but cannot issue another ID; state and progress stay unchanged.
    let mut exhausted_value = serde_json::to_value(&store).expect("store json");
    exhausted_value["next_id"] = json!(MAX_SAFE_INTEGER);
    let mut exhausted: ExperienceGemStore =
        serde_json::from_value(exhausted_value).expect("valid exhausted counter checkpoint");
    let before_exhausted = exhausted.clone();
    assert_eq!(
        exhausted.spawn_gem(hero, position, 1, 1),
        Err(PickupError::MaxSafeIdOverflow)
    );
    assert_eq!(exhausted, before_exhausted);
    assert_eq!(progress, ExperienceProgress::new());

    // Last allocatable ID: next_id MAX_SAFE_INTEGER - 1 issues that ID and
    // sets next_id to MAX_SAFE_INTEGER; the following spawn overflows.
    let mut near_value = serde_json::to_value(&store).expect("store json");
    near_value["next_id"] = json!(MAX_SAFE_INTEGER - 1);
    let mut near: ExperienceGemStore =
        serde_json::from_value(near_value).expect("valid near-bound counter");
    let last = near.spawn_gem(hero, position, 1, 1).expect("last safe id");
    assert_eq!(last.get(), MAX_SAFE_INTEGER - 1);
    assert_eq!(near.next_id(), MAX_SAFE_INTEGER);
    let before_near = near.clone();
    assert_eq!(
        near.spawn_gem(hero, position, 1, 1),
        Err(PickupError::MaxSafeIdOverflow)
    );
    assert_eq!(near, before_near);

    // Collected XP sum overflow rolls back all removals/magnet changes.
    let mut overflow_store = ExperienceGemStore::new();
    let at_hero = point_units(0, 0);
    let first = overflow_store
        .spawn_gem(hero, at_hero, MAX_SAFE_INTEGER, 1)
        .expect("first max amount");
    let second = overflow_store
        .spawn_gem(hero, at_hero, MAX_SAFE_INTEGER, 1)
        .expect("second max amount");
    let before_overflow = overflow_store.clone();
    let error = step_pickups(&mut overflow_store, &mut progress, at_hero, allowed())
        .expect_err("collected sum overflows");
    assert_eq!(error, PickupError::AmountOutOfBounds);
    assert_eq!(overflow_store, before_overflow);
    assert_eq!(progress, ExperienceProgress::new());
    assert!(overflow_store.get(first).is_some());
    assert!(overflow_store.get(second).is_some());
    assert!(!overflow_store.get(first).expect("first").is_magnet());
    assert!(!overflow_store.get(second).expect("second").is_magnet());
}

#[test]
fn spawn_at_hero_point_is_collected_only_by_pickup_step_once() {
    let mut store = ExperienceGemStore::new();
    let mut progress = ExperienceProgress::new();
    let hero = point_units(0, 0);
    let id = store
        .spawn_gem(hero, hero, 1, 1)
        .expect("spawn at hero point allowed");
    assert_eq!(progress.total_xp(), 0, "spawn never awards XP directly");
    assert_eq!(store.gem_count(), 1);

    let result = step(&mut store, &mut progress, hero);
    assert!(result.advanced);
    assert_eq!(result.blocked, None);
    assert_eq!(result.collected_gems, vec![id]);
    assert_eq!(result.collected_xp, 1);
    assert_eq!(result.progress, progress);
    assert_eq!(progress.level(), 1);
    assert_eq!(progress.total_xp(), 1);
    assert_eq!(progress.pending_level_ups(), 0);
    assert!(result.levelled.is_empty());
    assert_eq!(result.last_levelled(), None);
    assert_eq!(store.gem_count(), 0);
    assert!(store.get(id).is_none());

    // Same hero point again: no duplicate collection/XP/respawn.
    let again = step(&mut store, &mut progress, hero);
    assert!(again.advanced);
    assert!(again.collected_gems.is_empty());
    assert_eq!(again.collected_xp, 0);
    assert_eq!(progress.total_xp(), 1);
    assert_eq!(again.progress, progress);
    assert_eq!(store.gem_count(), 0);

    // IDs never reuse a collected ID.
    let next = store
        .spawn_gem(hero, point_units(10, 0), 1, 1)
        .expect("next gem");
    assert_eq!(next.get(), 2);
    assert_eq!(store.next_id(), 3);

    // An empty floor advances cleanly with no progress change.
    let empty_store = ExperienceGemStore::new();
    let empty_progress = ExperienceProgress::new();
    let mut empty_store_mut = empty_store.clone();
    let mut empty_progress_mut = empty_progress;
    let empty = step(&mut empty_store_mut, &mut empty_progress_mut, hero);
    assert!(empty.advanced);
    assert_eq!(empty.blocked, None);
    assert!(empty.collected_gems.is_empty());
    assert_eq!(empty.collected_xp, 0);
    assert_eq!(empty_store_mut, empty_store);
    assert_eq!(empty_progress_mut, empty_progress);
    assert_eq!(empty.levelled, Vec::new());
}

#[test]
fn magnet_and_collection_boundaries_follow_strict_source_comparisons() {
    let mut progress = ExperienceProgress::new();
    let gem_at_origin = point_units(0, 0);

    // Magnet boundary: exactly 70 units is NOT magnetized (source `d < 70`).
    let mut store = ExperienceGemStore::new();
    let exact_70 = point_units(70, 0);
    let id = store
        .spawn_gem(exact_70, gem_at_origin, 1, 1)
        .expect("spawn at exact 70");
    for _ in 0..4 {
        let result = step(&mut store, &mut progress, exact_70);
        assert!(result.collected_gems.is_empty());
        assert_eq!(result.collected_xp, 0);
    }
    let gem = store.get(id).expect("still lying");
    assert!(!gem.is_magnet());
    assert_eq!(gem.position(), gem_at_origin);
    assert_eq!(progress.total_xp(), 0);

    // One raw unit inside 70 magnetizes immediately, moves in the same tick,
    // and is not collected (distance far above 16 after the pull).
    let just_inside = point_raw(raw_units(70) - 1, 0);
    let result = step(&mut store, &mut progress, just_inside);
    assert!(result.collected_gems.is_empty());
    let gem = store.get(id).expect("magnetized gem present");
    assert!(gem.is_magnet());
    assert_eq!(gem.position().x.raw(), BASE_PULL_STEP_RAW as i32);
    assert_eq!(gem.position().y.raw(), 0);

    // Collection boundary: exactly 16 units magnetizes but is NOT collected
    // (`d < 16` strict); the pull step moves it inside, then next tick takes it.
    let mut boundary_store = ExperienceGemStore::new();
    let exact_16 = point_units(16, 0);
    let boundary_id = boundary_store
        .spawn_gem(exact_16, gem_at_origin, 1, 1)
        .expect("spawn at exact 16");
    let first = step(&mut boundary_store, &mut progress, exact_16);
    assert!(first.collected_gems.is_empty());
    assert_eq!(first.collected_xp, 0);
    let moved = boundary_store.get(boundary_id).expect("not yet collected");
    assert!(moved.is_magnet());
    assert_eq!(moved.position().x.raw(), BASE_PULL_STEP_RAW as i32);
    assert_eq!(moved.position().y.raw(), 0);
    let remaining =
        u128::try_from(raw_units(16) - i32::try_from(BASE_PULL_STEP_RAW).expect("fits"))
            .expect("positive remaining raw distance");
    assert_eq!(
        moved.position().squared_distance(exact_16),
        remaining * remaining
    );
    let second = step(&mut boundary_store, &mut progress, exact_16);
    assert_eq!(second.collected_gems, vec![boundary_id]);
    assert_eq!(second.collected_xp, 1);
    assert!(boundary_store.get(boundary_id).is_none());

    // One raw unit inside 16 collects on the same tick it magnetizes.
    let mut inside_store = ExperienceGemStore::new();
    let hero_at_16 = point_units(16, 0);
    let gem_just_inside = point_raw(1, 0);
    let inside_id = inside_store
        .spawn_gem(hero_at_16, gem_just_inside, 2, 2)
        .expect("spawn just inside collection range");
    let inside = step(&mut inside_store, &mut progress, hero_at_16);
    assert_eq!(inside.collected_gems, vec![inside_id]);
    assert_eq!(inside.collected_xp, 2);
    assert!(inside_store.get(inside_id).is_none());
}

#[test]
fn pull_step_base_and_fast_scaling_are_pinned_integer_rules() {
    let mut store = ExperienceGemStore::new();
    let mut progress = ExperienceProgress::new();
    let hero = point_units(60, 0);
    let id = store
        .spawn_gem(hero, point_units(0, 0), 1, 3)
        .expect("spawn at 60 units");

    // d=60 units < 152, so max(380, d*2.5)=380 and pullStep=380/30 units:
    // rounded integer raw 830_123. Values pin the exact bounded arithmetic.
    let expected_positions = [
        830_123,     // moved east from 0 toward hero at 3_932_160
        2 * 830_123, // 1_660_246
        3 * 830_123, // 2_490_369
        4 * 830_123, // 3_320_492 (611_668 raw from hero, collected next tick)
    ];
    for expected_x in expected_positions {
        let result = step(&mut store, &mut progress, hero);
        assert!(result.collected_gems.is_empty());
        assert_eq!(result.collected_xp, 0);
        let gem = store.get(id).expect("gem still on floor");
        assert!(gem.is_magnet());
        assert_eq!(gem.position(), point_raw(expected_x, 0));
    }
    let collected = step(&mut store, &mut progress, hero);
    assert_eq!(collected.collected_gems, vec![id]);
    assert_eq!(collected.collected_xp, 1);
    assert_eq!(progress.total_xp(), 1);
    assert_eq!(progress.pending_level_ups(), 0);
    // Collected XP uses value_xp, not worth_xp (look tier).
    assert_eq!(progress.level(), 1);

    // Fast branch: with persistent magnet (e.g. restored source state),
    // d=300 units > 152 chooses d*2.5/30 = d/12 = 25 units = 1_638_400 raw.
    let mut saved = serde_json::to_value(ExperienceGemStore::new()).expect("empty store json");
    saved["gems"] = json!([{
        "id": 1,
        "position": {"x": 0, "y": 0},
        "value_xp": 1,
        "worth_xp": 1,
        "magnet": true,
    }]);
    saved["next_id"] = json!(2);
    let mut fast_store: ExperienceGemStore =
        serde_json::from_value(saved).expect("restored persistent magnet");
    let far_hero = point_units(300, 0);
    let fast = step(&mut fast_store, &mut progress, far_hero);
    assert!(fast.collected_gems.is_empty());
    let fast_gem = fast_store.get(gem_id(1)).expect("fast gem");
    assert_eq!(fast_gem.position(), point_raw(1_638_400, 0));
    assert!(fast_gem.is_magnet());
}

#[test]
fn hero_moving_away_still_return_collects_five_xp_and_pops_level_two() {
    // Build the actual hero path with the existing movement contract:
    // start (0,0), walk east to x=60, then move away east to x=80, then
    // return west to x=60 (passing x70 exact) and stand still while gems
    // pull in. All positions come from HeroMovement, never mouse or float.
    let mut hero = HeroMovement::new();
    let east = MoveIntent::Direction(UnitVector::EAST);
    for _ in 0..12 {
        hero = advance_tick(&hero, east, allowed())
            .expect("east move")
            .state;
    }
    assert_eq!(hero.position(), point_units(60, 0));
    for _ in 0..4 {
        hero = advance_tick(&hero, east, allowed())
            .expect("move away east")
            .state;
    }
    let away = hero.position();
    assert_eq!(away, point_units(80, 0));

    // Five Fallen kills at the same death spot x=0 each emit one exact XP 1
    // SpawnGem command at the death position.
    let death_spot = point_units(0, 0);
    let mut store = ExperienceGemStore::new();
    let mut progress = ExperienceProgress::new();
    let mut expected_ids = Vec::new();
    for id in 1..=5_u32 {
        let command = kill_command(id, death_spot);
        assert_eq!(
            command,
            PickupCommand::SpawnGem {
                position: death_spot,
                value_xp: 1,
                worth_xp: 1,
            }
        );
        let gem_id = store
            .spawn_from_pickup_command(away, command)
            .expect("spawn each Fallen gem");
        expected_ids.push(gem_id);
    }
    assert_eq!(expected_ids, (1..=5).map(gem_id).collect::<Vec<_>>());
    // Spawn itself never awards XP.
    assert_eq!(progress, ExperienceProgress::new());

    // Standing still outside pickupRadius 70: no movement, no magnet, no XP.
    for _ in 0..3 {
        let result = step(&mut store, &mut progress, away);
        assert!(result.collected_gems.is_empty());
        assert_eq!(result.collected_xp, 0);
    }
    for gem in store.gems() {
        assert!(!gem.is_magnet());
        assert_eq!(gem.position(), death_spot);
    }
    assert_eq!(progress, ExperienceProgress::new());

    // Walk back west: x=80 -> 75 -> 70 -> 65 -> 60. At 75 and exact 70 no
    // magnet (`< 70` strict); at 65 all five magnetize and move once.
    let west = MoveIntent::Direction(UnitVector::WEST);
    let mut expected_hero_x = 80;
    for _ in 0..2 {
        hero = advance_tick(&hero, west, allowed())
            .expect("return west")
            .state;
        expected_hero_x -= 5;
        assert_eq!(hero.position(), point_units(expected_hero_x, 0));
        let result = step(&mut store, &mut progress, hero.position());
        assert!(result.collected_gems.is_empty());
        for gem in store.gems() {
            assert!(!gem.is_magnet());
            assert_eq!(gem.position(), death_spot);
        }
    }
    assert_eq!(expected_hero_x, 70);

    for _ in 0..2 {
        hero = advance_tick(&hero, west, allowed())
            .expect("return into pickup radius")
            .state;
        expected_hero_x -= 5;
        assert_eq!(hero.position(), point_units(expected_hero_x, 0));
        let result = step(&mut store, &mut progress, hero.position());
        assert!(result.collected_gems.is_empty());
        for gem in store.gems() {
            assert!(gem.is_magnet());
        }
    }
    assert_eq!(hero.position(), point_units(60, 0));
    // One pull tick at x65 and one at x60: gem raw x is 2 * 830_123.
    for gem in store.gems() {
        assert_eq!(gem.position(), point_raw(2 * 830_123, 0));
    }

    // Stand still ("Still") at x=60: two more pull ticks move to
    // 4 * 830_123 raw (611_668 raw from hero, <16 units), then the next
    // tick collects all five in stable ID order and levels to 2.
    let still = hero.position();
    for _ in 0..2 {
        let result = step(&mut store, &mut progress, still);
        assert!(result.collected_gems.is_empty());
    }
    for gem in store.gems() {
        assert_eq!(gem.position(), point_raw(4 * 830_123, 0));
    }
    assert_eq!(
        still.squared_distance(point_raw(4 * 830_123, 0)),
        u128::from(611_668_u32) * u128::from(611_668_u32)
    );

    let pop = step(&mut store, &mut progress, still);
    assert!(pop.advanced);
    assert_eq!(pop.collected_gems, expected_ids);
    assert_eq!(pop.collected_xp, 5);
    assert_eq!(pop.progress, progress);
    assert_eq!(progress.level(), 2);
    assert_eq!(progress.total_xp(), 5);
    assert_eq!(progress.pending_level_ups(), 1);
    assert_eq!(progress.xp_into_level(), 0);
    assert_eq!(
        pop.levelled,
        vec![Levelled {
            level: 2,
            pending: 1,
        }]
    );
    assert_eq!(
        pop.last_levelled(),
        Some(Levelled {
            level: 2,
            pending: 1,
        })
    );
    assert_eq!(store.gem_count(), 0);

    // No duplicate collection and no respawn after the card pop.
    let after = step(&mut store, &mut progress, still);
    assert!(after.collected_gems.is_empty());
    assert_eq!(after.collected_xp, 0);
    assert_eq!(progress.total_xp(), 5);
    assert_eq!(progress.pending_level_ups(), 1);
    assert_eq!(store.gem_count(), 0);

    // Caller may consume the pending level-up when offering the card.
    assert_eq!(progress.consume_pending_level_up(), Ok(0));
    assert_eq!(progress.pending_level_ups(), 0);
    assert_eq!(
        progress.consume_pending_level_up(),
        Err(PickupError::NoPendingLevelUp)
    );
}

#[test]
fn xp_thresholds_source_delta_semantics_and_level_three_support() {
    let mut progress = ExperienceProgress::new();
    assert_eq!(progress.gain_xp(0), Ok(Vec::new()));
    assert_eq!(progress, ExperienceProgress::new());

    // 1 -> 2 threshold is 5 cumulative XP.
    assert_eq!(progress.gain_xp(4), Ok(Vec::new()));
    assert_eq!(progress.level(), 1);
    assert_eq!(progress.total_xp(), 4);
    assert_eq!(progress.pending_level_ups(), 0);
    assert_eq!(
        progress.gain_xp(1),
        Ok(vec![Levelled {
            level: 2,
            pending: 1,
        }])
    );
    assert_eq!(progress.level(), 2);
    assert_eq!(progress.total_xp(), 5);
    assert_eq!(progress.pending_level_ups(), 1);

    // xpForLevel(2)=9 is a per-level delta, not cumulative 9: a fresh gem
    // worth 9 leaves the hero at level 2 with 4 XP into that level.
    let mut fresh = ExperienceProgress::new();
    assert_eq!(
        fresh.gain_xp(9),
        Ok(vec![Levelled {
            level: 2,
            pending: 1,
        }])
    );
    assert_eq!(fresh.level(), 2);
    assert_eq!(fresh.total_xp(), 9);
    assert_eq!(fresh.xp_into_level(), 4);
    assert_eq!(fresh.pending_level_ups(), 1);

    // 9 more after level 2 reaches level 3 at cumulative 5 + 9 = 14.
    let mut to_three = ExperienceProgress::new();
    assert_eq!(
        to_three.gain_xp(13),
        Ok(vec![Levelled {
            level: 2,
            pending: 1,
        }])
    );
    assert_eq!(to_three.level(), 2);
    assert_eq!(to_three.total_xp(), 13);
    assert_eq!(to_three.xp_into_level(), 8);
    assert_eq!(
        to_three.gain_xp(1),
        Ok(vec![Levelled {
            level: 3,
            pending: 2,
        }])
    );
    assert_eq!(to_three.level(), 3);
    assert_eq!(to_three.total_xp(), 14);
    assert_eq!(to_three.xp_into_level(), 0);
    assert_eq!(to_three.pending_level_ups(), 2);
    assert_eq!(to_three.consume_pending_level_up(), Ok(1));
    assert_eq!(to_three.consume_pending_level_up(), Ok(0));
    assert_eq!(
        to_three.consume_pending_level_up(),
        Err(PickupError::NoPendingLevelUp)
    );

    // A single 14 XP gain emits both source callbacks in order.
    let mut burst = ExperienceProgress::new();
    assert_eq!(
        burst.gain_xp(14),
        Ok(vec![
            Levelled {
                level: 2,
                pending: 1,
            },
            Levelled {
                level: 3,
                pending: 2,
            },
        ])
    );
    assert_eq!(burst.level(), 3);
    assert_eq!(burst.total_xp(), 14);
    assert_eq!(burst.pending_level_ups(), 2);

    // Positive gain past the verified level-3 total needs the f64 pow curve:
    // typed UnsupportedSubsequentCurve with complete rollback.
    let mut at_fresh = ExperienceProgress::new();
    assert_eq!(
        at_fresh.gain_xp(15),
        Err(PickupError::UnsupportedSubsequentCurve)
    );
    assert_eq!(at_fresh, ExperienceProgress::new());

    let mut at_level_two = ExperienceProgress::new();
    at_level_two.gain_xp(5).expect("level two");
    let before_two = at_level_two;
    assert_eq!(
        at_level_two.gain_xp(10),
        Err(PickupError::UnsupportedSubsequentCurve)
    );
    assert_eq!(at_level_two, before_two);

    let mut at_level_three = burst;
    let before_three = at_level_three;
    assert_eq!(
        at_level_three.gain_xp(1),
        Err(PickupError::UnsupportedSubsequentCurve)
    );
    assert_eq!(at_level_three, before_three);

    // Level 3 zero-XP gain is a no-op (source while raw > 0) and valid.
    let mut no_op = at_level_three;
    assert_eq!(no_op.gain_xp(0), Ok(Vec::new()));
    assert_eq!(no_op, at_level_three);
}

#[test]
fn pickup_step_level_curve_errors_rollback_store_and_progress() {
    let mut store = ExperienceGemStore::new();
    let mut progress = ExperienceProgress::new();
    let hero = point_units(0, 0);
    let unsupported = store
        .spawn_gem(hero, hero, 15, 15)
        .expect("spawn large gem");
    let before_store = store.clone();
    let before_progress = progress;
    let error = step_pickups(&mut store, &mut progress, hero, allowed())
        .expect_err("curve beyond verified total is unsupported");
    assert_eq!(error, PickupError::UnsupportedSubsequentCurve);
    assert_eq!(store, before_store);
    assert_eq!(progress, before_progress);
    assert!(store.get(unsupported).is_some());
    assert!(!store.get(unsupported).expect("gem").is_magnet());

    // Multiple gems collected in one tick are atomic together: one XP 1 gem
    // plus one XP 14 gem total 15 from fresh level 1 is unsupported and
    // neither gem moves nor is removed.
    let mut mixed = ExperienceGemStore::new();
    let one = mixed.spawn_gem(hero, hero, 1, 1).expect("one xp gem");
    let fourteen = mixed
        .spawn_gem(hero, hero, 14, 14)
        .expect("fourteen xp gem");
    let mut mixed_progress = ExperienceProgress::new();
    let mixed_before = mixed.clone();
    let mixed_progress_before = mixed_progress;
    let error = step_pickups(&mut mixed, &mut mixed_progress, hero, allowed())
        .expect_err("combined gain beyond level-3 total unsupported");
    assert_eq!(error, PickupError::UnsupportedSubsequentCurve);
    assert_eq!(mixed, mixed_before);
    assert_eq!(mixed_progress, mixed_progress_before);
    assert!(mixed.get(one).is_some());
    let far = mixed.get(fourteen).expect("fourteen gem remains");
    assert_eq!(far.position(), hero);
    assert!(!far.is_magnet());

    // Exactly 14 is supported in one tick: level 3, pending 2, two callbacks.
    let mut exact_store = ExperienceGemStore::new();
    let mut exact_progress = ExperienceProgress::new();
    let id = exact_store
        .spawn_gem(hero, hero, 14, 1)
        .expect("14 xp gem with distinct worth");
    let result = step(&mut exact_store, &mut exact_progress, hero);
    assert_eq!(result.collected_gems, vec![id]);
    assert_eq!(result.collected_xp, 14);
    assert_eq!(result.progress.level(), 3);
    assert_eq!(result.progress.total_xp(), 14);
    assert_eq!(result.progress.pending_level_ups(), 2);
    assert_eq!(
        result.levelled,
        vec![
            Levelled {
                level: 2,
                pending: 1,
            },
            Levelled {
                level: 3,
                pending: 2,
            },
        ]
    );

    // A gem worth 9 collected from fresh awards with value_xp (not worth_xp)
    // and stays at level 2 with 4 into the level.
    let mut worth_store = ExperienceGemStore::new();
    let mut worth_progress = ExperienceProgress::new();
    let worth_id = worth_store
        .spawn_gem(hero, hero, 9, 1)
        .expect("value 9 worth 1 gem");
    let worth_result = step(&mut worth_store, &mut worth_progress, hero);
    assert_eq!(worth_result.collected_gems, vec![worth_id]);
    assert_eq!(worth_result.collected_xp, 9);
    assert_eq!(worth_progress.level(), 2);
    assert_eq!(worth_progress.total_xp(), 9);
    assert_eq!(worth_progress.pending_level_ups(), 1);

    // A positive gem on a level-3 hero is unsupported atomically.
    let mut level_three_progress = exact_progress;
    let mut level_three_store = ExperienceGemStore::new();
    let late_id = level_three_store
        .spawn_gem(hero, hero, 1, 1)
        .expect("late gem");
    let before_late_store = level_three_store.clone();
    let before_late_progress = level_three_progress;
    let error = step_pickups(
        &mut level_three_store,
        &mut level_three_progress,
        hero,
        allowed(),
    )
    .expect_err("level 3 curve unsupported");
    assert_eq!(error, PickupError::UnsupportedSubsequentCurve);
    assert_eq!(level_three_store, before_late_store);
    assert_eq!(level_three_progress, before_late_progress);
    assert!(level_three_store.get(late_id).is_some());
}

#[test]
fn blocked_play_states_do_not_move_collect_or_progress() {
    let hero = point_units(0, 0);
    let mut progress = ExperienceProgress::new();
    let mut store = ExperienceGemStore::new();
    let in_hand = store.spawn_gem(hero, hero, 4, 4).expect("gem at hero");
    let near = point_units(30, 0);
    let pulled = store
        .spawn_gem(hero, near, 1, 1)
        .expect("gem in magnet range");
    let before_store = store.clone();
    let before_progress = progress;

    for blocked_state in [
        MotionEligibility::Paused,
        MotionEligibility::LevelUp,
        MotionEligibility::Dead,
    ] {
        let result = step_pickups(&mut store, &mut progress, hero, blocked_state)
            .expect("blocked result is typed without error");
        assert!(!result.advanced);
        assert_eq!(result.blocked, Some(blocked_state));
        assert!(result.collected_gems.is_empty());
        assert_eq!(result.collected_xp, 0);
        assert_eq!(result.progress, progress);
        assert!(result.levelled.is_empty());
        assert_unchanged(&store, &progress, &before_store, &before_progress);
        assert!(store.get(in_hand).is_some());
        let pulled_gem = store.get(pulled).expect("pulled gem frozen");
        assert!(!pulled_gem.is_magnet());
        assert_eq!(pulled_gem.position(), near);
    }

    // Once Playing permits motion, the same state advances normally.
    let result =
        step_pickups(&mut store, &mut progress, hero, allowed()).expect("playing pickup tick");
    assert!(result.advanced);
    assert_eq!(result.blocked, None);
    assert_eq!(result.collected_gems, vec![in_hand]);
    assert_eq!(result.collected_xp, 4);
    assert_eq!(progress.total_xp(), 4);
    let pulled_gem = store.get(pulled).expect("pulled gem present");
    assert!(pulled_gem.is_magnet());
    assert_eq!(
        pulled_gem.position().x.raw(),
        raw_units(30) - BASE_PULL_STEP_RAW as i32
    );
}

#[test]
fn max_gems_folds_source_pair_tie_fallback_and_all_magnet_soft_cap() {
    // Pair fold: 250 gems spaced 1 unit on a line, hero at origin. The
    // 251st spawn folds the farthest gem (id 250 at x=749) with its nearest
    // lying neighbor (id 249 at x=748, distance 1 <= MERGE_REACH 160).
    let mut pair_store = ExperienceGemStore::new();
    let hero = point_units(0, 0);
    for index in 0..MAX_GEMS {
        let x = 500 + i32::try_from(index).expect("index fits i32");
        let gem = pair_store
            .spawn_gem(hero, point_units(x, 0), 1, 1)
            .expect("fill gem");
        assert_eq!(gem.get(), index as u64 + 1);
    }
    assert_eq!(pair_store.gem_count(), MAX_GEMS);
    let new_id = pair_store
        .spawn_gem(hero, point_units(5000, 0), 3, 7)
        .expect("spawn over cap folds");
    assert_eq!(new_id.get(), 251);
    assert_eq!(pair_store.gem_count(), MAX_GEMS);
    assert!(pair_store.get(gem_id(249)).is_none());
    let far = pair_store.get(gem_id(250)).expect("far gem kept");
    assert_eq!(far.value_xp(), 2);
    assert_eq!(far.worth_xp(), 2);
    let spawned = pair_store.get(new_id).expect("new gem");
    assert_eq!(spawned.value_xp(), 3);
    assert_eq!(spawned.worth_xp(), 7);
    assert_eq!(spawned.position(), point_units(5000, 0));
    assert_eq!(pair_store.next_id(), 252);

    // Value and worth merge independently: source `take` sums value and
    // worthOf; far keeps its own position and look worth sums.
    let mut worth_store = ExperienceGemStore::new();
    for index in 0..MAX_GEMS {
        let x = 500 + i32::try_from(index).expect("index fits i32");
        let (value, worth) = if index == MAX_GEMS - 1 {
            (1, 11)
        } else if index == MAX_GEMS - 2 {
            (4, 7)
        } else {
            (1, 1)
        };
        worth_store
            .spawn_gem(hero, point_units(x, 0), value, worth)
            .expect("fill worth gem");
    }
    worth_store
        .spawn_gem(hero, point_units(6000, 0), 1, 1)
        .expect("fold worth");
    let far = worth_store.get(gem_id(250)).expect("far worth gem");
    assert_eq!(far.value_xp(), 5);
    assert_eq!(far.worth_xp(), 18);
}

#[test]
fn max_gems_tie_merge_reach_boundary_and_no_pair_fallback() {
    // Equal-distance tie: all 250 gems at the same point. Farthest from hero
    // ties choose earliest insertion (id 1); nearest neighbor ties choose the
    // later list entry (id 250 due `<=`), so id 1 takes id 250's XP.
    let mut tie_store = ExperienceGemStore::new();
    let hero = point_units(0, 0);
    for _ in 0..MAX_GEMS {
        tie_store
            .spawn_gem(hero, point_units(10, 0), 1, 1)
            .expect("tie gem");
    }
    tie_store
        .spawn_gem(hero, point_units(4000, 0), 1, 1)
        .expect("tie fold spawn");
    assert_eq!(tie_store.gem_count(), MAX_GEMS);
    let first = tie_store.get(gem_id(1)).expect("earliest farthest");
    assert_eq!(first.value_xp(), 2);
    assert_eq!(first.worth_xp(), 2);
    assert!(tie_store.get(gem_id(250)).is_none());
    assert!(tie_store.get(gem_id(2)).is_some());

    // Inclusive MERGE_REACH boundary: farthest gem at (1160,1000) has its
    // neighbor at (1000,1000) exactly 160 units away. Other 248 gems lie on
    // a grid farther from the hero with spacing 170 > 160, so none pairs.
    // Source nearestGem uses inclusive `d2 <= reach^2`, so the far gem takes
    // the boundary neighbor.
    let mut reach_store = ExperienceGemStore::new();
    for i in 0..16_i32 {
        for j in 0..16_i32 {
            if i * 16 + j >= 248 {
                continue;
            }
            let x = -3000 + i * 170;
            let y = -3000 + j * 170;
            reach_store
                .spawn_gem(hero, point_units(x, y), 1, 1)
                .expect("grid gem");
        }
    }
    assert_eq!(reach_store.gem_count(), 248);
    let far_id = reach_store
        .spawn_gem(hero, point_units(1160, 1000), 1, 3)
        .expect("farthest reach gem");
    let near_id = reach_store
        .spawn_gem(hero, point_units(1000, 1000), 1, 5)
        .expect("boundary neighbor gem");
    assert_eq!(far_id.get(), 249);
    assert_eq!(near_id.get(), 250);
    let reached = reach_store
        .spawn_gem(hero, point_units(6000, 0), 2, 2)
        .expect("spawn triggering inclusive reach fold");
    assert_eq!(reached.get(), 251);
    assert_eq!(reach_store.gem_count(), MAX_GEMS);
    assert!(reach_store.get(near_id).is_none());
    let far = reach_store.get(far_id).expect("far took boundary neighbor");
    assert_eq!(far.value_xp(), 2);
    assert_eq!(far.worth_xp(), 8);

    // No lying pair: 250 gems on a spacing-170 grid (all > MERGE_REACH from
    // each other). Farthest id 240 at (2380,2550) goes into its nearest
    // neighbor id 239 at (2380,2380) (distance 170; the other equal-distance
    // neighbor id 224 loses the later-entry tie). New gem stays unchanged.
    let mut alone_store = ExperienceGemStore::new();
    for i in 0..15_i32 {
        for j in 0..16_i32 {
            alone_store
                .spawn_gem(hero, point_units(i * 170, j * 170), 1, 1)
                .expect("grid alone gem");
        }
    }
    for j in 0..10_i32 {
        alone_store
            .spawn_gem(hero, point_units(15 * 170, j * 170), 1, 1)
            .expect("last row gem");
    }
    assert_eq!(alone_store.gem_count(), MAX_GEMS);
    let alone_farthest = gem_id(240);
    let alone_into = gem_id(239);
    let alone_new = alone_store
        .spawn_gem(hero, point_units(6000, 0), 4, 6)
        .expect("no pair fallback folds farthest into nearest");
    assert_eq!(alone_new.get(), 251);
    assert_eq!(alone_store.gem_count(), MAX_GEMS);
    assert!(alone_store.get(alone_farthest).is_none());
    let into = alone_store.get(alone_into).expect("nearest received xp");
    assert_eq!(into.value_xp(), 2);
    assert_eq!(into.worth_xp(), 2);
    let new_gem = alone_store.get(alone_new).expect("new gem");
    assert_eq!(new_gem.value_xp(), 4);
    assert_eq!(new_gem.worth_xp(), 6);

    // Fold overflow is atomic: far MAX_SAFE + near 1 fails without consuming
    // the new id or altering either source gem.
    let mut overflow_store = ExperienceGemStore::new();
    for index in 0..MAX_GEMS {
        let x = 500 + i32::try_from(index).expect("index fits i32");
        let value = if index == MAX_GEMS - 1 {
            MAX_SAFE_INTEGER
        } else {
            1
        };
        overflow_store
            .spawn_gem(hero, point_units(x, 0), value, 1)
            .expect("overflow fill");
    }
    let overflow_before = overflow_store.clone();
    assert_eq!(
        overflow_store.spawn_gem(hero, point_units(5000, 0), 1, 1),
        Err(PickupError::AmountOutOfBounds)
    );
    assert_eq!(overflow_store, overflow_before);
    assert_eq!(overflow_store.next_id(), MAX_GEMS as u64 + 1);
}

#[test]
fn all_magnetized_floor_preserves_source_soft_cap_policy() {
    let hero = point_units(0, 0);
    let mut store = ExperienceGemStore::new();
    for index in 0..MAX_GEMS {
        let x = 500 + i32::try_from(index).expect("index fits i32");
        store
            .spawn_gem(hero, point_units(x, 0), 1, 1)
            .expect("fill gem");
    }
    // Restore the same floor with persistent magnet state (source state can
    // hold all-magnet gems from pull mechanics outside this slice).
    let mut value = serde_json::to_value(&store).expect("store json");
    for gem in value["gems"].as_array_mut().expect("gems array") {
        gem["magnet"] = json!(true);
    }
    let mut all_magnet: ExperienceGemStore =
        serde_json::from_value(value).expect("valid all-magnet checkpoint");
    let new_id = all_magnet
        .spawn_gem(hero, point_units(6000, 0), 2, 2)
        .expect("no lying gem to fold: source spawns beyond cap");
    assert_eq!(new_id.get(), 251);
    assert_eq!(all_magnet.gem_count(), MAX_GEMS + 1);
    assert!(!all_magnet.get(new_id).expect("new gem").is_magnet());
    assert!(
        all_magnet
            .gems()
            .iter()
            .filter(|gem| gem.is_magnet())
            .count()
            == MAX_GEMS
    );
}

#[test]
fn strict_checkpoint_schema_and_restore_of_next_id() {
    // Fresh valid JSON shape: raw integers, explicit schema 1.
    let mut store = ExperienceGemStore::new();
    let mut progress = ExperienceProgress::new();
    let hero = point_units(0, 0);
    let gem1 = store
        .spawn_gem(hero, point_units(20, 0), 1, 3)
        .expect("gem1");
    let gem2 = store
        .spawn_gem(hero, point_units(40, 0), 2, 2)
        .expect("gem2");
    assert_eq!(gem1.get(), 1);
    assert_eq!(gem2.get(), 2);
    let progress_before = progress;
    assert_eq!(
        progress.gain_xp(6),
        Ok(vec![Levelled {
            level: 2,
            pending: 1,
        }])
    );
    assert_ne!(progress, progress_before);
    assert_eq!(progress.level(), 2);
    assert_eq!(progress.total_xp(), 6);
    assert_eq!(progress.pending_level_ups(), 1);

    let store_json = serde_json::to_string(&store).expect("store json");
    let store_value: Value = serde_json::from_str(&store_json).expect("store value");
    let full_store_value = store_value.clone();
    assert_eq!(
        store_json,
        r#"{"schema_version":1,"next_id":3,"gems":[{"id":1,"position":{"x":1310720,"y":0},"value_xp":1,"worth_xp":3,"magnet":false},{"id":2,"position":{"x":2621440,"y":0},"value_xp":2,"worth_xp":2,"magnet":false}]}"#
    );
    assert!(store_value["schema_version"].is_u64());
    assert!(store_value["next_id"].is_u64());
    assert!(
        store_value["gems"][0]["position"]["x"].is_i64()
            || store_value["gems"][0]["position"]["x"].is_u64()
    );
    assert!(store_value["gems"][0]["value_xp"].is_u64());
    assert!(store_value["gems"][0]["worth_xp"].is_u64());
    assert!(!store_value["gems"][0]["value_xp"].is_f64());
    assert!(!store_value["gems"][0]["position"]["x"].is_f64());

    let progress_json = serde_json::to_string(&progress).expect("progress json");
    assert_eq!(
        progress_json,
        r#"{"schema_version":1,"level":2,"total_xp":6,"pending_level_ups":1}"#
    );
    assert_eq!(
        serde_json::from_str::<ExperienceGemStore>(&store_json).expect("store roundtrip"),
        store
    );
    assert_eq!(
        serde_json::from_str::<ExperienceProgress>(&progress_json).expect("progress roundtrip"),
        progress
    );

    // Collect gem1, restore the remaining floor, and continue identifiers
    // without reusing collected id 1.
    let collected = step(&mut store, &mut progress, point_units(20, 0));
    assert_eq!(collected.collected_gems, vec![gem1]);
    assert_eq!(store.gem_count(), 1);
    let restored_json = serde_json::to_string(&store).expect("remaining store json");
    let mut restored: ExperienceGemStore =
        serde_json::from_str(&restored_json).expect("restore remaining floor");
    let next = restored
        .spawn_gem(hero, point_units(50, 0), 1, 1)
        .expect("next id after restore");
    assert_eq!(next.get(), 3, "collected id 1 must not be reused");
    assert_eq!(restored.next_id(), 4);
    assert!(restored.get(gem1).is_none());
    assert!(restored.get(gem2).is_some());

    // Stale next_id checkpoint (counter not above existing IDs) is rejected.
    let mut stale_value = serde_json::to_value(&restored).expect("restored value");
    stale_value["next_id"] = json!(3);
    assert!(
        serde_json::from_value::<ExperienceGemStore>(stale_value).is_err(),
        "next_id equal to an existing gem id is stale"
    );
    let mut zero_counter = serde_json::to_value(&restored).expect("restored value");
    zero_counter["next_id"] = json!(0);
    assert!(serde_json::from_value::<ExperienceGemStore>(zero_counter).is_err());

    // Store tampering matrix: unknown/missing/duplicate/float/negative/null/
    // out-of-range amounts/positions/IDs/order/schema must all fail.
    let base_store = full_store_value;
    let tamper_cases: Vec<(&str, ValueMutation)> = vec![
        ("unknown top field", Box::new(|v| v["extra"] = json!(0))),
        (
            "missing next_id",
            Box::new(|v| {
                v.as_object_mut().expect("object").remove("next_id");
            }),
        ),
        (
            "missing gems",
            Box::new(|v| {
                v.as_object_mut().expect("object").remove("gems");
            }),
        ),
        ("schema 2", Box::new(|v| v["schema_version"] = json!(2))),
        ("float next_id", Box::new(|v| v["next_id"] = json!(3.0))),
        ("negative next_id", Box::new(|v| v["next_id"] = json!(-1))),
        ("null next_id", Box::new(|v| v["next_id"] = json!(null))),
        (
            "unsafe next_id",
            Box::new(|v| v["next_id"] = json!(MAX_SAFE_INTEGER + 1)),
        ),
        (
            "unknown gem field",
            Box::new(|v| v["gems"][0]["extra"] = json!(1)),
        ),
        ("zero gem id", Box::new(|v| v["gems"][0]["id"] = json!(0))),
        (
            "gem id past counter",
            Box::new(|v| {
                v["gems"][1]["id"] = json!(3);
                v["next_id"] = json!(3);
            }),
        ),
        (
            "float gem id",
            Box::new(|v| v["gems"][0]["id"] = json!(1.0)),
        ),
        (
            "negative gem id",
            Box::new(|v| v["gems"][0]["id"] = json!(-1)),
        ),
        (
            "zero value",
            Box::new(|v| v["gems"][0]["value_xp"] = json!(0)),
        ),
        (
            "zero worth",
            Box::new(|v| v["gems"][0]["worth_xp"] = json!(0)),
        ),
        (
            "float value",
            Box::new(|v| v["gems"][0]["value_xp"] = json!(1.0)),
        ),
        (
            "negative value",
            Box::new(|v| v["gems"][0]["value_xp"] = json!(-1)),
        ),
        (
            "null value",
            Box::new(|v| v["gems"][0]["value_xp"] = json!(null)),
        ),
        (
            "unsafe value",
            Box::new(|v| v["gems"][0]["value_xp"] = json!(MAX_SAFE_INTEGER + 1)),
        ),
        (
            "float position",
            Box::new(|v| v["gems"][0]["position"]["x"] = json!(0.0)),
        ),
        (
            "out-of-bound position",
            Box::new(|v| v["gems"][0]["position"]["x"] = json!(i32::MAX)),
        ),
        (
            "non-bool magnet",
            Box::new(|v| v["gems"][0]["magnet"] = json!(1)),
        ),
        (
            "unsorted gems",
            Box::new(|v| {
                let gems = v["gems"].as_array_mut().expect("gems");
                gems.reverse();
                v["next_id"] = json!(10);
            }),
        ),
        (
            "duplicate gem ids",
            Box::new(|v| {
                let gems = v["gems"].as_array_mut().expect("gems");
                gems[1]["id"] = json!(1);
            }),
        ),
    ];
    for (label, mutate) in tamper_cases {
        let mut value = base_store.clone();
        mutate(&mut value);
        assert!(
            serde_json::from_value::<ExperienceGemStore>(value).is_err(),
            "store tamper must fail: {label}"
        );
    }
    // Duplicate JSON key rejection for the strict shape.
    for raw_json in [
        r#"{"schema_version":1,"schema_version":1,"next_id":1,"gems":[]}"#,
        r#"{"schema_version":1,"next_id":1,"next_id":1,"gems":[]}"#,
        r#"{"schema_version":1,"next_id":1,"gems":[{"id":1,"id":1,"position":{"x":0,"y":0},"value_xp":1,"worth_xp":1,"magnet":false}]}"#,
        r#"{"schema_version":1,"next_id":1,"gems":[{"id":1,"position":{"x":0,"y":0},"value_xp":1,"worth_xp":1,"magnet":false,"magnet":false}]}"#,
        r#"{"schema_version":1,"next_id":1,"gems":[{"id":1,"position":{"x":0,"y":0},"value_xp":1,"worth_xp":1,"magnet":false,"extra":1}]}"#,
    ] {
        assert!(
            serde_json::from_str::<ExperienceGemStore>(raw_json).is_err(),
            "duplicate/unknown raw store JSON must fail: {raw_json}"
        );
    }

    // Progress save validation: exact supported shapes only.
    for (level, total_xp, pending) in [
        (1, 0, 0),
        (1, 4, 0),
        (2, 5, 0),
        (2, 5, 1),
        (2, 13, 1),
        (3, 14, 0),
        (3, 14, 2),
    ] {
        let p = ExperienceProgress::from_parts(level, total_xp, pending)
            .expect("supported progress shape");
        let json = serde_json::to_string(&p).expect("progress json");
        assert_eq!(
            serde_json::from_str::<ExperienceProgress>(&json).expect("progress roundtrip"),
            p
        );
    }
    for (level, total_xp, pending, expected) in [
        (0, 0, 0, PickupError::InvalidExperienceLevel),
        (4, 15, 0, PickupError::UnsupportedSubsequentCurve),
        (1, 5, 0, PickupError::InvalidExperienceTotal),
        (2, 4, 0, PickupError::InvalidExperienceTotal),
        (2, 14, 0, PickupError::InvalidExperienceTotal),
        (3, 13, 0, PickupError::InvalidExperienceTotal),
        (3, 15, 0, PickupError::InvalidExperienceTotal),
        (1, 0, 1, PickupError::InvalidPendingLevelUps),
        (2, 5, 2, PickupError::InvalidPendingLevelUps),
        (3, 14, 3, PickupError::InvalidPendingLevelUps),
        (1, MAX_SAFE_INTEGER + 1, 0, PickupError::AmountOutOfBounds),
    ] {
        assert_eq!(
            ExperienceProgress::from_parts(level, total_xp, pending),
            Err(expected),
            "invalid progress shape {level}/{total_xp}/{pending}"
        );
    }

    // Progress JSON tampering/unknown/duplicate/float/negative/null/overlevel.
    let base_progress = serde_json::to_value(progress).expect("base progress value");
    let progress_tamper: Vec<(&str, ValueMutation)> = vec![
        ("unknown field", Box::new(|v| v["extra"] = json!(0))),
        ("schema 2", Box::new(|v| v["schema_version"] = json!(2))),
        (
            "level 4",
            Box::new(|v| {
                v["level"] = json!(4);
                v["total_xp"] = json!(15);
            }),
        ),
        ("level 0", Box::new(|v| v["level"] = json!(0))),
        (
            "level 2 total 14",
            Box::new(|v| {
                v["level"] = json!(2);
                v["total_xp"] = json!(14);
            }),
        ),
        (
            "level 2 total 4",
            Box::new(|v| {
                v["level"] = json!(2);
                v["total_xp"] = json!(4);
                v["pending_level_ups"] = json!(0);
            }),
        ),
        (
            "level 3 total 15",
            Box::new(|v| {
                v["level"] = json!(3);
                v["total_xp"] = json!(15);
            }),
        ),
        (
            "pending too high",
            Box::new(|v| {
                v["pending_level_ups"] = json!(2);
            }),
        ),
        ("float total", Box::new(|v| v["total_xp"] = json!(6.0))),
        ("negative total", Box::new(|v| v["total_xp"] = json!(-1))),
        ("null total", Box::new(|v| v["total_xp"] = json!(null))),
        (
            "unsafe total",
            Box::new(|v| v["total_xp"] = json!(MAX_SAFE_INTEGER + 1)),
        ),
    ];
    for (label, mutate) in progress_tamper {
        let mut value = base_progress.clone();
        mutate(&mut value);
        assert!(
            serde_json::from_value::<ExperienceProgress>(value).is_err(),
            "progress tamper must fail: {label}"
        );
    }
    for raw_json in [
        r#"{"schema_version":1,"schema_version":1,"level":1,"total_xp":0,"pending_level_ups":0}"#,
        r#"{"schema_version":1,"level":1,"total_xp":0,"total_xp":0,"pending_level_ups":0}"#,
        r#"{"schema_version":1,"level":1,"total_xp":0,"pending_level_ups":0,"extra":1}"#,
    ] {
        assert!(
            serde_json::from_str::<ExperienceProgress>(raw_json).is_err(),
            "duplicate/unknown raw progress JSON must fail: {raw_json}"
        );
    }
}

#[test]
fn extreme_world_pull_is_bounded_deterministic_and_overflow_free() {
    // Persistent magnet at the negative world bound, hero at the positive
    // bound: distance is 2*MAX_WORLD_COORD_RAW raw; fast pull d/12 fits the
    // bounded Q16 step and moves deterministically without overflow.
    let mut saved = serde_json::to_value(ExperienceGemStore::new()).expect("empty store json");
    saved["gems"] = json!([{
        "id": 1,
        "position": {"x": -MAX_WORLD_COORD_RAW, "y": 0},
        "value_xp": 1,
        "worth_xp": 1,
        "magnet": true,
    }]);
    saved["next_id"] = json!(2);
    let store: ExperienceGemStore = serde_json::from_value(saved).expect("extreme saved store");
    let hero = point_raw(MAX_WORLD_COORD_RAW, 0);
    let mut progress = ExperienceProgress::new();
    let step_raw = 2_u128 * u128::from(MAX_WORLD_COORD_RAW as u32) / 12;
    assert_eq!(step_raw, 357_892_096);
    for run in 0..2 {
        let mut copy = store.clone();
        let result = step(&mut copy, &mut progress, hero);
        assert!(result.collected_gems.is_empty());
        let gem = copy.get(gem_id(1)).expect("extreme gem");
        assert_eq!(
            gem.position().x.raw(),
            -MAX_WORLD_COORD_RAW + i32::try_from(step_raw).expect("step fits i32")
        );
        assert_eq!(
            gem.position().x.raw(),
            -2_147_352_576 + 357_892_096,
            "run {run}"
        );
        assert!(gem.is_magnet());
    }
}

#[test]
fn golden_scenario_repeats_identically_and_never_touches_rng() {
    fn run() -> (
        Vec<PickupStepResult>,
        ExperienceGemStore,
        ExperienceProgress,
    ) {
        let hero = point_units(0, 0);
        let mut store = ExperienceGemStore::new();
        let mut progress = ExperienceProgress::new();
        let pulled = store
            .spawn_gem(hero, point_units(60, 0), 1, 3)
            .expect("pull gem");
        let boundary = store
            .spawn_gem(hero, point_units(70, 0), 1, 1)
            .expect("exact 70 gem");
        assert_eq!(pulled.get(), 1);
        assert_eq!(boundary.get(), 2);
        let mut results = Vec::new();
        for _ in 0..5 {
            results.push(step(&mut store, &mut progress, hero));
        }
        (results, store, progress)
    }

    let rng = RngStreams::new(0x5eed).expect("rng");
    let snapshots_before = rng.snapshots();
    let first = run();
    let second = run();
    assert_eq!(first, second, "identical commands must be deterministic");
    assert_eq!(
        rng.snapshots(),
        snapshots_before,
        "XP gem spawn/pickup never consumes RNG"
    );

    let (results, store, progress) = first;
    for (index, result) in results.iter().enumerate() {
        assert!(result.collected_gems.is_empty() || index == 4);
    }
    assert_eq!(results[4].collected_gems, vec![gem_id(1)]);
    assert_eq!(results[4].collected_xp, 1);
    assert!(results[4].levelled.is_empty());
    assert_eq!(progress, results[4].progress);
    assert_eq!(progress.level(), 1);
    assert_eq!(progress.total_xp(), 1);
    assert_eq!(progress.pending_level_ups(), 0);
    // Exact-70 gem stays unmoved after five pickup ticks (strict < 70).
    let boundary = store.get(gem_id(2)).expect("boundary gem stays");
    assert_eq!(boundary.position(), point_units(70, 0));
    assert!(!boundary.is_magnet());
    assert_eq!(
        serde_json::to_string(&store).expect("golden store json"),
        r#"{"schema_version":1,"next_id":3,"gems":[{"id":2,"position":{"x":4587520,"y":0},"value_xp":1,"worth_xp":1,"magnet":false}]}"#
    );
    assert_eq!(
        serde_json::to_string(&progress).expect("golden progress json"),
        r#"{"schema_version":1,"level":1,"total_xp":1,"pending_level_ups":0}"#
    );
}
