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
    FIELD_RADIUS_RAW, FIELD_SPAWN_RADIUS_RAW, FIRST_EVENT_TICK, INITIAL_DIRECTOR_GENERATION,
    LAST_SUPPORTED_TICK, MAX_OWED, NORMAL_ACT_STREAM_ID, SceneryKind, UnsupportedEncounter,
    act_one_phase_at_tick, blood_moor_pick, blood_moor_pick_slot, centered_offset_raw,
    normal_field_minimum_at_minute, normal_opening_batch_at_tick, normal_opening_floor_at_tick,
    normal_opening_ranged_cap_at_tick, normal_players_at_tick, roll_inclusive, scaled_fraction_raw,
    turn_from_angle_draw,
};
use d2s_sim::ids::{MAX_SAFE_INTEGER, TICKS_PER_SECOND};
use d2s_sim::monster::{MonsterActor, MonsterId, MonsterKind};
use d2s_sim::rng::{RngError, RngStreams, StreamId};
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
        for scenery in &init.initial_scenery {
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
        assert!(!director.ranged_held());
        assert!(director.actors().is_empty());
    }

    // Golden state after construction for the integration seed.
    let (_, rng, _) = fresh(0x1234_5678, zero());
    assert_eq!(rng.snapshot(StreamId::Gameplay).state, 0x4993_7c7f);
    assert_eq!(rng.snapshot(StreamId::Gameplay).draws, 20);
}

#[test]
fn construction_is_atomic_on_rng_draw_and_act_began_bounds() {
    // Draw counter at the canonical safe-integer maximum: first draw fails typed, no
    // director produced, and the original RNG (state/draws/begun/streams) is unchanged.
    let base = RngStreams::new(0x1234_5678).unwrap();
    let mut value = serde_json::to_value(&base).unwrap();
    value["gameplay"]["draws"] = json!(MAX_SAFE_INTEGER);
    let mut rng: RngStreams = serde_json::from_value(value).unwrap();
    let before = rng.clone();
    assert_eq!(
        Director::start_normal_act_i(&content(), &mut rng, zero()),
        Err(DirectorError::Rng(RngError::CounterOutOfBounds {
            stream: "gameplay"
        }))
    );
    assert_eq!(rng, before);

    // actBegan begin counter at u32::MAX: the 20 scenery draws succeed on the staged
    // clone, then actBegan fails; the whole construction commits nothing.
    let mut value = serde_json::to_value(&base).unwrap();
    value["gameplay"]["begun"] = json!({"5": u32::MAX});
    let mut rng: RngStreams = serde_json::from_value(value).unwrap();
    let before = rng.clone();
    assert_eq!(
        Director::start_normal_act_i(&content(), &mut rng, zero()),
        Err(DirectorError::Rng(RngError::ActBeganCounterOutOfBounds {
            stream: "gameplay"
        }))
    );
    assert_eq!(rng, before);
    assert_eq!(rng.snapshot(StreamId::Gameplay).draws, 0);

    // Geometry overflow during initial scenery placement also rolls back the staged RNG.
    let mut rng = RngStreams::new(0x1234_5678).unwrap();
    let before = rng.clone();
    let at_bound = WorldPoint::from_raw(0x7FFE_0000, 0x7FFE_0000).unwrap();
    let err = Director::start_normal_act_i(&content(), &mut rng, at_bound).unwrap_err();
    assert!(matches!(err, DirectorError::Geometry(_)), "got {err:?}");
    assert_eq!(rng, before);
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
    hero: WorldPoint,
    scenery: &[d2s_sim::director::ScenerySpawnRequest],
) {
    assert_eq!(scenery.len(), expected_count);
    for item in scenery {
        // placeProps order: extra radius argument, default angle, randomProp, skill draw.
        let extra_raw = rr.next_raw();
        let angle_raw = rr.next_raw();
        let kind_raw = rr.next_raw();
        let skill_raw = rr.next_raw();
        let turn = expected_turn(angle_raw);
        let radius_raw =
            FIELD_SPAWN_RADIUS_RAW + 40 * 65_536 + expected_scaled_fraction_raw(extra_raw, 300);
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
    }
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
    assert_scenery_list(&mut rr, 5, hero, &outcome.scenery);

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
    assert_scenery_list(&mut rr, 5, hero, &outcome.scenery);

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

fn scripted_run(
    seed: u32,
    hero: WorldPoint,
    ticks: u64,
    remove_all_at: &[u64],
) -> (Director, RngStreams, Vec<String>) {
    let (mut director, mut rng, _) = fresh(seed, hero);
    let mut trace = Vec::new();
    for tick in 1..=ticks {
        if remove_all_at.contains(&tick) {
            let ids: Vec<MonsterId> = director.actors().iter().map(|a| a.monster_id).collect();
            for id in ids {
                director.remove_actor(id).unwrap();
            }
        }
        let outcome = director
            .step(
                DirectorInput {
                    hero_position: hero,
                },
                &mut rng,
            )
            .unwrap();
        trace.push(format!(
            "{}:{}:{}:{:?}:{}:{}",
            outcome.tick,
            outcome.spawns.len(),
            outcome.remaining_budget,
            outcome
                .spawns
                .iter()
                .map(|r| (r.monster_id.get(), r.kind))
                .collect::<Vec<_>>(),
            outcome.scenery.len(),
            outcome.owed
        ));
        let checkpoint = DirectorCheckpoint::new(director.clone(), rng.clone()).unwrap();
        trace.push(serde_json::to_string(&checkpoint).unwrap());
    }
    (director, rng, trace)
}

#[test]
fn checkpoint_save_resume_continues_identically_without_reroll_or_id_reuse() {
    let seed = 0x1234_5678u32;
    let hero = WorldPoint::from_units(3, -2).unwrap();
    let removal_plan = [2u64, 4, 7];

    // Uninterrupted reference run.
    let (final_director, final_rng, full_trace) = scripted_run(seed, hero, 10, &removal_plan);

    // Run to tick 2, pause, serialize strict checkpoint, restore, continue with identical
    // removal plan; every subsequent outcome and checkpoint byte string must match.
    let (mut director, mut rng, _) = fresh(seed, hero);
    let mut resumed_trace = Vec::new();
    for tick in 1..=2u64 {
        if removal_plan.contains(&tick) {
            let ids: Vec<MonsterId> = director.actors().iter().map(|a| a.monster_id).collect();
            for id in ids {
                director.remove_actor(id).unwrap();
            }
        }
        let outcome = director
            .step(
                DirectorInput {
                    hero_position: hero,
                },
                &mut rng,
            )
            .unwrap();
        resumed_trace.push(format!(
            "{}:{}:{}:{:?}:{}:{}",
            outcome.tick,
            outcome.spawns.len(),
            outcome.remaining_budget,
            outcome
                .spawns
                .iter()
                .map(|r| (r.monster_id.get(), r.kind))
                .collect::<Vec<_>>(),
            outcome.scenery.len(),
            outcome.owed
        ));
        let checkpoint = DirectorCheckpoint::new(director.clone(), rng.clone()).unwrap();
        resumed_trace.push(serde_json::to_string(&checkpoint).unwrap());
    }
    let checkpoint = DirectorCheckpoint::new(director.clone(), rng.clone()).unwrap();
    let json = serde_json::to_string(&checkpoint).unwrap();
    // Byte equality across separate serializations (deterministic field order / integers).
    assert_eq!(json, serde_json::to_string(&checkpoint).unwrap());
    let restored: DirectorCheckpoint = serde_json::from_str(&json).unwrap();
    assert_eq!(restored, checkpoint);
    assert_eq!(restored.validate(), Ok(()));
    let (mut director, mut rng) = restored.into_parts();
    assert_eq!(director.ticks(), 2);
    assert!(director.next_monster_id() > 1);
    // No reroll: resuming must not duplicate ids or roll back the high-water counter.
    let high_water = director.next_monster_id();
    for tick in 3..=10u64 {
        if removal_plan.contains(&tick) {
            let ids: Vec<MonsterId> = director.actors().iter().map(|a| a.monster_id).collect();
            for id in ids {
                director.remove_actor(id).unwrap();
            }
        }
        let outcome = director
            .step(
                DirectorInput {
                    hero_position: hero,
                },
                &mut rng,
            )
            .unwrap();
        if tick == 4 {
            // tick 4 removes the field (from tick 1 spawns), so it re-spawns ids above the
            // preserved high-water; never 1..N again.
            for request in &outcome.spawns {
                assert!(u64::from(request.monster_id.get()) >= high_water);
            }
        }
        resumed_trace.push(format!(
            "{}:{}:{}:{:?}:{}:{}",
            outcome.tick,
            outcome.spawns.len(),
            outcome.remaining_budget,
            outcome
                .spawns
                .iter()
                .map(|r| (r.monster_id.get(), r.kind))
                .collect::<Vec<_>>(),
            outcome.scenery.len(),
            outcome.owed
        ));
        let checkpoint = DirectorCheckpoint::new(director.clone(), rng.clone()).unwrap();
        resumed_trace.push(serde_json::to_string(&checkpoint).unwrap());
    }
    assert_eq!(resumed_trace, full_trace);
    assert_eq!(director, final_director);
    assert_eq!(rng, final_rng);

    // Two fresh runs produce identical outcome and checkpoint bytes.
    let (_, _, trace_a) = scripted_run(seed, hero, 10, &removal_plan);
    let (_, _, trace_b) = scripted_run(seed, hero, 10, &removal_plan);
    assert_eq!(trace_a, trace_b);
}

// ---------------------------------------------------------------------------
// Strict serde schema / tamper rejection (positive and negative)
// ---------------------------------------------------------------------------

fn tick_one_checkpoint_value() -> (Value, Director, RngStreams) {
    let (mut director, mut rng, _) = fresh(0x1234_5678, zero());
    director
        .step(
            DirectorInput {
                hero_position: zero(),
            },
            &mut rng,
        )
        .unwrap();
    let checkpoint = DirectorCheckpoint::new(director.clone(), rng.clone()).unwrap();
    let value = serde_json::to_value(&checkpoint).unwrap();
    (value, director, rng)
}

#[test]
fn checkpoint_serde_rejects_unknown_schema_fields_and_tampering() {
    let (valid, _director, _rng) = tick_one_checkpoint_value();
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
    v.as_object_mut().unwrap().remove("rng");
    assert_rejected("missing rng field", v);
    let mut v = valid.clone();
    v["director"].as_object_mut().unwrap().remove("actors");
    assert_rejected("missing actors field", v);

    // Schema, act, generation, tick/phase, event cursor, timers, counters and bounds.
    let mut v = valid.clone();
    v["schema_version"] = json!(2);
    assert_rejected("checkpoint schema 2", v);
    let mut v = valid.clone();
    v["director"]["schema"] = json!(2);
    assert_rejected("director schema 2", v);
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
    v["director"]["next_event_index"] = json!(99);
    assert_rejected("event cursor out of range", v);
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
    v["director"]["next_monster_id"] = json!(5); // actors include id 5
    assert_rejected("next_monster_id at live actor", v);
    let mut v = valid.clone();
    v["director"]["next_pack_id"] = json!(0);
    assert_rejected("next_pack_id zero", v);
    let mut v = valid.clone();
    v["director"]["next_pack_id"] = json!(2); // pack 2 live
    assert_rejected("next_pack_id at live pack", v);
    let mut v = valid.clone();
    v["director"]["owed"] = json!(MAX_OWED + 1);
    assert_rejected("owed bound", v);
    let mut v = valid.clone();
    v["director"]["breakable_props_alive"] = json!(11);
    assert_rejected("props bound", v);
    let mut v = valid.clone();
    v["director"]["ranged_held"] = json!("yes");
    assert_rejected("wrong primitive type", v);

    // Actor identity/order/kind/membership invariants.
    let mut v = valid.clone();
    v["director"]["actors"][0]["monster_id"] = json!(0);
    assert_rejected("actor id zero", v);
    let mut v = valid.clone();
    v["director"]["actors"][1]["monster_id"] = json!(1);
    assert_rejected("duplicate actor id", v);
    let mut v = valid.clone();
    v["director"]["actors"].as_array_mut().unwrap().swap(0, 1);
    assert_rejected("unsorted actor ids", v);
    let mut v = valid.clone();
    v["director"]["actors"][0]["pool_kind"] = json!("quillrat1");
    assert_rejected("unsupported actor kind", v);
    let mut v = valid.clone();
    v["director"]["actors"][0]["pack_id"] = json!(0);
    assert_rejected("actor pack id zero", v);
    let mut v = valid.clone();
    v["director"]["actors"][0]["pack_id"] = json!(3); // == next_pack_id
    assert_rejected("actor pack id at high-water", v);
    let mut v = valid.clone();
    v["director"]["actors"][0]["spawned_tick"] = json!(0);
    assert_rejected("actor spawn tick zero", v);
    let mut v = valid.clone();
    v["director"]["actors"][0]["spawned_tick"] = json!(2); // > director ticks 1
    assert_rejected("actor spawn tick beyond ticks", v);
    let mut v = valid.clone();
    v["director"]["actors"][0]["member_index"] = json!(16);
    assert_rejected("member index bound", v);
    let mut v = valid.clone();
    v["director"]["actors"][1]["party_index"] = json!(16);
    assert_rejected("party index bound", v);
    // Duplicate (pack_id, member_index, party_index) triple with distinct ids.
    let mut v = valid.clone();
    v["director"]["actors"][1]["monster_id"] = json!(2);
    v["director"]["actors"][1]["party_index"] = Value::Null;
    assert_rejected("duplicate membership triple", v);

    // RNG snapshot integrity is validated by the checkpoint envelope.
    let mut v = valid.clone();
    v["rng"]["gameplay"]["seed"] = json!(0x1234_5679);
    assert_rejected("rng seed mismatch", v);
    let mut v = valid.clone();
    v["rng"]["gameplay"]["draws"] = json!(MAX_SAFE_INTEGER + 1);
    assert_rejected("rng draws past safe integer", v);
    let mut v = valid.clone();
    v["rng"]["item_ids"]["seed"] = json!(1);
    assert_rejected("item stream seed tamper", v);

    // A direct Director deserialize applies the same validation.
    let direct = valid.clone();
    let director_value = direct["director"].clone();
    assert!(serde_json::from_value::<Director>(director_value.clone()).is_ok());
    let mut tampered_director = director_value;
    tampered_director["next_monster_id"] = json!(0);
    assert!(serde_json::from_value::<Director>(tampered_director).is_err());
}

#[test]
fn step_rollback_on_rng_boundary_identity_exhaustion_and_geometry() {
    let hero = zero();
    // Tick 2 after clearing the field consumes draws: hold the gameplay stream at MAX-1
    // so the first draw succeeds and a later draw fails; rollback must restore MAX-1.
    let (mut director, mut rng, _) = fresh(0x1234_5678, hero);
    director
        .step(
            DirectorInput {
                hero_position: hero,
            },
            &mut rng,
        )
        .unwrap();
    let ids: Vec<MonsterId> = director.actors().iter().map(|a| a.monster_id).collect();
    for id in ids {
        director.remove_actor(id).unwrap();
    }
    let checkpoint = DirectorCheckpoint::new(director.clone(), rng.clone()).unwrap();
    let value = serde_json::to_value(&checkpoint).unwrap();

    // At MAX draws the next needed draw is rejected; state and RNG unchanged.
    let mut v = value.clone();
    v["rng"]["gameplay"]["draws"] = json!(MAX_SAFE_INTEGER);
    let restored: DirectorCheckpoint = serde_json::from_value(v).unwrap();
    let (mut d, mut r) = restored.into_parts();
    let d_before = d.clone();
    let r_before = r.clone();
    assert_eq!(
        d.step(
            DirectorInput {
                hero_position: hero
            },
            &mut r
        ),
        Err(DirectorError::Rng(RngError::CounterOutOfBounds {
            stream: "gameplay"
        }))
    );
    assert_eq!(d, d_before);
    assert_eq!(r, r_before);
    assert_eq!(r.snapshot(StreamId::Gameplay).draws, MAX_SAFE_INTEGER);

    // One draw of headroom: first draw mutates the staged clone, second fails; rollback.
    let mut v = value.clone();
    v["rng"]["gameplay"]["draws"] = json!(MAX_SAFE_INTEGER - 1);
    let restored: DirectorCheckpoint = serde_json::from_value(v).unwrap();
    let (mut d, mut r) = restored.into_parts();
    let d_before = d.clone();
    let r_before = r.clone();
    assert_eq!(
        d.step(
            DirectorInput {
                hero_position: hero
            },
            &mut r
        ),
        Err(DirectorError::Rng(RngError::CounterOutOfBounds {
            stream: "gameplay"
        }))
    );
    assert_eq!(d, d_before);
    assert_eq!(r, r_before);
    assert_eq!(r.snapshot(StreamId::Gameplay).draws, MAX_SAFE_INTEGER - 1);

    // A quiet tick (field full) needs no draw and succeeds even at MAX draws.
    let (mut director, mut rng, _) = fresh(0xdead_beef, hero);
    director
        .step(
            DirectorInput {
                hero_position: hero,
            },
            &mut rng,
        )
        .unwrap();
    let checkpoint = DirectorCheckpoint::new(director, rng).unwrap();
    let mut v = serde_json::to_value(&checkpoint).unwrap();
    v["rng"]["gameplay"]["draws"] = json!(MAX_SAFE_INTEGER);
    let restored: DirectorCheckpoint = serde_json::from_value(v).unwrap();
    let (mut d, mut r) = restored.into_parts();
    let outcome = d
        .step(
            DirectorInput {
                hero_position: hero,
            },
            &mut r,
        )
        .unwrap();
    assert_eq!(outcome.tick, 2);
    assert!(outcome.spawns.is_empty());
    assert_eq!(r.snapshot(StreamId::Gameplay).draws, MAX_SAFE_INTEGER);

    // MonsterId exhaustion: high-water at u32::MAX allows one final id then fails; the
    // whole multi-pack step rolls back (no partial id/state/RNG commit).
    let (mut director, mut rng, _) = fresh(0x1234_5678, hero);
    director
        .step(
            DirectorInput {
                hero_position: hero,
            },
            &mut rng,
        )
        .unwrap();
    let ids: Vec<MonsterId> = director.actors().iter().map(|a| a.monster_id).collect();
    for id in ids {
        director.remove_actor(id).unwrap();
    }
    let checkpoint = DirectorCheckpoint::new(director, rng).unwrap();
    let mut v = serde_json::to_value(&checkpoint).unwrap();
    v["director"]["next_monster_id"] = json!(u64::from(u32::MAX));
    let restored: DirectorCheckpoint = serde_json::from_value(v).unwrap();
    let (mut d, mut r) = restored.into_parts();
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
    let mut v = serde_json::to_value(&checkpoint).unwrap();
    v["director"]["next_pack_id"] = json!(u64::from(u32::MAX) + 1);
    let restored: DirectorCheckpoint = serde_json::from_value(v).unwrap();
    let (mut d, mut r) = restored.into_parts();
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

    // Geometry overflow: hero at the positive world bound with an accepted pack angle
    // overflows the anchor; draws were made on the staged clone and must roll back.
    let (mut d, mut r, _) = fresh(0x1234_5678, zero());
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
}
