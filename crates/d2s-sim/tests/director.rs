//! Independent tests for the bounded Normal Act I Blood Moor director.
//!
//! Golden raw draws and per-tick RNG states were derived by an independent Python probe
//! (see `.local/director-evidence/probe2.py` during development, ignored and uncommitted)
//! implementing the pinned source `simRandom.ts` mulberry32/fmix32 arithmetic and the
//! documented new-engine integer policy. Positions are verified from those independently
//! re-derived raw draws through the model Q16.16 direction primitive, never by comparing
//! the implementation with itself.

use d2s_content::encounter::{
    DamageRaw, DamageUnits, ExactRational, ModeTiming, MonsterOpeningRow, MonsterTimings,
    TimingEvent, derive_damage_units, derive_radius,
};
use d2s_model::geometry::{Turn, UnitVector, WorldCoord, WorldPoint, WorldVector};
use d2s_sim::director::{
    ACT_LENGTH_TICKS, ACT_ONE_EVENTS, ActOneEventKind, ActOnePhase, BLOOD_MOOR_POOL,
    BLOOD_MOOR_POOL_WEIGHT_TOTAL, DIRECTOR_CHECKPOINT_SCHEMA, DIRECTOR_SCHEMA_VERSION, Director,
    DirectorCheckpoint, DirectorContent, DirectorError, DirectorInput, EarlyMonsterKind,
    FIELD_RADIUS_RAW, FIELD_SPAWN_RADIUS_RAW, FIRST_EVENT_TICK, INITIAL_CONSTRUCTION_DRAWS,
    INITIAL_DIRECTOR_GENERATION, INITIAL_PROP_RADIUS_MAX_RAW, INITIAL_PROP_RADIUS_MIN_RAW,
    LAST_SUPPORTED_TICK, MAX_BIND_DRAW_DELTA, MAX_OWED, MAX_TOTAL_BOUND_DRAWS,
    NORMAL_ACT_STREAM_ID, PLACE_PROP_RADIUS_MAX_RAW, PLACE_PROP_RADIUS_MIN_RAW, SceneryId,
    SceneryKind, SceneryOrigin, UnsupportedEncounter, act_one_phase_at_tick, blood_moor_pick,
    blood_moor_pick_slot, centered_offset_raw, normal_field_minimum_at_minute,
    normal_opening_batch_at_tick, normal_opening_floor_at_tick, normal_opening_ranged_cap_at_tick,
    normal_players_at_tick, roll_inclusive, scaled_fraction_raw, turn_from_angle_draw,
};
use d2s_sim::ids::{MAX_SAFE_INTEGER, TICKS_PER_SECOND};
use d2s_sim::monster::{
    AttackMode, HealthHalf, HeroTarget, MonsterActor, MonsterDefinition, MonsterId, MonsterKind,
    tick_monsters,
};
use d2s_sim::movement::MotionEligibility;
use d2s_sim::rng::{RngStreams, StreamId};
use serde_json::{Value, json};

// ---------------------------------------------------------------------------
// Independent source reference (mulberry32 / fmix32 from simRandom.ts)
// ---------------------------------------------------------------------------

fn ref_mix32(mut h: u32) -> u32 {
    h ^= h >> 16;
    h = h.wrapping_mul(2_246_822_507);
    h ^= h >> 13;
    h = h.wrapping_mul(3_266_489_909);
    h ^ (h >> 16)
}

fn ref_act_began_state(seed: u32, act: u32, times_before: u32) -> u32 {
    let act_part = act.wrapping_add(1).wrapping_mul(2_654_435_761);
    let times_part = times_before.wrapping_add(1).wrapping_mul(2_146_121_005);
    ref_mix32(seed ^ ref_mix32(act_part ^ ref_mix32(times_part)))
}

struct RefRng {
    state: u32,
}

impl RefRng {
    fn new(state: u32) -> Self {
        Self { state }
    }

    fn next_raw(&mut self) -> u32 {
        self.state = self.state.wrapping_add(1_831_565_813);
        let mut t = self.state;
        t = (t ^ (t >> 15)).wrapping_mul(t | 1);
        t ^= t.wrapping_add((t ^ (t >> 7)).wrapping_mul(t | 61));
        t ^ (t >> 14)
    }
}

fn expected_turn(raw: u32) -> Turn {
    Turn::from_raw((raw >> 16) as u16)
}

fn expected_round_half_up(num: u64, den: u64) -> u64 {
    (num * 2 + den) / (2 * den)
}

fn expected_scaled_fraction_raw(raw: u32, units: u32) -> i32 {
    let product = u64::from(raw) * u64::from(units);
    expected_round_half_up(product, 1 << 16) as i32
}

fn expected_centered_offset_raw(raw: u32, width: u32) -> i32 {
    let num = (2 * i64::from(raw) - (1i64 << 32)) * i64::from(width);
    let den: i64 = 1 << 17;
    if num >= 0 {
        ((num * 2 + den) / (2 * den)) as i32
    } else {
        -(((-num) * 2 + den) / (2 * den)) as i32
    }
}

fn expected_point(origin: WorldPoint, turn: Turn, radius_raw: i32) -> WorldPoint {
    let vector = UnitVector::from_turn(turn)
        .scaled(WorldCoord::from_raw(radius_raw).unwrap())
        .unwrap();
    origin.checked_add_vector(vector).unwrap()
}

fn expected_offset_point(anchor: WorldPoint, x_raw: u32, y_raw: u32, party: bool) -> WorldPoint {
    let (xw, yw) = if party { (70, 50) } else { (50, 40) };
    let vector = WorldVector {
        dx: WorldCoord::from_raw(expected_centered_offset_raw(x_raw, xw)).unwrap(),
        dy: WorldCoord::from_raw(expected_centered_offset_raw(y_raw, yw)).unwrap(),
    };
    anchor.checked_add_vector(vector).unwrap()
}

fn expected_roll_inclusive(raw: u32, min: u32, max: u32) -> u32 {
    min + (((u128::from(raw) * u128::from(max - min + 1)) >> 32) as u32)
}

// ---------------------------------------------------------------------------
// Accepted content fixtures (same pinned facts as the content contract)
// ---------------------------------------------------------------------------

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

fn content() -> DirectorContent {
    DirectorContent::from_opening_rows(&fallen_row(), &zombie_row()).expect("valid content")
}

fn fresh(
    seed: u32,
    hero: WorldPoint,
) -> (
    Director,
    RngStreams,
    Vec<d2s_sim::director::ScenerySpawnRequest>,
) {
    let mut rng = RngStreams::new(seed).unwrap();
    let init = Director::start_normal_act_i(&content(), &mut rng, hero).unwrap();
    (init.director, rng, init.initial_scenery)
}

fn zero() -> WorldPoint {
    WorldPoint::ZERO
}

// ---------------------------------------------------------------------------
// Reference and pure-rule tests
// ---------------------------------------------------------------------------

#[test]
fn independent_reference_rng_matches_source_golden_vectors() {
    // Golden values independently produced by the Python probe of simRandom.ts.
    let mut rng = RefRng::new(0x1234_5678);
    let pre: Vec<u32> = (0..4).map(|_| rng.next_raw()).collect();
    assert_eq!(
        pre,
        vec![455_919_406, 4_042_750_857, 4_036_713_555, 1_004_527_575]
    );
    assert_eq!(ref_act_began_state(0x1234_5678, 5, 0), 0x4993_7c7f);

    let mut act = RefRng::new(ref_act_began_state(0x1234_5678, 5, 0));
    let first: Vec<u32> = (0..4).map(|_| act.next_raw()).collect();
    assert_eq!(
        first,
        vec![3_009_546_014, 2_308_927_553, 670_942_132, 3_506_783_228]
    );

    let mut rng = RefRng::new(0xdead_beef);
    let pre: Vec<u32> = (0..4).map(|_| rng.next_raw()).collect();
    assert_eq!(
        pre,
        vec![4_043_151_706, 1_147_597_007, 3_315_858_022, 1_538_288_752]
    );
    assert_eq!(ref_act_began_state(0xdead_beef, 5, 0), 0xc4fd_3728);
}

#[test]
fn source_field_formula_boundaries_are_exact_in_ticks() {
    // Density clock clamps at ACT_LENGTH = 360 s = 10800 ticks.
    assert_eq!(ACT_LENGTH_TICKS, 10_800);
    assert_eq!(TICKS_PER_SECOND, 30);
    // fieldMinimum(minute): [25, 38, 51, 61, 70, 80] through PEAK_MINUTE=5, then 80.
    assert_eq!(
        (0..=6)
            .map(normal_field_minimum_at_minute)
            .collect::<Vec<_>>(),
        vec![25, 38, 51, 61, 70, 80, 80]
    );
    // openingFloor: 8 holds to 60 s, climbs at exact half-up 90 s = 23, reaches the
    // minute floors (38 -> 51 -> 61 -> 70 -> 80) by 2:00 and follows fieldMinimum.
    for (tick, expected) in [
        (0u64, 8u32),
        (1, 8),
        (899, 8),
        (1799, 8),
        (1800, 8), // exactly 60 s: rise starts at 8
        (2700, 23),
        (3599, 38),
        (3600, 51), // exactly 120 s: minimum jumped to minute-2 floor 51
        (5400, 61),
        (7200, 70),
        (9000, 80),
        (10_800, 80),
        (20_000, 80), // density clock clamp
    ] {
        assert_eq!(normal_opening_floor_at_tick(tick), expected, "tick {tick}");
    }
    // openingRangedCap: 0 before 30 s, 2 on [30 s, 60 s), then rise to cap 30 by 120 s;
    // at 90 s exact round(2 + 28*0.5) = 16.
    for (tick, expected) in [
        (0u64, 0u32),
        (899, 0),
        (900, 2),
        (1799, 2),
        (1800, 2),
        (2700, 16),
        (3599, 30),
        (3600, 30),
        (10_800, 30),
    ] {
        assert_eq!(
            normal_opening_ranged_cap_at_tick(tick),
            expected,
            "tick {tick}"
        );
    }
    // openingBatch: none before 60 s, then 1 + floor(minute/3).
    for (tick, expected) in [
        (0u64, 0u32),
        (1, 0),
        (1799, 0),
        (1800, 1),
        (2700, 1),
        (3599, 1),
        (3600, 1), // minute 2: 1 + floor(2/3) = 1
        (5400, 2), // minute 3: 1 + floor(3/3) = 2
        (10_800, 3),
        (20_000, 3),
    ] {
        assert_eq!(normal_opening_batch_at_tick(tick), expected, "tick {tick}");
    }
    // Strict phase boundary: minute 1 belongs to Cold Plains, not Blood Moor.
    assert_eq!(act_one_phase_at_tick(1799), ActOnePhase::BloodMoor);
    assert_eq!(act_one_phase_at_tick(1800), ActOnePhase::ColdPlains);
    assert_eq!(act_one_phase_at_tick(3599), ActOnePhase::ColdPlains);
    assert_eq!(act_one_phase_at_tick(3600), ActOnePhase::StonyField);
    assert_eq!(act_one_phase_at_tick(5400), ActOnePhase::DarkWood);
    assert_eq!(act_one_phase_at_tick(7200), ActOnePhase::TamoeHighland);
    assert_eq!(act_one_phase_at_tick(9000), ActOnePhase::Catacombs);
    // Normal /players gate at 1:30 (2700 ticks): 1 -> 2 -> 3 at 3:00 -> 4 at 4:30.
    assert_eq!(normal_players_at_tick(0), 1);
    assert_eq!(normal_players_at_tick(2699), 1);
    assert_eq!(normal_players_at_tick(2700), 2);
    assert_eq!(normal_players_at_tick(5399), 2);
    assert_eq!(normal_players_at_tick(5400), 3);
    assert_eq!(normal_players_at_tick(8099), 3);
    assert_eq!(normal_players_at_tick(8100), 4);
    assert_eq!(normal_players_at_tick(100_000), 4);

    // Event schedule: 15 sorted source entries; first is Corpsefire at 55 s; the inserted
    // champion packs are 90 s and 270 s while 180 s already has Coldcrow.
    assert_eq!(ACT_ONE_EVENTS.len(), 15);
    assert_eq!(ACT_ONE_EVENTS[0].at_seconds, 55);
    assert_eq!(
        ACT_ONE_EVENTS[0].kind,
        ActOneEventKind::SuperUniqueCorpsefire
    );
    assert_eq!(
        ACT_ONE_EVENTS[3],
        d2s_sim::director::ActOneEvent {
            at_seconds: 90,
            kind: ActOneEventKind::ChampionPack
        }
    );
    assert_eq!(
        ACT_ONE_EVENTS[7],
        d2s_sim::director::ActOneEvent {
            at_seconds: 180,
            kind: ActOneEventKind::SuperUniqueColdcrow
        }
    );
    assert_eq!(
        ACT_ONE_EVENTS[11],
        d2s_sim::director::ActOneEvent {
            at_seconds: 270,
            kind: ActOneEventKind::ChampionPackLate
        }
    );
    assert!(
        ACT_ONE_EVENTS
            .windows(2)
            .all(|w| w[0].at_seconds < w[1].at_seconds)
    );
    assert_eq!(FIRST_EVENT_TICK, 1650);
    assert_eq!(LAST_SUPPORTED_TICK, 1649);
}

#[test]
fn pool_selection_inclusion_ties_and_stable_duplicate_slots() {
    assert_eq!(BLOOD_MOOR_POOL.len(), 5);
    assert_eq!(
        BLOOD_MOOR_POOL,
        [
            (EarlyMonsterKind::Fallen1, 2),
            (EarlyMonsterKind::Fallen1, 2),
            (EarlyMonsterKind::FallenShaman1, 1),
            (EarlyMonsterKind::QuillRat1, 2),
            (EarlyMonsterKind::Zombie1, 2),
        ]
    );
    assert_eq!(
        BLOOD_MOOR_POOL.iter().map(|(_, w)| *w).sum::<u32>(),
        BLOOD_MOOR_POOL_WEIGHT_TOTAL
    );
    assert_eq!(BLOOD_MOOR_POOL_WEIGHT_TOTAL, 9);

    let expected_kinds = [
        EarlyMonsterKind::Fallen1,
        EarlyMonsterKind::Fallen1,
        EarlyMonsterKind::FallenShaman1,
        EarlyMonsterKind::QuillRat1,
        EarlyMonsterKind::Zombie1,
    ];
    let cumulative = [0u32, 2, 4, 5, 7, 9];
    for bucket in 0u32..9 {
        // First raw whose integer bucket is `bucket`; equality at a cumulative boundary
        // belongs to the next slot, matching JS `(roll -= w) < 0`.
        let raw_min = (u128::from(bucket) * (1u128 << 32)).div_ceil(9) as u32;
        let raw_max = (((u128::from(bucket) + 1) * (1u128 << 32)) / 9) as u32;
        let raw_max = if bucket == 8 {
            u32::MAX
        } else {
            raw_max.saturating_sub(1)
        };
        let slot = (0..5)
            .find(|index| bucket < cumulative[*index + 1])
            .unwrap();
        for raw in [raw_min, raw_max] {
            assert_eq!(
                blood_moor_pick_slot(raw),
                slot as u8,
                "bucket {bucket} raw {raw}"
            );
            assert_eq!(blood_moor_pick(raw), expected_kinds[slot]);
        }
        if bucket > 0 {
            let previous_slot = (0..5)
                .find(|index| bucket - 1 < cumulative[*index + 1])
                .unwrap();
            assert_eq!(blood_moor_pick_slot(raw_min - 1), previous_slot as u8);
        }
    }
    assert_eq!(blood_moor_pick(0), EarlyMonsterKind::Fallen1);
    assert_eq!(blood_moor_pick(u32::MAX), EarlyMonsterKind::Zombie1);

    // between([min,max]) = min + floor(raw * span / 2^32)
    assert_eq!(roll_inclusive(0, 2, 3), 2);
    assert_eq!(roll_inclusive(u32::MAX, 2, 3), 3);
    let threshold = ((1u128 << 32) / 2) as u32; // first raw giving span/2 == 1 of 2
    assert_eq!(roll_inclusive(threshold - 1, 2, 3), 2);
    assert_eq!(roll_inclusive(threshold, 2, 3), 3);
    assert_eq!(roll_inclusive(0, 2, 6), 2);
    assert_eq!(roll_inclusive(u32::MAX, 2, 6), 6);
    assert_eq!(roll_inclusive(0, 1, 2), 1);
    assert_eq!(roll_inclusive(u32::MAX, 1, 2), 2);

    // Roster classification: shaman and quill rat are legal fromAfar candidates, never
    // filtered; only fallen1/zombie1 map to the bounded supported monster kinds.
    assert!(EarlyMonsterKind::FallenShaman1.from_afar());
    assert!(EarlyMonsterKind::QuillRat1.from_afar());
    assert!(!EarlyMonsterKind::Fallen1.from_afar());
    assert!(!EarlyMonsterKind::Zombie1.from_afar());
    assert_eq!(
        EarlyMonsterKind::Fallen1.supported_monster_kind(),
        Some(MonsterKind::Fallen1)
    );
    assert_eq!(
        EarlyMonsterKind::Zombie1.supported_monster_kind(),
        Some(MonsterKind::Zombie1)
    );
    assert_eq!(
        EarlyMonsterKind::FallenShaman1.supported_monster_kind(),
        None
    );
    assert_eq!(EarlyMonsterKind::QuillRat1.supported_monster_kind(), None);
}

#[test]
fn numeric_angle_radius_and_offset_policy_is_explicit() {
    assert_eq!(FIELD_RADIUS_RAW, 40_102_701);
    assert_eq!(FIELD_SPAWN_RADIUS_RAW, 42_724_141);
    assert_eq!(turn_from_angle_draw(0), Turn::from_raw(0));
    assert_eq!(turn_from_angle_draw(0x0000_FFFF), Turn::from_raw(0));
    assert_eq!(turn_from_angle_draw(0x0001_0000), Turn::from_raw(1));
    assert_eq!(turn_from_angle_draw(u32::MAX), Turn::from_raw(65_535));
    assert_eq!(turn_from_angle_draw(0x1234_5678), Turn::from_raw(0x1234));

    // fraction scaled raw: round(raw/2^32 * units * 65536), half-up; tie at 0.5 = 1.
    assert_eq!(scaled_fraction_raw(0, 160).unwrap(), 0);
    assert_eq!(scaled_fraction_raw(0x8000_0000, 160).unwrap(), 80 * 65_536);
    assert_eq!(scaled_fraction_raw(0x0000_8000, 1).unwrap(), 1);
    assert_eq!(scaled_fraction_raw(0x0000_8001, 1).unwrap(), 1);
    assert_eq!(scaled_fraction_raw(u32::MAX, 300).unwrap(), 300 * 65_536);
    assert_eq!(
        scaled_fraction_raw(123_456_789, 160).unwrap(),
        expected_scaled_fraction_raw(123_456_789, 160)
    );

    // centered offset: (raw/2^32 - 0.5) * width in Q16.16; ties round away from zero.
    assert_eq!(centered_offset_raw(0, 50).unwrap(), -25 * 65_536);
    assert_eq!(centered_offset_raw(0x8000_0000, 50).unwrap(), 0);
    assert_eq!(centered_offset_raw(0x8000_0000 + 32_768, 1).unwrap(), 1);
    assert_eq!(centered_offset_raw(0x8000_0000 - 32_768, 1).unwrap(), -1);
    for raw in [0u32, 1, 0x7FFF_FFFF, 0x8000_0000, 0xFFFF_FFFF, 0x1234_5678] {
        for width in [40u32, 50, 70] {
            assert_eq!(
                centered_offset_raw(raw, width).unwrap(),
                expected_centered_offset_raw(raw, width)
            );
        }
    }
}

#[test]
fn content_validation_checks_pinned_group_party_facts() {
    let content = content();
    assert_eq!(content.fallen1().kind(), MonsterKind::Fallen1);
    assert_eq!(content.zombie1().kind(), MonsterKind::Zombie1);
    assert_eq!(content.definition(MonsterKind::Fallen1), content.fallen1());
    assert_eq!(content.definition(MonsterKind::Zombie1), content.zombie1());

    let mut bad = fallen_row();
    bad.raw_group = [1, 2];
    assert_eq!(
        DirectorContent::from_opening_rows(&bad, &zombie_row()),
        Err(DirectorError::InvalidContent(
            d2s_sim::director::InvalidDirectorContent::FallenRawGroupMismatch
        ))
    );
    let mut bad = fallen_row();
    bad.group = [2, 3];
    assert_eq!(
        DirectorContent::from_opening_rows(&bad, &zombie_row()),
        Err(DirectorError::InvalidContent(
            d2s_sim::director::InvalidDirectorContent::FallenGroupMismatch
        ))
    );
    let mut bad = fallen_row();
    bad.party = [1, 1];
    assert_eq!(
        DirectorContent::from_opening_rows(&bad, &zombie_row()),
        Err(DirectorError::InvalidContent(
            d2s_sim::director::InvalidDirectorContent::FallenPartyMismatch
        ))
    );
    let mut bad = fallen_row();
    bad.group_lone_override = false;
    assert_eq!(
        DirectorContent::from_opening_rows(&bad, &zombie_row()),
        Err(DirectorError::InvalidContent(
            d2s_sim::director::InvalidDirectorContent::FallenLoneOverrideMismatch
        ))
    );
    let mut bad = zombie_row();
    bad.raw_group = [2, 3];
    assert_eq!(
        DirectorContent::from_opening_rows(&fallen_row(), &bad),
        Err(DirectorError::InvalidContent(
            d2s_sim::director::InvalidDirectorContent::ZombieRawGroupMismatch
        ))
    );
    let mut bad = zombie_row();
    bad.group = [1, 1];
    assert_eq!(
        DirectorContent::from_opening_rows(&fallen_row(), &bad),
        Err(DirectorError::InvalidContent(
            d2s_sim::director::InvalidDirectorContent::ZombieGroupMismatch
        ))
    );
    let mut bad = zombie_row();
    bad.party = [2, 3];
    assert_eq!(
        DirectorContent::from_opening_rows(&fallen_row(), &bad),
        Err(DirectorError::InvalidContent(
            d2s_sim::director::InvalidDirectorContent::ZombiePartyMismatch
        ))
    );
    let mut bad = zombie_row();
    bad.group_lone_override = true;
    assert_eq!(
        DirectorContent::from_opening_rows(&fallen_row(), &bad),
        Err(DirectorError::InvalidContent(
            d2s_sim::director::InvalidDirectorContent::ZombieLoneOverrideMismatch
        ))
    );

    // Swapped rows are rejected by the accepted content key check.
    assert!(matches!(
        DirectorContent::from_opening_rows(&zombie_row(), &fallen_row()),
        Err(DirectorError::Monster(_))
    ));
    // A tampered derived field (life) is rejected by the monster definition builder.
    let mut bad = fallen_row();
    bad.life = 11;
    assert!(matches!(
        DirectorContent::from_opening_rows(&bad, &zombie_row()),
        Err(DirectorError::Monster(_))
    ));
    // The content binding is definition-level: raw MonsterOpeningRow fields that
    // MonsterDefinition does not consume (here poison_resist_percent) are documented as
    // outside the binding and may differ without changing the bound actor definitions.
    let mut unused_field = fallen_row();
    unused_field.poison_resist_percent = 50;
    let definition_only = DirectorContent::from_opening_rows(&unused_field, &zombie_row())
        .expect("unused raw row field is outside the MonsterDefinition binding");
    assert_eq!(definition_only, content);
    assert_eq!(definition_only.fallen1(), content.fallen1());
}

// ---------------------------------------------------------------------------
// Construction: 20 pre-act scenery draws then actBegan(5)
// ---------------------------------------------------------------------------

#[test]
fn construction_consumes_20_pre_act_scenery_draws_then_act_began_5() {
    for seed in [0u32, 0x1234_5678, 0xdead_beef] {
        let mut rng = RngStreams::new(seed).unwrap();
        let before = rng.clone();
        let hero = WorldPoint::from_units(7, -3).unwrap();
        let init = Director::start_normal_act_i(&content(), &mut rng, hero).unwrap();

        // Initial scenery: 5 props * (angle, radius, randomProp, skillCooldown) = 20 draws.
        let mut pre = RefRng::new(seed);
        assert_eq!(init.initial_scenery.len(), 5);
        for (index, scenery) in init.initial_scenery.iter().enumerate() {
            let angle_raw = pre.next_raw();
            let radius_draw = pre.next_raw();
            let kind_raw = pre.next_raw();
            let skill_draw = pre.next_raw();
            let turn = expected_turn(angle_raw);
            let radius_raw = 120 * 65_536 + expected_scaled_fraction_raw(radius_draw, 160);
            assert_eq!(scenery.angle_turn, turn);
            assert_eq!(scenery.radius_raw, radius_raw);
            assert_eq!(scenery.position, expected_point(hero, turn, radius_raw));
            assert_eq!(
                scenery.kind,
                if kind_raw < 0x8000_0000 {
                    SceneryKind::Barrel
                } else {
                    SceneryKind::Urn
                }
            );
            assert_eq!(scenery.skill_cooldown_draw, skill_draw);
            assert_eq!(scenery.scenery_id, SceneryId::new(index as u32 + 1));
            assert_eq!(scenery.origin, SceneryOrigin::Initial);
            assert_eq!(scenery.spawned_tick, 0);
            assert!(
                (INITIAL_PROP_RADIUS_MIN_RAW..=INITIAL_PROP_RADIUS_MAX_RAW).contains(&radius_raw)
            );
        }

        // The gameplay stream was reset by actBegan(5, None) after the 20 pre-act draws.
        let snap = rng.snapshot(StreamId::Gameplay);
        assert_eq!(snap.name, "gameplay");
        assert_eq!(snap.seed, seed);
        assert_eq!(snap.draws, 20);
        assert_eq!(snap.state, ref_act_began_state(seed, 5, 0));
        assert_eq!(rng.gameplay().act_begins().get(&5), Some(&1));
        assert_eq!(NORMAL_ACT_STREAM_ID, 5);
        // Special streams never advance and stay byte-identical.
        assert_eq!(
            rng.snapshot(StreamId::ItemIds),
            before.snapshot(StreamId::ItemIds)
        );
        assert_eq!(
            rng.snapshot(StreamId::ShatteredLight),
            before.snapshot(StreamId::ShatteredLight)
        );

        let director = init.director;
        assert_eq!(director.ticks(), 0);
        assert_eq!(director.phase(), ActOnePhase::BloodMoor);
        assert_eq!(director.generation(), INITIAL_DIRECTOR_GENERATION);
        assert_eq!(director.next_monster_id(), 1);
        assert_eq!(director.next_pack_id(), 1);
        assert_eq!(director.owed(), 0);
        assert_eq!(director.breakable_props_alive(), 5);
        assert_eq!(director.scenery(), init.initial_scenery.as_slice());
        assert_eq!(director.next_scenery_id(), 6);
        assert_eq!(director.run_seed(), seed);
        assert_eq!(director.rng_draws(), INITIAL_CONSTRUCTION_DRAWS);
        assert_eq!(director.rng_state(), ref_act_began_state(seed, 5, 0));
        assert_eq!(director.rng_binding().run_seed(), seed);
        assert_eq!(director.rng_binding().gameplay_seed(), seed);
        assert_eq!(director.rng_binding().act_began(), 1);
        assert!(!director.ranged_held());
        assert!(director.actors().is_empty());
        assert!(director.packs().is_empty());
    }

    // Golden state after construction for the integration seed.
    let (_, rng, _) = fresh(0x1234_5678, zero());
    assert_eq!(rng.snapshot(StreamId::Gameplay).state, 0x4993_7c7f);
    assert_eq!(rng.snapshot(StreamId::Gameplay).draws, 20);
}

#[test]
fn constructor_rejects_preexisting_gameplay_draws_before_any_mutation() {
    // Three prior gameplay draws plus non-default item-id/Shattered Light states:
    // constructor rejects typed before the 20 property draws, actBegan(5), or any
    // director/entity/pack allocation. The complete RNG snapshot stays byte-identical.
    let seed = 0x1234_5678u32;
    let mut rng = RngStreams::new(seed).unwrap();
    let fresh_item = rng.snapshot(StreamId::ItemIds);
    let fresh_light = rng.snapshot(StreamId::ShatteredLight);
    for _ in 0..3 {
        rng.draw_gameplay().unwrap();
    }
    for _ in 0..2 {
        rng.draw_item_id().unwrap();
    }
    for _ in 0..2 {
        rng.draw_shattered_light().unwrap();
    }
    assert_eq!(rng.snapshot(StreamId::Gameplay).draws, 3);
    assert_eq!(rng.snapshot(StreamId::ItemIds).draws, fresh_item.draws + 2);
    assert_eq!(
        rng.snapshot(StreamId::ShatteredLight).draws,
        fresh_light.draws + 2
    );
    let before = rng.clone();
    let before_bytes = serde_json::to_string(&rng).unwrap();
    let before_gameplay = rng.snapshot(StreamId::Gameplay);
    let before_item = rng.snapshot(StreamId::ItemIds);
    let before_light = rng.snapshot(StreamId::ShatteredLight);
    assert!(rng.gameplay().act_begins().is_empty());

    let err =
        Director::start_normal_act_i(&content(), &mut rng, WorldPoint::from_units(4, -2).unwrap())
            .unwrap_err();
    assert_eq!(err, DirectorError::PreexistingGameplayDraws { found: 3 });
    // Sanitized typed code (debug variant) and readable display with the found count.
    let typed = format!("{err:?}");
    assert!(typed.contains("PreexistingGameplayDraws"), "{typed}");
    let display = err.to_string();
    assert!(display.contains("fresh Normal Act I RNG"), "{display}");
    assert!(display.contains('3'), "{display}");
    assert!(
        !display.contains('/'),
        "display must not leak paths: {display}"
    );

    // Full RNG byte equality, every stream snapshot unchanged, no draw consumed, no begin.
    assert_eq!(rng, before);
    assert_eq!(serde_json::to_string(&rng).unwrap(), before_bytes);
    assert_eq!(rng.snapshot(StreamId::Gameplay), before_gameplay);
    assert_eq!(rng.snapshot(StreamId::ItemIds), before_item);
    assert_eq!(rng.snapshot(StreamId::ShatteredLight), before_light);
    assert_eq!(rng.snapshot(StreamId::Gameplay).draws, 3);
    assert!(rng.gameplay().act_begins().is_empty());
}

#[test]
fn constructor_rejects_begun_markers_and_nonfresh_gameplay_state_atomically() {
    let seed = 0x1234_5678u32;
    let base = RngStreams::new(seed).unwrap();

    // Zero gameplay draws but an act-begin marker already present: must not be reused as
    // a fresh constructor stream even though it would look draw-zero compatible.
    for begun in [json!({"5": 1}), json!({"2": 1}), json!({"5": 1, "1": 2})] {
        let mut value = serde_json::to_value(&base).unwrap();
        value["gameplay"]["begun"] = begun;
        let mut rng: RngStreams = serde_json::from_value(value).unwrap();
        assert_eq!(rng.snapshot(StreamId::Gameplay).draws, 0);
        let before = rng.clone();
        let before_bytes = serde_json::to_string(&rng).unwrap();
        let err = Director::start_normal_act_i(&content(), &mut rng, zero()).unwrap_err();
        assert_eq!(err, DirectorError::PreexistingActBegin);
        let display = err.to_string();
        assert!(display.contains("PreexistingActBegin"), "{display}");
        assert!(display.contains("fresh Normal Act I RNG"), "{display}");
        assert_eq!(rng, before);
        assert_eq!(serde_json::to_string(&rng).unwrap(), before_bytes);
        assert!(!rng.gameplay().act_begins().is_empty());
        assert_eq!(rng.snapshot(StreamId::Gameplay).draws, 0);
    }

    // Zero draws, empty begun map, but state not equal to fresh seed: reject typed before
    // any property draw/begin. (Recorded as state/seed mismatch, not silently reset.)
    let mut value = serde_json::to_value(&base).unwrap();
    value["gameplay"]["state"] = json!(0xdead_beefu32);
    let mut rng: RngStreams = serde_json::from_value(value).unwrap();
    let before = rng.clone();
    let err = Director::start_normal_act_i(&content(), &mut rng, zero()).unwrap_err();
    assert_eq!(
        err,
        DirectorError::NonFreshGameplayState {
            expected: seed,
            found: 0xdead_beef,
        }
    );
    assert!(format!("{err:?}").contains("NonFreshGameplayState"));
    assert!(err.to_string().contains("NonFreshGameplayState"));
    assert!(err.to_string().contains("fresh gameplay state"));
    assert_eq!(rng, before);
    assert_eq!(rng.snapshot(StreamId::Gameplay).draws, 0);
    assert!(rng.gameplay().act_begins().is_empty());

    // Zero draws/state matching that seed but gameplay seed diverges from run_seed.
    let mut value = serde_json::to_value(&base).unwrap();
    value["gameplay"]["seed"] = json!(seed ^ 1);
    value["gameplay"]["state"] = json!(seed ^ 1);
    let mut rng: RngStreams = serde_json::from_value(value).unwrap();
    let before = rng.clone();
    let err = Director::start_normal_act_i(&content(), &mut rng, zero()).unwrap_err();
    assert_eq!(
        err,
        DirectorError::RngGameplaySeedMismatch {
            expected: seed,
            found: seed ^ 1,
        }
    );
    assert_eq!(rng, before);
    assert_eq!(rng.snapshot(StreamId::Gameplay).draws, 0);
    assert!(rng.gameplay().act_begins().is_empty());
}

#[test]
fn fresh_constructor_preserves_unused_streams_and_tick_zero_checkpoint_is_valid() {
    // Unused item-id and Shattered Light states may differ from zero; fresh gameplay is
    // still accepted, tick-0 checkpoint stores cleanly, and unused streams stay bit-equal.
    let seed = 0x1234_5678u32;
    let hero = WorldPoint::from_units(3, -1).unwrap();
    let mut rng = RngStreams::new(seed).unwrap();
    rng.draw_item_id().unwrap();
    rng.draw_item_id().unwrap();
    rng.draw_shattered_light().unwrap();
    let item_before = rng.snapshot(StreamId::ItemIds);
    let light_before = rng.snapshot(StreamId::ShatteredLight);
    let item_before_json = serde_json::to_string(rng.item_ids()).unwrap();
    let light_before_json = serde_json::to_string(rng.shattered_light()).unwrap();
    let light_plan_before = rng.shattered_light_plan_seed();
    assert!(rng.gameplay().act_begins().is_empty());
    assert_eq!(rng.snapshot(StreamId::Gameplay).draws, 0);

    let init = Director::start_normal_act_i(&content(), &mut rng, hero).unwrap();
    assert_eq!(init.initial_scenery.len(), 5);
    assert_eq!(init.director.ticks(), 0);
    assert_eq!(init.director.rng_draws(), INITIAL_CONSTRUCTION_DRAWS);
    assert_eq!(init.director.rng_state(), ref_act_began_state(seed, 5, 0));
    assert_eq!(rng.snapshot(StreamId::Gameplay).draws, 20);
    assert_eq!(
        rng.snapshot(StreamId::Gameplay).state,
        ref_act_began_state(seed, 5, 0)
    );
    assert_eq!(rng.gameplay().act_begins().get(&5), Some(&1));
    // Other streams bit-for-bit preserved (no reset or extra draws).
    assert_eq!(rng.snapshot(StreamId::ItemIds), item_before);
    assert_eq!(rng.snapshot(StreamId::ShatteredLight), light_before);
    assert_eq!(
        serde_json::to_string(rng.item_ids()).unwrap(),
        item_before_json
    );
    assert_eq!(
        serde_json::to_string(rng.shattered_light()).unwrap(),
        light_before_json
    );
    assert_eq!(rng.shattered_light_plan_seed(), light_plan_before);

    // Checkpoint at construction validates without any invalid draw offset.
    let checkpoint = DirectorCheckpoint::new(init.director.clone(), rng.clone(), &[]).unwrap();
    checkpoint.validate().unwrap();
    let restored: DirectorCheckpoint =
        serde_json::from_str(&serde_json::to_string(&checkpoint).unwrap()).unwrap();
    assert_eq!(restored.validate(), Ok(()));
    assert_eq!(restored.validate_against(&rng, &[]), Ok(()));
}

#[test]
fn fresh_constructor_still_matches_all_golden_states_and_geometry_rollback() {
    // Fresh gameplay is accepted for the golden seeds; construction draws/states unchanged.
    let fresh_checks = [
        (0x1234_5678u32, 0x4993_7c7fu32),
        (0xdead_beef, 0xc4fd_3728),
        (0, 0x6e46_241e),
        (5, 0x5a80_f60e),
    ];
    for (seed, expected_state) in fresh_checks {
        let mut rng = RngStreams::new(seed).unwrap();
        assert_eq!(rng.snapshot(StreamId::Gameplay).draws, 0);
        assert!(rng.gameplay().act_begins().is_empty());
        let init = Director::start_normal_act_i(&content(), &mut rng, zero()).unwrap();
        let snap = rng.snapshot(StreamId::Gameplay);
        assert_eq!(snap.draws, 20, "seed {seed:#x}");
        assert_eq!(snap.state, expected_state, "seed {seed:#x}");
        assert_eq!(snap.state, ref_act_began_state(seed, 5, 0));
        assert_eq!(rng.gameplay().act_begins().get(&5), Some(&1));
        assert_eq!(init.director.run_seed(), seed);
        // Saved without invalid offset even if other streams were already used.
        DirectorCheckpoint::new(init.director.clone(), rng.clone(), &[])
            .unwrap()
            .validate()
            .unwrap();
    }

    // Geometry overflow during initial scenery placement also rolls back the staged RNG.
    let mut rng = RngStreams::new(0x1234_5678).unwrap();
    let before = rng.clone();
    let at_bound = WorldPoint::from_raw(0x7FFE_0000, 0x7FFE_0000).unwrap();
    let err = Director::start_normal_act_i(&content(), &mut rng, at_bound).unwrap_err();
    assert!(matches!(err, DirectorError::Geometry(_)), "got {err:?}");
    assert_eq!(rng, before);
    assert_eq!(rng.snapshot(StreamId::Gameplay).draws, 0);
    assert!(rng.gameplay().act_begins().is_empty());
}

// ---------------------------------------------------------------------------
// Tick 1/2 golden sequences (seed 0x12345678 and 0xdeadbeef)
// ---------------------------------------------------------------------------

fn assert_held_pick(rr: &mut RefRng, golden_raw: u32, expected_kind: EarlyMonsterKind) {
    let raw = rr.next_raw();
    assert_eq!(raw, golden_raw);
    assert_eq!(blood_moor_pick(raw), expected_kind);
}

fn assert_fallen_pack(
    rr: &mut RefRng,
    expected_pack_id: u32,
    expected_first_id: u32,
    hero: WorldPoint,
    spawns: &[d2s_sim::director::SpawnRequest],
) {
    let angle_raw = rr.next_raw();
    let turn = expected_turn(angle_raw);
    let anchor = expected_point(hero, turn, FIELD_SPAWN_RADIUS_RAW);
    let group = expected_roll_inclusive(rr.next_raw(), 1, 1);
    assert_eq!(group, 1);
    let party_size = expected_roll_inclusive(rr.next_raw(), 2, 3);
    assert!((2..=3).contains(&party_size));
    assert_eq!(spawns.len(), 1 + party_size as usize);
    for (index, request) in spawns.iter().enumerate() {
        let (x_raw, y_raw, skill_raw, party_index) = if index == 0 {
            (rr.next_raw(), rr.next_raw(), rr.next_raw(), None)
        } else {
            (
                rr.next_raw(),
                rr.next_raw(),
                rr.next_raw(),
                Some((index - 1) as u16),
            )
        };
        let position = expected_offset_point(anchor, x_raw, y_raw, party_index.is_some());
        assert_eq!(
            request.monster_id,
            MonsterId::new(expected_first_id + index as u32)
        );
        assert_eq!(request.kind, MonsterKind::Fallen1);
        assert_eq!(request.facing, UnitVector::from_turn(turn));
        assert_eq!(request.position, position);
        assert_eq!(request.skill_cooldown_draw, skill_raw);
        assert_eq!(request.players_at_spawn, 1);
        assert_eq!(request.pack.pack_id.get(), expected_pack_id);
        assert_eq!(request.pack.anchor, anchor);
        assert_eq!(request.pack.member_index, 0);
        assert_eq!(request.pack.party_index, party_index);
        assert_eq!(request.pack.party_size, party_size as u16);
        assert_eq!(request.pack.source_leader, None);
    }
}

fn assert_zombie_pack(
    rr: &mut RefRng,
    expected_pack_id: u32,
    expected_first_id: u32,
    hero: WorldPoint,
    spawns: &[d2s_sim::director::SpawnRequest],
) {
    let angle_raw = rr.next_raw();
    let turn = expected_turn(angle_raw);
    let anchor = expected_point(hero, turn, FIELD_SPAWN_RADIUS_RAW);
    let group = expected_roll_inclusive(rr.next_raw(), 1, 2);
    assert!((1..=2).contains(&group));
    // Zombie has no minion kinds, so no party draw happens.
    assert_eq!(spawns.len(), group as usize);
    for (index, request) in spawns.iter().enumerate() {
        let x_raw = rr.next_raw();
        let y_raw = rr.next_raw();
        let skill_raw = rr.next_raw();
        let position = expected_offset_point(anchor, x_raw, y_raw, false);
        assert_eq!(
            request.monster_id,
            MonsterId::new(expected_first_id + index as u32)
        );
        assert_eq!(request.kind, MonsterKind::Zombie1);
        assert_eq!(request.facing, UnitVector::from_turn(turn));
        assert_eq!(request.position, position);
        assert_eq!(request.skill_cooldown_draw, skill_raw);
        assert_eq!(request.players_at_spawn, 1);
        assert_eq!(request.pack.pack_id.get(), expected_pack_id);
        assert_eq!(request.pack.anchor, anchor);
        assert_eq!(request.pack.member_index, index as u16);
        assert_eq!(request.pack.party_index, None);
        assert_eq!(request.pack.party_size, 0);
        assert_eq!(request.pack.source_leader, None);
    }
}

fn assert_scenery_list(
    rr: &mut RefRng,
    expected_count: usize,
    expected_first_id: u32,
    expected_tick: u64,
    hero: WorldPoint,
    scenery: &[d2s_sim::director::ScenerySpawnRequest],
) -> Vec<i32> {
    assert_eq!(scenery.len(), expected_count);
    let mut radii = Vec::with_capacity(expected_count);
    for (index, item) in scenery.iter().enumerate() {
        // placeProps order: extra radius argument, default angle, randomProp, skill draw.
        let extra_raw = rr.next_raw();
        let angle_raw = rr.next_raw();
        let kind_raw = rr.next_raw();
        let skill_raw = rr.next_raw();
        let turn = expected_turn(angle_raw);
        // `40 + rand*300` is the whole offscreenPoint extra margin. FIELD_SPAWN_RADIUS_RAW
        // already includes the default 40; only the 300-unit jitter is added.
        let radius_raw = FIELD_SPAWN_RADIUS_RAW + expected_scaled_fraction_raw(extra_raw, 300);
        assert!((PLACE_PROP_RADIUS_MIN_RAW..=PLACE_PROP_RADIUS_MAX_RAW).contains(&radius_raw));
        assert_eq!(
            item.scenery_id,
            SceneryId::new(expected_first_id + index as u32)
        );
        assert_eq!(item.origin, SceneryOrigin::PlaceProps);
        assert_eq!(item.spawned_tick, expected_tick);
        assert_eq!(item.angle_turn, turn);
        assert_eq!(item.radius_raw, radius_raw);
        assert_eq!(item.position, expected_point(hero, turn, radius_raw));
        assert_eq!(
            item.kind,
            if kind_raw < 0x8000_0000 {
                SceneryKind::Barrel
            } else {
                SceneryKind::Urn
            }
        );
        assert_eq!(item.skill_cooldown_draw, skill_raw);
        radii.push(radius_raw);
    }
    radii
}

#[test]
fn tick_one_seed_12345678_exact_held_picks_packs_positions_and_scenery() {
    let seed = 0x1234_5678u32;
    let hero = zero();
    let (mut director, mut rng, _) = fresh(seed, hero);
    let mut rr = RefRng::new(ref_act_began_state(seed, 5, 0));

    let outcome = director
        .step(
            DirectorInput {
                hero_position: hero,
            },
            &mut rng,
        )
        .unwrap();

    // Picks 0..8 from the independent golden trace: quill rat & shaman held (cap 0),
    // fallen1 pack, zombie pack, then four more held ranged picks (tries cap 8).
    assert_held_pick(&mut rr, 3_009_546_014, EarlyMonsterKind::QuillRat1);
    assert_held_pick(&mut rr, 2_308_927_553, EarlyMonsterKind::FallenShaman1);
    let fallen_pick = rr.next_raw();
    assert_eq!(fallen_pick, 670_942_132);
    assert_eq!(blood_moor_pick(fallen_pick), EarlyMonsterKind::Fallen1);
    assert_fallen_pack(&mut rr, 1, 1, hero, &outcome.spawns[0..4]);
    let zombie_pick = rr.next_raw();
    assert_eq!(zombie_pick, 3_687_870_633);
    assert_eq!(blood_moor_pick(zombie_pick), EarlyMonsterKind::Zombie1);
    assert_zombie_pack(&mut rr, 2, 5, hero, &outcome.spawns[4..5]);
    assert_held_pick(&mut rr, 2_426_327_528, EarlyMonsterKind::QuillRat1);
    assert_held_pick(&mut rr, 2_312_396_419, EarlyMonsterKind::FallenShaman1);
    assert_held_pick(&mut rr, 2_292_599_177, EarlyMonsterKind::FallenShaman1);
    assert_held_pick(&mut rr, 2_043_873_319, EarlyMonsterKind::FallenShaman1);
    let radii = assert_scenery_list(&mut rr, 5, 6, 1, hero, &outcome.scenery);
    // Independently expected corrected `placeProps` radii (no duplicated 40-unit margin).
    assert_eq!(
        radii,
        vec![47_640_633, 52_390_437, 62_171_463, 42_885_291, 56_503_305]
    );

    assert_eq!(outcome.spawns.len(), 5);
    assert_eq!(
        outcome.spawns.iter().map(|r| r.kind).collect::<Vec<_>>(),
        vec![
            MonsterKind::Fallen1,
            MonsterKind::Fallen1,
            MonsterKind::Fallen1,
            MonsterKind::Fallen1,
            MonsterKind::Zombie1
        ]
    );
    assert_eq!(outcome.tick, 1);
    assert_eq!(outcome.alive_before, 0);
    assert_eq!(outcome.ranged_before, 0);
    assert_eq!(outcome.minimum, 8);
    assert_eq!(outcome.ranged_cap, 0);
    assert_eq!(outcome.batch, 0);
    assert_eq!(outcome.planned, 8);
    assert_eq!(outcome.remaining_budget, 3);
    assert_eq!(outcome.alive_after, 5);
    assert_eq!(outcome.owed, 0);
    assert_eq!(director.ticks(), 1);
    assert_eq!(director.phase(), ActOnePhase::BloodMoor);
    assert!(director.ranged_held());
    assert_eq!(director.breakable_props_alive(), 10);
    assert_eq!(director.next_monster_id(), 6);
    assert_eq!(director.next_pack_id(), 3);
    assert_eq!(director.actors().len(), 5);
    assert_eq!(
        director
            .actors()
            .iter()
            .map(|actor| actor.pool_kind)
            .collect::<Vec<_>>(),
        vec![
            EarlyMonsterKind::Fallen1,
            EarlyMonsterKind::Fallen1,
            EarlyMonsterKind::Fallen1,
            EarlyMonsterKind::Fallen1,
            EarlyMonsterKind::Zombie1
        ]
    );
    for actor in director.actors() {
        assert_eq!(actor.spawned_tick, 1);
    }
    // Persisted pack frames (Fallen1 group 1 party 2-3 with anchor; Zombie1 group 1).
    assert_eq!(director.packs().len(), 2);
    assert_eq!(director.packs()[0].pack_id.get(), 1);
    assert_eq!(director.packs()[0].pool_kind, EarlyMonsterKind::Fallen1);
    assert_eq!(director.packs()[0].member_party_sizes, vec![3]);
    assert_eq!(director.packs()[1].pack_id.get(), 2);
    assert_eq!(director.packs()[1].pool_kind, EarlyMonsterKind::Zombie1);
    assert_eq!(director.packs()[1].member_party_sizes, vec![0]);
    // Persistent scenery: 5 initial (ids 1..=5) + 5 placeProps (ids 6..=10).
    assert_eq!(director.scenery().len(), 10);
    assert_eq!(director.next_scenery_id(), 11);
    assert_eq!(
        director
            .scenery()
            .iter()
            .map(|record| record.scenery_id.get())
            .collect::<Vec<_>>(),
        (1..=10).collect::<Vec<_>>()
    );
    assert_eq!(director.scenery()[0].origin, SceneryOrigin::Initial);
    assert_eq!(director.scenery()[5].origin, SceneryOrigin::PlaceProps);
    assert_eq!(director.scenery()[5].spawned_tick, 1);

    // Each request can directly spawn a validated bounded MonsterActor.
    let content = content();
    for request in &outcome.spawns {
        let actor = MonsterActor::spawn(
            request.monster_id,
            content.definition(request.kind).clone(),
            request.position,
            request.facing,
        )
        .expect("director spawn request must build a valid bounded actor");
        assert_eq!(actor.identity(), request.monster_id);
    }

    // Exact total stream accounting: 20 pre-act + 28 spawn/pick + 20 placeProps = 68.
    let snap = rng.snapshot(StreamId::Gameplay);
    assert_eq!(snap.draws, 68);
    assert_eq!(snap.state, 0xc1ba_5a6f);
    assert_eq!(snap.state, rr.state);
    assert_eq!(director.validate(), Ok(()));

    // Tick 2: top-up with 3 planned; picks shaman held, shaman held, fallen1 pack of 4;
    // overshoot 1 repays 1 owed; no placeProps draws (props already at cap).
    let outcome2 = director
        .step(
            DirectorInput {
                hero_position: hero,
            },
            &mut rng,
        )
        .unwrap();
    assert_held_pick(&mut rr, 2_264_336_523, EarlyMonsterKind::FallenShaman1);
    assert_held_pick(&mut rr, 2_148_999_610, EarlyMonsterKind::FallenShaman1);
    let fallen_pick = rr.next_raw();
    assert_eq!(fallen_pick, 723_501_385);
    assert_eq!(blood_moor_pick(fallen_pick), EarlyMonsterKind::Fallen1);
    assert_fallen_pack(&mut rr, 3, 6, hero, &outcome2.spawns);
    assert!(outcome2.scenery.is_empty());
    assert_eq!(outcome2.alive_before, 5);
    assert_eq!(outcome2.planned, 3);
    assert_eq!(outcome2.remaining_budget, -1);
    assert_eq!(outcome2.alive_after, 9);
    assert_eq!(outcome2.owed, 1);
    assert_eq!(outcome2.ranged_cap, 0);
    assert_eq!(rng.snapshot(StreamId::Gameplay).draws, 86);
    assert_eq!(rng.snapshot(StreamId::Gameplay).state, 0x6ec8_eda9);
    assert_eq!(rr.state, 0x6ec8_eda9);
    assert_eq!(director.owed(), 1);
    assert_eq!(director.next_monster_id(), 10);
    assert_eq!(director.next_pack_id(), 4);
    assert_eq!(director.scenery().len(), 10);
    assert_eq!(director.rng_draws(), 86);
    assert_eq!(director.rng_state(), 0x6ec8_eda9);

    // Tick 3: field full (9 >= 8), no batch before 60 s, no draws, state unchanged.
    let outcome3 = director
        .step(
            DirectorInput {
                hero_position: hero,
            },
            &mut rng,
        )
        .unwrap();
    assert!(outcome3.spawns.is_empty());
    assert!(outcome3.scenery.is_empty());
    assert_eq!(outcome3.planned, 0);
    assert_eq!(outcome3.remaining_budget, 0);
    assert_eq!(outcome3.owed, 1);
    assert_eq!(rng.snapshot(StreamId::Gameplay).draws, 86);
    assert_eq!(rng.snapshot(StreamId::Gameplay).state, 0x6ec8_eda9);
}

#[test]
fn tick_one_seed_deadbeef_exact_fill_and_zero_spawn_tail() {
    let seed = 0xdead_beefu32;
    let hero = zero();
    let (mut director, mut rng, _) = fresh(seed, hero);
    let mut rr = RefRng::new(ref_act_began_state(seed, 5, 0));

    let outcome = director
        .step(
            DirectorInput {
                hero_position: hero,
            },
            &mut rng,
        )
        .unwrap();
    let first_pick = rr.next_raw();
    assert_eq!(first_pick, 844_808_195);
    assert_eq!(blood_moor_pick(first_pick), EarlyMonsterKind::Fallen1);
    assert_fallen_pack(&mut rr, 1, 1, hero, &outcome.spawns[0..4]);
    assert_held_pick(&mut rr, 1_917_777_592, EarlyMonsterKind::FallenShaman1);
    let second_pick = rr.next_raw();
    assert_eq!(second_pick, 1_191_505_658);
    assert_eq!(blood_moor_pick(second_pick), EarlyMonsterKind::Fallen1);
    assert_fallen_pack(&mut rr, 2, 5, hero, &outcome.spawns[4..8]);
    let _ = assert_scenery_list(&mut rr, 5, 6, 1, hero, &outcome.scenery);

    assert_eq!(outcome.spawns.len(), 8);
    assert_eq!(outcome.planned, 8);
    assert_eq!(outcome.remaining_budget, 0);
    assert_eq!(outcome.owed, 0);
    assert_eq!(outcome.alive_after, 8);
    assert_eq!(rng.snapshot(StreamId::Gameplay).draws, 73);
    assert_eq!(rng.snapshot(StreamId::Gameplay).state, 0x5efd_76e1);
    assert_eq!(rr.state, 0x5efd_76e1);
    assert_eq!(director.next_monster_id(), 9);
    assert_eq!(director.next_pack_id(), 3);

    let outcome2 = director
        .step(
            DirectorInput {
                hero_position: hero,
            },
            &mut rng,
        )
        .unwrap();
    assert!(outcome2.spawns.is_empty());
    assert!(outcome2.scenery.is_empty());
    assert_eq!(outcome2.planned, 0);
    assert_eq!(outcome2.alive_before, 8);
    assert_eq!(outcome2.alive_after, 8);
    assert_eq!(rng.snapshot(StreamId::Gameplay).draws, 73);
    assert_eq!(rng.snapshot(StreamId::Gameplay).state, 0x5efd_76e1);
}

// ---------------------------------------------------------------------------
// Ranged hold, post-30 s unsupported roster, rollback
// ---------------------------------------------------------------------------

#[test]
fn ranged_cap_gate_holds_before_30s_and_rejects_legal_ranged_spawns_after() {
    let hero = zero();
    // Before 30 s: a held ranged pick consumes exactly the one weighted-pick draw and the
    // step continues up to 8 tries (already asserted in the seed 0x12345678 tick 1 test).
    let (mut director, mut rng, _) = fresh(0x1234_5678, hero);
    let first = director
        .step(
            DirectorInput {
                hero_position: hero,
            },
            &mut rng,
        )
        .unwrap();
    assert!(director.ranged_held());
    assert_eq!(first.spawns.len() + first.remaining_budget as usize, 8);
    assert!(
        first
            .spawns
            .iter()
            .all(|r| r.kind == MonsterKind::Fallen1 || r.kind == MonsterKind::Zombie1)
    );

    // From 30 s: seed 5 with the whole field cleared before each tick 900..905. Ticks
    // 900..904 happen to pick only supported monsters (cap is 2, ranged count 0), and tick
    // 905 would spawn the legal `fallenshaman1` -> typed Unsupported, full rollback.
    let (mut director, mut rng, _) = fresh(5, hero);
    for tick in 1..=899u64 {
        let input = DirectorInput {
            hero_position: hero,
        };
        // Kill nothing: tick 1 fills 8; ticks 2..899 are quiet.
        let outcome = director.step(input, &mut rng).unwrap();
        assert_eq!(outcome.tick, tick);
    }
    assert_eq!(director.ticks(), 899);
    assert_eq!(director.alive_count(), 8);
    for tick in 900..=904u64 {
        let ids: Vec<MonsterId> = director.actors().iter().map(|a| a.monster_id).collect();
        for id in ids {
            director.remove_actor(id).unwrap();
        }
        let expected_next = director.next_monster_id();
        let outcome = director
            .step(
                DirectorInput {
                    hero_position: hero,
                },
                &mut rng,
            )
            .unwrap();
        assert_eq!(outcome.tick, tick);
        assert_eq!(outcome.minimum, 8);
        assert_eq!(outcome.ranged_cap, 2);
        assert_eq!(outcome.batch, 0);
        assert!(outcome.scenery.is_empty());
        assert!(
            outcome
                .spawns
                .iter()
                .all(|r| r.kind == MonsterKind::Fallen1 || r.kind == MonsterKind::Zombie1)
        );
        // IDs stay strictly monotonic and are never reused over removed actors.
        for (index, request) in outcome.spawns.iter().enumerate() {
            assert_eq!(
                u64::from(request.monster_id.get()),
                expected_next + index as u64
            );
        }
        assert_eq!(
            director.next_monster_id(),
            expected_next + outcome.spawns.len() as u64
        );
    }
    // Tick 905: clear the field, snapshot, then the first pick would be fallenshaman1.
    let ids: Vec<MonsterId> = director.actors().iter().map(|a| a.monster_id).collect();
    for id in ids {
        director.remove_actor(id).unwrap();
    }
    let director_before = director.clone();
    let rng_before = rng.clone();
    let err = director
        .step(
            DirectorInput {
                hero_position: hero,
            },
            &mut rng,
        )
        .unwrap_err();
    assert_eq!(
        err,
        DirectorError::Unsupported(UnsupportedEncounter::PoolMonster {
            at_tick: 905,
            kind: EarlyMonsterKind::FallenShaman1,
        })
    );
    assert_eq!(director, director_before);
    assert_eq!(rng, rng_before);
    // Retry is deterministic and consumes nothing.
    assert_eq!(
        director.step(
            DirectorInput {
                hero_position: hero
            },
            &mut rng
        ),
        Err(err)
    );
    assert_eq!(director, director_before);
    assert_eq!(rng, rng_before);

    // Seed 0 with the field cleared before tick 900 would pick quillrat1 immediately.
    let (mut director, mut rng, _) = fresh(0, hero);
    for _ in 1..=899 {
        director
            .step(
                DirectorInput {
                    hero_position: hero,
                },
                &mut rng,
            )
            .unwrap();
    }
    let ids: Vec<MonsterId> = director.actors().iter().map(|a| a.monster_id).collect();
    for id in ids {
        director.remove_actor(id).unwrap();
    }
    let director_before = director.clone();
    let rng_before = rng.clone();
    assert_eq!(
        director.step(
            DirectorInput {
                hero_position: hero
            },
            &mut rng
        ),
        Err(DirectorError::Unsupported(
            UnsupportedEncounter::PoolMonster {
                at_tick: 900,
                kind: EarlyMonsterKind::QuillRat1,
            }
        ))
    );
    assert_eq!(director, director_before);
    assert_eq!(rng, rng_before);
}

// ---------------------------------------------------------------------------
// Supported window end: tick 1649 succeeds, tick 1650 event rolls back
// ---------------------------------------------------------------------------

#[test]
fn supported_window_commits_tick_1649_then_corpsefire_event_rolls_back() {
    let seed = 0xdead_beefu32;
    let hero = zero();
    let (mut director, mut rng, _) = fresh(seed, hero);
    for tick in 1..=LAST_SUPPORTED_TICK {
        let outcome = director
            .step(
                DirectorInput {
                    hero_position: hero,
                },
                &mut rng,
            )
            .unwrap();
        assert_eq!(outcome.tick, tick);
        if tick > 1 {
            assert!(outcome.spawns.is_empty());
            assert!(outcome.scenery.is_empty());
        }
        if tick >= 2 {
            // Timer firings with no props needed and zero batch consume no draws.
            assert_eq!(rng.snapshot(StreamId::Gameplay).draws, 73);
        }
    }
    assert_eq!(director.ticks(), 1649);
    assert_eq!(director.phase(), ActOnePhase::BloodMoor);
    assert_eq!(director.alive_count(), 8);

    let director_before = director.clone();
    let rng_before = rng.clone();
    let err = director
        .step(
            DirectorInput {
                hero_position: hero,
            },
            &mut rng,
        )
        .unwrap_err();
    assert_eq!(
        err,
        DirectorError::Unsupported(UnsupportedEncounter::ScheduledEvent {
            at_tick: 1650,
            event: ACT_ONE_EVENTS[0],
        })
    );
    assert_eq!(ACT_ONE_EVENTS[0].at_seconds, 55);
    assert_eq!(
        ACT_ONE_EVENTS[0].kind,
        ActOneEventKind::SuperUniqueCorpsefire
    );
    assert!(err.to_string().contains("Corpsefire"));
    assert_eq!(director, director_before);
    assert_eq!(rng, rng_before);
    assert_eq!(director.ticks(), 1649);
    // Retry remains the same atomic unsupported boundary.
    assert_eq!(
        director.step(
            DirectorInput {
                hero_position: hero
            },
            &mut rng
        ),
        Err(err)
    );
    assert_eq!(director, director_before);
    assert_eq!(rng, rng_before);
}

// ---------------------------------------------------------------------------
// Removal/compaction, ID monotonicity, checkpoint save/resume
// ---------------------------------------------------------------------------

#[test]
fn actor_removal_is_compaction_only_and_ids_never_reuse() {
    let seed = 0xdead_beefu32;
    let hero = zero();
    let (mut director, mut rng, _) = fresh(seed, hero);
    director
        .step(
            DirectorInput {
                hero_position: hero,
            },
            &mut rng,
        )
        .unwrap();
    let first_eight: Vec<MonsterId> = director
        .actors()
        .iter()
        .map(|actor| actor.monster_id)
        .collect();
    assert_eq!(first_eight.len(), 8);
    assert_eq!(first_eight[0], MonsterId::new(1));
    assert_eq!(director.next_monster_id(), 9);

    // Remove the first four; keeping ids 5..8 alive means top-up plans 4.
    for id in &first_eight[..4] {
        let removed = director.remove_actor(*id).unwrap();
        assert_eq!(removed.monster_id, *id);
        assert_eq!(
            director.remove_actor(*id),
            Err(DirectorError::UnknownFieldActor(*id))
        );
    }
    assert_eq!(director.alive_count(), 4);
    let outcome = director
        .step(
            DirectorInput {
                hero_position: hero,
            },
            &mut rng,
        )
        .unwrap();
    assert_eq!(outcome.alive_before, 4);
    assert_eq!(outcome.planned, 4);
    assert!(!outcome.spawns.is_empty());
    // Every newly allocated id starts at the monotonic high-water 9, never 1..4.
    for (index, request) in outcome.spawns.iter().enumerate() {
        assert_eq!(request.monster_id, MonsterId::new(9 + index as u32));
    }
    assert_eq!(director.next_monster_id(), 9 + outcome.spawns.len() as u64);
    assert!(
        director
            .actors()
            .iter()
            .all(|actor| actor.monster_id.get() >= 5)
    );
    // Actor records remain strictly sorted after removal and insertion.
    let ids: Vec<u32> = director
        .actors()
        .iter()
        .map(|a| a.monster_id.get())
        .collect();
    assert!(ids.windows(2).all(|w| w[0] < w[1]));
    director.validate().unwrap();

    // Unknown id is rejected without mutation.
    let before = director.clone();
    assert_eq!(
        director.remove_actor(MonsterId::new(999)),
        Err(DirectorError::UnknownFieldActor(MonsterId::new(999)))
    );
    assert_eq!(director, before);
}

fn actors_from_spawns(
    existing: &mut Vec<MonsterActor>,
    spawns: &[d2s_sim::director::SpawnRequest],
    content: &DirectorContent,
) {
    for request in spawns {
        let actor = MonsterActor::spawn(
            request.monster_id,
            content.definition(request.kind).clone(),
            request.position,
            request.facing,
        )
        .expect("valid bounded actor from director request");
        // Requests are allocated in strictly increasing id order.
        assert!(
            existing
                .last()
                .is_none_or(|last| last.identity() < actor.identity())
        );
        existing.push(actor);
    }
}

fn remove_all_context(director: &mut Director, actors: &mut Vec<MonsterActor>) {
    let ids: Vec<MonsterId> = director.actors().iter().map(|a| a.monster_id).collect();
    for id in ids {
        director.remove_actor(id).unwrap();
    }
    actors.clear();
}

fn scripted_run(
    seed: u32,
    hero: WorldPoint,
    ticks: u64,
    remove_all_at: &[u64],
) -> (Director, RngStreams, Vec<MonsterActor>, Vec<String>) {
    let content = content();
    let (mut director, mut rng, _) = fresh(seed, hero);
    let mut actors: Vec<MonsterActor> = Vec::new();
    let mut trace = Vec::new();
    for tick in 1..=ticks {
        if remove_all_at.contains(&tick) {
            remove_all_context(&mut director, &mut actors);
        }
        let outcome = director
            .step(
                DirectorInput {
                    hero_position: hero,
                },
                &mut rng,
            )
            .unwrap();
        actors_from_spawns(&mut actors, &outcome.spawns, &content);
        trace.push(format!(
            "{}:{}:{}:{:?}:{}:{}:{}:{}",
            outcome.tick,
            outcome.spawns.len(),
            outcome.remaining_budget,
            outcome
                .spawns
                .iter()
                .map(|r| (r.monster_id.get(), r.kind))
                .collect::<Vec<_>>(),
            outcome.scenery.len(),
            outcome.owed,
            director.scenery().len(),
            director.alive_count()
        ));
        director.sync_quiescent_context(&rng, &actors).unwrap();
        let checkpoint = DirectorCheckpoint::new(director.clone(), rng.clone(), &actors).unwrap();
        trace.push(serde_json::to_string(&checkpoint).unwrap());
    }
    (director, rng, actors, trace)
}

#[test]
fn checkpoint_save_resume_continues_identically_without_reroll_or_id_reuse() {
    let seed = 0x1234_5678u32;
    let hero = WorldPoint::from_units(3, -2).unwrap();
    let removal_plan = [2u64, 4, 7];

    // Uninterrupted reference run.
    let (final_director, final_rng, final_actors, full_trace) =
        scripted_run(seed, hero, 10, &removal_plan);

    // Run to tick 2, pause, serialize strict checkpoint, restore, continue with identical
    // removal plan; every subsequent outcome and checkpoint byte string must match.
    let content = content();
    let (mut director, mut rng, _) = fresh(seed, hero);
    let mut actors: Vec<MonsterActor> = Vec::new();
    let mut resumed_trace = Vec::new();
    for tick in 1..=2u64 {
        if removal_plan.contains(&tick) {
            remove_all_context(&mut director, &mut actors);
        }
        let outcome = director
            .step(
                DirectorInput {
                    hero_position: hero,
                },
                &mut rng,
            )
            .unwrap();
        actors_from_spawns(&mut actors, &outcome.spawns, &content);
        resumed_trace.push(format!(
            "{}:{}:{}:{:?}:{}:{}:{}:{}",
            outcome.tick,
            outcome.spawns.len(),
            outcome.remaining_budget,
            outcome
                .spawns
                .iter()
                .map(|r| (r.monster_id.get(), r.kind))
                .collect::<Vec<_>>(),
            outcome.scenery.len(),
            outcome.owed,
            director.scenery().len(),
            director.alive_count()
        ));
        director.sync_quiescent_context(&rng, &actors).unwrap();
        let checkpoint = DirectorCheckpoint::new(director.clone(), rng.clone(), &actors).unwrap();
        resumed_trace.push(serde_json::to_string(&checkpoint).unwrap());
    }
    let checkpoint = DirectorCheckpoint::new(director.clone(), rng.clone(), &actors).unwrap();
    let json = serde_json::to_string(&checkpoint).unwrap();
    // Byte equality across separate serializations (deterministic field order / integers).
    assert_eq!(json, serde_json::to_string(&checkpoint).unwrap());
    let restored: DirectorCheckpoint = serde_json::from_str(&json).unwrap();
    assert_eq!(restored, checkpoint);
    assert_eq!(restored.validate(), Ok(()));
    restored.validate_against(&rng, &actors).unwrap();
    // Scenario-specific validation rejects an unrelated context even when internally valid.
    let mut wrong_actors = actors.clone();
    wrong_actors.pop();
    assert_eq!(
        restored.validate_against(&rng, &wrong_actors),
        Err(DirectorError::MissingFieldActor(
            director.actors().last().unwrap().monster_id
        ))
    );
    let other_rng = RngStreams::new(seed ^ 1).unwrap();
    assert_eq!(
        restored.validate_against(&other_rng, &actors),
        Err(DirectorError::RngStreamsMismatch)
    );

    let (mut director, mut rng, mut actors) = restored.into_parts_with_actors();
    assert_eq!(director.ticks(), 2);
    assert!(director.next_monster_id() > 1);
    // No reroll: resuming must not duplicate ids or roll back the high-water counter.
    let high_water = director.next_monster_id();
    for tick in 3..=10u64 {
        if removal_plan.contains(&tick) {
            remove_all_context(&mut director, &mut actors);
        }
        let outcome = director
            .step(
                DirectorInput {
                    hero_position: hero,
                },
                &mut rng,
            )
            .unwrap();
        actors_from_spawns(&mut actors, &outcome.spawns, &content);
        if tick == 4 {
            for request in &outcome.spawns {
                assert!(u64::from(request.monster_id.get()) >= high_water);
            }
        }
        resumed_trace.push(format!(
            "{}:{}:{}:{:?}:{}:{}:{}:{}",
            outcome.tick,
            outcome.spawns.len(),
            outcome.remaining_budget,
            outcome
                .spawns
                .iter()
                .map(|r| (r.monster_id.get(), r.kind))
                .collect::<Vec<_>>(),
            outcome.scenery.len(),
            outcome.owed,
            director.scenery().len(),
            director.alive_count()
        ));
        director.sync_quiescent_context(&rng, &actors).unwrap();
        let checkpoint = DirectorCheckpoint::new(director.clone(), rng.clone(), &actors).unwrap();
        resumed_trace.push(serde_json::to_string(&checkpoint).unwrap());
    }
    assert_eq!(resumed_trace, full_trace);
    assert_eq!(director, final_director);
    assert_eq!(rng, final_rng);
    assert_eq!(actors, final_actors);

    // Two fresh runs produce identical outcome and checkpoint bytes.
    let (_, _, _, trace_a) = scripted_run(seed, hero, 10, &removal_plan);
    let (_, _, _, trace_b) = scripted_run(seed, hero, 10, &removal_plan);
    assert_eq!(trace_a, trace_b);
}

// ---------------------------------------------------------------------------
// Scenery persistence: tick-0 and post-props checkpoints preserve placements
// ---------------------------------------------------------------------------

#[test]
fn tick_zero_checkpoint_preserves_initial_scenery_and_resume_does_not_respawn() {
    let seed = 0x1234_5678u32;
    let hero = zero();
    let content = content();

    // Reference without checkpoint.
    let (mut ref_director, mut ref_rng, ref_init_scenery) = fresh(seed, hero);
    let ref_outcome = ref_director
        .step(
            DirectorInput {
                hero_position: hero,
            },
            &mut ref_rng,
        )
        .unwrap();

    // Checkpoint immediately after construction (no actors yet, RNG binding exact).
    let (director, rng, init_scenery) = fresh(seed, hero);
    assert_eq!(init_scenery.len(), 5);
    assert_eq!(director.scenery(), init_scenery.as_slice());
    let checkpoint = DirectorCheckpoint::new(director.clone(), rng.clone(), &[]).unwrap();
    let json = serde_json::to_string(&checkpoint).unwrap();
    let restored: DirectorCheckpoint = serde_json::from_str(&json).unwrap();
    assert_eq!(restored, checkpoint);
    restored.validate().unwrap();
    restored.validate_against(&rng, &[]).unwrap();
    let (mut director, mut rng, empty_actors) = restored.into_parts_with_actors();
    assert!(empty_actors.is_empty());
    // Initial scenery survived the roundtrip with identical ids/positions/metadata.
    assert_eq!(director.scenery(), init_scenery.as_slice());
    assert_eq!(director.scenery(), ref_init_scenery.as_slice());
    assert_eq!(director.breakable_props_alive(), 5);
    assert_eq!(director.next_scenery_id(), 6);
    assert_eq!(director.scenery()[0].origin, SceneryOrigin::Initial);
    assert_eq!(director.scenery()[4].scenery_id, SceneryId::new(5));

    // Resume tick 1: no regeneration/draw of the initial 5; draws and outcome match the
    // uninterrupted run exactly (same total 68 draws / state 0xc1ba5a6f).
    let outcome = director
        .step(
            DirectorInput {
                hero_position: hero,
            },
            &mut rng,
        )
        .unwrap();
    assert_eq!(outcome, ref_outcome);
    assert_eq!(director.scenery().len(), 10);
    assert_eq!(director.scenery()[0..5], init_scenery[..]);
    assert_eq!(director.scenery()[5..], outcome.scenery[..]);
    assert_eq!(
        outcome
            .scenery
            .iter()
            .map(|s| s.scenery_id.get())
            .collect::<Vec<_>>(),
        vec![6, 7, 8, 9, 10]
    );
    assert_eq!(rng.snapshot(StreamId::Gameplay).draws, 68);
    assert_eq!(rng.snapshot(StreamId::Gameplay).state, 0xc1ba_5a6f);
    assert_eq!(rng, ref_rng);
    let _ = content;

    // Post-props checkpoint keeps all 10 records; save/resume adds none and draws none.
    let mut actors = Vec::new();
    actors_from_spawns(&mut actors, &outcome.spawns, &content);
    director.sync_quiescent_context(&rng, &actors).unwrap();
    let checkpoint = DirectorCheckpoint::new(director.clone(), rng.clone(), &actors).unwrap();
    let restored: DirectorCheckpoint =
        serde_json::from_str(&serde_json::to_string(&checkpoint).unwrap()).unwrap();
    assert_eq!(restored.validate(), Ok(()));
    let (mut director, mut rng, mut actors) = restored.into_parts_with_actors();
    assert_eq!(director.scenery().len(), 10);
    let mut post_tick2_draws = None;
    for tick in 2..=30u64 {
        let outcome = director
            .step(
                DirectorInput {
                    hero_position: hero,
                },
                &mut rng,
            )
            .unwrap();
        assert_eq!(outcome.tick, tick);
        assert!(
            outcome.scenery.is_empty(),
            "all 10 persisted props remain; no placeProps draws"
        );
        if tick == 2 {
            // Tick 2 tops the field up from 5 to 8 as usual; actor draws only.
            actors_from_spawns(&mut actors, &outcome.spawns, &content);
            post_tick2_draws = Some(rng.snapshot(StreamId::Gameplay).draws);
        } else {
            assert!(outcome.spawns.is_empty());
            assert_eq!(
                rng.snapshot(StreamId::Gameplay).draws,
                post_tick2_draws.unwrap(),
                "ticks 3..=30 consume no draws while props are at cap"
            );
        }
    }
    assert_eq!(director.ticks(), 30);
    assert_eq!(director.scenery().len(), 10);
    assert_ne!(post_tick2_draws, Some(68));
}

#[test]
fn scenery_removal_frees_props_cap_and_replacement_uses_monotonic_ids() {
    let seed = 0x12345678u32;
    let hero = zero();
    let content = content();
    let (mut director, mut rng, _) = fresh(seed, hero);
    let first = director
        .step(
            DirectorInput {
                hero_position: hero,
            },
            &mut rng,
        )
        .unwrap();
    let mut actors = Vec::new();
    actors_from_spawns(&mut actors, &first.spawns, &content);
    assert_eq!(director.scenery().len(), 10);

    // Unknown/removed scenery is typed and atomic.
    let before = director.clone();
    assert_eq!(
        director.remove_scenery(SceneryId::new(999)),
        Err(DirectorError::UnknownScenery(SceneryId::new(999)))
    );
    assert_eq!(director, before);
    assert_eq!(
        director.remove_scenery(SceneryId::new(0)),
        Err(DirectorError::UnknownScenery(SceneryId::new(0)))
    );
    // Prop destruction is not supported at tick 1: the deterministic tick-1 scenery
    // (initial ids 1..=5 + placed ids 6..=10) must remain intact.
    let before = director.clone();
    assert!(matches!(
        director.remove_scenery(SceneryId::new(2)),
        Err(DirectorError::InvalidState(_))
    ));
    assert_eq!(director, before);
    assert_eq!(director.scenery().len(), 10);

    // Tick 2: tick-1 top-up runs as usual; removal becomes valid from tick 2 onward.
    let second = director
        .step(
            DirectorInput {
                hero_position: hero,
            },
            &mut rng,
        )
        .unwrap();
    actors_from_spawns(&mut actors, &second.spawns, &content);
    assert_eq!(director.ticks(), 2);
    assert!(second.scenery.is_empty());
    assert_eq!(rng.snapshot(StreamId::Gameplay).draws, 86);

    // Remove one initial prop (id 2) and one placed prop (id 7): count becomes 8.
    let removed_initial = director.remove_scenery(SceneryId::new(2)).unwrap();
    assert_eq!(removed_initial.origin, SceneryOrigin::Initial);
    let removed_placed = director.remove_scenery(SceneryId::new(7)).unwrap();
    assert_eq!(removed_placed.origin, SceneryOrigin::PlaceProps);
    assert_eq!(director.scenery().len(), 8);
    // Removal does not reuse ids and does not disturb RNG.
    assert_eq!(director.next_scenery_id(), 11);
    assert_eq!(rng.snapshot(StreamId::Gameplay).draws, 86);
    director.sync_quiescent_context(&rng, &actors).unwrap();
    let checkpoint = DirectorCheckpoint::new(director.clone(), rng.clone(), &actors).unwrap();
    let (mut director, mut rng, mut actors) = checkpoint.into_parts_with_actors();
    assert_eq!(director.scenery().len(), 8);

    // Tick 31 is the next `placeProps` second; it places exactly 2 replacements with ids
    // 11 and 12, no duplicates; draws increase by 8 (2 props * 4).
    let mut draws_before_tick31 = 0u64;
    for tick in 3..=31u64 {
        if tick == 31 {
            draws_before_tick31 = rng.snapshot(StreamId::Gameplay).draws;
        }
        let outcome = director
            .step(
                DirectorInput {
                    hero_position: hero,
                },
                &mut rng,
            )
            .unwrap();
        actors_from_spawns(&mut actors, &outcome.spawns, &content);
        if tick < 31 {
            assert!(outcome.scenery.is_empty());
        } else {
            assert_eq!(outcome.scenery.len(), 2);
            assert_eq!(
                outcome
                    .scenery
                    .iter()
                    .map(|s| s.scenery_id.get())
                    .collect::<Vec<_>>(),
                vec![11, 12]
            );
            assert!(
                outcome
                    .scenery
                    .iter()
                    .all(|s| s.origin == SceneryOrigin::PlaceProps && s.spawned_tick == 31)
            );
        }
    }
    assert_eq!(director.scenery().len(), 10);
    // Props at cap for ticks 2..=30 consume zero prop draws; tick 2's field top-up and
    // tick 31's two replacements account for the only draws after tick 1.
    assert_eq!(rng.snapshot(StreamId::Gameplay).draws, 94);
    assert_eq!(draws_before_tick31, 86);
    assert_eq!(94 - draws_before_tick31, 8);
    let ids: Vec<u32> = director
        .scenery()
        .iter()
        .map(|s| s.scenery_id.get())
        .collect();
    assert_eq!(ids, vec![1, 3, 4, 5, 6, 8, 9, 10, 11, 12]);
}

// ---------------------------------------------------------------------------
// Coherence: RNG binding, authoritative actors, pack structure
// ---------------------------------------------------------------------------

fn tick_one_parts(seed: u32) -> (Director, RngStreams, Vec<MonsterActor>) {
    let hero = zero();
    let content = content();
    let (mut director, mut rng, _) = fresh(seed, hero);
    let outcome = director
        .step(
            DirectorInput {
                hero_position: hero,
            },
            &mut rng,
        )
        .unwrap();
    let mut actors = Vec::new();
    actors_from_spawns(&mut actors, &outcome.spawns, &content);
    director.sync_quiescent_context(&rng, &actors).unwrap();
    (director, rng, actors)
}

#[test]
fn rng_counterpart_is_cross_bound_and_unrelated_streams_are_rejected_typed() {
    let (director, rng, actors) = tick_one_parts(0x1234_5678);
    assert_eq!(director.run_seed(), 0x1234_5678);
    assert_eq!(director.rng_draws(), 68);
    assert_eq!(director.rng_state(), 0xc1ba_5a6f);
    // Positive control: exact context constructs and validates.
    let checkpoint = DirectorCheckpoint::new(director.clone(), rng.clone(), &actors).unwrap();
    checkpoint.validate().unwrap();
    checkpoint.validate_against(&rng, &actors).unwrap();

    // Malicious example 1: director built with seed 0x12345678 paired with an unrelated
    // RNG built from seed 0xdeadbeef (even after the same Act I begin/draw shape).
    let mut unrelated = RngStreams::new(0xdead_beef).unwrap();
    unrelated.act_began(5, None).unwrap();
    for _ in 0..68 {
        unrelated.draw_gameplay().unwrap();
    }
    assert_eq!(
        DirectorCheckpoint::new(director.clone(), unrelated.clone(), &actors),
        Err(DirectorError::RngRunSeedMismatch {
            expected: 0x1234_5678,
            found: 0xdead_beef,
        })
    );
    let mut sync_director = director.clone();
    assert!(matches!(
        sync_director.sync_quiescent_context(&unrelated, &actors),
        Err(DirectorError::RngRunSeedMismatch { .. })
    ));
    assert_eq!(sync_director, director);

    // Same run seed but never began Act I: rejected typed.
    let unbegun = RngStreams::new(0x1234_5678).unwrap();
    assert_eq!(
        DirectorCheckpoint::new(director.clone(), unbegun, &actors),
        Err(DirectorError::RngActBeganMismatch)
    );

    // Same seed and begin but wrong state with matching draws: unrelated state is rejected
    // by both checkpoint exact check and the full fingerprint replay.
    let mut tampered_value = serde_json::to_value(&rng).unwrap();
    tampered_value["gameplay"]["state"] = json!(0x1111_2222u32);
    let tampered_rng: RngStreams = serde_json::from_value(tampered_value).unwrap();
    assert_eq!(
        DirectorCheckpoint::new(director.clone(), tampered_rng.clone(), &actors),
        Err(DirectorError::RngFingerprintMismatch {
            expected: 0xc1ba_5a6f,
            found: 0x1111_2222,
        })
    );
    // A consistent-looking tamper (binding and rng state changed together) is still
    // rejected by the independent replay from the pinned construction base.
    let checkpoint_value = serde_json::to_value(&checkpoint).unwrap();
    let mut consistent_tamper = checkpoint_value.clone();
    consistent_tamper["rng"]["gameplay"]["state"] = json!(0x1111_2222u32);
    consistent_tamper["director"]["rng_binding"]["state"] = json!(0x1111_2222u32);
    assert!(serde_json::from_value::<DirectorCheckpoint>(consistent_tamper).is_err());

    // Draws regressed / mismatch typed.
    let mut regressed_value = serde_json::to_value(&rng).unwrap();
    regressed_value["gameplay"]["draws"] = json!(67);
    let regressed: RngStreams = serde_json::from_value(regressed_value).unwrap();
    assert_eq!(
        DirectorCheckpoint::new(director.clone(), regressed, &actors),
        Err(DirectorError::RngDrawsMismatch {
            bound: 68,
            found: 67,
        })
    );

    // Parent integration shape: after director start -> tick1 -> 3 opening-hand draws,
    // the director bound snapshot is stale; checkpoint requires the controlled sync.
    let mut world_rng = rng.clone();
    for _ in 0..3 {
        world_rng.draw_gameplay().unwrap();
    }
    assert!(DirectorCheckpoint::new(director.clone(), world_rng.clone(), &actors).is_err());
    let mut synced = director.clone();
    synced
        .sync_quiescent_context(&world_rng, &actors)
        .expect("valid 3-draw successor lineage is accepted");
    assert_eq!(synced.rng_draws(), 71);
    assert_eq!(
        synced.rng_state(),
        world_rng.snapshot(StreamId::Gameplay).state
    );
    let ckpt = DirectorCheckpoint::new(synced.clone(), world_rng.clone(), &actors).unwrap();
    let restored: DirectorCheckpoint =
        serde_json::from_value(serde_json::to_value(&ckpt).unwrap()).unwrap();
    assert_eq!(restored.validate_against(&world_rng, &actors), Ok(()));
    // Resuming continues identically with the same 3 opening draws.
    let (mut resumed, mut resumed_rng, actors) = restored.into_parts_with_actors();
    let mut control = synced;
    let mut control_rng = world_rng;
    let control_outcome = control
        .step(
            DirectorInput {
                hero_position: zero(),
            },
            &mut control_rng,
        )
        .unwrap();
    let resumed_outcome = resumed
        .step(
            DirectorInput {
                hero_position: zero(),
            },
            &mut resumed_rng,
        )
        .unwrap();
    assert_eq!(resumed_outcome, control_outcome);
    assert_eq!(resumed_rng, control_rng);
    let _ = actors;

    // Fingerprint delta bound: advancing more than MAX_BIND_DRAW_DELTA draws without a
    // sync is rejected typed before stepping.
    let mut far_rng = RngStreams::new(0x1234_5678).unwrap();
    far_rng.act_began(5, None).unwrap();
    for _ in 0..(68 + MAX_BIND_DRAW_DELTA + 1) {
        far_rng.draw_gameplay().unwrap();
    }
    let mut far_director = director.clone();
    assert!(matches!(
        far_director.step(DirectorInput { hero_position: zero() }, &mut far_rng),
        Err(DirectorError::RngFingerprintDeltaTooLarge { delta }) if delta == MAX_BIND_DRAW_DELTA + 1
    ));
    assert_eq!(far_director, director);
    // Step rejects an unrelated RNG without drawing or mutating either side.
    let mut step_director = director.clone();
    let mut wrong_step_rng = unrelated.clone();
    let before = step_director.clone();
    let wrong_before = wrong_step_rng.clone();
    assert!(matches!(
        step_director.step(
            DirectorInput {
                hero_position: zero()
            },
            &mut wrong_step_rng
        ),
        Err(DirectorError::RngRunSeedMismatch { .. })
    ));
    assert_eq!(step_director, before);
    assert_eq!(wrong_step_rng, wrong_before);

    // Total draw count beyond the bounded checkpoint replay window is rejected typed at
    // the Director binding boundary (so no checkpoint can carry an unbounded draw count).
    let (director1, _rng1, _actors1) = tick_one_parts(0x1234_5678);
    let total = INITIAL_CONSTRUCTION_DRAWS + MAX_TOTAL_BOUND_DRAWS + 1;
    let mut director_value = serde_json::to_value(&director1).unwrap();
    director_value["rng_binding"]["draws"] = json!(total);
    let error = serde_json::from_value::<Director>(director_value).unwrap_err();
    assert!(
        error.to_string().contains("RNG binding") || error.to_string().contains("total draws"),
        "total draw bound must be reported typed: {error}"
    );
}

#[test]
fn authoritative_actor_context_mutations_are_rejected_and_legit_movement_is_accepted() {
    let (director, rng, actors) = tick_one_parts(0xdead_beef);
    let content = content();
    assert_eq!(actors.len(), 8);
    let positions_before: Vec<WorldPoint> = actors.iter().map(|a| a.position()).collect();

    // Malicious example 2a: mutate a live actor's synced position in the director only
    // (via JSON tamper) — unmatched by the authoritative actor snapshot.
    let checkpoint = DirectorCheckpoint::new(director.clone(), rng.clone(), &actors).unwrap();
    let valid_value = serde_json::to_value(&checkpoint).unwrap();
    let mut v = valid_value.clone();
    v["director"]["actors"][0]["position"]["x"] = json!(
        v["director"]["actors"][0]["position"]["x"]
            .as_i64()
            .unwrap()
            + 1
    );
    assert!(serde_json::from_value::<DirectorCheckpoint>(v).is_err());
    // 2b: mutate the authoritative actor position only — unmatched by the director.
    let mut v = valid_value.clone();
    v["actors"][0]["position"]["x"] = json!(v["actors"][0]["position"]["x"].as_i64().unwrap() + 1);
    assert!(serde_json::from_value::<DirectorCheckpoint>(v).is_err());
    // 2c: mutate facing in one side only.
    let mut v = valid_value.clone();
    let facing_x = v["director"]["actors"][0]["facing"]["x"].as_i64().unwrap();
    v["director"]["actors"][0]["facing"]["x"] = json!(facing_x - 1);
    assert!(serde_json::from_value::<DirectorCheckpoint>(v).is_err());

    // Legit authoritative movement via the real monster tick (hero far away: no attacks,
    // no RNG draws), then a quiescent sync + checkpoint must accept the new positions.
    let far_hero = WorldPoint::from_units(5000, 0).unwrap();
    let target = HeroTarget::new(far_hero, HealthHalf::full_life_units(80).unwrap());
    let mut moved_actors = actors.clone();
    let mut moved_rng = rng.clone();
    for _ in 0..5 {
        let tick = tick_monsters(
            &mut moved_actors,
            &target,
            &mut moved_rng,
            MotionEligibility::Allowed,
        )
        .unwrap();
        assert!(tick.advanced());
        assert!(tick.events().is_empty());
    }
    assert_eq!(moved_rng, rng, "far movement must consume no RNG draws");
    let positions_after: Vec<WorldPoint> = moved_actors.iter().map(|a| a.position()).collect();
    assert_ne!(
        positions_after, positions_before,
        "monsters must actually move"
    );
    assert!(
        positions_after
            .iter()
            .zip(positions_before.iter())
            .any(|(a, b)| a != b)
    );

    // Without the controlled sync, new rejects the unmoved director records.
    let err =
        DirectorCheckpoint::new(director.clone(), moved_rng.clone(), &moved_actors).unwrap_err();
    assert_eq!(
        err,
        DirectorError::ActorPositionMismatch {
            actor: actors[0].identity()
        }
    );

    // Sync the authoritative view (controlled phase call), then checkpoint and roundtrip.
    let mut synced = director.clone();
    synced
        .sync_quiescent_context(&moved_rng, &moved_actors)
        .unwrap();
    assert_eq!(
        synced
            .actors()
            .iter()
            .map(|r| r.position)
            .collect::<Vec<_>>(),
        positions_after
    );
    assert_eq!(
        synced.actors()[0].facing,
        moved_actors[0].facing(),
        "moved facing is authoritative"
    );
    let moved_checkpoint =
        DirectorCheckpoint::new(synced.clone(), moved_rng.clone(), &moved_actors).unwrap();
    let restored: DirectorCheckpoint =
        serde_json::from_str(&serde_json::to_string(&moved_checkpoint).unwrap()).unwrap();
    assert_eq!(restored.validate(), Ok(()));
    restored
        .validate_against(&moved_rng, &moved_actors)
        .unwrap();
    // The checkpoint stores the moved positions, not spawn coordinates.
    let stored_positions: Vec<WorldPoint> =
        restored.actors().iter().map(|a| a.position()).collect();
    assert_eq!(stored_positions, positions_after);
    let (mut resumed, mut resumed_rng, restored_actors) = restored.into_parts_with_actors();
    assert_eq!(restored_actors, moved_actors);
    // Continued ticks replay identically against an identical synced control; actual
    // positions remain part of the authoritative actor snapshot.
    let mut control = synced;
    let mut control_rng = moved_rng;
    let resumed_outcome = resumed
        .step(
            DirectorInput {
                hero_position: zero(),
            },
            &mut resumed_rng,
        )
        .unwrap();
    let control_outcome = control
        .step(
            DirectorInput {
                hero_position: zero(),
            },
            &mut control_rng,
        )
        .unwrap();
    assert_eq!(resumed_outcome, control_outcome);
    assert_eq!(resumed_rng, control_rng);
    let mut resumed_actors = restored_actors;
    actors_from_spawns(&mut resumed_actors, &resumed_outcome.spawns, &content);
    assert_eq!(
        resumed_actors[0].position(),
        positions_after[0],
        "existing moved actors keep their positions across resume"
    );

    // Dead actors must be removed before syncing/checkpointing; killing the pack leader
    // leaves its party followers valid through the persisted pack frame.
    let mut leader_dead = actors.clone();
    let leader_id = leader_dead[0].identity();
    let damage = leader_dead[0].health().max();
    let outcome = leader_dead[0].apply_ordinary_damage(damage).unwrap();
    assert!(outcome.killed);
    let mut d = director.clone();
    assert_eq!(
        d.sync_actors(&leader_dead),
        Err(DirectorError::DeadFieldActor(leader_id))
    );
    assert_eq!(
        DirectorCheckpoint::new(director.clone(), rng.clone(), &leader_dead),
        Err(DirectorError::DeadFieldActor(leader_id))
    );
    assert_eq!(d, director);
    // Missing actor (director still lists it) is rejected typed.
    let without_leader: Vec<MonsterActor> = leader_dead[1..].to_vec();
    assert_eq!(
        d.sync_actors(&without_leader),
        Err(DirectorError::MissingFieldActor(leader_id))
    );
    // Controlled removal then sync and checkpoint succeed; pack frame persists for the
    // surviving followers, and IDs are never reused.
    let removed = d.remove_actor(leader_id).unwrap();
    assert_eq!(removed.monster_id, leader_id);
    assert!(d.packs().iter().any(|frame| frame.pack_id.get() == 1));
    d.sync_quiescent_context(&rng, &without_leader).unwrap();
    assert_eq!(d.alive_count(), 7);
    let ckpt = DirectorCheckpoint::new(d.clone(), rng.clone(), &without_leader).unwrap();
    let restored: DirectorCheckpoint =
        serde_json::from_value(serde_json::to_value(&ckpt).unwrap()).unwrap();
    assert_eq!(restored.validate_against(&rng, &without_leader), Ok(()));
    // Next tick top-up sees 7 alive and plans 1; ids continue at high-water.
    let mut d2 = d;
    let mut rng2 = rng;
    let before_high = d2.next_monster_id();
    let next = d2
        .step(
            DirectorInput {
                hero_position: zero(),
            },
            &mut rng2,
        )
        .unwrap();
    assert_eq!(next.alive_before, 7);
    assert_eq!(next.planned, 1);
    assert_eq!(next.spawns.len(), 1);
    assert_eq!(u64::from(next.spawns[0].monster_id.get()), before_high);

    // Actor order, extra actor, and kind mismatch are rejected typed.
    let mut reversed = actors.clone();
    reversed.reverse();
    let mut d = director.clone();
    assert_eq!(
        d.sync_actors(&reversed),
        Err(DirectorError::ActorOrderMismatch)
    );
    let mut extra = actors.clone();
    extra.push(
        MonsterActor::spawn(
            MonsterId::new(director.next_monster_id() as u32),
            content.definition(MonsterKind::Fallen1).clone(),
            WorldPoint::ZERO,
            UnitVector::EAST,
        )
        .unwrap(),
    );
    assert!(matches!(
        director.clone().sync_actors(&extra),
        Err(DirectorError::ActorSetMismatch | DirectorError::MissingFieldActor(_))
    ));
    let mut kind_swapped = actors.clone();
    kind_swapped[0] = MonsterActor::spawn(
        kind_swapped[0].identity(),
        content.definition(MonsterKind::Zombie1).clone(),
        kind_swapped[0].position(),
        kind_swapped[0].facing(),
    )
    .unwrap();
    assert_eq!(
        director.clone().sync_actors(&kind_swapped),
        Err(DirectorError::ActorKindMismatch {
            actor: actors[0].identity()
        })
    );
}

#[test]
fn saved_world_restores_via_into_parts_with_actors_preserving_status_and_no_reconstruction() {
    let seed = 0x1234_5678u32;
    let hero = zero();
    let content = content();
    let (mut director, mut rng, _) = fresh(seed, hero);
    let outcome = director
        .step(
            DirectorInput {
                hero_position: hero,
            },
            &mut rng,
        )
        .unwrap();
    let mut actors = Vec::new();
    actors_from_spawns(&mut actors, &outcome.spawns, &content);
    assert_eq!(actors.len(), 5); // Fallen1 pack ids 1..4 + Zombie1 id 5
    let zombie_index = 4;
    assert_eq!(actors[zombie_index].content_id(), "zombie1");

    // Give the authoritative actors non-trivial status: health below max, active chill,
    // then real monster ticks next to the hero so the Zombie starts its attack animation
    // (mode/action clock/cooldown) and consumes gameplay RNG through the monster phase.
    let damage = actors[0].apply_ordinary_damage(3).unwrap();
    assert!(!damage.killed);
    assert_eq!(damage.applied_half, 3);
    actors[0].apply_chill(36_000).unwrap();
    actors[1].apply_chill(12_000).unwrap();
    assert_eq!(actors[0].health().current(), actors[0].health().max() - 3);
    assert_eq!(actors[0].chilled_for_units(), 36_000);

    let zombie_spot = actors[zombie_index].position();
    let target = HeroTarget::new(zombie_spot, HealthHalf::full_life_units(80).unwrap());
    let draws_before_monsters = rng.snapshot(StreamId::Gameplay).draws;
    for _ in 0..2 {
        let tick =
            tick_monsters(&mut actors, &target, &mut rng, MotionEligibility::Allowed).unwrap();
        assert!(tick.advanced());
    }
    assert!(
        actors[zombie_index].mode().attack().is_some(),
        "Zombie must be in attack animation mode: {:?}",
        actors[zombie_index].mode()
    );
    assert!(actors[zombie_index].action_clock_units() > 0);
    assert!(rng.snapshot(StreamId::Gameplay).draws > draws_before_monsters);
    assert!(actors[0].health().current() < actors[0].health().max());
    assert!(actors[0].chilled_for_units() > 0);

    // Quiescent general checkpoint: sync exact RNG + authoritative actors, save, reload.
    director.sync_quiescent_context(&rng, &actors).unwrap();
    let checkpoint = DirectorCheckpoint::new(director.clone(), rng.clone(), &actors).unwrap();
    let restored: DirectorCheckpoint =
        serde_json::from_str(&serde_json::to_string(&checkpoint).unwrap()).unwrap();
    assert_eq!(restored.validate(), Ok(()));
    restored.validate_against(&rng, &actors).unwrap();

    // Restore the saved world by destructuring with into_parts_with_actors, never by
    // calling Director::start_normal_act_i again (which would also reject nonfresh RNG).
    let mut rng_clone = rng.clone();
    assert!(matches!(
        Director::start_normal_act_i(&content, &mut rng_clone, hero),
        Err(DirectorError::PreexistingGameplayDraws { .. })
    ));
    let (mut resumed, mut resumed_rng, resumed_actors) = restored.into_parts_with_actors();
    assert_eq!(resumed.ticks(), 1);
    assert_eq!(resumed.run_seed(), seed);
    assert_eq!(resumed.scenery().len(), 10);
    assert_eq!(resumed_actors, actors);
    // Health, animation clocks, cooldown and chill are all preserved exactly.
    assert_eq!(resumed_actors[0].health(), actors[0].health());
    assert_eq!(
        resumed_actors[0].health().current(),
        actors[0].health().max() - 3
    );
    assert_eq!(
        resumed_actors[0].chilled_for_units(),
        actors[0].chilled_for_units()
    );
    assert!(resumed_actors[0].chilled_for_units() > 0);
    assert_eq!(
        resumed_actors[zombie_index].mode(),
        actors[zombie_index].mode()
    );
    assert!(resumed_actors[zombie_index].mode().attack().is_some());
    assert_eq!(
        resumed_actors[zombie_index].action_clock_units(),
        actors[zombie_index].action_clock_units()
    );
    assert_eq!(
        resumed_actors[zombie_index].cooldown_units(),
        actors[zombie_index].cooldown_units()
    );
    assert_eq!(resumed_actors, actors);

    // The continued director tick matches an uninterrupted control world with the same
    // restored RNG and authoritative actors; no reconstruction/reroll occurs.
    let mut control = director;
    let mut control_rng = rng;
    let resumed_outcome = resumed
        .step(
            DirectorInput {
                hero_position: hero,
            },
            &mut resumed_rng,
        )
        .unwrap();
    let control_outcome = control
        .step(
            DirectorInput {
                hero_position: hero,
            },
            &mut control_rng,
        )
        .unwrap();
    assert_eq!(resumed_outcome, control_outcome);
    assert_eq!(resumed_outcome.tick, 2);
    assert_eq!(resumed_rng, control_rng);
    assert_eq!(
        resumed_actors, actors,
        "director phase leaves actor state to the world"
    );
}

#[test]
fn pack_structure_leader_follower_anchor_party_and_liveness_tampering_rejected() {
    let (director, rng, actors) = tick_one_parts(0x1234_5678);
    assert_eq!(actors.len(), 5); // Fallen1 pack: leader id1 + 3 followers ids2..4; Zombie id5
    let checkpoint = DirectorCheckpoint::new(director.clone(), rng.clone(), &actors).unwrap();
    let valid = serde_json::to_value(&checkpoint).unwrap();
    // Structural shape: anchors live once per pack frame (member-0 leader), never on actors.
    assert!(valid["director"]["packs"][0].get("anchor").is_some());
    assert!(valid["director"]["actors"][0].get("anchor").is_none());
    assert!(valid["director"]["actors"][0].get("pack_anchor").is_none());

    let assert_rejected = |label: &str, value: Value| {
        let result: Result<DirectorCheckpoint, _> = serde_json::from_value(value);
        assert!(
            result.is_err(),
            "tampered checkpoint must be rejected: {label}"
        );
    };
    let assert_rejected_director = |label: &str, value: Value| {
        let result: Result<Director, _> = serde_json::from_value(value);
        assert!(
            result.is_err(),
            "tampered director must be rejected: {label}"
        );
    };

    // Malicious example 3: Fallen pack leader member_index=1 while followers reference
    // nonexistent member 0 (Fallen1 group is 1, so index 1 is out of range too).
    let mut v = valid.clone();
    v["director"]["actors"][0]["member_index"] = json!(1);
    assert_rejected("leader member_index 1 with followers at 0", v.clone());
    assert_rejected_director("leader member_index 1", v["director"].clone());
    // All Fallen records moved to member 1 still leaves no member-0 anchor/leader.
    let mut v = valid.clone();
    for index in 0..4 {
        v["director"]["actors"][index]["member_index"] = json!(1);
    }
    assert_rejected("pack with only member_index 1", v);

    // Leader anchor existence: pack frame missing anchor or with an invalid anchor is
    // rejected; adding a per-actor pack_anchor field (only-member-0 style DTO drift) is
    // rejected by strict unknown-field policy on both leader and followers.
    let mut v = valid.clone();
    v["director"]["packs"][0]
        .as_object_mut()
        .unwrap()
        .remove("anchor");
    assert_rejected("missing pack anchor", v);
    let mut v = valid.clone();
    v["director"]["packs"][0]["anchor"]["x"] = json!(0x7FFF_FFFF);
    assert_rejected("pack anchor outside world bound", v);
    let mut v = valid.clone();
    v["director"]["actors"][0]["pack_anchor"] = json!({"x": 0, "y": 0});
    assert_rejected("anchor field added to leader actor", v);
    let mut v = valid.clone();
    v["director"]["actors"][1]["pack_anchor"] = json!({"x": 0, "y": 0});
    assert_rejected("anchor field added to follower actor", v);
    // Removing the first (member-0) leader record and matching actor IS valid (leader
    // died and was controlled-removed): pack frame survives with followers and the
    // independent removed-MonsterId ledger records id 1 (no ID reuse).
    let mut v = valid.clone();
    v["director"]["actors"].as_array_mut().unwrap().remove(0);
    v["actors"].as_array_mut().unwrap().remove(0);
    v["director"]["monster_removed"] = json!([{"start": 1, "end": 1}]);
    assert!(serde_json::from_value::<DirectorCheckpoint>(v.clone()).is_ok());
    assert!(serde_json::from_value::<Director>(v["director"].clone()).is_ok());
    // Even with role swap between ids 1 and 2 it must be rejected.
    let mut v = valid.clone();
    v["director"]["actors"].as_array_mut().unwrap().remove(0);
    v["actors"].as_array_mut().unwrap().remove(0);
    assert!(serde_json::from_value::<DirectorCheckpoint>(v).is_err());

    // Party index/count bounds: follower party_index == party_size; duplicate follower
    // index; party_size tamper below a follower index; non-Fallen follower forbidden.
    let mut v = valid.clone();
    v["director"]["actors"][1]["party_index"] = json!(3);
    assert_rejected("follower party_index == party_size", v);
    // Swapping leader/follower roles between ids 1 and 2 keeps unique memberships but
    // violates the canonical creation order ((member 0 leader) before follower party 0).
    let mut v = valid.clone();
    v["director"]["actors"][0]["party_index"] = json!(0);
    v["director"]["actors"][1]["party_index"] = Value::Null;
    assert_rejected("leader/follower role swap order", v);
    let mut v = valid.clone();
    v["director"]["actors"][2]["party_index"] = json!(0);
    assert_rejected("duplicate follower party_index", v);
    let mut v = valid.clone();
    v["director"]["packs"][0]["member_party_sizes"][0] = json!(2);
    assert_rejected("party_size 2 with follower index 2", v);
    let mut v = valid.clone();
    v["director"]["packs"][0]["member_party_sizes"][0] = json!(1);
    assert_rejected("party_size 1 violates source [2,3]", v);
    let mut v = valid.clone();
    v["director"]["packs"][0]["member_party_sizes"] = json!([3, 0]);
    assert_rejected("Fallen1 group size 2 violates FIELD_LONE [1,1]", v);
    let mut v = valid.clone();
    v["director"]["packs"][1]["member_party_sizes"][0] = json!(2);
    assert_rejected("Zombie1 party non-zero", v);
    let mut v = valid.clone();
    v["director"]["actors"][4]["member_index"] = json!(1);
    assert_rejected("Zombie1 member_index 1 in group 1", v);
    let mut v = valid.clone();
    v["director"]["actors"][1]["pool_kind"] = json!("zombie1");
    assert_rejected("follower wrong kind", v);
    let mut v = valid.clone();
    v["director"]["actors"][0]["source_leader"] = json!(1);
    assert_rejected("source_leader must be null for field packs", v);
    let mut v = valid.clone();
    v["director"]["actors"][0]["spawned_tick"] = json!(2);
    assert_rejected("actor spawn tick beyond director ticks", v);
    // Pack frame spawned_tick must match actor tick.
    let mut v = valid.clone();
    v["director"]["packs"][0]["spawned_tick"] = json!(2);
    assert_rejected("pack frame tick mismatch", v);

    // Monotonic pack metadata: reordering pack frames/actors and duplicate pack ids.
    let mut v = valid.clone();
    v["director"]["packs"].as_array_mut().unwrap().swap(0, 1);
    assert_rejected("pack frames unsorted", v);
    let mut v = valid.clone();
    v["director"]["packs"][1]["pack_id"] = json!(1);
    assert_rejected("duplicate pack id", v);
    let mut v = valid.clone();
    v["director"]["packs"][0]["pack_id"] = json!(3);
    assert_rejected("pack id at high-water", v);
    let mut v = valid.clone();
    v["director"]["actors"][4]["pack_id"] = json!(1);
    // Zombie actor moved into Fallen pack: kind/tick/member structure mismatch.
    assert_rejected("actor pack interleave/kind mismatch", v);
    let mut v = valid.clone();
    v["director"]["actors"].as_array_mut().unwrap().swap(1, 2);

    // Liveness in serialized snapshots: a dead MonsterActor in the actor snapshot is
    // rejected even if positions match.
    let mut dead_actor = actors.clone();
    let dmg = dead_actor[1].health().max();
    dead_actor[1].apply_ordinary_damage(dmg).unwrap();
    let mut v = valid.clone();
    v["actors"] = serde_json::to_value(&dead_actor).unwrap();
    assert_rejected("dead actor in checkpoint snapshot", v);
    // MonsterActor snapshot unknown field rejected by strict actor deserialization.
    let mut v = valid.clone();
    v["actors"][0]["extra"] = json!(true);
    assert_rejected("unknown field in actor snapshot", v);

    // Scenery structural tampers (schema 3 persistent records + ledgers).
    let mut v = valid.clone();
    v["director"]["scenery"][0]["scenery_id"] = json!(0);
    assert_rejected("scenery id zero", v);
    let mut v = valid.clone();
    v["director"]["scenery"].as_array_mut().unwrap().swap(0, 1);
    assert_rejected("scenery out of order", v);
    let mut v = valid.clone();
    let last_scenery = v["director"]["scenery"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()
        .clone();
    v["director"]["scenery"]
        .as_array_mut()
        .unwrap()
        .push(last_scenery);
    assert_rejected("scenery > PROPS cap", v);
    let mut v = valid.clone();
    v["director"]["scenery"][0]["origin"] = json!("place_props");
    assert_rejected("initial id with place origin", v);
    let mut v = valid.clone();
    v["director"]["scenery"][0]["spawned_tick"] = json!(1);
    assert_rejected("initial scenery tick", v);
    let mut v = valid.clone();
    v["director"]["scenery"][5]["origin"] = json!("initial");
    assert_rejected("place id with initial origin", v);
    let mut v = valid.clone();
    v["director"]["scenery"][5]["spawned_tick"] = json!(0);
    assert_rejected("place scenery tick zero", v);
    let mut v = valid.clone();
    v["director"]["scenery"][5]["radius_raw"] = json!(12_345);
    assert_rejected("place scenery radius out of range", v);
    let mut v = valid.clone();
    v["director"]["scenery"][0]["radius_raw"] = json!(PLACE_PROP_RADIUS_MIN_RAW);
    assert_rejected("initial scenery radius out of range", v);
    let mut v = valid.clone();
    v["director"]["next_scenery_id"] = json!(6);
    assert_rejected("next_scenery_id below allocated ids", v);
    let mut v = valid.clone();
    v["director"]["next_scenery_id"] = json!(u64::from(u32::MAX) + 2);
    assert_rejected("next_scenery_id past 2^32", v);
    let mut v = valid.clone();
    v["director"]["scenery"][0]["extra"] = json!(1);
    assert_rejected("unknown scenery field", v);

    // Removing valid first leader/actor and frame mismatch: prune requirement means a
    // frame with no live actor must be absent.
    let mut v = valid.clone();
    v["director"]["actors"] = json!([]);
    v["actors"] = json!([]);
    assert_rejected("pack frames with no live actors", v);
}

#[test]
fn checkpoint_serde_rejects_unknown_schema_fields_and_tampering() {
    let (valid, _director, _rng, _actors) = tick_one_checkpoint_value();
    assert_eq!(valid["schema_version"], json!(DIRECTOR_CHECKPOINT_SCHEMA));
    assert_eq!(valid["director"]["schema"], json!(DIRECTOR_SCHEMA_VERSION));
    let roundtrip: DirectorCheckpoint = serde_json::from_value(valid.clone()).unwrap();
    assert_eq!(roundtrip.validate(), Ok(()));

    let assert_rejected = |label: &str, value: Value| {
        let result: Result<DirectorCheckpoint, _> = serde_json::from_value(value);
        assert!(
            result.is_err(),
            "tampered checkpoint must be rejected: {label}"
        );
    };

    // Unknown and missing fields at each object level.
    let mut v = valid.clone();
    v["extra"] = json!(1);
    assert_rejected("unknown checkpoint field", v);
    let mut v = valid.clone();
    v["director"]["extra"] = json!(1);
    assert_rejected("unknown director field", v);
    let mut v = valid.clone();
    v["director"]["actors"][0]["extra"] = json!(1);
    assert_rejected("unknown actor field", v);
    let mut v = valid.clone();
    v["director"]["packs"][0]["extra"] = json!(1);
    assert_rejected("unknown pack frame field", v);
    let mut v = valid.clone();
    v.as_object_mut().unwrap().remove("rng");
    assert_rejected("missing rng field", v);
    let mut v = valid.clone();
    v.as_object_mut().unwrap().remove("actors");
    assert_rejected("missing authoritative actors field", v);
    let mut v = valid.clone();
    v["director"].as_object_mut().unwrap().remove("scenery");
    assert_rejected("missing scenery field", v);
    let mut v = valid.clone();
    v["director"]["rng_binding"]
        .as_object_mut()
        .unwrap()
        .remove("draws");
    assert_rejected("missing rng binding field", v);
    let mut v = valid.clone();
    v["director"].as_object_mut().unwrap().remove("content");
    assert_rejected("missing content binding field", v);
    for field in [
        "monster_allocated",
        "pack_allocated",
        "scenery_allocated",
        "monster_removed",
        "pack_removed",
        "scenery_removed",
    ] {
        let mut v = valid.clone();
        v["director"].as_object_mut().unwrap().remove(field);
        assert_rejected("missing allocation ledger field", v);
    }
    let mut v = valid.clone();
    v["director"]["monster_removed"] = json!([{"start": 1, "end": 1, "extra": 0}]);
    assert_rejected("unknown removed-range field", v);
    let mut v = valid.clone();
    v["director"]
        .as_object_mut()
        .unwrap()
        .remove("step_history");
    assert_rejected("missing step history field", v);
    let mut v = valid.clone();
    v["director"]
        .as_object_mut()
        .unwrap()
        .remove("initial_hero_position");
    assert_rejected("missing initial hero position field", v);
    let mut v = valid.clone();
    v["director"]["step_history"][0]["extra"] = json!(1);
    assert_rejected("unknown step history field", v);
    let mut v = valid.clone();
    v["director"]["step_history"] = json!([]);
    assert_rejected("empty step history at tick 1", v);
    let mut v = valid.clone();
    v["director"]["step_history"][0]["tick"] = json!(2);
    assert_rejected("step history tick mismatch", v);
    let mut v = valid.clone();
    v["director"]["step_history"][0]["start_draws"] = json!(21);
    assert_rejected("tick-1 must start at 20 draws", v);
    let mut v = valid.clone();
    v["director"]["step_history"][0]["end_draws"] = json!(67);
    assert_rejected("step history end draws tamper", v);
    let mut v = valid.clone();
    v["director"]["step_history"][0]["alive_before"] = json!(1);
    assert_rejected("step history alive_before tamper", v);
    let mut v = valid.clone();
    v["director"]["step_history"][0]["scenery_live_before"] = json!(4);
    assert_rejected("step history scenery_live_before tamper", v);
    let mut v = valid.clone();
    v["director"]["step_history"][0]["monster_allocated"] = json!(4);
    assert_rejected("step history cumulative monster tamper", v);
    let mut v = valid.clone();
    v["director"]["step_history"][0]["pack_allocated"] = json!(1);
    assert_rejected("step history cumulative pack tamper", v);
    let mut v = valid.clone();
    v["director"]["step_history"][0]["scenery_allocated"] = json!(9);
    assert_rejected("step history cumulative scenery tamper", v);
    let mut v = valid.clone();
    v["director"]["step_history"][0]["owed"] = json!(1);
    assert_rejected("step history owed tamper", v);
    let mut v = valid.clone();
    v["director"]["step_history"][0]["ranged_held"] = json!(false);
    // ranged_held is true in the seed 0x12345678 tick-1 golden (held picks occurred).
    assert_rejected("step history held tamper", v);
    let mut v = valid.clone();
    v["director"]["step_history"][0]["hero_position"]["x"] = json!(
        v["director"]["step_history"][0]["hero_position"]["x"]
            .as_i64()
            .unwrap()
            + 1
    );
    assert_rejected("step history hero position tamper", v);
    let mut v = valid.clone();
    v["director"]["batch_timer_ticks"] = json!(29);
    assert_rejected("timer cadence tamper", v);

    // Schema, act, generation, tick/phase, event cursor, timers, counters and bounds.
    let mut v = valid.clone();
    v["schema_version"] = json!(1);
    assert_rejected("checkpoint schema 1", v);
    let mut v = valid.clone();
    v["director"]["schema"] = json!(1);
    assert_rejected("director schema 1", v);
    let mut v = valid.clone();
    v["schema_version"] = json!(2);
    assert_rejected("stale checkpoint schema 2", v);
    let mut v = valid.clone();
    v["director"]["schema"] = json!(2);
    assert_rejected("stale director schema 2", v);
    let mut v = valid.clone();
    v["schema_version"] = json!(3);
    assert_rejected("stale checkpoint schema 3", v);
    let mut v = valid.clone();
    v["director"]["schema"] = json!(3);
    assert_rejected("stale director schema 3", v);
    let mut v = valid.clone();
    v["director"]["act_index"] = json!(1);
    assert_rejected("act index", v);
    let mut v = valid.clone();
    v["director"]["act_stream"] = json!(0);
    assert_rejected("act stream", v);
    let mut v = valid.clone();
    v["director"]["generation"] = json!(0);
    assert_rejected("generation", v);
    let mut v = valid.clone();
    v["director"]["ticks"] = json!(LAST_SUPPORTED_TICK + 1);
    assert_rejected("ticks past supported", v);
    let mut v = valid.clone();
    v["director"]["phase"] = json!("cold_plains");
    assert_rejected("phase mismatch", v);
    let mut v = valid.clone();
    v["director"]["next_event_index"] = json!(1);
    assert_rejected("event cursor advanced", v);
    let mut v = valid.clone();
    v["director"]["batch_timer_ticks"] = json!(31);
    assert_rejected("batch timer", v);
    let mut v = valid.clone();
    v["director"]["prop_timer_ticks"] = json!(31);
    assert_rejected("prop timer", v);
    let mut v = valid.clone();
    v["director"]["next_monster_id"] = json!(0);
    assert_rejected("next_monster_id zero", v);
    let mut v = valid.clone();
    v["director"]["next_monster_id"] = json!(u64::from(u32::MAX) + 2);
    assert_rejected("next_monster_id past 2^32", v);
    let mut v = valid.clone();
    v["director"]["next_monster_id"] = json!(5);
    assert_rejected("next_monster_id at live actor", v);
    let mut v = valid.clone();
    v["director"]["next_pack_id"] = json!(0);
    assert_rejected("next_pack_id zero", v);
    let mut v = valid.clone();
    v["director"]["next_pack_id"] = json!(2);
    assert_rejected("next_pack_id at live pack", v);
    let mut v = valid.clone();
    v["director"]["owed"] = json!(MAX_OWED + 1);
    assert_rejected("owed bound", v);
    let mut v = valid.clone();
    v["director"]["ranged_held"] = json!("yes");
    assert_rejected("wrong primitive type", v);
    let mut v = valid.clone();
    v["director"]["rng_binding"]["gameplay_seed"] = json!(123);
    assert_rejected("rng binding gameplay seed mismatch", v);
    let mut v = valid.clone();
    v["director"]["rng_binding"]["act_began"] = json!(2);
    assert_rejected("rng binding act_began", v);
    let mut v = valid.clone();
    v["director"]["rng_binding"]["draws"] = json!(69);
    assert_rejected("rng binding draws mismatch", v);
    let mut v = valid.clone();
    v["director"]["rng_binding"]["draws"] = json!(MAX_SAFE_INTEGER);
    assert_rejected("rng binding draws past total bound", v);
    let mut v = valid.clone();
    v["rng"]["gameplay"]["seed"] = json!(0x1234_5679);
    assert_rejected("rng gameplay seed tamper", v);
    let mut v = valid.clone();
    v["rng"]["gameplay"]["draws"] = json!(MAX_SAFE_INTEGER + 1);
    assert_rejected("rng draws past safe integer", v);
    let mut v = valid.clone();
    v["rng"]["item_ids"]["seed"] = json!(1);
    assert_rejected("item stream seed tamper", v);

    // Actor identity/order/kind/membership invariants.
    let mut v = valid.clone();
    v["director"]["actors"][0]["monster_id"] = json!(0);
    assert_rejected("actor id zero", v);
    let mut v = valid.clone();
    v["director"]["actors"][0]["monster_id"] = json!(2);
    assert_rejected("duplicate actor id", v);
    let mut v = valid.clone();
    v["director"]["actors"][0]["monster_id"] = json!(5);
    assert_rejected("actor id at high-water", v);
    let mut v = valid.clone();
    v["director"]["actors"][0]["pool_kind"] = json!("quillrat1");
    assert_rejected("unsupported actor kind", v);
    let mut v = valid.clone();
    v["director"]["actors"][0]["pack_id"] = json!(0);
    assert_rejected("actor pack id zero", v);
    let mut v = valid.clone();
    v["director"]["actors"][0]["pack_id"] = json!(3);
    assert_rejected("actor pack id at high-water", v);
    let mut v = valid.clone();
    v["director"]["actors"][0]["spawned_tick"] = json!(0);
    assert_rejected("actor spawn tick zero", v);
    let mut v = valid.clone();
    v["director"]["actors"][0]["member_index"] = json!(16);
    assert_rejected("member index bound", v);
    let mut v = valid.clone();
    v["director"]["actors"][1]["party_index"] = json!(16);
    assert_rejected("party index bound", v);
    // Actor record order: swapping records makes ids unsorted and cross-context fails.
    let mut v = valid.clone();
    v["director"]["actors"].as_array_mut().unwrap().swap(0, 1);
    assert_rejected("actor records unsorted", v);

    // A direct Director deserialize applies the same local validation.
    let director_value = valid["director"].clone();
    assert!(serde_json::from_value::<Director>(director_value.clone()).is_ok());
    let mut tampered_director = director_value;
    tampered_director["next_monster_id"] = json!(0);
    assert!(serde_json::from_value::<Director>(tampered_director).is_err());
}

fn tick_one_checkpoint_value() -> (Value, Director, RngStreams, Vec<MonsterActor>) {
    let (director, rng, actors) = tick_one_parts(0x1234_5678);
    let checkpoint = DirectorCheckpoint::new(director.clone(), rng.clone(), &actors).unwrap();
    let value = serde_json::to_value(&checkpoint).unwrap();
    (value, director, rng, actors)
}

#[test]
fn step_rollback_on_rng_boundary_identity_exhaustion_and_geometry() {
    let hero = zero();
    let content = content();
    // Tick 2 after clearing the field consumes draws: hold the gameplay stream at MAX
    // draws so the next needed draw fails; rollback must restore director and RNG. Binding
    // is synchronized first (unchanged state/draws is a valid exact context).
    let (director, rng, mut actors) = tick_one_parts(0x1234_5678);
    let mut director = director;
    remove_all_context(&mut director, &mut actors);
    director.sync_quiescent_context(&rng, &actors).unwrap();
    let checkpoint = DirectorCheckpoint::new(director.clone(), rng.clone(), &actors).unwrap();
    let value = serde_json::to_value(&checkpoint).unwrap();

    let mut v = value.clone();
    v["rng"]["gameplay"]["draws"] = json!(MAX_SAFE_INTEGER);
    v["director"]["rng_binding"]["draws"] = json!(MAX_SAFE_INTEGER);
    // Construction-base replay bound rejects this at checkpoint load (exported) — the
    // in-memory step boundary is exercised directly below via a fresh synced director.
    assert!(serde_json::from_value::<DirectorCheckpoint>(v).is_err());

    // Tick-0 fresh binding is pinned to exactly 20 draws at the act-begin state, so a
    // tampered fresh Director with preexisting gameplay draws is rejected typed (this is
    // the rewind barrier for a tick-0 downgrade). A huge draw count also exceeds the
    // bounded total-draw window.
    let (fresh_director, fresh_rng, _) = fresh(0x1234_5678, hero);
    let mut director_value = serde_json::to_value(&fresh_director).unwrap();
    director_value["rng_binding"]["draws"] = json!(MAX_SAFE_INTEGER - 1);
    director_value["rng_binding"]["state"] = json!(0x1234_5678u32);
    assert!(serde_json::from_value::<Director>(director_value).is_err());
    assert_eq!(fresh_rng.snapshot(StreamId::Gameplay).draws, 20);
    // Step itself rejects an RNG whose lineage is not a bounded successor of the bound
    // snapshot, leaving both sides untouched (RNG CounterOutOfBounds is unreachable for
    // any audited state because draws are bounded well below MAX_SAFE_INTEGER).
    let (director1, rng1, _) = tick_one_parts(0x1234_5678);
    let mut d = director1.clone();
    let r1_before = rng1.clone();
    let mut huge_value = serde_json::to_value(&rng1).unwrap();
    huge_value["gameplay"]["draws"] = json!(MAX_SAFE_INTEGER);
    let mut huge_rng: RngStreams = serde_json::from_value(huge_value).unwrap();
    let huge_before = huge_rng.clone();
    assert_eq!(
        d.step(
            DirectorInput {
                hero_position: hero
            },
            &mut huge_rng
        ),
        Err(DirectorError::RngFingerprintDeltaTooLarge {
            delta: MAX_SAFE_INTEGER - rng1.snapshot(StreamId::Gameplay).draws
        })
    );
    assert_eq!(d, director1);
    assert_eq!(huge_rng, huge_before);
    assert_eq!(rng1, r1_before);

    // Geometry overflow with an accepted pack anchor overflows and rolls back staged
    // draws from a normal synced director.
    let mut d = director.clone();
    let mut r = rng.clone();
    let d_before = d.clone();
    let r_before = r.clone();
    let at_bound = WorldPoint::from_raw(0x7FFE_0000, 0x7FFE_0000).unwrap();
    let err = d
        .step(
            DirectorInput {
                hero_position: at_bound,
            },
            &mut r,
        )
        .unwrap_err();
    assert!(matches!(err, DirectorError::Geometry(_)), "got {err:?}");
    assert_eq!(d, d_before);
    assert_eq!(r, r_before);
    assert_eq!(r.snapshot(StreamId::Gameplay).draws, 68);

    // Unsupported ranged pick after 30 s rolls back completely (seed 0 clear at tick 900).
    let (mut d, mut r, _) = fresh(0, hero);
    for _ in 1..=899 {
        d.step(
            DirectorInput {
                hero_position: hero,
            },
            &mut r,
        )
        .unwrap();
    }
    remove_all_context(&mut d, &mut actors);
    let d_before = d.clone();
    let r_before = r.clone();
    assert_eq!(
        d.step(
            DirectorInput {
                hero_position: hero
            },
            &mut r
        ),
        Err(DirectorError::Unsupported(
            UnsupportedEncounter::PoolMonster {
                at_tick: 900,
                kind: EarlyMonsterKind::QuillRat1,
            }
        ))
    );
    assert_eq!(d, d_before);
    assert_eq!(r, r_before);

    // Event boundary tick 1650 rolls back too (seed 0xdeadbeef stays quiet).
    let (mut d, mut r, _) = fresh(0xdead_beef, hero);
    let mut d_actors = Vec::new();
    for _ in 1..=LAST_SUPPORTED_TICK {
        let outcome = d
            .step(
                DirectorInput {
                    hero_position: hero,
                },
                &mut r,
            )
            .unwrap();
        actors_from_spawns(&mut d_actors, &outcome.spawns, &content);
    }
    let d_before = d.clone();
    let r_before = r.clone();
    assert_eq!(
        d.step(
            DirectorInput {
                hero_position: hero
            },
            &mut r
        ),
        Err(DirectorError::Unsupported(
            UnsupportedEncounter::ScheduledEvent {
                at_tick: 1650,
                event: ACT_ONE_EVENTS[0],
            }
        ))
    );
    assert_eq!(d, d_before);
    assert_eq!(r, r_before);

    // Exhaustion paths use a tick-2 checkpoint (tick-1 checkpoints must match the exact
    // deterministic first-tick allocation replay, so their histories cannot be inflated).
    let (mut d0, mut r0, _) = fresh(0x1234_5678, hero);
    let mut tick12_actors = Vec::new();
    for _ in 0..2 {
        let outcome = d0
            .step(
                DirectorInput {
                    hero_position: hero,
                },
                &mut r0,
            )
            .unwrap();
        actors_from_spawns(&mut tick12_actors, &outcome.spawns, &content);
    }
    d0.sync_quiescent_context(&r0, &tick12_actors).unwrap();
    let ckpt = DirectorCheckpoint::new(d0.clone(), r0.clone(), &tick12_actors).unwrap();
    assert_eq!(d0.ticks(), 2);
    assert_eq!(tick12_actors.len(), 9);
    assert_eq!(d0.packs().len(), 3);

    // MonsterId exhaustion: high-water at u32::MAX allows one final id then fails; the
    // whole multi-pack step rolls back (no partial id/state/RNG commit).
    let mut v = serde_json::to_value(&ckpt).unwrap();
    v["director"]["next_monster_id"] = json!(u64::from(u32::MAX));
    v["director"]["monster_allocated"] = json!(u64::from(u32::MAX) - 1);
    // Live ids 1..=9 cover the start; removed range covers 10..=(2^32-2).
    v["director"]["monster_removed"] = json!([{"start": 10, "end": u64::from(u32::MAX) - 1}]);
    let restored: DirectorCheckpoint = serde_json::from_value(v).unwrap();
    let (mut d, mut r, mut actors) = restored.into_parts_with_actors();
    remove_all_context(&mut d, &mut actors);
    d.sync_quiescent_context(&r, &actors).unwrap();
    let d_before = d.clone();
    let r_before = r.clone();
    assert_eq!(
        d.step(
            DirectorInput {
                hero_position: hero
            },
            &mut r
        ),
        Err(DirectorError::MonsterIdentityExhausted)
    );
    assert_eq!(d, d_before);
    assert_eq!(r, r_before);

    // PackId exhaustion at 2^32 fails before any monster allocation, rolled back.
    let mut v = serde_json::to_value(&ckpt).unwrap();
    v["director"]["next_pack_id"] = json!(u64::from(u32::MAX) + 1);
    v["director"]["pack_allocated"] = json!(u64::from(u32::MAX));
    v["director"]["pack_removed"] = json!([{"start": 4, "end": u64::from(u32::MAX)}]);
    let restored: DirectorCheckpoint = serde_json::from_value(v).unwrap();
    let (mut d, mut r, mut actors) = restored.into_parts_with_actors();
    remove_all_context(&mut d, &mut actors);
    d.sync_quiescent_context(&r, &actors).unwrap();
    let d_before = d.clone();
    let r_before = r.clone();
    assert_eq!(
        d.step(
            DirectorInput {
                hero_position: hero
            },
            &mut r
        ),
        Err(DirectorError::PackIdentityExhausted)
    );
    assert_eq!(d, d_before);
    assert_eq!(r, r_before);

    // SceneryId exhaustion at 2^32 with a missing prop needed on tick 31 rolls back.
    let mut v = serde_json::to_value(&ckpt).unwrap();
    v["director"]["next_scenery_id"] = json!(u64::from(u32::MAX));
    v["director"]["scenery_allocated"] = json!(u64::from(u32::MAX) - 1);
    v["director"]["scenery_removed"] = json!([{"start": 11, "end": u64::from(u32::MAX) - 1}]);
    let restored: DirectorCheckpoint = serde_json::from_value(v).unwrap();
    let (mut d, mut r, mut actors) = restored.into_parts_with_actors();
    // Remove two placed props so tick 31 needs two allocations: the first succeeds with
    // id u32::MAX (next becomes 2^32), the second fails typed and the whole tick rolls back.
    d.remove_scenery(SceneryId::new(7)).unwrap();
    d.remove_scenery(SceneryId::new(8)).unwrap();
    // Advance ticks 3..=30 (tick 3 tops the field up; later ticks are quiet).
    for _ in 3..=30 {
        let outcome = d
            .step(
                DirectorInput {
                    hero_position: hero,
                },
                &mut r,
            )
            .unwrap();
        actors_from_spawns(&mut actors, &outcome.spawns, &content);
    }
    let d_before = d.clone();
    let r_before = r.clone();
    assert_eq!(
        d.step(
            DirectorInput {
                hero_position: hero
            },
            &mut r
        ),
        Err(DirectorError::SceneryIdentityExhausted)
    );
    assert_eq!(d, d_before);
    assert_eq!(r, r_before);
}

// ---------------------------------------------------------------------------
// Deep-review findings: tick-0 scenery completeness, independent allocation
// ledgers, and pinned content binding for authoritative MonsterActors.
// ---------------------------------------------------------------------------

fn valid_tick_one_value(seed: u32) -> (Value, Director, RngStreams, Vec<MonsterActor>) {
    let (director, rng, actors) = tick_one_parts(seed);
    let checkpoint = DirectorCheckpoint::new(director.clone(), rng.clone(), &actors).unwrap();
    let value = serde_json::to_value(&checkpoint).unwrap();
    (value, director, rng, actors)
}

#[test]
fn finding1_tick_zero_scenery_must_be_complete_and_resume_matches_golden() {
    let seed = 0x1234_5678u32;
    let hero = zero();
    let content = content();
    let (mut ref_director, mut ref_rng, ref_scenery) = fresh(seed, hero);
    let ref_outcome = ref_director
        .step(
            DirectorInput {
                hero_position: hero,
            },
            &mut ref_rng,
        )
        .unwrap();

    let (director, rng, _) = fresh(seed, hero);
    let checkpoint = DirectorCheckpoint::new(director.clone(), rng.clone(), &[]).unwrap();
    let valid = serde_json::to_value(&checkpoint).unwrap();
    assert_eq!(valid["director"]["scenery"].as_array().unwrap().len(), 5);
    assert_eq!(valid["director"]["scenery_allocated"], json!(5));
    assert_eq!(valid["director"]["next_scenery_id"], json!(6));
    assert_eq!(valid["director"]["scenery_removed"], json!([]));
    assert_eq!(valid["director"]["monster_allocated"], json!(0));
    assert_eq!(valid["director"]["pack_allocated"], json!(0));

    let assert_rejected = |label: &str, value: Value| {
        let result: Result<DirectorCheckpoint, _> = serde_json::from_value(value.clone());
        assert!(result.is_err(), "tick-0 tamper must be rejected: {label}");
        let direct: Result<Director, _> = serde_json::from_value(value["director"].clone());
        assert!(
            direct.is_err(),
            "tick-0 director tamper must be rejected: {label}"
        );
    };

    // Repro: empty initial-five array (previously accepted; tick1 then placed 10 props
    // ids 6..15 with 88 draws instead of ids 6..10 with 68).
    let mut v = valid.clone();
    v["director"]["scenery"] = json!([]);
    assert_rejected("empty tick-0 scenery", v);
    // Partial initial five (ids 3..=5 only).
    let mut v = valid.clone();
    let kept: Vec<Value> = v["director"]["scenery"]
        .as_array()
        .unwrap()
        .iter()
        .skip(2)
        .cloned()
        .collect();
    v["director"]["scenery"] = Value::Array(kept);
    assert_rejected("partial tick-0 scenery", v);
    // Explaining missing initial props with tombstones must still fail at tick 0.
    let mut v = valid.clone();
    v["director"]["scenery"] = json!([]);
    v["director"]["scenery_removed"] = json!([{"start": 1, "end": 5}]);
    assert_rejected("tick-0 tombstoned initial scenery", v);
    // Removing one initial record from the live list alone.
    let mut v = valid.clone();
    v["director"]["scenery"].as_array_mut().unwrap().remove(1);
    assert_rejected("four of five tick-0 scenery", v);
    // Tamper initial record fields inside their documented ranges: exact constructor
    // draw binding rejects kind, radius, angle, skill draw and inconsistent hero origin.
    let mut v = valid.clone();
    v["director"]["scenery"][0]["kind"] = json!(if ref_scenery[0].kind == SceneryKind::Barrel {
        "urn"
    } else {
        "barrel"
    });
    assert_rejected("initial kind mismatch", v);
    let mut v = valid.clone();
    v["director"]["scenery"][0]["radius_raw"] = json!(ref_scenery[0].radius_raw + 1);
    assert_rejected("initial radius mismatch", v);
    let mut v = valid.clone();
    let turn = u32::from(ref_scenery[0].angle_turn.raw());
    v["director"]["scenery"][0]["angle_turn"] = json!((turn + 1) % 65_536);
    assert_rejected("initial angle mismatch", v);
    let mut v = valid.clone();
    v["director"]["scenery"][0]["skill_cooldown_draw"] =
        json!(ref_scenery[0].skill_cooldown_draw.wrapping_add(1));
    assert_rejected("initial skill draw mismatch", v);
    let mut v = valid.clone();
    v["director"]["scenery"][1]["position"]["x"] = json!(
        v["director"]["scenery"][1]["position"]["x"]
            .as_i64()
            .unwrap()
            + 1
    );
    assert_rejected("initial position breaks shared hero origin", v);
    // Counters that omit initial props are rejected.
    let mut v = valid.clone();
    v["director"]["scenery_allocated"] = json!(4);
    v["director"]["next_scenery_id"] = json!(5 + 1);
    assert_rejected("initial allocation count truncated", v);

    // Valid tick-0 checkpoint roundtrips and resumes with exact golden tick-1: five new
    // props ids 6..=10, 68 total draws, state 0xc1ba5a6f, no duplicate ids 6..15 / 88.
    let restored: DirectorCheckpoint =
        serde_json::from_str(&serde_json::to_string(&checkpoint).unwrap()).unwrap();
    assert_eq!(restored.validate(), Ok(()));
    let (mut director, mut rng, empty_actors) = restored.into_parts_with_actors();
    assert!(empty_actors.is_empty());
    assert_eq!(director.scenery(), ref_scenery.as_slice());
    assert_eq!(director.scenery_allocated(), 5);
    assert_eq!(director.next_scenery_id(), 6);
    assert!(director.removed_scenery_ranges().is_empty());
    let outcome = director
        .step(
            DirectorInput {
                hero_position: hero,
            },
            &mut rng,
        )
        .unwrap();
    assert_eq!(outcome, ref_outcome);
    assert_eq!(outcome.spawns.len(), 5);
    assert_eq!(outcome.scenery.len(), 5);
    assert_eq!(
        outcome
            .scenery
            .iter()
            .map(|s| s.scenery_id.get())
            .collect::<Vec<_>>(),
        vec![6, 7, 8, 9, 10]
    );
    assert_eq!(outcome.spawns[0].monster_id, MonsterId::new(1));
    assert_eq!(rng.snapshot(StreamId::Gameplay).draws, 68);
    assert_eq!(rng.snapshot(StreamId::Gameplay).state, 0xc1ba_5a6f);
    assert_eq!(rng, ref_rng);
    assert_eq!(director.scenery_allocated(), 10);
    assert_eq!(director.next_scenery_id(), 11);
    // Tick-1 initial/placed props cannot be removed before tick 2.
    let before = director.clone();
    assert!(matches!(
        director.remove_scenery(SceneryId::new(2)),
        Err(DirectorError::InvalidState(_))
    ));
    assert_eq!(director, before);

    // Later tick: removing props cannot truncate totals or reuse ids via a lower next
    // counter or removed tombstone entries.
    let mut actors = Vec::new();
    actors_from_spawns(&mut actors, &outcome.spawns, &content);
    let second = director
        .step(
            DirectorInput {
                hero_position: hero,
            },
            &mut rng,
        )
        .unwrap();
    actors_from_spawns(&mut actors, &second.spawns, &content);
    assert_eq!(director.ticks(), 2);
    director.remove_scenery(SceneryId::new(2)).unwrap();
    director.remove_scenery(SceneryId::new(7)).unwrap();
    assert_eq!(director.scenery_allocated(), 10);
    assert_eq!(director.next_scenery_id(), 11);
    director.sync_quiescent_context(&rng, &actors).unwrap();
    let ckpt = DirectorCheckpoint::new(director.clone(), rng.clone(), &actors).unwrap();
    let valid_tick1 = serde_json::to_value(&ckpt).unwrap();
    assert_eq!(
        valid_tick1["director"]["scenery_removed"],
        json!([{"start": 2, "end": 2}, {"start": 7, "end": 7}])
    );
    let mut v = valid_tick1.clone();
    v["director"]["next_scenery_id"] = json!(10);
    v["director"]["scenery_allocated"] = json!(9);
    assert!(serde_json::from_value::<DirectorCheckpoint>(v).is_err());
    let mut v = valid_tick1.clone();
    v["director"]["scenery_removed"] = json!([]);
    assert!(serde_json::from_value::<DirectorCheckpoint>(v).is_err());
    let mut v = valid_tick1.clone();
    v["director"]["scenery_removed"] = json!([{"start": 2, "end": 2}]);
    assert!(serde_json::from_value::<DirectorCheckpoint>(v).is_err());
    // Tick-1 scenery allocations cannot be truncated below ten even if live placed
    // records and tombstones are dropped together.
    let mut v = valid_tick_one_value(0x1234_5678).0;
    v["director"]["scenery"] = json!(
        ref_scenery
            .iter()
            .map(|s| serde_json::to_value(s).unwrap())
            .collect::<Vec<_>>()
    );
    v["director"]["scenery_removed"] = json!([]);
    v["director"]["scenery_allocated"] = json!(5);
    v["director"]["next_scenery_id"] = json!(6);
    assert!(serde_json::from_value::<DirectorCheckpoint>(v).is_err());
}

#[test]
fn finding2_counters_and_tombstones_survive_pruning_and_reject_id_reuse() {
    let seed = 0x1234_5678u32;
    let hero = zero();
    let content = content();
    let (mut director, rng, _) = fresh(seed, hero);
    let mut rng = rng;
    let mut actors = Vec::new();
    for tick in 1..=2u64 {
        let outcome = director
            .step(
                DirectorInput {
                    hero_position: hero,
                },
                &mut rng,
            )
            .unwrap();
        actors_from_spawns(&mut actors, &outcome.spawns, &content);
        if tick == 1 {
            assert_eq!(outcome.spawns.len(), 5);
        }
    }
    assert_eq!(director.ticks(), 2);
    assert_eq!(director.monster_allocated(), 9);
    assert_eq!(director.pack_allocated(), 3);
    assert_eq!(director.scenery_allocated(), 10);
    assert_eq!(director.next_monster_id(), 10);
    assert_eq!(director.next_pack_id(), 4);
    assert_eq!(director.next_scenery_id(), 11);
    assert_eq!(rng.snapshot(StreamId::Gameplay).draws, 86);

    // Prop destruction is rejected at tick 1 (checked elsewhere), valid from tick 2. Remove
    // every live actor and every live prop at tick 2: live tables empty, cumulative totals/
    // next counters unchanged, tombstones record full provenance (reverse removal order).
    let all_actor_ids: Vec<MonsterId> = director.actors().iter().map(|a| a.monster_id).collect();
    for id in all_actor_ids.iter().rev() {
        director.remove_actor(*id).unwrap();
    }
    let all_scenery_ids: Vec<SceneryId> = director.scenery().iter().map(|s| s.scenery_id).collect();
    for id in all_scenery_ids.iter().rev() {
        director.remove_scenery(*id).unwrap();
    }
    assert!(director.actors().is_empty());
    assert!(director.packs().is_empty());
    assert!(director.scenery().is_empty());
    assert_eq!(director.monster_allocated(), 9);
    assert_eq!(director.pack_allocated(), 3);
    assert_eq!(director.scenery_allocated(), 10);
    assert_eq!(director.next_monster_id(), 10);
    assert_eq!(director.next_pack_id(), 4);
    assert_eq!(director.next_scenery_id(), 11);
    assert_eq!(director.removed_monster_ranges().len(), 1);
    assert_eq!(
        (
            director.removed_monster_ranges()[0].start,
            director.removed_monster_ranges()[0].end
        ),
        (1, 9)
    );
    assert_eq!(
        (
            director.removed_pack_ranges()[0].start,
            director.removed_pack_ranges()[0].end
        ),
        (1, 3)
    );
    assert_eq!(
        (
            director.removed_scenery_ranges()[0].start,
            director.removed_scenery_ranges()[0].end
        ),
        (1, 10)
    );
    actors.clear();
    director.sync_quiescent_context(&rng, &actors).unwrap();
    let pruned = DirectorCheckpoint::new(director.clone(), rng.clone(), &actors).unwrap();
    let pruned_value = serde_json::to_value(&pruned).unwrap();
    // Legitimate pruned-history checkpoint roundtrips (step history still audited).
    let restored: DirectorCheckpoint = serde_json::from_value(pruned_value.clone()).unwrap();
    assert_eq!(restored.validate(), Ok(()));

    let assert_rejected = |label: &str, value: Value| {
        let result: Result<DirectorCheckpoint, _> = serde_json::from_value(value);
        assert!(result.is_err(), "ledger tamper must be rejected: {label}");
    };

    // Repro: live entities removed, then next ids lowered to 1/1/6 => ID reuse previously.
    let mut v = pruned_value.clone();
    v["director"]["next_monster_id"] = json!(1);
    assert_rejected("lowered next_monster_id after pruning", v);
    let mut v = pruned_value.clone();
    v["director"]["next_pack_id"] = json!(1);
    assert_rejected("lowered next_pack_id after pruning", v);
    let mut v = pruned_value.clone();
    v["director"]["next_scenery_id"] = json!(6);
    assert_rejected("lowered next_scenery_id after pruning", v);
    // Counter must equal allocated + 1 even if both are lowered together while ranges
    // remain, and clearing history at tick 2 must fail audited replay.
    for (next_key, alloc_key, removed_key, expected) in [
        (
            "next_monster_id",
            "monster_allocated",
            "monster_removed",
            9u64,
        ),
        ("next_pack_id", "pack_allocated", "pack_removed", 3u64),
        (
            "next_scenery_id",
            "scenery_allocated",
            "scenery_removed",
            10u64,
        ),
    ] {
        let mut v = pruned_value.clone();
        v["director"][next_key] = json!(1);
        v["director"][alloc_key] = json!(0);
        v["director"][removed_key] = json!([]);
        assert_rejected("erased allocation history", v);

        let mut v = pruned_value.clone();
        v["director"][next_key] = json!(expected + 1);
        v["director"][alloc_key] = json!(expected);
        v["director"][removed_key] = json!([]);
        // Missing removed provenance: live empty + removed empty != allocated.
        assert_rejected("dropped tombstones with live empty", v);

        // Erase live/tombstones/counters/history together (rewind allocations to zero):
        // the audited step history still records the first/second-tick allocations.
        let mut v = pruned_value.clone();
        v["director"][next_key] = json!(1);
        v["director"][alloc_key] = json!(0);
        v["director"][removed_key] = json!([]);
        v["director"]["step_history"] = json!([]);
        assert_rejected("erased history plus counters", v);
    }
    // Explicit partial tombstones/duplicates/out-of-order/out-of-range/zero.
    let mut v = pruned_value.clone();
    v["director"]["monster_removed"] = json!([{"start": 1, "end": 7}]);
    assert_rejected("partial monster tombstones", v);
    let mut v = pruned_value.clone();
    v["director"]["monster_removed"] = json!([{"start": 1, "end": 5}, {"start": 5, "end": 9}]);
    assert_rejected("overlapping monster ranges", v);
    let mut v = pruned_value.clone();
    v["director"]["monster_removed"] = json!([{"start": 1, "end": 4}, {"start": 5, "end": 9}]);
    assert_rejected("adjacent unmerged monster ranges", v);
    let mut v = pruned_value.clone();
    v["director"]["monster_removed"] = json!([{"start": 5, "end": 9}, {"start": 1, "end": 4}]);
    assert_rejected("out-of-order monster ranges", v);
    let mut v = pruned_value.clone();
    v["director"]["monster_removed"] = json!([{"start": 0, "end": 9}]);
    assert_rejected("zero start monster range", v);
    let mut v = pruned_value.clone();
    v["director"]["monster_removed"] = json!([{"start": 1, "end": 10}]);
    assert_rejected("range past allocated", v);
    let mut v = pruned_value.clone();
    v["director"]["pack_removed"] = json!([{"start": 1, "end": 4}]);
    assert_rejected("pack range past allocated", v);
    let mut v = pruned_value.clone();
    v["director"]["pack_removed"] = json!([{"start": 1, "end": 1}, {"start": 2, "end": 3}]);
    assert_rejected("adjacent unmerged pack ranges", v);
    let mut v = pruned_value.clone();
    v["director"]["pack_removed"] = json!([{"start": 2, "end": 3}, {"start": 1, "end": 1}]);
    assert_rejected("out-of-order pack ranges", v);
    let mut v = pruned_value.clone();
    v["director"]["pack_removed"] = json!([{"start": 1, "end": 1}, {"start": 1, "end": 3}]);
    assert_rejected("duplicate pack ranges", v);
    let mut v = pruned_value.clone();
    v["director"]["scenery_removed"] = json!([{"start": 1, "end": 5}]);
    assert_rejected("partial scenery tombstones", v);
    let mut v = pruned_value.clone();
    v["director"]["scenery_removed"] = json!([{"start": 1, "end": 4}, {"start": 5, "end": 10}]);
    assert_rejected("adjacent unmerged scenery ranges", v);
    let mut v = pruned_value.clone();
    v["director"]["scenery_removed"] = json!([{"start": 6, "end": 10}, {"start": 1, "end": 5}]);
    assert_rejected("out-of-order scenery ranges", v);
    let mut v = pruned_value.clone();
    v["director"]["scenery_removed"] = json!([{"start": 1, "end": 10}, {"start": 1, "end": 10}]);
    assert_rejected("duplicate scenery ranges", v);
    let mut v = pruned_value.clone();
    v["director"]["scenery_removed"] = json!([{"start": 1, "end": 9}]);
    assert_rejected("scenery tombstones missing id 10", v);

    // Reloaded legitimate history continues at the preserved high-water: next spawn tick
    // allocates new ids >= 10 and packs >= 4, never reusing removed 1..9 / 1..3. Removed
    // scenery is replaced at tick 31 with ids >= 11.
    let (mut resumed, mut resumed_rng, mut resumed_actors) = restored.into_parts_with_actors();
    assert!(resumed_actors.is_empty());
    let mut next_ids = Vec::new();
    let mut next_packs = Vec::new();
    for tick in 3..=31u64 {
        let outcome = resumed
            .step(
                DirectorInput {
                    hero_position: hero,
                },
                &mut resumed_rng,
            )
            .unwrap();
        actors_from_spawns(&mut resumed_actors, &outcome.spawns, &content);
        for request in &outcome.spawns {
            next_ids.push(request.monster_id.get());
            next_packs.push(request.pack.pack_id.get());
        }
        if tick == 31 {
            assert_eq!(outcome.scenery.len(), 10);
            assert_eq!(
                outcome
                    .scenery
                    .iter()
                    .map(|s| s.scenery_id.get())
                    .collect::<Vec<_>>(),
                (11..=20).collect::<Vec<_>>()
            );
        } else {
            assert!(outcome.scenery.is_empty());
        }
    }
    assert!(!next_ids.is_empty());
    assert!(next_ids.iter().all(|id| *id >= 10), "{next_ids:?}");
    assert!(next_packs.iter().all(|id| *id >= 4), "{next_packs:?}");
    assert_eq!(resumed.monster_allocated(), resumed.next_monster_id() - 1);
    assert_eq!(resumed.pack_allocated(), resumed.next_pack_id() - 1);
    assert_eq!(resumed.scenery_allocated(), 20);
    assert_eq!(resumed.next_scenery_id(), 21);
    // The removed IDs 1..9 / 1..3 / 1..10 remain recorded in tombstones.
    assert!(
        resumed
            .removed_monster_ranges()
            .iter()
            .any(|r| r.start <= 1 && r.end >= 9)
    );
    assert!(
        resumed
            .removed_pack_ranges()
            .iter()
            .any(|r| r.start <= 1 && r.end >= 3)
    );
    assert!(
        resumed
            .removed_scenery_ranges()
            .iter()
            .any(|r| r.start <= 1 && r.end >= 10)
    );
}

#[test]
fn first_tick_allocation_provenance_matches_golden_seeds_including_zero_spawn() {
    // Seed 989 has all eight tick-1 picks held by the ranged cap (zero actors/packs):
    // zero allocation is valid and the replay must not require one. Other seeds cover
    // 5/8/10 first-tick actors. All tick-1 checkpoints must store and validate.
    for (seed, expected_monsters, expected_packs) in [
        (0x1234_5678u32, 5u64, 2u64),
        (0xdead_beef, 8, 2),
        (0, 10, 3),
        (5, 8, 3),
        (989, 0, 0),
    ] {
        let hero = zero();
        let content = content();
        let (mut director, mut rng, _) = fresh(seed, hero);
        let outcome = director
            .step(
                DirectorInput {
                    hero_position: hero,
                },
                &mut rng,
            )
            .unwrap();
        let mut actors = Vec::new();
        actors_from_spawns(&mut actors, &outcome.spawns, &content);
        assert_eq!(
            outcome.spawns.len() as u64,
            expected_monsters,
            "seed {seed} spawn count"
        );
        let mut packs_seen = std::collections::BTreeSet::new();
        for request in &outcome.spawns {
            packs_seen.insert(request.pack.pack_id);
        }
        assert_eq!(packs_seen.len() as u64, expected_packs, "seed {seed} packs");
        assert_eq!(director.monster_allocated(), expected_monsters);
        assert_eq!(director.pack_allocated(), expected_packs);
        assert_eq!(director.scenery_allocated(), 10);
        assert_eq!(director.scenery().len(), 10);
        director.sync_quiescent_context(&rng, &actors).unwrap();
        let checkpoint = DirectorCheckpoint::new(director, rng, &actors)
            .unwrap_or_else(|error| panic!("seed {seed} tick-1 checkpoint failed: {error}"));
        checkpoint.validate().unwrap();
        let restored: DirectorCheckpoint =
            serde_json::from_str(&serde_json::to_string(&checkpoint).unwrap()).unwrap();
        assert_eq!(restored.validate(), Ok(()), "seed {seed}");
    }
    // Seed 989 goldens: 48 total draws (20 construction + 8 held pick draws + 20
    // placeProps draws), state 0x551bb20b, five props ids 6..=10 and no actors.
    let (mut director, mut rng, _) = fresh(989, zero());
    let outcome = director
        .step(
            DirectorInput {
                hero_position: zero(),
            },
            &mut rng,
        )
        .unwrap();
    assert!(outcome.spawns.is_empty());
    assert_eq!(outcome.scenery.len(), 5);
    assert_eq!(rng.snapshot(StreamId::Gameplay).draws, 48);
    assert_eq!(rng.snapshot(StreamId::Gameplay).state, 0x551b_b20b);
    assert_eq!(director.monster_allocated(), 0);
    assert_eq!(director.pack_allocated(), 0);
    assert_eq!(director.scenery_allocated(), 10);
    let checkpoint = DirectorCheckpoint::new(director, rng, &[]).unwrap();
    assert_eq!(checkpoint.validate(), Ok(()));
}

#[test]
fn repro_erase_and_partial_rollback_rejected_after_public_sequence() {
    let seed = 0x1234_5678u32;
    let hero = zero();
    let content = content();
    // Public constructor -> tick 1 -> tick 2 -> sync -> checkpoint -> JSON sequence.
    let (mut director, mut rng, init_scenery) = fresh(seed, hero);
    let mut actors: Vec<MonsterActor> = Vec::new();
    let mut expected_spawn_ids = Vec::new();
    for _ in 1..=2u64 {
        let outcome = director
            .step(
                DirectorInput {
                    hero_position: hero,
                },
                &mut rng,
            )
            .unwrap();
        actors_from_spawns(&mut actors, &outcome.spawns, &content);
        expected_spawn_ids.extend(outcome.spawns.iter().map(|s| s.monster_id.get()));
    }
    assert_eq!(expected_spawn_ids, (1..=9).collect::<Vec<_>>());
    assert_eq!(director.ticks(), 2);
    assert_eq!(director.monster_allocated(), 9);
    assert_eq!(director.pack_allocated(), 3);
    assert_eq!(rng.snapshot(StreamId::Gameplay).draws, 86);
    assert_eq!(rng.snapshot(StreamId::Gameplay).state, 0x6ec8_eda9);
    director.sync_quiescent_context(&rng, &actors).unwrap();
    let checkpoint = DirectorCheckpoint::new(director.clone(), rng.clone(), &actors).unwrap();
    let valid = serde_json::to_value(&checkpoint).unwrap();
    assert_eq!(
        valid["director"]["step_history"].as_array().unwrap().len(),
        2
    );
    assert_eq!(
        valid["director"]["step_history"][1]["monster_allocated"],
        json!(9)
    );
    assert_eq!(
        valid["director"]["step_history"][1]["pack_allocated"],
        json!(3)
    );

    let assert_rejected = |label: &str, value: Value, code: &str| {
        let checkpoint_result: Result<DirectorCheckpoint, _> =
            serde_json::from_value(value.clone());
        let err = checkpoint_result.expect_err(label);
        assert!(
            err.to_string().contains(code),
            "{label}: expected typed code {code}, got {err}"
        );
        let director_result: Result<Director, _> =
            serde_json::from_value(value["director"].clone());
        assert!(
            director_result.is_err(),
            "{label}: Director deserialize must reject"
        );
    };

    // Repro A: full erase after tick 2 — actors/packs emptied, counters reset to 0/1 and
    // removed ledgers cleared, authoritative actor snapshot emptied.
    let mut erase = valid.clone();
    erase["director"]["actors"] = json!([]);
    erase["director"]["packs"] = json!([]);
    erase["director"]["monster_allocated"] = json!(0);
    erase["director"]["next_monster_id"] = json!(1);
    erase["director"]["monster_removed"] = json!([]);
    erase["director"]["pack_allocated"] = json!(0);
    erase["director"]["next_pack_id"] = json!(1);
    erase["director"]["pack_removed"] = json!([]);
    erase["actors"] = json!([]);
    assert_rejected(
        "full erase of tick-2 allocations",
        erase.clone(),
        "StepHistoryInvalid",
    );

    // Repro B: partial rollback to the tick-1 counts (5 monsters / 2 packs), keeping live
    // ids 1..5 and pack frames 1..2, dropping tick-2 ids 6..9 and pack 3.
    let partial_base = |value: &mut Value| {
        value["director"]["actors"]
            .as_array_mut()
            .unwrap()
            .truncate(5);
        value["actors"].as_array_mut().unwrap().truncate(5);
        value["director"]["packs"]
            .as_array_mut()
            .unwrap()
            .truncate(2);
        value["director"]["monster_allocated"] = json!(5);
        value["director"]["next_monster_id"] = json!(6);
        value["director"]["monster_removed"] = json!([]);
        value["director"]["pack_allocated"] = json!(2);
        value["director"]["next_pack_id"] = json!(3);
        value["director"]["pack_removed"] = json!([]);
    };
    // B1: history left untouched (still says 9/3 after tick 2).
    let mut partial = valid.clone();
    partial_base(&mut partial);
    assert_rejected(
        "partial rollback with intact history",
        partial,
        "StepHistoryInvalid",
    );
    // B2: attacker also rewrites tick-2 history counters to 5/2 (keeps RNG draws/state).
    let mut partial = valid.clone();
    partial_base(&mut partial);
    partial["director"]["step_history"][1]["monster_allocated"] = json!(5);
    partial["director"]["step_history"][1]["pack_allocated"] = json!(2);
    // Consistency pass (allocated=next-1) still fails audited replay of tick 2.
    assert_rejected(
        "partial rollback rewriting history counters",
        partial,
        "StepReplayMismatch",
    );
    // B3: attacker additionally rewrites tick-2 start/end draws to claim a quiet step.
    let mut partial = valid.clone();
    partial_base(&mut partial);
    partial["director"]["step_history"][1]["monster_allocated"] = json!(5);
    partial["director"]["step_history"][1]["pack_allocated"] = json!(2);
    partial["director"]["step_history"][1]["end_draws"] = json!(68);
    assert_rejected(
        "partial rollback faking quiet tick-2 draws",
        partial,
        "StepReplayMismatch",
    );
    // B4: truncate history with the rollback (history length no longer equals ticks).
    let mut partial = valid.clone();
    partial_base(&mut partial);
    partial["director"]["step_history"]
        .as_array_mut()
        .unwrap()
        .truncate(1);
    assert_rejected(
        "partial rollback truncating history",
        partial,
        "StepHistoryInvalid",
    );

    // Valid control: the original checkpoint is untouched by rejected tamper attempts,
    // validates against the exact live RNG/actors, restores through into_parts_with_actors
    // and continues with the same outcome/IDs/RNG as an uninterrupted control. Remove
    // four actors in both paths (compaction only) so tick 3 tops up and allocates IDs;
    // the continuation must start at the preserved high-water 10, never reusing 1..9.
    assert_eq!(checkpoint.validate(), Ok(()));
    assert_eq!(checkpoint.validate_against(&rng, &actors), Ok(()));
    let restored: DirectorCheckpoint =
        serde_json::from_str(&serde_json::to_string(&checkpoint).unwrap()).unwrap();
    assert_eq!(restored.validate_against(&rng, &actors), Ok(()));
    let (mut resumed, mut resumed_rng, mut resumed_actors) = restored.into_parts_with_actors();
    assert_eq!(resumed_actors, actors);
    let mut control = director;
    let mut control_rng = rng.clone();
    for id in 1..=4u32 {
        control.remove_actor(MonsterId::new(id)).unwrap();
        resumed.remove_actor(MonsterId::new(id)).unwrap();
    }
    // Authoritative live actors now keep ids 5..=9 (matching both directors).
    resumed_actors.retain(|a| a.identity().get() >= 5);
    resumed
        .sync_quiescent_context(&resumed_rng, &resumed_actors)
        .unwrap();
    let control_outcome = control
        .step(
            DirectorInput {
                hero_position: hero,
            },
            &mut control_rng,
        )
        .unwrap();
    let control_ids: Vec<u32> = control_outcome
        .spawns
        .iter()
        .map(|s| s.monster_id.get())
        .collect();
    let control_packs: Vec<u32> = control_outcome
        .spawns
        .iter()
        .map(|s| s.pack.pack_id.get())
        .collect();
    assert!(!control_ids.is_empty());
    assert!(control_ids.iter().all(|id| *id >= 10), "{control_ids:?}");
    assert!(control_packs.iter().all(|id| *id >= 4), "{control_packs:?}");
    let resumed_outcome = resumed
        .step(
            DirectorInput {
                hero_position: hero,
            },
            &mut resumed_rng,
        )
        .unwrap();
    assert_eq!(resumed_outcome, control_outcome);
    assert_eq!(resumed_rng, control_rng);
    assert_eq!(
        resumed_outcome
            .spawns
            .iter()
            .map(|s| s.monster_id.get())
            .collect::<Vec<_>>(),
        control_ids
    );
    assert_eq!(
        resumed_outcome
            .spawns
            .iter()
            .map(|s| s.pack.pack_id.get())
            .collect::<Vec<_>>(),
        control_packs
    );
    actors_from_spawns(&mut resumed_actors, &resumed_outcome.spawns, &content);
    assert!(resumed_actors.len() > 5);
    assert_eq!(resumed.ticks(), 3);
    assert_eq!(&resumed.scenery()[..5], &init_scenery[..]);
}

#[test]
fn repro_tick1_scenery_forgery_rejected_public_checkpoint_sequence() {
    let seed = 0x1234_5678u32;
    let hero = zero();
    let content = content();
    // Public constructor -> tick 1 -> sync -> checkpoint sequence.
    let (mut director, mut rng, init_scenery) = fresh(seed, hero);
    assert!(matches!(
        director.remove_scenery(SceneryId::new(2)),
        Err(DirectorError::InvalidState(_))
    ));
    assert_eq!(director.scenery(), init_scenery.as_slice());
    let outcome = director
        .step(
            DirectorInput {
                hero_position: hero,
            },
            &mut rng,
        )
        .unwrap();
    let mut actors = Vec::new();
    actors_from_spawns(&mut actors, &outcome.spawns, &content);
    assert_eq!(outcome.scenery.len(), 5);
    assert_eq!(
        outcome
            .scenery
            .iter()
            .map(|s| s.scenery_id.get())
            .collect::<Vec<_>>(),
        vec![6, 7, 8, 9, 10]
    );
    // Tick-1 prop removal is rejected; the deterministic 10 props stay intact.
    let before = director.clone();
    assert!(matches!(
        director.remove_scenery(SceneryId::new(6)),
        Err(DirectorError::InvalidState(_))
    ));
    assert_eq!(director, before);
    director.sync_quiescent_context(&rng, &actors).unwrap();
    let checkpoint = DirectorCheckpoint::new(director.clone(), rng.clone(), &actors).unwrap();
    let valid = serde_json::to_value(&checkpoint).unwrap();
    let valid_placed: Vec<Value> = valid["director"]["scenery"]
        .as_array()
        .unwrap()
        .iter()
        .skip(5)
        .cloned()
        .collect();
    assert_eq!(valid_placed.len(), 5);
    assert_eq!(
        valid["director"]["step_history"].as_array().unwrap().len(),
        1
    );

    let assert_rejected = |label: &str, value: Value, code: &str| {
        let checkpoint_result: Result<DirectorCheckpoint, _> =
            serde_json::from_value(value.clone());
        let err = checkpoint_result.expect_err(label);
        assert!(
            err.to_string().contains(code),
            "{label}: expected typed code {code}, got {err}"
        );
        let director_result: Result<Director, _> =
            serde_json::from_value(value["director"].clone());
        assert!(
            director_result.is_err(),
            "{label}: Director deserialize must reject"
        );
    };

    // Repro: substitute ids 11..=20 from copies of the valid tick-1 placed records, mark
    // initial+placed ids 1..=10 removed, set allocated=20/next=21. Previously accepted.
    let mut forged = valid.clone();
    let mut copied: Vec<Value> = Vec::new();
    for index in 0..10 {
        let mut record = valid_placed[index % 5].clone();
        record["scenery_id"] = json!(11 + index as u32);
        copied.push(record);
    }
    forged["director"]["scenery"] = Value::Array(copied);
    forged["director"]["scenery_removed"] = json!([{"start": 1, "end": 10}]);
    forged["director"]["scenery_allocated"] = json!(20);
    forged["director"]["next_scenery_id"] = json!(21);
    assert_rejected(
        "copied tick-1 placed scenery as ids 11..=20",
        forged.clone(),
        "StepHistoryInvalid",
    );

    // Tick-1 initial disappearance: drop initial id 1 into the removed range while keeping
    // the other records/totals at 10 (rejected at tick 1: initial props must remain).
    let mut missing_initial = valid.clone();
    missing_initial["director"]["scenery"]
        .as_array_mut()
        .unwrap()
        .remove(0);
    missing_initial["director"]["scenery_removed"] = json!([{"start": 1, "end": 1}]);
    assert_rejected(
        "tick-1 initial scenery id 1 removed",
        missing_initial,
        "TickOneSceneryIncomplete",
    );
    // Tick-1 omitted placed record (id 10 tombstoned at tick 1): partition explains the
    // gap, but tick-1 placed scenery is mandatory so it is rejected.
    let mut missing_placed = valid.clone();
    missing_placed["director"]["scenery"]
        .as_array_mut()
        .unwrap()
        .pop();
    missing_placed["director"]["scenery_removed"] = json!([{"start": 10, "end": 10}]);
    assert_rejected(
        "tick-1 placed scenery missing",
        missing_placed,
        "TickOneSceneryIncomplete",
    );
    // Same omission without a tombstone fails the allocation partition typed.
    let mut missing_placed = valid.clone();
    missing_placed["director"]["scenery"]
        .as_array_mut()
        .unwrap()
        .pop();
    assert_rejected(
        "tick-1 placed scenery missing without tombstone",
        missing_placed,
        "AllocationLedgerInvalid",
    );
    // Tick-1 copy of a placed record with wrong kind or radius/position under the right
    // id is rejected by exact replayed record provenance.
    let mut wrong_kind = valid.clone();
    let recorded_kind = valid_placed[0]["kind"].as_str().unwrap();
    wrong_kind["director"]["scenery"][5]["kind"] = json!(if recorded_kind == "barrel" {
        "urn"
    } else {
        "barrel"
    });
    assert_rejected(
        "tick-1 placed kind tamper",
        wrong_kind,
        "SceneryProvenanceMismatch",
    );
    let mut wrong_pos = valid.clone();
    wrong_pos["director"]["scenery"][5]["position"]["x"] = json!(
        wrong_pos["director"]["scenery"][5]["position"]["x"]
            .as_i64()
            .unwrap()
            + 1
    );
    assert_rejected(
        "tick-1 placed position tamper",
        wrong_pos,
        "SceneryProvenanceMismatch",
    );

    // Original valid checkpoint unchanged; restore -> tick 2 matches control; no scenery
    // is regenerated (still the same 10 records) and RNG golden continues.
    assert_eq!(checkpoint.validate_against(&rng, &actors), Ok(()));
    let mut control = director;
    let mut control_rng = rng.clone();
    let control_outcome = control
        .step(
            DirectorInput {
                hero_position: hero,
            },
            &mut control_rng,
        )
        .unwrap();
    let restored: DirectorCheckpoint =
        serde_json::from_str(&serde_json::to_string(&checkpoint).unwrap()).unwrap();
    let (mut resumed, mut resumed_rng, mut resumed_actors) = restored.into_parts_with_actors();
    let resumed_outcome = resumed
        .step(
            DirectorInput {
                hero_position: hero,
            },
            &mut resumed_rng,
        )
        .unwrap();
    assert_eq!(resumed_outcome, control_outcome);
    assert_eq!(resumed_rng, control_rng);
    assert_eq!(resumed_outcome.tick, 2);
    assert!(resumed_outcome.scenery.is_empty());
    assert_eq!(resumed.scenery(), control.scenery());
    assert_eq!(resumed.scenery().len(), 10);
    assert_eq!(rng.snapshot(StreamId::Gameplay).draws, 68);
    actors_from_spawns(&mut resumed_actors, &resumed_outcome.spawns, &content);
    // Draws/state after the control tick 2 match the independent golden (unsync world
    // draws not added: tick 2 director step consumes 18 draws -> 86 / 0x6ec8eda9).
    assert_eq!(resumed_rng.snapshot(StreamId::Gameplay).draws, 86);
    assert_eq!(resumed_rng.snapshot(StreamId::Gameplay).state, 0x6ec8_eda9);
    assert_eq!(&resumed.scenery()[..5], &init_scenery[..]);
    assert_eq!(
        resumed
            .scenery()
            .iter()
            .map(|s| s.scenery_id.get())
            .collect::<Vec<_>>(),
        (1..=10).collect::<Vec<_>>()
    );
}

#[test]
fn finding3_pinned_content_binding_rejects_forged_actor_definitions() {
    let (valid, director, rng, actors) = valid_tick_one_value(0x1234_5678);
    let assert_rejected = |label: &str, value: Value| {
        let result: Result<DirectorCheckpoint, _> = serde_json::from_value(value);
        assert!(result.is_err(), "content tamper must be rejected: {label}");
    };

    // Repro: stored MonsterActor with damage_a1_half=1234 passes generic
    // MonsterActor/definition validation but must fail the director content binding.
    let mut forged_actor_value = serde_json::to_value(&actors[0]).unwrap();
    forged_actor_value["definition"]["damage_a1_half"] = json!(1234);
    let forged_damage_actor: MonsterActor =
        serde_json::from_value(forged_actor_value.clone()).expect("generic actor def accepts 1234");
    assert_eq!(
        forged_damage_actor
            .definition()
            .attack_damage_half(AttackMode::A1),
        1234
    );
    let mut forged_actors = actors.clone();
    forged_actors[0] = forged_damage_actor;
    let director_before = director.clone();
    let mut d = director.clone();
    assert_eq!(
        d.sync_actors(&forged_actors),
        Err(DirectorError::ActorDefinitionMismatch {
            actor: actors[0].identity()
        })
    );
    assert_eq!(d, director_before);
    assert_eq!(
        DirectorCheckpoint::new(director.clone(), rng.clone(), &forged_actors),
        Err(DirectorError::ActorDefinitionMismatch {
            actor: actors[0].identity()
        })
    );
    let mut v = valid.clone();
    v["actors"] = serde_json::to_value(&forged_actors).unwrap();
    let error = serde_json::from_value::<DirectorCheckpoint>(v.clone()).unwrap_err();
    assert!(
        error.to_string().contains("ActorDefinitionMismatch"),
        "typed code must be in the load error: {error}"
    );
    assert_rejected("actor damage 1234 in checkpoint", v);
    // Consistent forged life/health max=current=200 passes generic MonsterActor
    // validation (definition life is even/positive and health matches it) but violates
    // the pinned life_half=20/76 definitions.
    let mut forged_actor_value = serde_json::to_value(&actors[0]).unwrap();
    forged_actor_value["definition"]["life_half"] = json!(200);
    forged_actor_value["health"] = json!({"current": 200, "max": 200});
    let forged_life_actor: MonsterActor = serde_json::from_value(forged_actor_value)
        .expect("health max=current=200 accepted generically");
    forged_life_actor
        .validate()
        .expect("generic actor state is self-consistent");
    assert_eq!(forged_life_actor.health().max(), 200);
    let mut forged_actors = actors.clone();
    forged_actors[0] = forged_life_actor;
    assert_eq!(
        director.clone().sync_actors(&forged_actors),
        Err(DirectorError::ActorDefinitionMismatch {
            actor: actors[0].identity()
        })
    );
    let mut v = valid.clone();
    v["actors"] = serde_json::to_value(&forged_actors).unwrap();
    assert_rejected("actor life/health 200 in checkpoint", v);
    // Generic validation accepts equal walk/chase speeds that differ from the pinned 90;
    // the content binding must still reject them.
    let mut forged_speed = serde_json::to_value(&actors[0]).unwrap();
    forged_speed["definition"]["walk_speed_units_per_second"] = json!(104);
    forged_speed["definition"]["chase_speed_units_per_second"] = json!(104);
    let forged_speed_actor: MonsterActor =
        serde_json::from_value(forged_speed).expect("generic def accepts speed 104/104");
    let mut list = actors.clone();
    list[0] = forged_speed_actor;
    assert_eq!(
        director.clone().sync_actors(&list),
        Err(DirectorError::ActorDefinitionMismatch {
            actor: actors[0].identity()
        })
    );
    // Forged timings/xp/cold/melee/radius are likewise rejected on sync.
    for (field, value) in [
        ("experience_points", json!(99)),
        ("cold_effect_percent", json!(-10)),
        ("melee_chance_percent", json!(99)),
        ("radius_raw", json!(12 * 65_536)),
    ] {
        let mut forged = serde_json::to_value(&actors[0]).unwrap();
        forged["definition"][field] = value;
        let actor: MonsterActor = match serde_json::from_value(forged) {
            Ok(actor) => actor,
            Err(_) => continue, // generic validation may already reject, still safe
        };
        let mut list = actors.clone();
        list[0] = actor;
        assert!(
            matches!(
                director.clone().sync_actors(&list),
                Err(DirectorError::ActorDefinitionMismatch { .. })
            ),
            "forged {field} must be rejected by pinned content binding"
        );
    }

    // Tampering the Director's own stored content binding (second forged profile) is
    // rejected at load even if both definitions and actors are changed consistently.
    let mut v = valid.clone();
    v["director"]["content"]["fallen1"]["damage_a1_half"] = json!(1234);
    let error = serde_json::from_value::<DirectorCheckpoint>(v.clone()).unwrap_err();
    assert!(
        error.to_string().contains("ContentBindingMismatch"),
        "typed code must be in the content load error: {error}"
    );
    assert_rejected("director content damaged", v);
    let mut v = valid.clone();
    v["director"]["content"]["fallen1"]["life_half"] = json!(200);
    assert_rejected("director content life forged", v);
    let mut v = valid.clone();
    v["director"]["content"]["zombie1"]["experience_points"] = json!(99);
    assert_rejected("director content xp forged", v);
    let mut v = valid.clone();
    v["director"]["content"]["fallen1"]["kind"] = json!("zombie1");
    assert_rejected("director content kind swap", v);
    let mut v = valid.clone();
    v["director"]["content"]
        .as_object_mut()
        .unwrap()
        .remove("zombie1");
    assert_rejected("director content missing definition", v);
    let mut v = valid.clone();
    v["director"]["content"]["extra"] = json!({});
    assert_rejected("director content unknown field", v);

    // Content constructor rejects self-consistent rows that are not the pinned facts,
    // even though MonsterDefinition::from_opening_row alone would accept them.
    let mut forged = fallen_row();
    forged.damage_raw = DamageRaw {
        a1: [2, 2],
        a2: [2, 2],
    };
    forged.damage_units = DamageUnits {
        a1: derive_damage_units([2, 2]).unwrap(),
        a2: derive_damage_units([2, 2]).unwrap(),
    };
    assert!(MonsterDefinition::from_opening_row(&forged).is_ok());
    assert_eq!(
        DirectorContent::from_opening_rows(&forged, &zombie_row()),
        Err(DirectorError::InvalidContent(
            d2s_sim::director::InvalidDirectorContent::DefinitionNotPinned
        ))
    );
    let mut forged = fallen_row();
    forged.hp_raw = [5, 5];
    forged.life = 20;
    assert!(MonsterDefinition::from_opening_row(&forged).is_ok());
    assert_eq!(
        DirectorContent::from_opening_rows(&forged, &zombie_row()),
        Err(DirectorError::InvalidContent(
            d2s_sim::director::InvalidDirectorContent::DefinitionNotPinned
        ))
    );
    // Positive control: valid checkpoint still validates against exact live context and
    // the stored content equals the canonical pinned definitions.
    assert_eq!(director.content(), &content());
    assert_eq!(
        director.content(),
        &DirectorContent::canonical_pinned().unwrap()
    );
    let ckpt: DirectorCheckpoint = serde_json::from_value(valid).unwrap();
    ckpt.validate().unwrap();
    ckpt.validate_against(&rng, &actors).unwrap();
}

// ---------------------------------------------------------------------------
// Deep re-review (request b3e2a71c) corrections: live-count history closure,
// tick-0 flags, opening-hand/alternate world-draw qualification.
// ---------------------------------------------------------------------------

#[test]
fn repro_older_live_actors_undercount_rejected_public_sequence() {
    let seed = 0x1234_5678u32;
    let hero = zero();
    let content = content();
    // Public constructor -> tick 1 -> tick 2 -> materialize -> sync -> checkpoint (v2).
    let (mut director, mut rng, init_scenery) = fresh(seed, hero);
    let mut actors: Vec<MonsterActor> = Vec::new();
    for _ in 1..=2u64 {
        let outcome = director
            .step(
                DirectorInput {
                    hero_position: hero,
                },
                &mut rng,
            )
            .unwrap();
        actors_from_spawns(&mut actors, &outcome.spawns, &content);
    }
    assert_eq!(actors.len(), 9);
    assert_eq!(director.monster_allocated(), 9);
    assert_eq!(director.pack_allocated(), 3);
    assert_eq!(rng.snapshot(StreamId::Gameplay).draws, 86);
    assert_eq!(rng.snapshot(StreamId::Gameplay).state, 0x6ec8_eda9);
    director.sync_quiescent_context(&rng, &actors).unwrap();
    let checkpoint2 = DirectorCheckpoint::new(director.clone(), rng.clone(), &actors).unwrap();
    let v2 = serde_json::to_value(&checkpoint2).unwrap();
    let actors_v2_snapshot = v2["actors"].clone();
    let director_actors_v2 = v2["director"]["actors"].clone();
    let director_packs_v2 = v2["director"]["packs"].clone();

    // Publicly remove all nine actors, then step tick 3: alive_before=0, spawns IDs 10..19
    // (packs 4..6), no scenery placement.
    let all_ids: Vec<MonsterId> = director.actors().iter().map(|a| a.monster_id).collect();
    for id in &all_ids {
        director.remove_actor(*id).unwrap();
    }
    assert!(director.actors().is_empty());
    assert!(director.packs().is_empty());
    actors.clear();
    let tick3 = director
        .step(
            DirectorInput {
                hero_position: hero,
            },
            &mut rng,
        )
        .unwrap();
    let ids3: Vec<u32> = tick3.spawns.iter().map(|s| s.monster_id.get()).collect();
    assert_eq!(ids3, (10..=19).collect::<Vec<_>>());
    assert_eq!(
        tick3
            .spawns
            .iter()
            .map(|s| s.pack.pack_id.get())
            .collect::<Vec<_>>(),
        vec![4, 4, 4, 5, 5, 5, 6, 6, 6, 6]
    );
    assert!(tick3.scenery.is_empty());
    actors_from_spawns(&mut actors, &tick3.spawns, &content);
    director.sync_quiescent_context(&rng, &actors).unwrap();
    let checkpoint3 = DirectorCheckpoint::new(director.clone(), rng.clone(), &actors).unwrap();
    let v3 = serde_json::to_value(&checkpoint3).unwrap();
    assert_eq!(
        v3["director"]["step_history"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()["alive_before"],
        json!(0)
    );
    let actors_v3_snapshot = v3["actors"].clone();
    let director_actors_v3 = v3["director"]["actors"].clone();
    let director_packs_v3 = v3["director"]["packs"].clone();

    // Repro: restore the original tick-1/2 actors and packs so 19 actors are final live,
    // clear the tombstones to keep the allocation partition superficially valid, and keep
    // tick 3's history `alive_before: 0`. Impossible: actors 1..9 spawned before tick 3
    // and are still live in the checkpoint, so countField had to count at least 9.
    let mut tampered = v3.clone();
    let mut live_actor_records = director_actors_v2.as_array().unwrap().clone();
    live_actor_records.extend(director_actors_v3.as_array().unwrap().iter().cloned());
    tampered["director"]["actors"] = Value::Array(live_actor_records);
    let mut live_packs = director_packs_v2.as_array().unwrap().clone();
    live_packs.extend(director_packs_v3.as_array().unwrap().iter().cloned());
    tampered["director"]["packs"] = Value::Array(live_packs);
    let mut live_actor_snaps = actors_v2_snapshot.as_array().unwrap().clone();
    live_actor_snaps.extend(actors_v3_snapshot.as_array().unwrap().iter().cloned());
    tampered["actors"] = Value::Array(live_actor_snaps);
    tampered["director"]["monster_removed"] = json!([]);
    tampered["director"]["pack_removed"] = json!([]);
    assert_eq!(tampered["director"]["actors"].as_array().unwrap().len(), 19);
    assert_eq!(tampered["actors"].as_array().unwrap().len(), 19);
    assert_eq!(
        tampered["director"]["step_history"][2]["alive_before"],
        json!(0)
    );

    let checkpoint_error =
        serde_json::from_value::<DirectorCheckpoint>(tampered.clone()).unwrap_err();
    let checkpoint_text = checkpoint_error.to_string();
    assert!(
        checkpoint_text.contains("StepHistoryInvalid"),
        "expected typed history rejection, got {checkpoint_text}"
    );
    assert!(
        checkpoint_text.contains("alive_before undercounts"),
        "expected live-count lower-bound rejection, got {checkpoint_text}"
    );
    let director_error =
        serde_json::from_value::<Director>(tampered["director"].clone()).unwrap_err();
    assert!(director_error.to_string().contains("StepHistoryInvalid"));
    assert!(
        serde_json::from_str::<DirectorCheckpoint>(&serde_json::to_string(&checkpoint3).unwrap())
            .is_ok(),
        "original checkpoint bytes remain valid"
    );

    // Variant: restoring ids 1..9 and additionally rewriting tick 3's alive_before to 9
    // while keeping the same RNG/draws/allocations must fail replay (with alive_before 9
    // the tick would spawn nothing, not 10 actors IDs 10..19).
    let mut rewritten_count = tampered.clone();
    rewritten_count["director"]["step_history"][2]["alive_before"] = json!(9);
    let error = serde_json::from_value::<DirectorCheckpoint>(rewritten_count).unwrap_err();
    let text = error.to_string();
    assert!(
        text.contains("StepReplayMismatch") || text.contains("StepHistoryInvalid"),
        "rewritten alive_before with old RNG must fail replay: {text}"
    );

    // Positive control: the untampered tick-3 checkpoint validates against the exact RNG
    // and 10 authoritative actors, restores through into_parts_with_actors, and continues
    // with fresh IDs >= 20 and packs >= 7 (never reusing removed 1..9 / 1..3).
    assert_eq!(checkpoint3.validate(), Ok(()));
    assert_eq!(checkpoint3.validate_against(&rng, &actors), Ok(()));
    let restored: DirectorCheckpoint =
        serde_json::from_str(&serde_json::to_string(&checkpoint3).unwrap()).unwrap();
    let (mut resumed, mut resumed_rng, resumed_actors) = restored.into_parts_with_actors();
    assert_eq!(resumed_actors, actors);
    assert_eq!(&resumed.scenery()[..5], &init_scenery[..]);
    assert_eq!(resumed.scenery().len(), 10);
    let mut control = director;
    let mut control_rng = rng.clone();
    // Kill the tick-3 field before tick 4 in both control and resumed paths.
    for id in resumed
        .actors()
        .iter()
        .map(|a| a.monster_id)
        .collect::<Vec<_>>()
    {
        resumed.remove_actor(id).unwrap();
    }
    for id in control
        .actors()
        .iter()
        .map(|a| a.monster_id)
        .collect::<Vec<_>>()
    {
        control.remove_actor(id).unwrap();
    }
    let control_outcome = control
        .step(
            DirectorInput {
                hero_position: hero,
            },
            &mut control_rng,
        )
        .unwrap();
    let resumed_outcome = resumed
        .step(
            DirectorInput {
                hero_position: hero,
            },
            &mut resumed_rng,
        )
        .unwrap();
    assert_eq!(resumed_outcome, control_outcome);
    assert_eq!(resumed_rng, control_rng);
    assert!(!resumed_outcome.spawns.is_empty());
    assert!(
        resumed_outcome
            .spawns
            .iter()
            .all(|s| s.monster_id.get() >= 20)
    );
    assert!(
        resumed_outcome
            .spawns
            .iter()
            .all(|s| s.pack.pack_id.get() >= 7)
    );
    assert_eq!(
        resumed.next_monster_id(),
        20 + resumed_outcome.spawns.len() as u64
    );
}

#[test]
fn scenery_live_before_undercount_at_placement_tick_rejected_public_sequence() {
    let seed = 0x1234_5678u32;
    let hero = zero();
    let content = content();
    // Public sequence: tick 1 (10 props), tick 2, remove prop 7 at tick 2 (prop destruction
    // is supported from tick 2), ticks 3..=31 (tick 31 places one replacement id 11).
    let (mut director, mut rng, init_scenery) = fresh(seed, hero);
    let mut actors: Vec<MonsterActor> = Vec::new();
    let tick1 = director
        .step(
            DirectorInput {
                hero_position: hero,
            },
            &mut rng,
        )
        .unwrap();
    actors_from_spawns(&mut actors, &tick1.spawns, &content);
    let original_scenery = director.scenery().to_vec();
    assert_eq!(original_scenery.len(), 10);
    let recovered_id7 = original_scenery
        .iter()
        .find(|record| record.scenery_id == SceneryId::new(7))
        .unwrap()
        .clone();
    assert_eq!(recovered_id7.origin, SceneryOrigin::PlaceProps);
    assert_eq!(recovered_id7.spawned_tick, 1);

    let tick2 = director
        .step(
            DirectorInput {
                hero_position: hero,
            },
            &mut rng,
        )
        .unwrap();
    actors_from_spawns(&mut actors, &tick2.spawns, &content);
    assert_eq!(director.ticks(), 2);
    let removed = director.remove_scenery(SceneryId::new(7)).unwrap();
    assert_eq!(removed, recovered_id7);
    assert_eq!(director.scenery().len(), 9);
    assert!(director.scenery().iter().all(|s| s.scenery_id.get() != 7));

    let mut tick31_scenery = None;
    for tick in 3..=31u64 {
        let outcome = director
            .step(
                DirectorInput {
                    hero_position: hero,
                },
                &mut rng,
            )
            .unwrap();
        actors_from_spawns(&mut actors, &outcome.spawns, &content);
        if tick == 31 {
            assert_eq!(outcome.scenery.len(), 1);
            assert_eq!(outcome.scenery[0].scenery_id, SceneryId::new(11));
            assert_eq!(outcome.scenery[0].origin, SceneryOrigin::PlaceProps);
            assert_eq!(outcome.scenery[0].spawned_tick, 31);
            tick31_scenery = Some(outcome.scenery.clone());
        } else if tick > 3 {
            assert!(outcome.scenery.is_empty(), "no placement before tick 31");
        }
    }
    assert!(tick31_scenery.is_some());
    assert_eq!(director.scenery().len(), 10);
    assert_eq!(director.scenery_allocated(), 11);
    assert_eq!(director.next_scenery_id(), 12);
    assert_eq!(rng.snapshot(StreamId::Gameplay).draws, 90);
    // Tick 31's recorded history has the pre-placement live count of 9.
    director.sync_quiescent_context(&rng, &actors).unwrap();
    let checkpoint31 = DirectorCheckpoint::new(director.clone(), rng.clone(), &actors).unwrap();
    let v31 = serde_json::to_value(&checkpoint31).unwrap();
    let last_history = v31["director"]["step_history"]
        .as_array()
        .unwrap()
        .last()
        .unwrap();
    assert_eq!(last_history["tick"], json!(31));
    assert_eq!(last_history["scenery_live_before"], json!(9));
    let last_scenery = v31["director"]["step_history"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()["scenery_allocated"]
        .clone();
    assert_eq!(last_scenery, json!(11));

    // Repro forgery: restore the original prop 7 into the final live set (ids 1..=10 from
    // tick-1 records), tombstone the tick-31 replacement 11 and keep tick 31's history
    // saying scenery_live_before=9. Live + removed partitions 1..=11 and all records are
    // valid constructor/tick-1 placements, but the final live set has 10 old props while
    // tick 31 claimed only 9 live before placing.
    let mut tampered = v31.clone();
    tampered["director"]["scenery"] = serde_json::to_value(&original_scenery).unwrap();
    tampered["director"]["scenery_removed"] = json!([{"start": 11, "end": 11}]);
    assert_eq!(
        tampered["director"]["scenery"].as_array().unwrap().len(),
        10
    );
    let error = serde_json::from_value::<DirectorCheckpoint>(tampered.clone()).unwrap_err();
    let text = error.to_string();
    assert!(
        text.contains("StepHistoryInvalid"),
        "expected typed history rejection, got {text}"
    );
    assert!(
        text.contains("scenery_live_before undercounts"),
        "expected scenery live lower-bound rejection, got {text}"
    );
    let director_error =
        serde_json::from_value::<Director>(tampered["director"].clone()).unwrap_err();
    assert!(director_error.to_string().contains("StepHistoryInvalid"));

    // Variant: restoring prop 7 and dropping the tick-31 replacement without recording any
    // tombstone fails the allocation partition (superficially 10 live / allocated 11).
    let mut missing_11 = v31.clone();
    missing_11["director"]["scenery"] = serde_json::to_value(&original_scenery).unwrap();
    assert!(serde_json::from_value::<DirectorCheckpoint>(missing_11).is_err());

    // Positive control: original checkpoint still validates against the live RNG/actors,
    // restores through into_parts_with_actors, and continues without regenerating scenery.
    assert_eq!(checkpoint31.validate(), Ok(()));
    assert_eq!(checkpoint31.validate_against(&rng, &actors), Ok(()));
    let restored: DirectorCheckpoint =
        serde_json::from_str(&serde_json::to_string(&checkpoint31).unwrap()).unwrap();
    let (mut resumed, mut resumed_rng, resumed_actors) = restored.into_parts_with_actors();
    assert_eq!(resumed_actors, actors);
    assert_eq!(&resumed.scenery()[..5], &init_scenery[..]);
    assert_eq!(
        resumed
            .scenery()
            .iter()
            .map(|s| s.scenery_id.get())
            .collect::<Vec<_>>(),
        vec![1, 2, 3, 4, 5, 6, 8, 9, 10, 11]
    );
    let mut control = director;
    let mut control_rng = rng.clone();
    let control_outcome = control
        .step(
            DirectorInput {
                hero_position: hero,
            },
            &mut control_rng,
        )
        .unwrap();
    let resumed_outcome = resumed
        .step(
            DirectorInput {
                hero_position: hero,
            },
            &mut resumed_rng,
        )
        .unwrap();
    assert_eq!(resumed_outcome, control_outcome);
    assert_eq!(resumed_rng, control_rng);
    assert!(resumed_outcome.scenery.is_empty());
    assert_eq!(resumed.scenery(), control.scenery());
    assert_eq!(resumed.scenery().len(), 10);
    assert_eq!(rng.snapshot(StreamId::Gameplay).draws, 90);
}

#[test]
fn fresh_tick_zero_flags_required_at_validation_and_deserialization() {
    let seed = 0x1234_5678u32;
    let (mut ref_director, mut ref_rng, _) = fresh(seed, zero());
    let ref_outcome = ref_director
        .step(
            DirectorInput {
                hero_position: zero(),
            },
            &mut ref_rng,
        )
        .unwrap();

    let (director, rng, _) = fresh(seed, zero());
    assert_eq!(director.owed(), 0);
    assert!(!director.ranged_held());
    let checkpoint = DirectorCheckpoint::new(director.clone(), rng.clone(), &[]).unwrap();
    checkpoint.validate().unwrap();
    checkpoint.validate_against(&rng, &[]).unwrap();
    let valid = serde_json::to_value(&checkpoint).unwrap();
    assert_eq!(valid["director"]["ticks"], json!(0));
    assert_eq!(valid["director"]["owed"], json!(0));
    assert_eq!(valid["director"]["ranged_held"], json!(false));

    let assert_rejected = |label: &str, value: Value| {
        let checkpoint_error =
            serde_json::from_value::<DirectorCheckpoint>(value.clone()).unwrap_err();
        let text = checkpoint_error.to_string();
        assert!(
            text.contains("StepHistoryInvalid") && text.contains("fresh tick-0 owed"),
            "{label}: expected typed fresh tick-0 flag rejection, got {text}"
        );
        let director_error =
            serde_json::from_value::<Director>(value["director"].clone()).unwrap_err();
        assert!(
            director_error.to_string().contains("fresh tick-0 owed"),
            "{label}: Director deserialization must reject the flags too"
        );
    };
    let mut v = valid.clone();
    v["director"]["owed"] = json!(123);
    assert_rejected("tick-0 owed nonzero", v);
    let mut v = valid.clone();
    v["director"]["ranged_held"] = json!(true);
    assert_rejected("tick-0 ranged_held true", v);
    let mut v = valid.clone();
    v["director"]["owed"] = json!(1);
    v["director"]["ranged_held"] = json!(true);
    assert_rejected("tick-0 both flags invalid", v);

    // The valid original checkpoint is unchanged and still resumes golden tick 1 exactly.
    assert_eq!(serde_json::to_value(&checkpoint).unwrap(), valid);
    assert_eq!(checkpoint.validate_against(&rng, &[]), Ok(()));
    let restored: DirectorCheckpoint =
        serde_json::from_str(&serde_json::to_string(&checkpoint).unwrap()).unwrap();
    let (mut resumed, mut resumed_rng, empty) = restored.into_parts_with_actors();
    assert!(empty.is_empty());
    let outcome = resumed
        .step(
            DirectorInput {
                hero_position: zero(),
            },
            &mut resumed_rng,
        )
        .unwrap();
    assert_eq!(outcome, ref_outcome);
    assert_eq!(resumed_rng, ref_rng);
    assert_eq!(resumed_rng.snapshot(StreamId::Gameplay).draws, 68);
    assert_eq!(resumed_rng.snapshot(StreamId::Gameplay).state, 0xc1ba_5a6f);
}

#[test]
fn opening_hand_three_draws_then_tick2_starts_at_71_golden() {
    let seed = 0x1234_5678u32;
    let hero = zero();
    let content = content();
    // Public constructor -> tick 1 -> materialize -> three opening-hand gameplay draws.
    let (mut director, mut rng, _) = fresh(seed, hero);
    let tick1 = director
        .step(
            DirectorInput {
                hero_position: hero,
            },
            &mut rng,
        )
        .unwrap();
    let mut actors = Vec::new();
    actors_from_spawns(&mut actors, &tick1.spawns, &content);
    assert_eq!(actors.len(), 5);
    assert_eq!(rng.snapshot(StreamId::Gameplay).draws, 68);
    assert_eq!(rng.snapshot(StreamId::Gameplay).state, 0xc1ba_5a6f);
    for _ in 0..3 {
        rng.draw_gameplay().unwrap();
    }
    assert_eq!(rng.snapshot(StreamId::Gameplay).draws, 71);
    assert_eq!(rng.snapshot(StreamId::Gameplay).state, 0x093c_c84e);

    // Quiescent sync/checkpoint after the opening hand; restore via into_parts_with_actors.
    director.sync_quiescent_context(&rng, &actors).unwrap();
    assert_eq!(director.rng_draws(), 71);
    let checkpoint = DirectorCheckpoint::new(director.clone(), rng.clone(), &actors).unwrap();
    let restored: DirectorCheckpoint =
        serde_json::from_str(&serde_json::to_string(&checkpoint).unwrap()).unwrap();
    restored.validate_against(&rng, &actors).unwrap();
    let (mut resumed, mut resumed_rng, mut resumed_actors) = restored.into_parts_with_actors();
    let tick2 = resumed
        .step(
            DirectorInput {
                hero_position: hero,
            },
            &mut resumed_rng,
        )
        .unwrap();
    // Independently re-derived golden (python probe of pinned source rules): tick 2 starts
    // at 71 draws, ends at 93 draws / 0x6af9435c, spawns 5 actors IDs 6..=10 (zombie pack
    // IDs 6,7 in pack 3; fallen1 pack IDs 8,9,10 in pack 4), owed 2.
    assert_eq!(tick2.tick, 2);
    assert_eq!(tick2.alive_before, 5);
    assert_eq!(tick2.planned, 3);
    assert_eq!(tick2.remaining_budget, -2);
    assert_eq!(tick2.owed, 2);
    assert_eq!(tick2.spawns.len(), 5);
    assert_eq!(
        tick2
            .spawns
            .iter()
            .map(|s| (s.monster_id.get(), s.kind, s.pack.pack_id.get()))
            .collect::<Vec<_>>(),
        vec![
            (6, MonsterKind::Zombie1, 3),
            (7, MonsterKind::Zombie1, 3),
            (8, MonsterKind::Fallen1, 4),
            (9, MonsterKind::Fallen1, 4),
            (10, MonsterKind::Fallen1, 4),
        ]
    );
    assert_eq!(resumed_rng.snapshot(StreamId::Gameplay).draws, 93);
    assert_eq!(resumed_rng.snapshot(StreamId::Gameplay).state, 0x6af9_435c);
    let history = resumed.step_history();
    assert_eq!(history.len(), 2);
    assert_eq!((history[0].start_draws, history[0].end_draws), (20, 68));
    assert_eq!((history[1].start_draws, history[1].end_draws), (71, 93));
    assert_eq!(history[1].alive_before, 5);
    assert_eq!(history[1].monster_allocated, 10);
    assert_eq!(history[1].pack_allocated, 4);
    assert_eq!(history[1].owed, 2);
    actors_from_spawns(&mut resumed_actors, &tick2.spawns, &content);
    resumed
        .sync_quiescent_context(&resumed_rng, &resumed_actors)
        .unwrap();
    resumed
        .validate()
        .expect("opening-hand tick-2 history validates");
    let checkpoint2 =
        DirectorCheckpoint::new(resumed.clone(), resumed_rng.clone(), &resumed_actors).unwrap();
    checkpoint2
        .validate_against(&resumed_rng, &resumed_actors)
        .unwrap();

    // Control without checkpoint resumes identically.
    let mut control = director;
    let mut control_rng = rng;
    let control_tick2 = control
        .step(
            DirectorInput {
                hero_position: hero,
            },
            &mut control_rng,
        )
        .unwrap();
    assert_eq!(control_tick2, tick2);
    assert_eq!(control_rng, resumed_rng);
}

#[test]
fn alternate_world_draw_history_is_legitimate_and_accepted() {
    // Deep review Blocker 1 qualification: the tick-2 draw shift (19,669 intervening
    // gameplay draws after tick 1) is reachable through the public API by other world
    // phases, so it is a valid alternate history, not a rejected tamper. The director
    // audits its own step intervals against the supplied quiescent RNG/actor snapshot; it
    // does not authenticate other world-phase draw history.
    let seed = 0x1234_5678u32;
    let hero = zero();
    let content = content();
    let (mut director, mut rng, _) = fresh(seed, hero);
    let tick1 = director
        .step(
            DirectorInput {
                hero_position: hero,
            },
            &mut rng,
        )
        .unwrap();
    let mut actors = Vec::new();
    actors_from_spawns(&mut actors, &tick1.spawns, &content);
    assert_eq!(rng.snapshot(StreamId::Gameplay).draws, 68);
    assert_eq!(rng.snapshot(StreamId::Gameplay).state, 0xc1ba_5a6f);

    for _ in 0..19_669 {
        rng.draw_gameplay().unwrap();
    }
    assert_eq!(rng.snapshot(StreamId::Gameplay).draws, 19_737);
    assert_eq!(rng.snapshot(StreamId::Gameplay).state, 0x7f1b_8f48);
    director.sync_quiescent_context(&rng, &actors).unwrap();
    assert_eq!(director.rng_draws(), 19_737);
    let checkpoint1 = DirectorCheckpoint::new(director.clone(), rng.clone(), &actors).unwrap();
    checkpoint1.validate().unwrap();

    let tick2 = director
        .step(
            DirectorInput {
                hero_position: hero,
            },
            &mut rng,
        )
        .unwrap();
    // Independently re-derived: at 19737 draws the next eight Blood Moor picks are all
    // held by the ranged cap, so tick 2 consumes 8 draws and allocates nothing.
    assert_eq!(tick2.tick, 2);
    assert_eq!(tick2.alive_before, 5);
    assert_eq!(tick2.planned, 3);
    assert_eq!(tick2.remaining_budget, 3);
    assert!(tick2.spawns.is_empty());
    assert!(tick2.scenery.is_empty());
    assert_eq!(rng.snapshot(StreamId::Gameplay).draws, 19_745);
    assert_eq!(rng.snapshot(StreamId::Gameplay).state, 0xe877_5ef0);
    let history = director.step_history();
    assert_eq!(
        (history[1].start_draws, history[1].end_draws),
        (19_737, 19_745)
    );
    assert_eq!(history[1].alive_before, 5);
    assert_eq!(history[1].monster_allocated, 5);
    assert_eq!(history[1].pack_allocated, 2);
    assert_eq!(history[1].scenery_allocated, 10);
    assert_eq!(history[1].owed, 0);

    director.sync_quiescent_context(&rng, &actors).unwrap();
    let checkpoint2 = DirectorCheckpoint::new(director.clone(), rng.clone(), &actors).unwrap();
    checkpoint2.validate().unwrap();
    checkpoint2.validate_against(&rng, &actors).unwrap();
    let restored: DirectorCheckpoint =
        serde_json::from_str(&serde_json::to_string(&checkpoint2).unwrap()).unwrap();
    let (mut resumed, mut resumed_rng, mut resumed_actors) = restored.into_parts_with_actors();
    assert_eq!(resumed_actors, actors);
    // Golden continuation from the public alternate history: tick 3 starts at 19745,
    // spawns three fallen1 IDs 6,7,8 in pack 3 (14 draws), ends at 19759 / 0xe0d80a56.
    let tick3 = resumed
        .step(
            DirectorInput {
                hero_position: hero,
            },
            &mut resumed_rng,
        )
        .unwrap();
    assert_eq!(tick3.tick, 3);
    assert_eq!(tick3.alive_before, 5);
    assert_eq!(
        tick3
            .spawns
            .iter()
            .map(|s| (s.monster_id.get(), s.kind, s.pack.pack_id.get()))
            .collect::<Vec<_>>(),
        vec![
            (6, MonsterKind::Fallen1, 3),
            (7, MonsterKind::Fallen1, 3),
            (8, MonsterKind::Fallen1, 3),
        ]
    );
    assert_eq!(resumed_rng.snapshot(StreamId::Gameplay).draws, 19_759);
    assert_eq!(resumed_rng.snapshot(StreamId::Gameplay).state, 0xe0d8_0a56);
    // Matching uninterrupted control gives the same outcome and IDs (no reuse < 6).
    let mut control = director;
    let mut control_rng = rng;
    let control_tick3 = control
        .step(
            DirectorInput {
                hero_position: hero,
            },
            &mut control_rng,
        )
        .unwrap();
    assert_eq!(control_tick3, tick3);
    assert_eq!(control_rng, resumed_rng);
    actors_from_spawns(&mut resumed_actors, &tick3.spawns, &content);
    assert_eq!(resumed_actors.len(), 8);
}

#[test]
fn repro_tick2_scenery_live_before_must_be_ten_even_with_legal_post_tick2_removal() {
    // Deep review request ff95f172 remaining blocker: seed 0x12345678, fresh director,
    // step ticks 1+2, remove prop id 7 after tick 2 (legal public API), sync the full actor
    // set, checkpoint; editing only step_history[1].scenery_live_before to 9 previously
    // deserialized, validated and validate_against-accepted. But tick-0/tick-1 removals
    // are forbidden and tick 1 always fills to PROP_CAP=10, so tick 2 must start at ten.
    let seed = 0x1234_5678u32;
    let hero = zero();
    let content = content();
    let (mut director, mut rng, init_scenery) = fresh(seed, hero);
    let tick1 = director
        .step(
            DirectorInput {
                hero_position: hero,
            },
            &mut rng,
        )
        .unwrap();
    let mut actors = Vec::new();
    actors_from_spawns(&mut actors, &tick1.spawns, &content);
    // Public API rejects removing prop 7 during the tick-1 (pre-tick-2) window.
    let before = director.clone();
    assert!(matches!(
        director.remove_scenery(SceneryId::new(7)),
        Err(DirectorError::InvalidState(_))
    ));
    assert_eq!(director, before);
    assert_eq!(director.scenery().len(), 10);

    let tick2 = director
        .step(
            DirectorInput {
                hero_position: hero,
            },
            &mut rng,
        )
        .unwrap();
    actors_from_spawns(&mut actors, &tick2.spawns, &content);
    assert_eq!(director.ticks(), 2);
    assert_eq!(actors.len(), 9);
    assert_eq!(rng.snapshot(StreamId::Gameplay).draws, 86);
    assert_eq!(rng.snapshot(StreamId::Gameplay).state, 0x6ec8_eda9);
    assert_eq!(director.step_history()[1].scenery_live_before, 10);
    assert_eq!(director.scenery().len(), 10);

    // Legal post-tick-2 removal of prop id 7 via the public API: tombstones 7..=7, live
    // count 9, cumulative totals unchanged (10 allocated / next 11).
    let removed = director.remove_scenery(SceneryId::new(7)).unwrap();
    assert_eq!(removed.scenery_id, SceneryId::new(7));
    assert_eq!(removed.origin, SceneryOrigin::PlaceProps);
    assert!(director.scenery().iter().all(|s| s.scenery_id.get() != 7));
    assert_eq!(director.scenery().len(), 9);
    assert_eq!(director.scenery_allocated(), 10);
    assert_eq!(director.next_scenery_id(), 11);
    assert_eq!(
        director.removed_scenery_ranges(),
        &[d2s_sim::director::RemovedRange { start: 7, end: 7 }]
    );
    assert_eq!(director.step_history()[1].scenery_live_before, 10);
    assert_eq!(rng.snapshot(StreamId::Gameplay).draws, 86);

    // Baseline checkpoint validates and stores tick-2 scenery_live_before = 10.
    director.sync_quiescent_context(&rng, &actors).unwrap();
    let checkpoint = DirectorCheckpoint::new(director.clone(), rng.clone(), &actors).unwrap();
    checkpoint.validate().unwrap();
    checkpoint.validate_against(&rng, &actors).unwrap();
    let valid = serde_json::to_value(&checkpoint).unwrap();
    assert_eq!(
        valid["director"]["step_history"][1]["scenery_live_before"],
        json!(10)
    );
    assert_eq!(
        valid["director"]["scenery_removed"],
        json!([{"start": 7, "end": 7}])
    );
    assert_eq!(valid["director"]["scenery_allocated"], json!(10));

    // Repro: edit ONLY step_history[1].scenery_live_before to 9. The encoded history claims
    // prop 7 was already gone when tick 2 began (destroyed during the forbidden tick-0/1
    // window), even though the later removal and final live set are consistent.
    let mut tampered = valid.clone();
    tampered["director"]["step_history"][1]["scenery_live_before"] = json!(9);
    let checkpoint_error =
        serde_json::from_value::<DirectorCheckpoint>(tampered.clone()).unwrap_err();
    let text = checkpoint_error.to_string();
    assert!(
        text.contains("StepHistoryInvalid"),
        "expected typed history rejection, got {text}"
    );
    assert!(
        text.contains("tick 2 must start with the deterministic ten live props"),
        "expected tick-2 ten-prop rejection, got {text}"
    );
    let director_error =
        serde_json::from_value::<Director>(tampered["director"].clone()).unwrap_err();
    let director_text = director_error.to_string();
    assert!(
        director_text.contains("StepHistoryInvalid"),
        "{director_text}"
    );
    assert!(
        director_text.contains("tick 2 must start with the deterministic ten live props"),
        "{director_text}"
    );
    // A typed rejection also applies to a longer history where tick 2 is followed by many
    // later ticks and legal removals: the tick-2 record is still exact.
    let mut longer = valid.clone();
    longer["director"]["step_history"][1]["scenery_live_before"] = json!(9);
    assert!(serde_json::from_value::<DirectorCheckpoint>(longer).is_err());

    // Malformed/truncated histories do not panic and fail with normal typed errors.
    for history in [
        json!([]),
        json!([valid["director"]["step_history"][0]]),
        json!([valid["director"]["step_history"][1]]),
    ] {
        let mut v = valid.clone();
        v["director"]["step_history"] = history;
        let err = serde_json::from_value::<DirectorCheckpoint>(v).unwrap_err();
        let text = err.to_string();
        assert!(
            text.contains("StepHistoryInvalid") || text.contains("missing field"),
            "malformed history must fail typed without panicking: {text}"
        );
    }
    // Tick 2 record with the wrong tick number but scenery_live_before=9: still typed.
    let mut wrong_tick = valid.clone();
    wrong_tick["director"]["step_history"][1]["scenery_live_before"] = json!(9);
    wrong_tick["director"]["step_history"][1]["tick"] = json!(3);
    assert!(serde_json::from_value::<DirectorCheckpoint>(wrong_tick).is_err());
    // A scenery_live_before above ten at tick 2 is likewise rejected.
    let mut above = valid.clone();
    above["director"]["step_history"][1]["scenery_live_before"] = json!(11);
    assert!(serde_json::from_value::<DirectorCheckpoint>(above).is_err());

    // Positive control: original checkpoint is untouched, validates against the exact RNG
    // and actor context, restores through into_parts_with_actors, and continues identically
    // to the uninterrupted control (same draws, spawns and scenery outcome). The legal
    // post-tick-2 removal persists in later history (tick 3.. starts at 9 live props) and
    // tick 31 places exactly one replacement id 11, all still validating.
    assert_eq!(checkpoint.validate(), Ok(()));
    assert_eq!(checkpoint.validate_against(&rng, &actors), Ok(()));
    let restored: DirectorCheckpoint =
        serde_json::from_str(&serde_json::to_string(&checkpoint).unwrap()).unwrap();
    let (mut resumed, mut resumed_rng, mut resumed_actors) = restored.into_parts_with_actors();
    assert_eq!(resumed_actors, actors);
    let mut control = director;
    let mut control_rng = rng.clone();

    let control_tick3 = control
        .step(
            DirectorInput {
                hero_position: hero,
            },
            &mut control_rng,
        )
        .unwrap();
    let resumed_tick3 = resumed
        .step(
            DirectorInput {
                hero_position: hero,
            },
            &mut resumed_rng,
        )
        .unwrap();
    assert_eq!(resumed_tick3, control_tick3);
    assert_eq!(resumed_rng, control_rng);
    // Nine live actors fill the opening floor: tick 3 spawns nothing and consumes no draws.
    assert_eq!(resumed_tick3.alive_before, 9);
    assert!(resumed_tick3.spawns.is_empty());
    assert!(resumed_tick3.scenery.is_empty());
    assert_eq!(resumed_rng.snapshot(StreamId::Gameplay).draws, 86);
    assert_eq!(resumed_rng.snapshot(StreamId::Gameplay).state, 0x6ec8_eda9);
    assert_eq!(resumed.step_history()[2].scenery_live_before, 9);
    assert_eq!(resumed.step_history()[1].scenery_live_before, 10);

    // Continue both to tick 31: the legal missing prop is replaced once (id 11, 4 draws),
    // with tick 2 still recorded as starting at ten and later ticks starting at nine.
    let mut tick31_scenery = None;
    for tick in 4..=31u64 {
        let c = control
            .step(
                DirectorInput {
                    hero_position: hero,
                },
                &mut control_rng,
            )
            .unwrap();
        let r = resumed
            .step(
                DirectorInput {
                    hero_position: hero,
                },
                &mut resumed_rng,
            )
            .unwrap();
        assert_eq!(r, c);
        actors_from_spawns(&mut resumed_actors, &r.spawns, &content);
        if tick == 31 {
            assert_eq!(r.scenery.len(), 1);
            assert_eq!(r.scenery[0].scenery_id, SceneryId::new(11));
            tick31_scenery = Some(r.scenery[0].clone());
        } else {
            assert!(c.spawns.is_empty());
            assert!(r.scenery.is_empty());
        }
    }
    assert!(tick31_scenery.is_some());
    assert_eq!(resumed_rng, control_rng);
    assert_eq!(resumed_rng.snapshot(StreamId::Gameplay).draws, 90);
    assert_eq!(resumed_rng.snapshot(StreamId::Gameplay).state, 0x2376_d57d);
    // The single replacement keeps the exact source-derived placement fields from the
    // 31st-tick four draws (extra 2431789077, angle 1186788400 -> turn 18108,
    // randomProp 141273106 -> Barrel, skill draw 3883681085).
    let placed = tick31_scenery.unwrap();
    assert_eq!(placed.kind, SceneryKind::Barrel);
    assert_eq!(placed.angle_turn, Turn::from_raw(18_108));
    assert_eq!(placed.radius_raw, 53_855_988);
    assert_eq!(placed.skill_cooldown_draw, 3_883_681_085);
    assert_eq!(placed.origin, SceneryOrigin::PlaceProps);
    assert_eq!(placed.spawned_tick, 31);
    assert_eq!(resumed.ticks(), 31);
    assert_eq!(resumed.step_history()[1].scenery_live_before, 10);
    assert_eq!(resumed.step_history()[30].scenery_live_before, 9);
    assert_eq!(resumed.scenery().len(), 10);
    assert_eq!(
        resumed
            .scenery()
            .iter()
            .map(|s| s.scenery_id.get())
            .collect::<Vec<_>>(),
        vec![1, 2, 3, 4, 5, 6, 8, 9, 10, 11]
    );
    assert_eq!(resumed.scenery_allocated(), 11);
    assert_eq!(resumed.next_scenery_id(), 12);
    assert_eq!(&resumed.scenery()[..5], &init_scenery[..]);
    resumed
        .sync_quiescent_context(&resumed_rng, &resumed_actors)
        .unwrap();
    let end_checkpoint =
        DirectorCheckpoint::new(resumed.clone(), resumed_rng.clone(), &resumed_actors).unwrap();
    end_checkpoint.validate().unwrap();
    end_checkpoint
        .validate_against(&resumed_rng, &resumed_actors)
        .unwrap();
    let end_value = serde_json::to_value(&end_checkpoint).unwrap();
    assert_eq!(
        end_value["director"]["step_history"][1]["scenery_live_before"],
        json!(10)
    );
    assert_eq!(
        end_value["director"]["step_history"][30]["scenery_live_before"],
        json!(9)
    );
    let mut end_tampered = end_value;
    end_tampered["director"]["step_history"][1]["scenery_live_before"] = json!(9);
    assert!(serde_json::from_value::<DirectorCheckpoint>(end_tampered).is_err());
}
