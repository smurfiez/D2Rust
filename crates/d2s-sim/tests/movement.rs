//! Source-evidenced Sorceress normal open-field movement contract tests.
//!
//! Exercises the registered public `d2s_sim::movement` API and
//! `d2s_model::geometry` primitives directly. Behavior comes from pinned build
//! `20261224.1` / `b9cdbd537` (`player.ts`, `config.ts`, `Game.ts`, `input.ts`,
//! `padControl.ts`, `gamepad.ts`): origin `(0, 0)`, facing east,
//! `BASE_SPEED = 150`, `TICK = 1 / 30` (exactly 5 world units / 327_680 raw
//! per full-speed tick), keyboard/touch direction normalized to full speed,
//! pad analog deflection preserving magnitude (already conditioned by
//! `stickVector` dead-zone/0.95 clamp to `<= 1` full deflection), open-field
//! `x += dx * speed * dt` with normalized facing, click-to-walk stopping at
//! residual distance strictly below `ARRIVE_DISTANCE = 6` world units, and
//! explicit typed rejection of source speed modifiers (`chillSlow` statuses:
//! `chill`, `frozen`, `webbed`, `decrepify`, `holyFreeze`).

use d2s_model::geometry::{
    GeometryError, MAX_WORLD_COORD_RAW, MIN_WORLD_COORD_RAW, Q16_16_SCALE, UnitVector, WorldCoord,
    WorldPoint, WorldVector,
};
use d2s_sim::movement::{
    ANALOG_MAGNITUDE_FULL_RAW, AnalogMagnitude, CLICK_STOP_DISTANCE_UNITS,
    HERO_MOVEMENT_SCHEMA_VERSION, HERO_SPEED_PER_TICK_RAW, HERO_SPEED_PER_TICK_UNITS,
    HERO_SPEED_UNITS_PER_SECOND, HeroMovement, InvalidMovementState, MotionEligibility,
    MotionStage, MoveIntent, MovementError, MovementModifier, MovementStep, SpeedModifierScope,
    UnsupportedMovement, advance_tick, base_step_with_modifiers, check_supported_modifiers,
};

fn coord_units(units: i32) -> WorldCoord {
    WorldCoord::from_units(units).expect("unit coordinate within bound")
}

fn coord_raw(raw: i32) -> WorldCoord {
    WorldCoord::from_raw(raw).expect("raw coordinate within bound")
}

fn point_units(x: i32, y: i32) -> WorldPoint {
    WorldPoint::from_units(x, y).expect("unit point within bound")
}

fn point_raw(x: i32, y: i32) -> WorldPoint {
    WorldPoint::from_raw(x, y).expect("raw point within bound")
}

fn vector_raw(dx: i32, dy: i32) -> WorldVector {
    WorldVector::from_raw(dx, dy).expect("raw vector within bound")
}

fn allowed() -> MotionEligibility {
    MotionEligibility::Allowed
}

fn diagonal_unit(sx: i32, sy: i32) -> UnitVector {
    UnitVector::normalize(WorldVector::from_units(sx, sy).expect("diagonal vector"))
        .expect("normalized diagonal")
}

fn diagonal_intent(sx: i32, sy: i32) -> MoveIntent {
    MoveIntent::direction_from_vector(WorldVector::from_units(sx, sy).expect("diagonal vector"))
        .expect("normalized diagonal intent")
}

fn assert_json_integer_only(value: &serde_json::Value) {
    match value {
        serde_json::Value::Number(number) => {
            assert!(
                number.is_i64() || number.is_u64(),
                "authoritative serialization must use integers only, found {number}"
            );
            assert!(
                !number.is_f64(),
                "no floating-point number may be serialized"
            );
        }
        serde_json::Value::Object(map) => {
            for (key, item) in map {
                assert!(!key.is_empty(), "serialized key must be non-empty");
                assert_json_integer_only(item);
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                assert_json_integer_only(item);
            }
        }
        serde_json::Value::String(_) | serde_json::Value::Bool(_) | serde_json::Value::Null => {}
    }
}

#[test]
fn constants_match_pinned_sorceress_source() {
    // config.ts: BASE_SPEED = 150, TICK = 1/30; player.ts starts at origin facing east.
    assert_eq!(HERO_SPEED_UNITS_PER_SECOND, 150);
    assert_eq!(HERO_SPEED_PER_TICK_UNITS, 5);
    assert_eq!(HERO_SPEED_PER_TICK_RAW, 327_680);
    assert_eq!(HERO_SPEED_PER_TICK_RAW, 5 * Q16_16_SCALE);
    assert_eq!(ANALOG_MAGNITUDE_FULL_RAW, 65_536);
    assert_eq!(CLICK_STOP_DISTANCE_UNITS, 6);
    assert_eq!(HERO_MOVEMENT_SCHEMA_VERSION, 1);
    assert_eq!(AnalogMagnitude::ZERO.raw(), 0);
    assert_eq!(AnalogMagnitude::FULL.raw(), ANALOG_MAGNITUDE_FULL_RAW);
    assert_eq!(AnalogMagnitude::default(), AnalogMagnitude::ZERO);
    assert!(AnalogMagnitude::ZERO.is_zero());
    assert!(!AnalogMagnitude::FULL.is_zero());
    assert_eq!(
        AnalogMagnitude::from_raw(32_768).expect("half").raw(),
        32_768
    );
    assert_eq!(
        AnalogMagnitude::from_raw(32_768)
            .expect("half")
            .effective_step()
            .expect("step")
            .raw(),
        163_840
    );
    assert_eq!(
        AnalogMagnitude::from_raw(16_384)
            .expect("quarter")
            .effective_step()
            .expect("step")
            .raw(),
        81_920
    );
    assert_eq!(
        AnalogMagnitude::FULL.effective_step().expect("step").raw(),
        HERO_SPEED_PER_TICK_RAW
    );
    assert_eq!(
        AnalogMagnitude::ZERO.effective_step().expect("step").raw(),
        0
    );
    assert_eq!(
        AnalogMagnitude::from_raw(-1),
        Err(MovementError::AnalogMagnitudeOutOfRange { raw: -1 })
    );
    assert_eq!(
        AnalogMagnitude::from_raw(ANALOG_MAGNITUDE_FULL_RAW + 1),
        Err(MovementError::AnalogMagnitudeOutOfRange { raw: 65_537 })
    );
    assert_eq!(
        WorldCoord::from_ratio(150, 30).expect("exact ratio").raw(),
        HERO_SPEED_PER_TICK_RAW
    );

    let initial = HeroMovement::new();
    assert_eq!(initial, HeroMovement::default());
    assert_eq!(initial, HeroMovement::INITIAL);
    assert_eq!(initial.position(), WorldPoint::ZERO);
    assert_eq!(initial.position().x.raw(), 0);
    assert_eq!(initial.position().y.raw(), 0);
    assert_eq!(initial.facing(), UnitVector::EAST);
    assert_eq!(initial.facing().raw_components(), (65_536, 0));
    assert_eq!(initial.stage(), MotionStage::Idle);
    assert_eq!(initial.click_target(), None);
    assert_eq!(initial.keyboard_direction(), None);
    assert_eq!(initial.validate(), Ok(()));
}

#[test]
fn zero_ticks_and_idle_intents_preserve_initial_position_and_facing() {
    let initial = HeroMovement::new();
    // Zero ticks: no time has advanced, state is exactly the initial state.
    assert_eq!(initial, HeroMovement::INITIAL);

    // Zero input / idle ticks: KeepCurrent with no stage and Stop both hold
    // position and east facing, never moving or resetting facing.
    for intent in [MoveIntent::KeepCurrent, MoveIntent::Stop] {
        let mut state = initial;
        for _ in 0..10 {
            let step = advance_tick(&state, intent, allowed()).expect("idle tick");
            assert!(!step.moved);
            assert_eq!(step.used, WorldVector::ZERO);
            assert_eq!(step.state, initial);
            assert_eq!(step.state.position(), WorldPoint::ZERO);
            assert_eq!(step.state.facing(), UnitVector::EAST);
            assert_eq!(step.state.facing().raw_components(), (65_536, 0));
            assert_eq!(step.state.stage(), MotionStage::Idle);
            state = step.state;
        }
        // Pure function: the previous state value was not mutated.
        assert_eq!(initial, HeroMovement::INITIAL);
    }
}

#[test]
fn east_full_speed_moves_exactly_five_world_units_every_tick() {
    let mut state = HeroMovement::new();
    let expected_step = WorldVector::from_raw(HERO_SPEED_PER_TICK_RAW, 0).expect("east step");
    assert_eq!(expected_step, vector_raw(327_680, 0));

    for tick in 1..=6 {
        let step = advance_tick(&state, MoveIntent::Direction(UnitVector::EAST), allowed())
            .expect("east tick");
        assert!(step.moved);
        assert_eq!(step.used, expected_step);
        assert_eq!(step.state.position().x.raw(), tick * 327_680);
        assert_eq!(step.state.position().y.raw(), 0);
        assert_eq!(step.state.facing(), UnitVector::EAST);
        assert_eq!(step.state.stage(), MotionStage::Direction(UnitVector::EAST));
        assert_eq!(step.state.click_target(), None);
        assert_eq!(
            step.state,
            HeroMovement::from_parts(
                point_raw(tick * 327_680, 0),
                UnitVector::EAST,
                MotionStage::Direction(UnitVector::EAST),
            )
            .expect("valid moving state")
        );
        state = step.state;
    }

    // KeepCurrent maintains the active keyboard direction at the same full speed.
    let step = advance_tick(&state, MoveIntent::KeepCurrent, allowed()).expect("held direction");
    assert!(step.moved);
    assert_eq!(step.used, expected_step);
    assert_eq!(step.state.position().x.raw(), 7 * 327_680);
    assert_eq!(step.state.facing(), UnitVector::EAST);

    // The inherent method is exactly the free pure function.
    let via_method = state
        .advance_tick(MoveIntent::KeepCurrent, allowed())
        .expect("method tick");
    let via_function =
        advance_tick(&state, MoveIntent::KeepCurrent, allowed()).expect("function tick");
    assert_eq!(via_method, via_function);
    assert!(via_method.moved);
    assert_eq!(via_method.state.position().x.raw(), 7 * 327_680);

    // No acceleration: the very first tick equals the steady-state tick, and the
    // applied displacement matches geometry's exact 150/30 test vector.
    let geometry_advance = WorldPoint::ZERO
        .advance_towards(
            UnitVector::EAST,
            WorldCoord::from_ratio(150, 30).expect("step"),
        )
        .expect("geometry advance");
    let first = advance_tick(
        &HeroMovement::new(),
        MoveIntent::Direction(UnitVector::EAST),
        allowed(),
    )
    .expect("first tick");
    assert_eq!(first.state.position(), geometry_advance.position);
    assert_eq!(first.used, geometry_advance.used);
}

#[test]
fn keyboard_diagonals_normalize_without_excessive_speed() {
    // Both diagonals and left-up: geometry normalizes (1,1) and (-1,-1) to
    // (46_341, 46_341) raw; the bounded 5-unit step is (231_704, 231_704) so
    // the whole used vector never exceeds the 327_680-raw step squared.
    for (sx, sy) in [(1, 1), (-1, 1), (-1, -1), (1, -1)] {
        let expected_unit = diagonal_unit(sx, sy);
        assert_eq!(expected_unit.raw_components(), (sx * 46_341, sy * 46_341));
        let intent = diagonal_intent(sx, sy);
        assert_eq!(intent, MoveIntent::Direction(expected_unit));

        let step = advance_tick(&HeroMovement::new(), intent, allowed()).expect("diagonal tick");
        assert!(step.moved);
        assert_eq!(
            step.used,
            vector_raw(sx * 231_704, sy * 231_704),
            "diagonal uses repaired bounded step from geometry"
        );
        assert_eq!(step.state.position(), point_raw(sx * 231_704, sy * 231_704));
        assert_eq!(
            step.state.facing(),
            expected_unit,
            "facing is a normalized diagonal, not an 8-way cardinal"
        );
        assert_eq!(
            step.state.facing().raw_components(),
            (sx * 46_341, sy * 46_341)
        );
        assert_ne!(step.state.facing().raw_x(), 0);
        assert_ne!(step.state.facing().raw_y(), 0);
        assert_eq!(step.state.stage(), MotionStage::Direction(expected_unit));

        // Diagonal speed squared stays at or below the cardinal 5-unit squared
        // distance and within geometry's documented bounded floor (no ~7.07
        // fast diagonal, no whole-vector speed excess).
        let diagonal_sq = 2u128 * 231_704u128 * 231_704u128;
        let cardinal_sq = 327_680u128 * 327_680u128;
        assert_eq!(step.used.length_squared(), diagonal_sq);
        assert!(
            diagonal_sq <= cardinal_sq,
            "diagonal must not exceed 5-unit step"
        );
        let shortfall = cardinal_sq - diagonal_sq;
        assert!(
            shortfall < 3 * 327_680,
            "diagonal speed shortfall {shortfall}"
        );
        assert_eq!(
            step.used,
            expected_unit
                .bounded_scaled(coord_units(5))
                .expect("bounded")
        );
    }

    // Raw bounded Q16 vector normalization (3, 4) composes geometry exactly.
    let expected =
        UnitVector::normalize(WorldVector::from_units(3, 4).expect("3,4")).expect("unit 3,4");
    let intent = MoveIntent::direction_from_vector(WorldVector::from_units(3, 4).expect("3,4"))
        .expect("normalized intent");
    assert_eq!(intent, MoveIntent::Direction(expected));
    let step = advance_tick(&HeroMovement::new(), intent, allowed()).expect("3,4 tick");
    let bounded = expected.bounded_scaled(coord_units(5)).expect("bounded");
    assert_eq!(step.used, bounded);
    assert_eq!(step.state.facing(), expected);
    assert_eq!(step.used.length_squared(), bounded.length_squared());
    assert!(step.used.length_squared() <= 327_680u128 * 327_680u128);
}

#[test]
fn stop_retains_position_and_facing_while_clearing_stage() {
    // Establish a moving diagonal facing, then Stop: position, facing and
    // zero displacement hold, stage becomes Idle.
    let moved = advance_tick(&HeroMovement::new(), diagonal_intent(-1, -1), allowed())
        .expect("left-up move")
        .state;
    assert_eq!(moved.facing().raw_components(), (-46_341, -46_341));
    let position_before = moved.position();

    let stopped = advance_tick(&moved, MoveIntent::Stop, allowed()).expect("stop");
    assert!(!stopped.moved);
    assert_eq!(stopped.used, WorldVector::ZERO);
    assert_eq!(stopped.state.position(), position_before);
    assert_eq!(stopped.state.facing().raw_components(), (-46_341, -46_341));
    assert_eq!(stopped.state.stage(), MotionStage::Idle);
    assert_eq!(stopped.state.click_target(), None);
    assert_eq!(stopped.state.keyboard_direction(), None);

    // Further Stop/KeepCurrent ticks from the tiny held state never move or reset facing.
    let mut state = stopped.state;
    for intent in [MoveIntent::Stop, MoveIntent::KeepCurrent] {
        for _ in 0..3 {
            let step = advance_tick(&state, intent, allowed()).expect("held stop");
            assert!(!step.moved);
            assert_eq!(step.used, WorldVector::ZERO);
            assert_eq!(step.state, stopped.state);
            state = step.state;
        }
    }
}

#[test]
fn reverse_direction_is_immediate_next_tick_without_inertia() {
    let east = advance_tick(
        &HeroMovement::new(),
        MoveIntent::Direction(UnitVector::EAST),
        allowed(),
    )
    .expect("east")
    .state;
    assert_eq!(east.position().x.raw(), 327_680);
    assert_eq!(east.facing(), UnitVector::EAST);

    let west = advance_tick(&east, MoveIntent::Direction(UnitVector::WEST), allowed())
        .expect("immediate reverse");
    assert!(west.moved);
    assert_eq!(west.used, vector_raw(-327_680, 0));
    assert_eq!(west.state.position(), WorldPoint::ZERO);
    assert_eq!(west.state.facing(), UnitVector::WEST);
    assert_eq!(west.state.stage(), MotionStage::Direction(UnitVector::WEST));

    let west_again = advance_tick(
        &west.state,
        MoveIntent::Direction(UnitVector::WEST),
        allowed(),
    )
    .expect("west again");
    assert_eq!(west_again.used, vector_raw(-327_680, 0));
    assert_eq!(west_again.state.position(), point_raw(-327_680, 0));
    assert_eq!(west_again.state.facing(), UnitVector::WEST);
}

#[test]
fn invalid_zero_and_non_unit_raw_directions_fail_typed_without_mutation() {
    // Zero is an explicit typed failure, never silently accepted as "no move"
    // (no-key input uses Stop/KeepCurrent instead).
    assert_eq!(
        MoveIntent::direction_from_vector(WorldVector::ZERO),
        Err(MovementError::ZeroDirection)
    );
    assert_eq!(
        MoveIntent::direction_from_raw_unit(0, 0),
        Err(MovementError::ZeroDirection)
    );
    assert_eq!(
        MoveIntent::direction_from_raw_vector(0, 0),
        Err(MovementError::ZeroDirection)
    );

    // A partial (below full-deflection) vector is never silently normalized
    // to full keyboard speed. Half stick 32_768 raw is 0.5 world unit; the
    // keyboard helper must reject it with typed guidance to use analog.
    for partial in [
        (32_768, 0),
        (0, 32_768),
        (58_982, 0),
        (16_384, 0),
        (23_170, 23_170),
        (-32_768, 0),
    ] {
        let error = MoveIntent::direction_from_raw_vector(partial.0, partial.1)
            .expect_err("partial vector must not become full speed");
        assert_eq!(
            error,
            MovementError::PartialDirection,
            "partial {partial:?}"
        );
        let text = error.to_string();
        assert!(text.contains("partial"), "{text}");
        assert!(text.contains("analog_from_raw_vector"), "{text}");
        assert!(text.contains("preserve magnitude"), "{text}");
    }
    assert_eq!(
        MoveIntent::direction_from_vector(vector_raw(32_768, 0)),
        Err(MovementError::PartialDirection)
    );
    assert_eq!(
        MoveIntent::direction_from_vector(vector_raw(32_768, 32_768)),
        Err(MovementError::PartialDirection)
    );
    assert_eq!(
        MoveIntent::direction_from_raw_vector(32_768, 0),
        Err(MovementError::PartialDirection)
    );
    // Half stick through the raw-unit keyboard literal also fails typed
    // instead of passing as full-speed East.
    assert_eq!(
        MoveIntent::direction_from_raw_unit(32_768, 0),
        Err(MovementError::InvalidDirection)
    );
    // Full-deflection direction vectors still normalize to full speed.
    assert_eq!(
        MoveIntent::direction_from_raw_vector(65_536, 0),
        Ok(MoveIntent::Direction(UnitVector::EAST))
    );
    assert_eq!(
        MoveIntent::direction_from_vector(WorldVector::from_units(1, 1).expect("diagonal vector")),
        Ok(MoveIntent::Direction(diagonal_unit(1, 1)))
    );

    // A raw direction that is not approximately unit length fails typed.
    assert_eq!(
        MoveIntent::direction_from_raw_unit(1, 0),
        Err(MovementError::InvalidDirection)
    );
    assert_eq!(
        MoveIntent::direction_from_raw_unit(131_072, 0),
        Err(MovementError::InvalidDirection)
    );
    assert_eq!(
        MoveIntent::direction_from_raw_unit(65_536, 65_536),
        Err(MovementError::InvalidDirection)
    );
    assert_eq!(
        MoveIntent::direction_from_raw_unit(70_000, 0),
        Err(MovementError::InvalidDirection)
    );
    // Bounded raw range is enforced before the unit-norm check (i32::MIN/MAX
    // cannot overflow or panic).
    assert_eq!(
        MoveIntent::direction_from_raw_unit(i32::MAX, 0),
        Err(MovementError::OutOfRange)
    );
    assert_eq!(
        MoveIntent::direction_from_raw_unit(i32::MIN, 0),
        Err(MovementError::OutOfRange)
    );
    assert_eq!(
        MoveIntent::direction_from_raw_vector(i32::MAX, 0),
        Err(MovementError::OutOfRange)
    );
    // Geometry review boundary: i32::MIN components must fail typed/atomically
    // and never wrap or panic in debug/release.
    assert_eq!(
        MoveIntent::direction_from_raw_unit(i32::MIN, i32::MIN),
        Err(MovementError::OutOfRange)
    );
    assert_eq!(
        MoveIntent::direction_from_raw_unit(i32::MIN, 0),
        Err(MovementError::OutOfRange)
    );
    assert_eq!(
        MoveIntent::direction_from_raw_unit(i32::MIN, i32::MAX),
        Err(MovementError::OutOfRange)
    );

    // Valid raw Q16 units are accepted unchanged.
    assert_eq!(
        MoveIntent::direction_from_raw_unit(65_536, 0),
        Ok(MoveIntent::Direction(UnitVector::EAST))
    );
    assert_eq!(
        MoveIntent::direction_from_raw_unit(46_341, 46_341),
        Ok(MoveIntent::Direction(diagonal_unit(1, 1)))
    );

    // Malformed raw commands are rejected at the strict deserialization
    // boundary; an existing state remains exactly unchanged.
    let state = advance_tick(
        &HeroMovement::new(),
        MoveIntent::Direction(UnitVector::EAST),
        allowed(),
    )
    .expect("east")
    .state;
    let snapshot = state;
    for bad in [
        r#"{"Direction":{"x":0,"y":0}}"#,
        r#"{"Direction":{"x":131072,"y":0}}"#,
        r#"{"Direction":{"x":65536,"y":65536}}"#,
        r#"{"Direction":{"x":65536.0,"y":0}}"#,
        r#"{"WalkTo":{"x":2147352577,"y":0}}"#,
    ] {
        assert!(
            serde_json::from_str::<MoveIntent>(bad).is_err(),
            "malformed move intent must fail: {bad}"
        );
    }
    assert!(
        serde_json::from_str::<MoveIntent>(r#"{"Direction":{"x":0,"y":0}}"#)
            .expect_err("zero direction")
            .to_string()
            .contains("zero vector")
    );
    assert!(
        serde_json::from_str::<MoveIntent>(r#"{"Direction":{"x":131072,"y":0}}"#)
            .expect_err("non-unit direction")
            .to_string()
            .contains("not approximately unit length")
    );
    assert_eq!(state, snapshot);
}

#[test]
fn boundary_overflow_fails_typed_atomically_and_exact_edge_succeeds() {
    let max_x = point_raw(MAX_WORLD_COORD_RAW, 0);
    let at_edge = HeroMovement::from_parts(max_x, UnitVector::EAST, MotionStage::Idle)
        .expect("valid boundary state");
    let snapshot = at_edge;

    // Moving east from the maximum gameplay coordinate crosses the bounded
    // world range: typed overflow, no clamped position, no changed facing/stage.
    assert_eq!(
        advance_tick(&at_edge, MoveIntent::Direction(UnitVector::EAST), allowed()),
        Err(MovementError::Overflow)
    );
    assert_eq!(at_edge, snapshot);
    assert_eq!(at_edge.position(), max_x);
    assert_eq!(at_edge.facing(), UnitVector::EAST);
    assert_eq!(at_edge.stage(), MotionStage::Idle);
    assert!(
        MovementError::Overflow
            .to_string()
            .contains("exceeded the bounded world coordinate range")
    );

    // Analog movement obeys the same checked world bound atomically (no
    // clamping and no partial mutation), including a half-deflection step.
    let analog_half = MoveIntent::Analog {
        direction: UnitVector::EAST,
        magnitude: AnalogMagnitude::from_raw(32_768).expect("half"),
    };
    assert_eq!(
        advance_tick(&at_edge, analog_half, allowed()),
        Err(MovementError::Overflow)
    );
    assert_eq!(at_edge, snapshot);
    let one_raw_before_edge = HeroMovement::from_parts(
        point_raw(MAX_WORLD_COORD_RAW - 1, 0),
        UnitVector::EAST,
        MotionStage::Idle,
    )
    .expect("one raw before edge");
    // Even half-pace analog cannot fit in one raw unit at the edge.
    assert_eq!(
        advance_tick(&one_raw_before_edge, analog_half, allowed()),
        Err(MovementError::Overflow)
    );
    assert_eq!(
        one_raw_before_edge.position().x.raw(),
        MAX_WORLD_COORD_RAW - 1
    );

    // Vertical overflow is likewise typed and atomic.
    let max_y = point_raw(0, MAX_WORLD_COORD_RAW);
    let at_y_edge = HeroMovement::from_parts(max_y, UnitVector::SOUTH, MotionStage::Idle)
        .expect("valid vertical boundary");
    let before_y = at_y_edge;
    assert_eq!(
        advance_tick(
            &at_y_edge,
            MoveIntent::Direction(UnitVector::SOUTH),
            allowed()
        ),
        Err(MovementError::Overflow)
    );
    assert_eq!(at_y_edge, before_y);

    // Exact reach of the edge succeeds; a further east tick then overflows.
    let near_edge = HeroMovement::from_parts(
        point_raw(MAX_WORLD_COORD_RAW - 5 * Q16_16_SCALE, 0),
        UnitVector::EAST,
        MotionStage::Idle,
    )
    .expect("valid near-edge state");
    let reached = advance_tick(
        &near_edge,
        MoveIntent::Direction(UnitVector::EAST),
        allowed(),
    )
    .expect("exact edge reach");
    assert!(reached.moved);
    assert_eq!(reached.used, vector_raw(327_680, 0));
    assert_eq!(reached.state.position(), max_x);
    assert_eq!(
        advance_tick(
            &reached.state,
            MoveIntent::Direction(UnitVector::EAST),
            allowed()
        ),
        Err(MovementError::Overflow)
    );
    assert_eq!(reached.state.position(), max_x);

    // A bounded click target near the edge never snaps/overshoots: target is
    // 6 units away from the start, one accepted step leaves residual 1.
    let walk_start = HeroMovement::from_parts(
        point_raw(MAX_WORLD_COORD_RAW - 6 * Q16_16_SCALE, 0),
        UnitVector::EAST,
        MotionStage::Idle,
    )
    .expect("valid walk start");
    let walk = advance_tick(&walk_start, MoveIntent::WalkTo(max_x), allowed())
        .expect("bounded click walk");
    assert!(walk.moved);
    assert_eq!(walk.used, vector_raw(327_680, 0));
    assert_eq!(
        walk.state.position(),
        point_raw(MAX_WORLD_COORD_RAW - Q16_16_SCALE, 0)
    );
    assert_eq!(walk.state.stage(), MotionStage::Idle);
    assert_eq!(walk.state.facing(), UnitVector::EAST);
}

#[test]
fn walk_to_100_east_moves_nineteen_ticks_then_idles_at_residual_five() {
    let target = point_units(100, 0);
    let mut state = HeroMovement::new();
    let mut moving_ticks = 0u32;

    for tick in 1..=19 {
        let intent = if tick == 1 {
            MoveIntent::WalkTo(target)
        } else {
            MoveIntent::KeepCurrent
        };
        let step = advance_tick(&state, intent, allowed()).expect("east walk tick");
        assert!(step.moved, "tick {tick} should move");
        assert_eq!(step.used, vector_raw(327_680, 0));
        assert_eq!(step.state.position().x.raw(), tick * 327_680);
        assert_eq!(step.state.position().y.raw(), 0);
        assert_eq!(step.state.facing(), UnitVector::EAST);
        moving_ticks += 1;
        state = step.state;
    }
    assert_eq!(moving_ticks, 19);
    // Last moving tick leaves exactly 5 units residual, strictly below 6: target
    // clears immediately and the hero idles without snapping to 100.
    assert_eq!(
        state.position(),
        point_raw(100 * Q16_16_SCALE - 5 * Q16_16_SCALE, 0)
    );
    assert_eq!(state.position(), point_raw(95 * Q16_16_SCALE, 0));
    assert_eq!(state.position().x.raw(), 6_225_920);
    assert_eq!(
        state.position().squared_distance(target),
        (5 * Q16_16_SCALE as u128) * (5 * Q16_16_SCALE as u128)
    );
    assert_eq!(state.stage(), MotionStage::Idle);
    assert_eq!(state.click_target(), None);
    assert_eq!(state.facing(), UnitVector::EAST);

    // Idle ticks afterwards hold position and facing.
    for _ in 0..5 {
        let step = advance_tick(&state, MoveIntent::KeepCurrent, allowed()).expect("arrived idle");
        assert!(!step.moved);
        assert_eq!(step.used, WorldVector::ZERO);
        assert_eq!(step.state, state);
        state = step.state;
    }

    // Walking west to -100 is symmetric and faces west immediately.
    let mut west = HeroMovement::new();
    for tick in 1..=19 {
        let intent = if tick == 1 {
            MoveIntent::WalkTo(point_units(-100, 0))
        } else {
            MoveIntent::KeepCurrent
        };
        let step = advance_tick(&west, intent, allowed()).expect("west walk tick");
        assert!(step.moved);
        assert_eq!(step.used, vector_raw(-327_680, 0));
        assert_eq!(step.state.facing(), UnitVector::WEST);
        west = step.state;
    }
    assert_eq!(west.position(), point_raw(-95 * Q16_16_SCALE, 0));
    assert_eq!(west.stage(), MotionStage::Idle);
    assert_eq!(west.facing(), UnitVector::WEST);
    assert!(
        !advance_tick(&west, MoveIntent::KeepCurrent, allowed())
            .expect("west idle")
            .moved
    );
}

#[test]
fn walk_to_within_stop_distance_does_not_move_or_reset_facing() {
    // Target 2 world units away from the origin: strictly < 6, so stays put,
    // clears the target, and retains the previous non-east facing.
    let facing_north =
        HeroMovement::from_parts(WorldPoint::ZERO, UnitVector::NORTH, MotionStage::Idle)
            .expect("north facing state");
    let step = advance_tick(
        &facing_north,
        MoveIntent::WalkTo(point_units(2, 0)),
        allowed(),
    )
    .expect("close target");
    assert!(!step.moved);
    assert_eq!(step.used, WorldVector::ZERO);
    assert_eq!(step.state.position(), WorldPoint::ZERO);
    assert_eq!(step.state.facing(), UnitVector::NORTH);
    assert_eq!(step.state.facing().raw_components(), (0, -65_536));
    assert_eq!(step.state.stage(), MotionStage::Idle);
    assert_eq!(step.state.click_target(), None);

    // Zero distance and strictly-under-6 raw residual (6 units - 1 raw) also stop.
    for target in [
        WorldPoint::ZERO,
        point_raw(6 * Q16_16_SCALE - 1, 0),
        point_raw(0, 6 * Q16_16_SCALE - 1),
    ] {
        let step = advance_tick(&facing_north, MoveIntent::WalkTo(target), allowed())
            .expect("under stop distance");
        assert!(!step.moved);
        assert_eq!(step.used, WorldVector::ZERO);
        assert_eq!(step.state.position(), WorldPoint::ZERO);
        assert_eq!(step.state.facing(), UnitVector::NORTH);
        assert_eq!(step.state.stage(), MotionStage::Idle);
    }

    // Exactly 6 world units is not strictly < 6: accepts one full step to residual 1.
    let exact = advance_tick(
        &HeroMovement::new(),
        MoveIntent::WalkTo(point_units(6, 0)),
        allowed(),
    )
    .expect("exactly six");
    assert!(exact.moved);
    assert_eq!(exact.used, vector_raw(327_680, 0));
    assert_eq!(exact.state.position(), point_raw(5 * Q16_16_SCALE, 0));
    assert_eq!(
        exact.state.position().squared_distance(point_units(6, 0)),
        (Q16_16_SCALE as u128) * (Q16_16_SCALE as u128)
    );
    assert_eq!(exact.state.facing(), UnitVector::EAST);
    assert_eq!(exact.state.stage(), MotionStage::Idle);

    // A (6, 6)-unit coordinate offset (sqrt(72) units away) also accepts one
    // normalized diagonal step, never overshoots, and stops at residual < 6.
    let diagonal_target =
        WorldPoint::from_raw(6 * Q16_16_SCALE, 6 * Q16_16_SCALE).expect("diagonal 6,6 target");
    let diagonal = advance_tick(
        &HeroMovement::new(),
        MoveIntent::WalkTo(diagonal_target),
        allowed(),
    )
    .expect("diagonal exactly six");
    assert!(diagonal.moved);
    assert_eq!(diagonal.used, vector_raw(231_704, 231_704));
    assert_eq!(diagonal.state.position(), point_raw(231_704, 231_704));
    assert_eq!(diagonal.state.facing(), diagonal_unit(1, 1));
    assert_eq!(diagonal.state.stage(), MotionStage::Idle);
    assert_eq!(
        diagonal.state.position().squared_distance(diagonal_target),
        {
            let dx = (6 * Q16_16_SCALE - 231_704) as u128;
            dx * dx + dx * dx
        }
    );
}

#[test]
fn reviewed_geometry_boundaries_are_typed_and_never_pass_or_exceed_step() {
    // Repaired f89a5df review expectations: arbitrary i32 pairs (including
    // i32::MIN) must fail typed in debug and release, never wrap or panic.
    for (x, y) in [
        (i32::MIN, i32::MIN),
        (i32::MIN, 0),
        (0, i32::MIN),
        (i32::MAX, i32::MAX),
        (i32::MIN, i32::MAX),
    ] {
        assert!(
            UnitVector::from_raw(x, y).is_err(),
            "raw unit ({x}, {y}) must be a typed geometry error"
        );
    }

    // Reviewed point-advance cases where the rounded step could pass a tiny
    // coordinate or exceed the whole-vector maximum distance. The movement
    // module composes these primitives, so pin the repaired contract here.
    for (tx, ty, max_raw) in [
        (3, 327_681, 327_680),
        (1, 98_304, 98_304),
        (464_683, 464_683, 657_161),
    ] {
        let target = point_raw(tx, ty);
        let max_delta = coord_raw(max_raw);
        let advance = WorldPoint::ZERO
            .advance_towards_point(target, max_delta)
            .expect("repaired point advance");
        assert!(advance.used.dx.raw() >= 0 && advance.used.dx.raw() <= tx);
        assert!(advance.used.dy.raw() >= 0 && advance.used.dy.raw() <= ty);
        assert_eq!(
            advance.position,
            point_raw(advance.used.dx.raw(), advance.used.dy.raw())
        );
        assert!(
            advance.used.length_squared() <= (max_raw as u128) * (max_raw as u128),
            "used squared must stay within max step squared for ({tx}, {ty})/{max_raw}"
        );
        assert!(
            advance.position.squared_distance(target) <= WorldPoint::ZERO.squared_distance(target)
        );
    }
}

#[test]
fn close_click_targets_below_stop_distance_never_move_or_reset_facing() {
    // Geometry review cases with tiny residuals that are strictly below the
    // 6-world-unit stop distance: (1, 98_304) is 1.5 units, and (1, 393_215)
    // is just under 6 units (393_216 raw). Click-to-walk must stop before any
    // point-advance call, never snap, never pass the target, and preserve
    // prior facing.
    let facing_north =
        HeroMovement::from_parts(WorldPoint::ZERO, UnitVector::NORTH, MotionStage::Idle)
            .expect("north state");
    for target in [
        point_raw(1, 98_304),
        point_raw(1, 393_215),
        point_raw(3, 393_215),
    ] {
        assert!(
            WorldPoint::ZERO
                .distance_less_than(target, coord_units(6))
                .expect("strict stop predicate"),
            "target {target:?} must be strictly below 6 world units"
        );
        let step = advance_tick(&facing_north, MoveIntent::WalkTo(target), allowed())
            .expect("close click stops");
        assert!(!step.moved);
        assert_eq!(step.used, WorldVector::ZERO);
        assert_eq!(step.state.position(), WorldPoint::ZERO);
        assert_eq!(step.state.facing(), UnitVector::NORTH);
        assert_eq!(step.state.stage(), MotionStage::Idle);
        assert_eq!(step.state.click_target(), None);
    }
}

#[test]
fn tiny_coordinate_click_target_never_passes_target_or_exceeds_step_bound() {
    // Geometry review case translated to the fixed 5-unit click step:
    // target offset (3 raw, 393_216 raw) is just over 6 world units away and
    // has a tiny x coordinate. Under the repaired bounded policy the step is
    // clamped to x <= 3 raw and the applied used vector's squared length must
    // stay within the 5-unit step squared; the target must not be skipped.
    let target = point_raw(3, 393_216);
    assert!(
        !WorldPoint::ZERO
            .distance_less_than(target, coord_units(6))
            .expect("predicate")
    );
    let step = advance_tick(&HeroMovement::new(), MoveIntent::WalkTo(target), allowed())
        .expect("tiny coordinate click");
    assert!(step.moved);
    assert!(
        step.used.dx.raw() >= 0 && step.used.dx.raw() <= 3,
        "used x must not pass target x=3: {:?}",
        step.used
    );
    assert!(step.used.dy.raw() >= 0 && step.used.dy.raw() <= 393_216);
    assert_eq!(
        step.state.position(),
        point_raw(step.used.dx.raw(), step.used.dy.raw()),
        "used must equal the exact position delta"
    );
    assert_eq!(
        step.state
            .position()
            .checked_displacement_to(target)
            .expect("residual")
            .dx
            .raw(),
        3 - step.used.dx.raw()
    );
    assert_eq!(
        step.state
            .position()
            .checked_displacement_to(target)
            .expect("residual")
            .dy
            .raw(),
        393_216 - step.used.dy.raw()
    );
    let max_sq = (327_680u128) * (327_680u128);
    assert!(
        step.used.length_squared() <= max_sq,
        "clamped used vector must stay within max step squared: {} > {max_sq}",
        step.used.length_squared()
    );
    // Residual after this single step is far below 6 world units: target clears
    // without snapping (position is not target).
    assert!(
        step.state
            .position()
            .distance_less_than(target, coord_units(6))
            .expect("residual predicate")
    );
    assert_ne!(step.state.position(), target);
    assert_eq!(step.state.stage(), MotionStage::Idle);
    assert_eq!(
        step.state.facing(),
        UnitVector::normalize(step.used).expect("actual facing")
    );
}

#[test]
fn diagonal_click_target_with_tiny_residual_stops_without_overshoot() {
    // Geometry review case: target (464_683, 464_683) raw is about 10.027
    // world units away. With the fixed 5-unit click step and strict < 6 stop,
    // one step leaves a residual just above 5 units and clears the target; no
    // coordinate may pass the target.
    let target = point_raw(464_683, 464_683);
    let step = advance_tick(&HeroMovement::new(), MoveIntent::WalkTo(target), allowed())
        .expect("diagonal tiny residual click");
    assert!(step.moved);
    assert!(step.used.dx.raw() > 0 && step.used.dx.raw() <= 464_683);
    assert!(step.used.dy.raw() > 0 && step.used.dy.raw() <= 464_683);
    assert_eq!(step.used.dx.raw(), step.used.dy.raw());
    assert_eq!(
        step.state.position(),
        point_raw(step.used.dx.raw(), step.used.dy.raw())
    );
    assert!(
        step.state
            .position()
            .distance_less_than(target, coord_units(6))
            .expect("residual predicate")
    );
    assert_ne!(step.state.position(), target);
    assert_eq!(step.state.stage(), MotionStage::Idle);
    assert_eq!(
        step.state.facing(),
        UnitVector::normalize(step.used).expect("actual facing")
    );
    // Diagonal step speed stays within geometry's documented bounded floor.
    let max_sq = 327_680u128 * 327_680u128;
    assert!(step.used.length_squared() <= max_sq);
    let shortfall = max_sq - step.used.length_squared();
    assert!(
        shortfall < 3 * 327_680,
        "diagonal speed shortfall {shortfall}"
    );
}

#[test]
fn keyboard_clears_click_target_and_walk_to_clears_keyboard() {
    // Click walking east, then keyboard south: click target clears immediately.
    let walking = advance_tick(
        &HeroMovement::new(),
        MoveIntent::WalkTo(point_units(100, 0)),
        allowed(),
    )
    .expect("walk start");
    assert_eq!(
        walking.state.stage(),
        MotionStage::WalkTo(point_units(100, 0))
    );
    assert_eq!(walking.state.click_target(), Some(point_units(100, 0)));
    assert_eq!(walking.state.position(), point_units(5, 0));

    let south = advance_tick(
        &walking.state,
        MoveIntent::Direction(UnitVector::SOUTH),
        allowed(),
    )
    .expect("keyboard clears target");
    assert!(south.moved);
    assert_eq!(south.used, vector_raw(0, 327_680));
    assert_eq!(south.state.position(), point_units(5, 5));
    assert_eq!(south.state.facing(), UnitVector::SOUTH);
    assert_eq!(
        south.state.stage(),
        MotionStage::Direction(UnitVector::SOUTH)
    );
    assert_eq!(south.state.click_target(), None);

    // KeepCurrent continues the keyboard direction rather than the old click target.
    let held =
        advance_tick(&south.state, MoveIntent::KeepCurrent, allowed()).expect("held keyboard");
    assert!(held.moved);
    assert_eq!(held.used, vector_raw(0, 327_680));
    assert_eq!(held.state.position(), point_units(5, 10));
    assert_eq!(
        held.state.stage(),
        MotionStage::Direction(UnitVector::SOUTH)
    );

    // WalkTo clears the keyboard direction and walks the fixed world target.
    let target = point_units(5, 100);
    let click = advance_tick(&held.state, MoveIntent::WalkTo(target), allowed())
        .expect("walk clears keyboard");
    assert!(click.moved);
    assert_eq!(click.used, vector_raw(0, 327_680));
    assert_eq!(click.state.position(), point_units(5, 15));
    assert_eq!(click.state.facing(), UnitVector::SOUTH);
    assert_eq!(click.state.stage(), MotionStage::WalkTo(target));
    assert_eq!(click.state.keyboard_direction(), None);
    assert_eq!(click.state.click_target(), Some(target));

    // Stop clears click target and keyboard direction, retaining position/facing.
    let stopped = advance_tick(&click.state, MoveIntent::Stop, allowed()).expect("stop click");
    assert!(!stopped.moved);
    assert_eq!(stopped.state.position(), point_units(5, 15));
    assert_eq!(stopped.state.facing(), UnitVector::SOUTH);
    assert_eq!(stopped.state.stage(), MotionStage::Idle);
    assert_eq!(stopped.state.click_target(), None);
    assert_eq!(stopped.state.keyboard_direction(), None);
}

#[test]
fn walk_direction_and_facing_use_normalized_world_geometry_not_cardinals() {
    // Target offset (30, 40) world units has exact 3-4-5 real direction; the
    // Q16 unit vector is geometry's normalization, not an 8-way cardinal and
    // not a screen-pixel/draw-layer/texture-position offset.
    let target = point_units(30, 40);
    let expected_direction = UnitVector::normalize(WorldVector::from_units(30, 40).expect("30,40"))
        .expect("unit direction");
    assert_ne!(expected_direction, UnitVector::EAST);
    assert_ne!(expected_direction, UnitVector::SOUTH);
    assert_ne!(expected_direction.raw_x(), 0);
    assert_ne!(expected_direction.raw_y(), 0);

    let step = advance_tick(&HeroMovement::new(), MoveIntent::WalkTo(target), allowed())
        .expect("walk 30,40");
    assert!(step.moved);
    assert_eq!(step.state.facing(), expected_direction);
    let geometry_step = WorldPoint::ZERO
        .advance_towards_point(target, coord_units(5))
        .expect("geometry");
    assert_eq!(step.used, geometry_step.used);
    assert_eq!(step.state.position(), geometry_step.position);
    assert_eq!(
        step.used,
        expected_direction
            .bounded_scaled(coord_units(5))
            .expect("bounded scaled")
    );
    // Distance moved is 5 world units (raw ~327_680) from the true world
    // position, independent of hero radius 12 / pickup radius 70 presentation
    // facts; the final tick reaches a residual 5 without snapping to (30, 40).
    assert_eq!(step.state.stage(), MotionStage::WalkTo(target));

    // Walk all the way until stop and assert the remaining distance is in
    // [0, 6) world units, never snapping exactly onto the target.
    let mut state = step.state;
    let mut ticks = 1u32;
    loop {
        let next = advance_tick(&state, MoveIntent::KeepCurrent, allowed()).expect("walk tick");
        ticks += 1;
        if !next.moved {
            state = next.state;
            break;
        }
        state = next.state;
        assert!(ticks < 100, "walk must terminate");
    }
    assert_eq!(state.stage(), MotionStage::Idle);
    assert_eq!(state.facing(), expected_direction);
    let residual_sq = state.position().squared_distance(target);
    let stop_sq = (6 * Q16_16_SCALE as u128) * (6 * Q16_16_SCALE as u128);
    assert!(
        residual_sq < stop_sq,
        "stopped inside strictly-under-6 band"
    );
    assert_ne!(state.position(), target, "click-to-walk never snaps");
    assert_eq!(ticks, 10); // 10 ticks of 5 units cover the 50-unit target distance.

    // Exact 6-unit cardinal click target: one step moves exactly 5 world units
    // (not radius-adjusted or screen-scaled), leaving 1 world unit residual.
    let cardinal_click = advance_tick(
        &HeroMovement::new(),
        MoveIntent::WalkTo(point_units(6, 0)),
        allowed(),
    )
    .expect("cardinal click");
    assert_eq!(cardinal_click.used, vector_raw(327_680, 0));
    assert_eq!(cardinal_click.state.position(), point_units(5, 0));
    assert_eq!(cardinal_click.state.facing(), UnitVector::EAST);

    // Coordinate transformation is direct world units: the position raw delta
    // equals 5 * Q16 scale, with no layer/texture/radius offset (12) applied.
    assert_eq!(
        cardinal_click.used.dx.raw(),
        5 * Q16_16_SCALE,
        "true world coordinate step"
    );
    assert_ne!(cardinal_click.used.dx.raw(), (5 - 12) * Q16_16_SCALE);
}

#[test]
fn far_bounded_walk_target_normalizes_without_displacement_overflow() {
    // Opposite gameplay bounds exceed one bounded WorldVector component, but
    // geometry's point advance supports the full range; direction_toward must
    // recover the same normalized cardinal/diagonal directions.
    let far_east = HeroMovement::from_parts(
        point_raw(MIN_WORLD_COORD_RAW, 0),
        UnitVector::EAST,
        MotionStage::Idle,
    )
    .expect("min x state");
    let target = point_raw(MAX_WORLD_COORD_RAW, 0);
    let step =
        advance_tick(&far_east, MoveIntent::WalkTo(target), allowed()).expect("far east walk");
    assert!(step.moved);
    assert_eq!(step.used, vector_raw(327_680, 0));
    assert_eq!(
        step.state.position(),
        point_raw(MIN_WORLD_COORD_RAW + 327_680, 0)
    );
    assert_eq!(step.state.facing(), UnitVector::EAST);
    assert_eq!(step.state.stage(), MotionStage::WalkTo(target));

    let far_diagonal = HeroMovement::from_parts(
        point_raw(MIN_WORLD_COORD_RAW, MIN_WORLD_COORD_RAW),
        UnitVector::EAST,
        MotionStage::Idle,
    )
    .expect("min corner state");
    let corner_target = point_raw(MAX_WORLD_COORD_RAW, MAX_WORLD_COORD_RAW);
    let diagonal_step = advance_tick(&far_diagonal, MoveIntent::WalkTo(corner_target), allowed())
        .expect("far diagonal walk");
    assert!(diagonal_step.moved);
    assert_eq!(diagonal_step.used, vector_raw(231_704, 231_704));
    assert_eq!(diagonal_step.state.facing(), diagonal_unit(1, 1));
    assert_eq!(
        diagonal_step.state.stage(),
        MotionStage::WalkTo(corner_target)
    );
}

#[test]
fn blocked_eligibility_prevents_any_position_facing_or_stage_change() {
    assert!(MotionEligibility::Allowed.allows_motion());
    for eligibility in [
        MotionEligibility::Paused,
        MotionEligibility::LevelUp,
        MotionEligibility::Dead,
    ] {
        assert!(!eligibility.allows_motion());

        // Active click walk and active direction states, plus initial state.
        let walking = advance_tick(
            &HeroMovement::new(),
            MoveIntent::WalkTo(point_units(100, 0)),
            allowed(),
        )
        .expect("walk")
        .state;
        let directed = advance_tick(
            &HeroMovement::new(),
            MoveIntent::Direction(UnitVector::SOUTH),
            allowed(),
        )
        .expect("direction")
        .state;
        let analog = advance_tick(
            &HeroMovement::new(),
            MoveIntent::analog_from_raw_vector(32_768, 0).expect("half analog"),
            allowed(),
        )
        .expect("analog")
        .state;
        assert_eq!(analog.position(), point_raw(163_840, 0));

        for state in [HeroMovement::new(), walking, directed, analog] {
            let snapshot = state;
            for intent in [
                MoveIntent::KeepCurrent,
                MoveIntent::Direction(UnitVector::WEST),
                MoveIntent::analog_from_raw_vector(16_384, 0).expect("quarter analog"),
                MoveIntent::Analog {
                    direction: UnitVector::WEST,
                    magnitude: AnalogMagnitude::FULL,
                },
                MoveIntent::WalkTo(point_units(0, 100)),
                MoveIntent::Stop,
            ] {
                assert_eq!(
                    advance_tick(&state, intent, eligibility),
                    Err(MovementError::MotionBlocked(eligibility))
                );
                assert_eq!(state, snapshot);
                assert_eq!(state.position(), snapshot.position());
                assert_eq!(state.facing(), snapshot.facing());
                assert_eq!(state.stage(), snapshot.stage());
            }
        }
    }
    assert!(
        MovementError::MotionBlocked(MotionEligibility::Paused)
            .to_string()
            .contains("blocked in state paused")
    );
    assert!(
        MovementError::MotionBlocked(MotionEligibility::LevelUp)
            .to_string()
            .contains("blocked in state level_up")
    );
    assert!(
        MovementError::MotionBlocked(MotionEligibility::Dead)
            .to_string()
            .contains("blocked in state dead")
    );
}

#[test]
fn analog_half_and_quarter_preserve_magnitude_and_pace() {
    let half = AnalogMagnitude::from_raw(32_768).expect("half");
    let quarter = AnalogMagnitude::from_raw(16_384).expect("quarter");

    // Source input.ts pad vector with preserved magnitude: 32_768 raw is 0.5
    // world unit of stick deflection -> half speed, not keyboard full speed.
    assert_eq!(
        MoveIntent::analog_from_raw_vector(32_768, 0),
        Ok(MoveIntent::Analog {
            direction: UnitVector::EAST,
            magnitude: half,
        })
    );
    let intent = MoveIntent::analog_from_raw_vector(32_768, 0).expect("half analog");
    match intent {
        MoveIntent::Analog {
            direction,
            magnitude,
        } => {
            assert_eq!(direction, UnitVector::EAST);
            assert_eq!(magnitude.raw(), 32_768);
            assert_eq!(magnitude, half);
            assert_ne!(magnitude, AnalogMagnitude::ZERO);
            assert_ne!(magnitude, AnalogMagnitude::FULL);
        }
        other => panic!("expected Analog, got {other:?}"),
    }

    let first = advance_tick(&HeroMovement::new(), intent, allowed()).expect("half tick");
    assert!(first.moved);
    // Exact 2.5 world units = 163_840 raw (not the 327_680 full-speed step).
    assert_eq!(first.used, vector_raw(163_840, 0));
    assert_eq!(first.used.dx.raw(), 163_840);
    assert_eq!(first.used.dx.raw(), 5 * Q16_16_SCALE / 2);
    assert_ne!(first.used, vector_raw(327_680, 0));
    assert_eq!(first.used.length_squared(), 163_840u128 * 163_840u128);
    assert_eq!(first.state.position(), point_raw(163_840, 0));
    assert_eq!(first.state.position(), point_raw(Q16_16_SCALE * 5 / 2, 0));
    assert_eq!(first.state.facing(), UnitVector::EAST);
    assert_eq!(
        first.state.stage(),
        MotionStage::Analog {
            direction: UnitVector::EAST,
            magnitude: half,
        }
    );
    assert_eq!(first.state.analog(), Some((UnitVector::EAST, half)));
    assert_eq!(first.state.click_target(), None);
    assert_eq!(first.state.keyboard_direction(), None);

    // Two half-speed ticks cover exactly the same 5-unit distance as one full
    // keyboard tick; KeepCurrent continues the analog stage at half pace.
    let second = advance_tick(&first.state, MoveIntent::KeepCurrent, allowed()).expect("half 2");
    assert!(second.moved);
    assert_eq!(second.used, vector_raw(163_840, 0));
    assert_eq!(second.state.position(), point_raw(327_680, 0));
    assert_eq!(second.state.position(), point_units(5, 0));
    assert_eq!(second.state.facing(), UnitVector::EAST);
    assert_eq!(second.state.stage(), first.state.stage());

    let keyboard = advance_tick(
        &HeroMovement::new(),
        MoveIntent::Direction(UnitVector::EAST),
        allowed(),
    )
    .expect("keyboard full tick");
    assert_eq!(keyboard.used, vector_raw(327_680, 0));
    assert_eq!(keyboard.state.position(), second.state.position());
    assert_eq!(keyboard.state.position(), point_units(5, 0));
    assert_ne!(first.used, keyboard.used);
    assert_eq!(first.used.dx.raw() * 2, keyboard.used.dx.raw());

    // Quarter deflection 16_384 raw -> 81_920 raw (1.25 world units); four
    // quarter ticks equal one full-speed tick's position.
    let quarter_intent = MoveIntent::analog_from_raw_vector(16_384, 0).expect("quarter");
    assert_eq!(
        quarter_intent,
        MoveIntent::Analog {
            direction: UnitVector::EAST,
            magnitude: quarter,
        }
    );
    let mut quarter_state = HeroMovement::new();
    for _ in 0..4 {
        let step = advance_tick(&quarter_state, quarter_intent, allowed()).expect("quarter tick");
        assert!(step.moved);
        assert_eq!(step.used, vector_raw(81_920, 0));
        assert_eq!(step.used.dx.raw(), 5 * Q16_16_SCALE / 4);
        assert_eq!(step.state.facing(), UnitVector::EAST);
        assert_eq!(
            step.state.stage(),
            MotionStage::Analog {
                direction: UnitVector::EAST,
                magnitude: quarter,
            }
        );
        quarter_state = step.state;
    }
    assert_eq!(quarter_state.position(), point_units(5, 0));
    assert_eq!(quarter_state.position(), keyboard.state.position());

    // Negative deflection walks west at the preserved magnitude, facing west.
    let west = advance_tick(
        &HeroMovement::new(),
        MoveIntent::analog_from_raw_vector(-32_768, 0).expect("west half"),
        allowed(),
    )
    .expect("west half tick");
    assert!(west.moved);
    assert_eq!(west.used, vector_raw(-163_840, 0));
    assert_eq!(west.state.position(), point_raw(-163_840, 0));
    assert_eq!(west.state.facing(), UnitVector::WEST);
    assert_eq!(
        west.state.stage(),
        MotionStage::Analog {
            direction: UnitVector::WEST,
            magnitude: half,
        }
    );

    // Full deflection matches the keyboard full step exactly; typed FULL and
    // raw 65_536 agree.
    let full = advance_tick(
        &HeroMovement::new(),
        MoveIntent::Analog {
            direction: UnitVector::EAST,
            magnitude: AnalogMagnitude::FULL,
        },
        allowed(),
    )
    .expect("full analog");
    assert_eq!(full.used, keyboard.used);
    assert_eq!(full.state.position(), keyboard.state.position());
    assert_eq!(
        MoveIntent::analog_from_raw_vector(65_536, 0),
        Ok(MoveIntent::Analog {
            direction: UnitVector::EAST,
            magnitude: AnalogMagnitude::FULL,
        })
    );
    // Negative full deflection is bounded west full speed.
    let full_west = advance_tick(
        &HeroMovement::new(),
        MoveIntent::analog_from_raw_vector(-65_536, 0).expect("west full"),
        allowed(),
    )
    .expect("west full tick");
    assert_eq!(full_west.used, vector_raw(-327_680, 0));
    assert_eq!(full_west.state.facing(), UnitVector::WEST);

    // Above full deflection and unbounded input fail typed, never speed-boost.
    assert_eq!(
        MoveIntent::analog_from_raw_vector(65_537, 0),
        Err(MovementError::AnalogMagnitudeOutOfRange { raw: 65_537 })
    );
    assert_eq!(
        MoveIntent::analog_from_raw_vector(65_536, 65_536),
        Err(MovementError::AnalogMagnitudeOutOfRange { raw: 92_681 })
    );
    assert_eq!(
        MoveIntent::analog_from_raw_vector(70_000, 0),
        Err(MovementError::AnalogMagnitudeOutOfRange { raw: 70_000 })
    );
    assert_eq!(
        MoveIntent::analog_from_raw_vector(i32::MAX, 0),
        Err(MovementError::OutOfRange)
    );
    assert_eq!(
        MoveIntent::analog_from_raw_vector(i32::MIN, i32::MIN),
        Err(MovementError::OutOfRange)
    );
}

#[test]
fn analog_zero_is_stop_and_preserves_facing() {
    // Source zero move vector has no direction: accepted as Stop, not a silent
    // east reset or full-speed move.
    assert_eq!(
        MoveIntent::analog_from_raw_vector(0, 0),
        Ok(MoveIntent::Stop)
    );

    // Establish a non-east facing and non-zero position via half analog north
    // (coordinate +y is down/south, so north is negative dy).
    let north = advance_tick(
        &HeroMovement::new(),
        MoveIntent::analog_from_raw_vector(0, -32_768).expect("half north"),
        allowed(),
    )
    .expect("north tick");
    assert_eq!(north.used, vector_raw(0, -163_840));
    assert_eq!(north.state.position(), point_raw(0, -163_840));
    assert_eq!(north.state.facing(), UnitVector::NORTH);
    let position = north.state.position();

    let zero_raw = advance_tick(
        &north.state,
        MoveIntent::analog_from_raw_vector(0, 0).expect("zero raw"),
        allowed(),
    )
    .expect("zero raw tick");
    assert!(!zero_raw.moved);
    assert_eq!(zero_raw.used, WorldVector::ZERO);
    assert_eq!(zero_raw.state.position(), position);
    assert_eq!(zero_raw.state.facing(), UnitVector::NORTH);
    assert_eq!(zero_raw.state.stage(), MotionStage::Idle);
    assert_eq!(zero_raw.state.analog(), None);

    // Explicit Analog with zero magnitude is accepted and preserves the
    // previous facing/position even when its direction field is non-north.
    for direction in [UnitVector::EAST, UnitVector::SOUTH, UnitVector::WEST] {
        let zero = advance_tick(
            &north.state,
            MoveIntent::Analog {
                direction,
                magnitude: AnalogMagnitude::ZERO,
            },
            allowed(),
        )
        .expect("zero analog");
        assert!(!zero.moved);
        assert_eq!(zero.used, WorldVector::ZERO);
        assert_eq!(zero.state.position(), position);
        assert_eq!(zero.state.facing(), UnitVector::NORTH);
        assert_eq!(zero.state.stage(), MotionStage::Idle);
    }

    // Zero analog clears an active click target and keyboard direction while
    // holding position and facing.
    let walking = advance_tick(
        &HeroMovement::new(),
        MoveIntent::WalkTo(point_units(100, 0)),
        allowed(),
    )
    .expect("walk")
    .state;
    let stopped_walk = advance_tick(
        &walking,
        MoveIntent::analog_from_raw_vector(0, 0).expect("zero raw"),
        allowed(),
    )
    .expect("zero stops walk");
    assert!(!stopped_walk.moved);
    assert_eq!(stopped_walk.state.position(), walking.position());
    assert_eq!(stopped_walk.state.facing(), UnitVector::EAST);
    assert_eq!(stopped_walk.state.stage(), MotionStage::Idle);
    assert_eq!(stopped_walk.state.click_target(), None);

    let directed = advance_tick(
        &north.state,
        MoveIntent::Direction(UnitVector::SOUTH),
        allowed(),
    )
    .expect("keyboard south")
    .state;
    assert_eq!(directed.facing(), UnitVector::SOUTH);
    let stopped_direction = advance_tick(
        &directed,
        MoveIntent::Analog {
            direction: UnitVector::EAST,
            magnitude: AnalogMagnitude::ZERO,
        },
        allowed(),
    )
    .expect("zero stops direction");
    assert!(!stopped_direction.moved);
    assert_eq!(stopped_direction.state.position(), directed.position());
    assert_eq!(stopped_direction.state.facing(), UnitVector::SOUTH);
    assert_eq!(stopped_direction.state.stage(), MotionStage::Idle);
    assert_eq!(stopped_direction.state.keyboard_direction(), None);
}

#[test]
fn analog_diagonal_preserves_magnitude_and_bounded_budget() {
    let diag = diagonal_unit(1, 1);
    assert_eq!(diag.raw_components(), (46_341, 46_341));
    let half = AnalogMagnitude::from_raw(32_768).expect("half");

    // Exact typed half diagonal: bounded step (115_852, 115_852), half of the
    // keyboard diagonal (231_704, 231_704), within the 163_840^2 budget.
    let half_step = advance_tick(
        &HeroMovement::new(),
        MoveIntent::Analog {
            direction: diag,
            magnitude: half,
        },
        allowed(),
    )
    .expect("half diagonal");
    assert!(half_step.moved);
    assert_eq!(half_step.used, vector_raw(115_852, 115_852));
    assert_eq!(half_step.state.position(), point_raw(115_852, 115_852));
    assert_eq!(half_step.state.facing(), diag);
    assert_eq!(half_step.state.analog(), Some((diag, half)));
    let half_budget = 163_840u128 * 163_840u128;
    assert!(half_step.used.length_squared() <= half_budget);
    assert_eq!(half_step.used.length_squared(), 26_843_371_808);
    assert_eq!(
        half_step.used,
        diag.bounded_scaled(WorldCoord::from_raw(163_840).expect("half step"))
            .expect("bounded half")
    );

    // Keyboard diagonal remains the full bounded 5-unit step, not half and not
    // double speed; two half diagonal steps equal one full keyboard diagonal.
    let keyboard_diag = advance_tick(&HeroMovement::new(), MoveIntent::Direction(diag), allowed())
        .expect("keyboard diagonal");
    assert_eq!(keyboard_diag.used, vector_raw(231_704, 231_704));
    assert!(keyboard_diag.used.length_squared() <= 327_680u128 * 327_680u128);
    let twice_half =
        advance_tick(&half_step.state, MoveIntent::KeepCurrent, allowed()).expect("second half");
    assert!(twice_half.moved);
    assert_eq!(twice_half.used, vector_raw(115_852, 115_852));
    assert_eq!(twice_half.state.position(), point_raw(231_704, 231_704));
    assert_eq!(twice_half.state.position(), keyboard_diag.state.position());
    assert_eq!(twice_half.state.facing(), diag);

    // Quarter diagonal: (57_926, 57_926), within the 81_920^2 budget.
    let quarter_step = advance_tick(
        &HeroMovement::new(),
        MoveIntent::Analog {
            direction: diag,
            magnitude: AnalogMagnitude::from_raw(16_384).expect("quarter"),
        },
        allowed(),
    )
    .expect("quarter diagonal");
    assert_eq!(quarter_step.used, vector_raw(57_926, 57_926));
    assert!(quarter_step.used.length_squared() <= 81_920u128 * 81_920u128);
    assert_eq!(quarter_step.state.facing(), diag);

    // Raw diagonal half stick (23_170, 23_170): exact floor length is 32_767
    // raw (true length ~32_767.33), never rounded up or normalized to full
    // speed; the bounded budget uses 5 * 32_767 = 163_835 raw.
    let raw_intent = MoveIntent::analog_from_raw_vector(23_170, 23_170).expect("raw diag half");
    match raw_intent {
        MoveIntent::Analog {
            direction,
            magnitude,
        } => {
            assert_eq!(direction, diag);
            assert_eq!(magnitude.raw(), 32_767);
        }
        other => panic!("expected Analog, got {other:?}"),
    }
    let raw_step =
        advance_tick(&HeroMovement::new(), raw_intent, allowed()).expect("raw diag tick");
    assert!(raw_step.moved);
    assert_eq!(raw_step.used, vector_raw(115_848, 115_848));
    assert_eq!(raw_step.state.position(), point_raw(115_848, 115_848));
    assert_eq!(raw_step.state.facing(), diag);
    let raw_budget = 163_835u128 * 163_835u128;
    assert!(raw_step.used.length_squared() <= raw_budget);
    assert_eq!(raw_step.used.length_squared(), 26_841_518_208);
    assert_ne!(raw_step.used, vector_raw(115_852, 115_852));
    assert_ne!(raw_step.used, keyboard_diag.used);

    // Directed non-axis diagonal raw vector (46_341, 23_170): preserved
    // magnitude 51_810 raw (0.79 deflection) and normalized direction
    // (58_617, 29_308), step 259_050 raw, bounded used (231_700, 115_848).
    let directed_intent =
        MoveIntent::analog_from_raw_vector(46_341, 23_170).expect("directed diagonal");
    let directed_magnitude = AnalogMagnitude::from_raw(51_810).expect("magnitude");
    assert_eq!(
        directed_intent,
        MoveIntent::Analog {
            direction: UnitVector::from_raw(58_617, 29_308).expect("direction"),
            magnitude: directed_magnitude,
        }
    );
    let directed = advance_tick(&HeroMovement::new(), directed_intent, allowed())
        .expect("directed diagonal tick");
    assert!(directed.moved);
    assert_eq!(directed.used, vector_raw(231_700, 115_848));
    assert_eq!(directed.state.position(), point_raw(231_700, 115_848));
    assert_eq!(
        directed.state.facing(),
        UnitVector::from_raw(58_617, 29_308).expect("direction")
    );
    assert_eq!(
        directed.state.facing(),
        UnitVector::normalize(directed.used).expect("actual facing")
    );
    let directed_budget = 259_050u128 * 259_050u128;
    assert!(directed.used.length_squared() <= directed_budget);
    assert_eq!(directed.used.length_squared(), 67_105_649_104);
    assert!(directed.used.length_squared() < 327_680u128 * 327_680u128);
    assert_eq!(
        directed.used,
        directed
            .state
            .facing()
            .bounded_scaled(WorldCoord::from_raw(259_050).expect("step"))
            .expect("bounded")
    );

    // Raw geometry-normalized full diagonal (46_341, 46_341) keeps full
    // magnitude (floor 65_536) and matches keyboard full diagonal exactly.
    let raw_full = MoveIntent::analog_from_raw_vector(46_341, 46_341).expect("raw full diagonal");
    assert_eq!(
        raw_full,
        MoveIntent::Analog {
            direction: diag,
            magnitude: AnalogMagnitude::FULL,
        }
    );
    let raw_full_step = advance_tick(&HeroMovement::new(), raw_full, allowed()).expect("raw full");
    assert_eq!(raw_full_step.used, keyboard_diag.used);
    assert_eq!(raw_full_step.state.facing(), diag);

    // Slightly under-full raw diagonal (46_340, 46_340): floor magnitude
    // 65_534, bounded used (231_697, 231_697), budget (327_670)^2; magnitude is
    // never rounded up to full.
    let under_full = MoveIntent::analog_from_raw_vector(46_340, 46_340).expect("under full");
    match under_full {
        MoveIntent::Analog { magnitude, .. } => assert_eq!(magnitude.raw(), 65_534),
        other => panic!("expected Analog, got {other:?}"),
    }
    let under_step =
        advance_tick(&HeroMovement::new(), under_full, allowed()).expect("under full tick");
    assert_eq!(under_step.used, vector_raw(231_697, 231_697));
    assert!(under_step.used.length_squared() <= 327_670u128 * 327_670u128);
    assert_eq!(under_step.state.facing(), diag);
}

#[test]
fn analog_reverse_is_immediate_next_tick_without_inertia() {
    let half = AnalogMagnitude::from_raw(32_768).expect("half");
    let east = advance_tick(
        &HeroMovement::new(),
        MoveIntent::Analog {
            direction: UnitVector::EAST,
            magnitude: half,
        },
        allowed(),
    )
    .expect("east half");
    assert_eq!(east.used, vector_raw(163_840, 0));
    assert_eq!(east.state.facing(), UnitVector::EAST);
    assert_eq!(east.state.position(), point_raw(163_840, 0));

    let west = advance_tick(
        &east.state,
        MoveIntent::Analog {
            direction: UnitVector::WEST,
            magnitude: half,
        },
        allowed(),
    )
    .expect("immediate analog reverse");
    assert!(west.moved);
    assert_eq!(west.used, vector_raw(-163_840, 0));
    assert_eq!(west.state.position(), WorldPoint::ZERO);
    assert_eq!(west.state.facing(), UnitVector::WEST);
    assert_eq!(west.state.analog(), Some((UnitVector::WEST, half)));

    // No inertia pass-through or smoothing on the following tick either.
    let west_again =
        advance_tick(&west.state, MoveIntent::KeepCurrent, allowed()).expect("west half again");
    assert_eq!(west_again.used, vector_raw(-163_840, 0));
    assert_eq!(west_again.state.position(), point_raw(-163_840, 0));
    assert_eq!(west_again.state.facing(), UnitVector::WEST);
}

#[test]
fn analog_and_other_intents_clear_each_other() {
    let half = AnalogMagnitude::from_raw(32_768).expect("half");
    let analog_south = MoveIntent::Analog {
        direction: UnitVector::SOUTH,
        magnitude: half,
    };

    // WalkTo active, then analog: click target clears, half-speed south.
    let walking = advance_tick(
        &HeroMovement::new(),
        MoveIntent::WalkTo(point_units(100, 0)),
        allowed(),
    )
    .expect("walk");
    assert_eq!(walking.state.position(), point_units(5, 0));
    assert_eq!(walking.state.click_target(), Some(point_units(100, 0)));

    let analog = advance_tick(&walking.state, analog_south, allowed()).expect("analog clears walk");
    assert!(analog.moved);
    assert_eq!(analog.used, vector_raw(0, 163_840));
    assert_eq!(
        analog.state.position(),
        point_raw(5 * Q16_16_SCALE, 163_840)
    );
    assert_eq!(analog.state.facing(), UnitVector::SOUTH);
    assert_eq!(analog.state.click_target(), None);
    assert_eq!(analog.state.keyboard_direction(), None);
    assert_eq!(analog.state.analog(), Some((UnitVector::SOUTH, half)));

    // KeepCurrent continues analog south at half pace.
    let held =
        advance_tick(&analog.state, MoveIntent::KeepCurrent, allowed()).expect("held analog");
    assert!(held.moved);
    assert_eq!(held.used, vector_raw(0, 163_840));
    assert_eq!(held.state.position(), point_units(5, 5));
    assert_eq!(held.state.analog(), Some((UnitVector::SOUTH, half)));

    // WalkTo clears analog and resumes full-speed click walking.
    let walk_target = point_units(5, 100);
    let click = advance_tick(&held.state, MoveIntent::WalkTo(walk_target), allowed())
        .expect("walk clears analog");
    assert!(click.moved);
    assert_eq!(click.used, vector_raw(0, 327_680));
    assert_eq!(click.state.position(), point_units(5, 10));
    assert_eq!(click.state.facing(), UnitVector::SOUTH);
    assert_eq!(click.state.stage(), MotionStage::WalkTo(walk_target));
    assert_eq!(click.state.analog(), None);
    assert_eq!(click.state.keyboard_direction(), None);

    // Keyboard Direction clears analog and remains full speed (never half).
    let from_analog = advance_tick(
        &held.state,
        MoveIntent::Direction(UnitVector::EAST),
        allowed(),
    )
    .expect("keyboard clears analog");
    assert!(from_analog.moved);
    assert_eq!(from_analog.used, vector_raw(327_680, 0));
    assert_eq!(
        from_analog.state.stage(),
        MotionStage::Direction(UnitVector::EAST)
    );
    assert_eq!(from_analog.state.analog(), None);
    assert_eq!(
        from_analog.state.keyboard_direction(),
        Some(UnitVector::EAST)
    );

    let keyboard_to_analog = advance_tick(
        &from_analog.state,
        MoveIntent::Analog {
            direction: UnitVector::WEST,
            magnitude: half,
        },
        allowed(),
    )
    .expect("analog clears keyboard");
    assert!(keyboard_to_analog.moved);
    assert_eq!(keyboard_to_analog.used, vector_raw(-163_840, 0));
    assert_eq!(keyboard_to_analog.state.keyboard_direction(), None);
    assert_eq!(keyboard_to_analog.state.click_target(), None);
    assert_eq!(
        keyboard_to_analog.state.analog(),
        Some((UnitVector::WEST, half))
    );
    assert_eq!(keyboard_to_analog.state.facing(), UnitVector::WEST);

    // Direction also clears an active WalkTo target.
    let direction_clears_walk = advance_tick(
        &click.state,
        MoveIntent::Direction(UnitVector::EAST),
        allowed(),
    )
    .expect("direction clears walk");
    assert_eq!(direction_clears_walk.state.click_target(), None);
    assert_eq!(
        direction_clears_walk.state.stage(),
        MotionStage::Direction(UnitVector::EAST)
    );

    // Stop clears analog and retains position/facing.
    let stopped = advance_tick(&keyboard_to_analog.state, MoveIntent::Stop, allowed())
        .expect("stop clears analog");
    assert!(!stopped.moved);
    assert_eq!(
        stopped.state.position(),
        keyboard_to_analog.state.position()
    );
    assert_eq!(stopped.state.facing(), UnitVector::WEST);
    assert_eq!(stopped.state.stage(), MotionStage::Idle);
    assert_eq!(stopped.state.analog(), None);
}

#[test]
fn analog_strict_serialization_and_invariants() {
    let half = AnalogMagnitude::from_raw(32_768).expect("half");
    let quarter = AnalogMagnitude::from_raw(16_384).expect("quarter");

    // AnalogMagnitude is a bare raw integer and validates 0..=65_536.
    assert_eq!(serde_json::to_string(&half).expect("mag json"), "32768");
    assert_eq!(serde_json::to_string(&quarter).expect("mag json"), "16384");
    assert_eq!(
        serde_json::to_string(&AnalogMagnitude::ZERO).expect("mag json"),
        "0"
    );
    assert_eq!(
        serde_json::to_string(&AnalogMagnitude::FULL).expect("mag json"),
        "65536"
    );
    for (raw, value) in [(0, 0i32), (1, 1), (32_768, 32_768), (65_536, 65_536)] {
        let magnitude = AnalogMagnitude::from_raw(raw).expect("valid magnitude");
        let json = serde_json::to_string(&magnitude).expect("serialize");
        assert_eq!(json, raw.to_string());
        assert_eq!(
            serde_json::from_str::<AnalogMagnitude>(&json).expect("restore"),
            magnitude
        );
        assert_eq!(magnitude.raw(), value);
    }
    for bad in [
        "-1",
        "-32768",
        "65537",
        "100000",
        "0.5",
        "32768.0",
        "\"32768\"",
        "null",
        "true",
        "4294967296",
    ] {
        assert!(
            serde_json::from_str::<AnalogMagnitude>(bad).is_err(),
            "invalid analog magnitude must fail: {bad}"
        );
    }
    assert!(
        serde_json::from_str::<AnalogMagnitude>("-1")
            .expect_err("negative")
            .to_string()
            .contains("outside [0, 65536]")
    );
    assert!(
        serde_json::from_str::<AnalogMagnitude>("65537")
            .expect_err("above full")
            .to_string()
            .contains("outside [0, 65536]")
    );
    assert!(
        serde_json::from_str::<AnalogMagnitude>("0.5")
            .expect_err("float")
            .to_string()
            .contains("invalid type")
    );

    // Exact canonical MoveIntent / MotionStage / state JSON with raw integers.
    let half_intent = MoveIntent::analog_from_raw_vector(32_768, 0).expect("half analog");
    let half_intent_json = r#"{"Analog":{"direction":{"x":65536,"y":0},"magnitude":32768}}"#;
    assert_eq!(
        serde_json::to_string(&half_intent).expect("serialize intent"),
        half_intent_json
    );
    assert_eq!(
        serde_json::from_str::<MoveIntent>(half_intent_json).expect("restore intent"),
        half_intent
    );

    let half_stage = MotionStage::Analog {
        direction: UnitVector::EAST,
        magnitude: half,
    };
    let half_stage_json = r#"{"Analog":{"direction":{"x":65536,"y":0},"magnitude":32768}}"#;
    assert_eq!(
        serde_json::to_string(&half_stage).expect("serialize stage"),
        half_stage_json
    );
    assert_eq!(
        serde_json::from_str::<MotionStage>(half_stage_json).expect("restore stage"),
        half_stage
    );

    let half_state = advance_tick(&HeroMovement::new(), half_intent, allowed())
        .expect("half tick")
        .state;
    let half_state_json = concat!(
        r#"{"schema_version":1,"position":{"x":163840,"y":0},"#,
        r#""facing":{"x":65536,"y":0},"stage":{"Analog":{"direction":{"x":65536,"y":0},"magnitude":32768}}}"#
    );
    assert_eq!(
        serde_json::to_string(&half_state).expect("serialize state"),
        half_state_json
    );
    assert_eq!(
        serde_json::from_str::<HeroMovement>(half_state_json).expect("restore state"),
        half_state
    );
    assert_json_integer_only(
        &serde_json::from_str::<serde_json::Value>(half_state_json).expect("value"),
    );
    assert!(!half_state_json.contains('.'));

    // Quarter and full diagonal stage JSON preserve magnitude and direction.
    let diagonal = diagonal_unit(1, 1);
    let diag_state = advance_tick(
        &HeroMovement::new(),
        MoveIntent::Analog {
            direction: diagonal,
            magnitude: AnalogMagnitude::from_raw(16_384).expect("quarter"),
        },
        allowed(),
    )
    .expect("quarter diagonal")
    .state;
    let diag_json = serde_json::to_string(&diag_state).expect("serialize diag");
    assert_eq!(
        diag_json,
        concat!(
            r#"{"schema_version":1,"position":{"x":57926,"y":57926},"#,
            r#""facing":{"x":46341,"y":46341},"stage":{"Analog":{"direction":{"x":46341,"y":46341},"magnitude":16384}}}"#
        )
    );
    assert_eq!(
        serde_json::from_str::<HeroMovement>(&diag_json).expect("restore diag"),
        diag_state
    );

    // Zero magnitude is valid as an input Analog intent (Stop semantics) and
    // roundtrips without being converted to east or full speed.
    let zero_intent_json = r#"{"Analog":{"direction":{"x":65536,"y":0},"magnitude":0}}"#;
    let zero_intent: MoveIntent =
        serde_json::from_str(zero_intent_json).expect("zero analog intent");
    assert_eq!(
        zero_intent,
        MoveIntent::Analog {
            direction: UnitVector::EAST,
            magnitude: AnalogMagnitude::ZERO,
        }
    );
    assert_eq!(
        serde_json::to_string(&zero_intent).expect("serialize zero intent"),
        zero_intent_json
    );
    let zero_step = advance_tick(&half_state, zero_intent, allowed()).expect("zero intent tick");
    assert!(!zero_step.moved);
    assert_eq!(zero_step.used, WorldVector::ZERO);
    assert_eq!(zero_step.state.position(), half_state.position());
    assert_eq!(zero_step.state.facing(), UnitVector::EAST);
    assert_eq!(zero_step.state.stage(), MotionStage::Idle);

    // Malformed MoveIntent payloads: strict fields, bounds, no floats/strings.
    for bad in [
        r#"{"Analog":{"direction":{"x":65536,"y":0}}}"#,
        r#"{"Analog":{"magnitude":32768}}"#,
        r#"{"Analog":{"direction":{"x":65536,"y":0},"magnitude":32768,"extra":0}}"#,
        r#"{"Analog":{"direction":{"x":65536,"y":0},"direction":{"x":65536,"y":0},"magnitude":32768}}"#,
        r#"{"Analog":{"direction":{"x":65536,"y":0},"magnitude":32768,"magnitude":32768}}"#,
        r#"{"Analog":{"direction":{"x":65536,"y":0},"magnitude":65537}}"#,
        r#"{"Analog":{"direction":{"x":65536,"y":0},"magnitude":-1}}"#,
        r#"{"Analog":{"direction":{"x":65536,"y":0},"magnitude":0.5}}"#,
        r#"{"Analog":{"direction":{"x":65536,"y":0},"magnitude":"32768"}}"#,
        r#"{"Analog":{"direction":{"x":0,"y":0},"magnitude":32768}}"#,
        r#"{"Analog":{"direction":{"x":32768,"y":32768},"magnitude":32768}}"#,
        r#"{"Analog":{"direction":{"x":1,"y":0},"magnitude":32768}}"#,
        r#"{"Analog":{"direction":{"x":65536,"y":0},"magnitude":32768,"Stop":null}}"#,
        r#"{"Analog":null}"#,
        r#"{"Analog":[{"x":65536,"y":0},32768]}"#,
        r#""Analog""#,
    ] {
        assert!(
            serde_json::from_str::<MoveIntent>(bad).is_err(),
            "malformed analog intent must fail: {bad}"
        );
    }
    for (bad, needle) in [
        (
            r#"{"Analog":{"direction":{"x":65536,"y":0},"magnitude":65537}}"#,
            "outside [0, 65536]",
        ),
        (
            r#"{"Analog":{"direction":{"x":65536,"y":0},"magnitude":-1}}"#,
            "outside [0, 65536]",
        ),
        (
            r#"{"Analog":{"direction":{"x":65536,"y":0},"magnitude":0.5}}"#,
            "invalid type",
        ),
        (
            r#"{"Analog":{"direction":{"x":65536,"y":0},"magnitude":32768,"extra":0}}"#,
            "unknown field",
        ),
    ] {
        let error = serde_json::from_str::<MoveIntent>(bad)
            .expect_err("malformed")
            .to_string();
        assert!(error.contains(needle), "{bad}: unexpected error {error}");
    }

    // Persisted HeroMovement / MotionStage cannot hold Analog with zero
    // magnitude (unreachable state) and reject other malformed payloads.
    let malformed_states = [
        r#"{"schema_version":1,"position":{"x":0,"y":0},"facing":{"x":65536,"y":0},"stage":{"Analog":{"direction":{"x":65536,"y":0},"magnitude":0}}}"#,
        r#"{"schema_version":1,"position":{"x":0,"y":0},"facing":{"x":65536,"y":0},"stage":{"Analog":{"direction":{"x":65536,"y":0}}}}"#,
        r#"{"schema_version":1,"position":{"x":0,"y":0},"facing":{"x":65536,"y":0},"stage":{"Analog":{"magnitude":32768}}}"#,
        r#"{"schema_version":1,"position":{"x":0,"y":0},"facing":{"x":65536,"y":0},"stage":{"Analog":{"direction":{"x":65536,"y":0},"magnitude":32768,"extra":0}}}"#,
        r#"{"schema_version":1,"position":{"x":0,"y":0},"facing":{"x":65536,"y":0},"stage":{"Analog":{"direction":{"x":65536,"y":0},"magnitude":65537}}}"#,
        r#"{"schema_version":1,"position":{"x":0,"y":0},"facing":{"x":65536,"y":0},"stage":{"Analog":{"direction":{"x":65536,"y":0},"magnitude":-1}}}"#,
        r#"{"schema_version":1,"position":{"x":0,"y":0},"facing":{"x":65536,"y":0},"stage":{"Analog":{"direction":{"x":65536,"y":0},"magnitude":0.5}}}"#,
        r#"{"schema_version":1,"position":{"x":0,"y":0},"facing":{"x":65536,"y":0},"stage":{"Analog":{"direction":{"x":0,"y":0},"magnitude":32768}}}"#,
        r#"{"schema_version":1,"position":{"x":0,"y":0},"facing":{"x":65536,"y":0},"stage":{"Analog":{"direction":{"x":32768,"y":32768},"magnitude":32768}}}"#,
        r#"{"schema_version":1,"position":{"x":0,"y":0},"facing":{"x":65536,"y":0},"stage":{"Analog":null}}"#,
        r#"{"schema_version":1,"position":{"x":0,"y":0},"facing":{"x":65536,"y":0},"stage":"Analog"}"#,
        r#"{"schema_version":1,"position":{"x":0,"y":0},"facing":{"x":65536,"y":0},"stage":{"Analog":{"direction":{"x":65536,"y":0},"magnitude":32768},"Idle":null}}"#,
    ];
    for bad in malformed_states {
        assert!(
            serde_json::from_str::<HeroMovement>(bad).is_err(),
            "malformed analog movement state must fail: {bad}"
        );
    }
    let zero_stage_error = serde_json::from_str::<HeroMovement>(
        r#"{"schema_version":1,"position":{"x":0,"y":0},"facing":{"x":65536,"y":0},"stage":{"Analog":{"direction":{"x":65536,"y":0},"magnitude":0}}}"#,
    )
    .expect_err("zero analog stage")
    .to_string();
    assert!(
        zero_stage_error.contains("zero magnitude"),
        "unexpected zero analog error: {zero_stage_error}"
    );

    // from_parts enforces the same persisted invariant and accepts valid
    // non-zero analog states.
    assert_eq!(
        HeroMovement::from_parts(
            WorldPoint::ZERO,
            UnitVector::EAST,
            MotionStage::Analog {
                direction: UnitVector::EAST,
                magnitude: AnalogMagnitude::ZERO,
            },
        ),
        Err(MovementError::InvalidState(
            InvalidMovementState::ZeroAnalogMagnitude
        ))
    );
    let valid = HeroMovement::from_parts(point_raw(163_840, 0), UnitVector::EAST, half_stage)
        .expect("valid analog state");
    assert_eq!(valid, half_state);
    assert_eq!(valid.validate(), Ok(()));
    assert_eq!(valid.analog(), Some((UnitVector::EAST, half)));
}

#[test]
fn strict_serialization_is_raw_integer_only_roundtrips_and_rejects_malformed() {
    // Exact canonical initial JSON.
    let initial_json = r#"{"schema_version":1,"position":{"x":0,"y":0},"facing":{"x":65536,"y":0},"stage":"Idle"}"#;
    assert_eq!(
        serde_json::to_string(&HeroMovement::new()).expect("serialize"),
        initial_json
    );
    let restored: HeroMovement = serde_json::from_str(initial_json).expect("initial restore");
    assert_eq!(restored, HeroMovement::new());
    assert_eq!(
        serde_json::to_string(&restored).expect("reserialize"),
        initial_json
    );

    // Walking state serializes raw integer coordinates, facing and target.
    let walking = advance_tick(
        &HeroMovement::new(),
        MoveIntent::WalkTo(point_units(100, 0)),
        allowed(),
    )
    .expect("walk")
    .state;
    let walking_json = concat!(
        r#"{"schema_version":1,"position":{"x":327680,"y":0},"#,
        r#""facing":{"x":65536,"y":0},"stage":{"WalkTo":{"x":6553600,"y":0}}}"#
    );
    assert_eq!(
        serde_json::to_string(&walking).expect("serialize"),
        walking_json
    );
    let restored_walking: HeroMovement =
        serde_json::from_str(walking_json).expect("walking restore");
    assert_eq!(restored_walking, walking);
    assert_eq!(
        serde_json::to_string(&restored_walking).expect("reserialize"),
        walking_json
    );

    // Keyboard stage serializes raw normalized unit direction.
    let diagonal = advance_tick(&HeroMovement::new(), diagonal_intent(1, 1), allowed())
        .expect("diagonal")
        .state;
    let diagonal_json = concat!(
        r#"{"schema_version":1,"position":{"x":231704,"y":231704},"#,
        r#""facing":{"x":46341,"y":46341},"stage":{"Direction":{"x":46341,"y":46341}}}"#
    );
    assert_eq!(
        serde_json::to_string(&diagonal).expect("serialize"),
        diagonal_json
    );
    assert_eq!(
        serde_json::from_str::<HeroMovement>(diagonal_json).expect("diagonal restore"),
        diagonal
    );

    // No floating point or opaque arrays anywhere in state JSON.
    let value: serde_json::Value = serde_json::from_str(diagonal_json).expect("json value");
    assert_json_integer_only(&value);
    assert!(diagonal_json.contains("\"schema_version\":1"));
    assert!(!diagonal_json.contains('.'));

    // MoveIntent roundtrips and exact canonical shapes.
    assert_eq!(
        serde_json::to_string(&MoveIntent::KeepCurrent).expect("serialize"),
        r#""KeepCurrent""#
    );
    assert_eq!(
        serde_json::to_string(&MoveIntent::Stop).expect("serialize"),
        r#""Stop""#
    );
    assert_eq!(
        serde_json::to_string(&MoveIntent::Direction(UnitVector::EAST)).expect("serialize"),
        r#"{"Direction":{"x":65536,"y":0}}"#
    );
    assert_eq!(
        serde_json::to_string(&MoveIntent::WalkTo(point_units(100, 0))).expect("serialize"),
        r#"{"WalkTo":{"x":6553600,"y":0}}"#
    );
    for intent in [
        MoveIntent::KeepCurrent,
        MoveIntent::Stop,
        MoveIntent::Direction(diagonal_unit(-1, 1)),
        MoveIntent::WalkTo(point_raw(123, -456)),
    ] {
        let json = serde_json::to_string(&intent).expect("serialize intent");
        assert_eq!(
            serde_json::from_str::<MoveIntent>(&json).expect("restore intent"),
            intent
        );
    }

    // Malformed move intents are rejected, including extra/duplicate entries.
    for bad in [
        r#""Jump""#,
        r#""idle""#,
        r#"{"Stop":null}"#,
        r#"{"KeepCurrent":null}"#,
        r#"{"Idle":{}}"#,
        r#"{"Direction":{"x":65536,"y":0},"Stop":null}"#,
        r#"{"Direction":{"x":65536,"y":0,"extra":1}}"#,
        r#"{"WalkTo":{"x":65536}}"#,
        r#"{"WalkTo":{"x":65536,"y":0,"z":0}}"#,
        r#"{}"#,
        r#"null"#,
        r#"123"#,
    ] {
        assert!(
            serde_json::from_str::<MoveIntent>(bad).is_err(),
            "malformed move intent must be rejected: {bad}"
        );
    }

    // Malformed HeroMovement states fail with typed/visible errors.
    let malformed_states = [
        // Unknown field.
        r#"{"schema_version":1,"position":{"x":0,"y":0},"facing":{"x":65536,"y":0},"stage":"Idle","extra":0}"#,
        // Missing field.
        r#"{"schema_version":1,"position":{"x":0,"y":0},"facing":{"x":65536,"y":0}}"#,
        // Duplicate field.
        r#"{"schema_version":1,"schema_version":1,"position":{"x":0,"y":0},"facing":{"x":65536,"y":0},"stage":"Idle"}"#,
        // Unsupported schema version.
        r#"{"schema_version":2,"position":{"x":0,"y":0},"facing":{"x":65536,"y":0},"stage":"Idle"}"#,
        // Zero facing.
        r#"{"schema_version":1,"position":{"x":0,"y":0},"facing":{"x":0,"y":0},"stage":"Idle"}"#,
        // Non-unit facing.
        r#"{"schema_version":1,"position":{"x":0,"y":0},"facing":{"x":131072,"y":0},"stage":"Idle"}"#,
        // Out-of-range position raw.
        r#"{"schema_version":1,"position":{"x":2147352577,"y":0},"facing":{"x":65536,"y":0},"stage":"Idle"}"#,
        // Float coordinate.
        r#"{"schema_version":1,"position":{"x":0.0,"y":0},"facing":{"x":65536,"y":0},"stage":"Idle"}"#,
        // Unknown stage variant / malformed stage payload.
        r#"{"schema_version":1,"position":{"x":0,"y":0},"facing":{"x":65536,"y":0},"stage":"Run"}"#,
        r#"{"schema_version":1,"position":{"x":0,"y":0},"facing":{"x":65536,"y":0},"stage":{"Direction":{"x":0,"y":0}}}"#,
        r#"{"schema_version":1,"position":{"x":0,"y":0},"facing":{"x":65536,"y":0},"stage":{"Direction":{"x":1,"y":0}}}"#,
        r#"{"schema_version":1,"position":{"x":0,"y":0},"facing":{"x":65536,"y":0},"stage":{"Idle":null}}"#,
        r#"{"schema_version":1,"position":{"x":0,"y":0},"facing":{"x":65536,"y":0},"stage":{"WalkTo":{"x":1,"y":0}}}"#,
        // Persisted WalkTo target strictly inside 6 world units is invalid state.
        r#"{"schema_version":1,"position":{"x":0,"y":0},"facing":{"x":65536,"y":0},"stage":{"WalkTo":{"x":393215,"y":0}}}"#,
        // Persisted WalkTo target out of world range.
        r#"{"schema_version":1,"position":{"x":0,"y":0},"facing":{"x":65536,"y":0},"stage":{"WalkTo":{"x":2147352577,"y":0}}}"#,
    ];
    for bad in malformed_states {
        assert!(
            serde_json::from_str::<HeroMovement>(bad).is_err(),
            "malformed movement state must be rejected: {bad}"
        );
    }
    let version_error = serde_json::from_str::<HeroMovement>(
        r#"{"schema_version":2,"position":{"x":0,"y":0},"facing":{"x":65536,"y":0},"stage":"Idle"}"#,
    )
    .expect_err("version 2")
    .to_string();
    assert!(
        version_error.contains("unsupported hero movement schema version 2 (expected 1)"),
        "unexpected version error: {version_error}"
    );
    let close_target_error = serde_json::from_str::<HeroMovement>(
        r#"{"schema_version":1,"position":{"x":0,"y":0},"facing":{"x":65536,"y":0},"stage":{"WalkTo":{"x":393215,"y":0}}}"#,
    )
    .expect_err("close persisted target")
    .to_string();
    assert!(
        close_target_error
            .contains("click target is strictly within the 6-world-unit stop distance"),
        "unexpected state error: {close_target_error}"
    );

    // Exactly 6 units is a valid persisted WalkTo stage and roundtrips.
    let exact_six = HeroMovement::from_parts(
        WorldPoint::ZERO,
        UnitVector::EAST,
        MotionStage::WalkTo(point_units(6, 0)),
    )
    .expect("exactly six is valid persisted stage");
    let exact_six_json = r#"{"schema_version":1,"position":{"x":0,"y":0},"facing":{"x":65536,"y":0},"stage":{"WalkTo":{"x":393216,"y":0}}}"#;
    assert_eq!(
        serde_json::to_string(&exact_six).expect("serialize"),
        exact_six_json
    );
    assert_eq!(
        serde_json::from_str::<HeroMovement>(exact_six_json).expect("restore exact six"),
        exact_six
    );

    // from_parts enforces the same persisted invariant.
    assert_eq!(
        HeroMovement::from_parts(
            WorldPoint::ZERO,
            UnitVector::EAST,
            MotionStage::WalkTo(point_units(2, 0)),
        ),
        Err(MovementError::InvalidState(
            InvalidMovementState::ClickTargetWithinStopDistance
        ))
    );
    assert!(
        InvalidMovementState::ClickTargetWithinStopDistance
            .to_string()
            .contains("stop distance")
    );
}

#[test]
fn known_command_sequence_json_is_stable_across_repeated_executions() {
    let run_sequence = || -> Vec<(MovementStep, String, String)> {
        let mut state = HeroMovement::new();
        let commands = [
            MoveIntent::WalkTo(point_units(0, 100)),
            MoveIntent::KeepCurrent,
            MoveIntent::Direction(UnitVector::EAST),
            MoveIntent::Stop,
            // Current position is (5, 10) units; this target is 1 unit east,
            // strictly inside the stop distance, so it clears with no move.
            MoveIntent::WalkTo(point_units(6, 10)),
            diagonal_intent(1, 1),
        ];
        let mut results = Vec::new();
        for intent in commands {
            let step = advance_tick(&state, intent, allowed()).expect("sequence tick");
            let state_json = serde_json::to_string(&step.state).expect("state json");
            let step_json = serde_json::to_string(&step).expect("step json");
            // Strict integer-only wire data for both state and step report.
            let parsed: serde_json::Value = serde_json::from_str(&state_json).expect("state value");
            assert_json_integer_only(&parsed);
            let parsed_step: serde_json::Value =
                serde_json::from_str(&step_json).expect("step value");
            assert_json_integer_only(&parsed_step);
            // Every serialized state roundtrips exactly.
            assert_eq!(
                serde_json::from_str::<HeroMovement>(&state_json).expect("roundtrip"),
                step.state
            );
            results.push((step, state_json, step_json));
            state = step.state;
        }
        results
    };

    let first = run_sequence();
    let second = run_sequence();
    // Repeated identical executions are bit-for-bit identical (no RNG, time or
    // unordered iteration in movement).
    assert_eq!(first, second);

    // Exact golden JSON sequence: deterministic native/WASM coordinates, raw
    // integer fields, stable byte volume and key order.
    let expected_state_json = [
        r#"{"schema_version":1,"position":{"x":0,"y":327680},"facing":{"x":0,"y":65536},"stage":{"WalkTo":{"x":0,"y":6553600}}}"#,
        r#"{"schema_version":1,"position":{"x":0,"y":655360},"facing":{"x":0,"y":65536},"stage":{"WalkTo":{"x":0,"y":6553600}}}"#,
        r#"{"schema_version":1,"position":{"x":327680,"y":655360},"facing":{"x":65536,"y":0},"stage":{"Direction":{"x":65536,"y":0}}}"#,
        r#"{"schema_version":1,"position":{"x":327680,"y":655360},"facing":{"x":65536,"y":0},"stage":"Idle"}"#,
        r#"{"schema_version":1,"position":{"x":327680,"y":655360},"facing":{"x":65536,"y":0},"stage":"Idle"}"#,
        r#"{"schema_version":1,"position":{"x":559384,"y":887064},"facing":{"x":46341,"y":46341},"stage":{"Direction":{"x":46341,"y":46341}}}"#,
    ];
    let expected_step_json = [
        r#"{"state":{"schema_version":1,"position":{"x":0,"y":327680},"facing":{"x":0,"y":65536},"stage":{"WalkTo":{"x":0,"y":6553600}}},"moved":true,"used":{"dx":0,"dy":327680}}"#,
        r#"{"state":{"schema_version":1,"position":{"x":0,"y":655360},"facing":{"x":0,"y":65536},"stage":{"WalkTo":{"x":0,"y":6553600}}},"moved":true,"used":{"dx":0,"dy":327680}}"#,
        r#"{"state":{"schema_version":1,"position":{"x":327680,"y":655360},"facing":{"x":65536,"y":0},"stage":{"Direction":{"x":65536,"y":0}}},"moved":true,"used":{"dx":327680,"dy":0}}"#,
        r#"{"state":{"schema_version":1,"position":{"x":327680,"y":655360},"facing":{"x":65536,"y":0},"stage":"Idle"},"moved":false,"used":{"dx":0,"dy":0}}"#,
        r#"{"state":{"schema_version":1,"position":{"x":327680,"y":655360},"facing":{"x":65536,"y":0},"stage":"Idle"},"moved":false,"used":{"dx":0,"dy":0}}"#,
        r#"{"state":{"schema_version":1,"position":{"x":559384,"y":887064},"facing":{"x":46341,"y":46341},"stage":{"Direction":{"x":46341,"y":46341}}},"moved":true,"used":{"dx":231704,"dy":231704}}"#,
    ];
    for (index, (step, state_json, step_json)) in first.iter().enumerate() {
        assert_eq!(state_json, expected_state_json[index], "state json {index}");
        assert_eq!(step_json, expected_step_json[index], "step json {index}");
        assert_eq!(
            state_json.len(),
            expected_state_json[index].len(),
            "stable save JSON volume at step {index}"
        );
        assert!(step.moved || step.used == WorldVector::ZERO);
    }

    // Step 3 is the same-tick Direction clear of the click target; step 5
    // clears a WalkTo target already 1 unit away with no movement (facing kept).
    assert!(!first[4].0.moved);
    assert_eq!(first[4].0.state.facing(), UnitVector::EAST);
    assert!(first[2].0.moved);
    assert_eq!(
        first[2].0.state.stage(),
        MotionStage::Direction(UnitVector::EAST)
    );
}

#[test]
fn known_analog_and_keyboard_sequence_json_is_stable_across_repeated_executions() {
    // Golden sequence containing both half/quarter analog steps and a full
    // keyboard step, so the speed magnitude distinction can never go blind
    // again. Also covers diagonal analog facing/magnitude, immediate analog
    // reversal and zero analog clearing to Idle.
    let run_sequence = || -> Vec<(MovementStep, String, String)> {
        let mut state = HeroMovement::new();
        let commands = [
            MoveIntent::analog_from_raw_vector(32_768, 0).expect("half east"),
            MoveIntent::KeepCurrent,
            MoveIntent::analog_from_raw_vector(16_384, 0).expect("quarter east"),
            MoveIntent::Direction(UnitVector::EAST),
            MoveIntent::analog_from_raw_vector(23_170, 23_170).expect("raw diagonal"),
            MoveIntent::analog_from_raw_vector(-32_768, 0).expect("half west"),
            MoveIntent::analog_from_raw_vector(0, 0).expect("zero"),
        ];
        let mut results = Vec::new();
        for intent in commands {
            let step = advance_tick(&state, intent, allowed()).expect("sequence tick");
            let state_json = serde_json::to_string(&step.state).expect("state json");
            let step_json = serde_json::to_string(&step).expect("step json");
            let parsed: serde_json::Value = serde_json::from_str(&state_json).expect("state value");
            assert_json_integer_only(&parsed);
            let parsed_step: serde_json::Value =
                serde_json::from_str(&step_json).expect("step value");
            assert_json_integer_only(&parsed_step);
            assert_eq!(
                serde_json::from_str::<HeroMovement>(&state_json).expect("roundtrip"),
                step.state
            );
            results.push((step, state_json, step_json));
            state = step.state;
        }
        results
    };

    let first = run_sequence();
    let second = run_sequence();
    assert_eq!(first, second);

    let expected_state_json = [
        r#"{"schema_version":1,"position":{"x":163840,"y":0},"facing":{"x":65536,"y":0},"stage":{"Analog":{"direction":{"x":65536,"y":0},"magnitude":32768}}}"#,
        r#"{"schema_version":1,"position":{"x":327680,"y":0},"facing":{"x":65536,"y":0},"stage":{"Analog":{"direction":{"x":65536,"y":0},"magnitude":32768}}}"#,
        r#"{"schema_version":1,"position":{"x":409600,"y":0},"facing":{"x":65536,"y":0},"stage":{"Analog":{"direction":{"x":65536,"y":0},"magnitude":16384}}}"#,
        r#"{"schema_version":1,"position":{"x":737280,"y":0},"facing":{"x":65536,"y":0},"stage":{"Direction":{"x":65536,"y":0}}}"#,
        r#"{"schema_version":1,"position":{"x":853128,"y":115848},"facing":{"x":46341,"y":46341},"stage":{"Analog":{"direction":{"x":46341,"y":46341},"magnitude":32767}}}"#,
        r#"{"schema_version":1,"position":{"x":689288,"y":115848},"facing":{"x":-65536,"y":0},"stage":{"Analog":{"direction":{"x":-65536,"y":0},"magnitude":32768}}}"#,
        r#"{"schema_version":1,"position":{"x":689288,"y":115848},"facing":{"x":-65536,"y":0},"stage":"Idle"}"#,
    ];
    let expected_step_json = [
        r#"{"state":{"schema_version":1,"position":{"x":163840,"y":0},"facing":{"x":65536,"y":0},"stage":{"Analog":{"direction":{"x":65536,"y":0},"magnitude":32768}}},"moved":true,"used":{"dx":163840,"dy":0}}"#,
        r#"{"state":{"schema_version":1,"position":{"x":327680,"y":0},"facing":{"x":65536,"y":0},"stage":{"Analog":{"direction":{"x":65536,"y":0},"magnitude":32768}}},"moved":true,"used":{"dx":163840,"dy":0}}"#,
        r#"{"state":{"schema_version":1,"position":{"x":409600,"y":0},"facing":{"x":65536,"y":0},"stage":{"Analog":{"direction":{"x":65536,"y":0},"magnitude":16384}}},"moved":true,"used":{"dx":81920,"dy":0}}"#,
        r#"{"state":{"schema_version":1,"position":{"x":737280,"y":0},"facing":{"x":65536,"y":0},"stage":{"Direction":{"x":65536,"y":0}}},"moved":true,"used":{"dx":327680,"dy":0}}"#,
        r#"{"state":{"schema_version":1,"position":{"x":853128,"y":115848},"facing":{"x":46341,"y":46341},"stage":{"Analog":{"direction":{"x":46341,"y":46341},"magnitude":32767}}},"moved":true,"used":{"dx":115848,"dy":115848}}"#,
        r#"{"state":{"schema_version":1,"position":{"x":689288,"y":115848},"facing":{"x":-65536,"y":0},"stage":{"Analog":{"direction":{"x":-65536,"y":0},"magnitude":32768}}},"moved":true,"used":{"dx":-163840,"dy":0}}"#,
        r#"{"state":{"schema_version":1,"position":{"x":689288,"y":115848},"facing":{"x":-65536,"y":0},"stage":"Idle"},"moved":false,"used":{"dx":0,"dy":0}}"#,
    ];
    for (index, (step, state_json, step_json)) in first.iter().enumerate() {
        assert_eq!(state_json, expected_state_json[index], "state json {index}");
        assert_eq!(step_json, expected_step_json[index], "step json {index}");
        assert_eq!(state_json.len(), expected_state_json[index].len());
        assert!(step.moved || step.used == WorldVector::ZERO);
    }

    // Explicitly pin the magnitude distinction: steps 0/1 are half speed
    // (163_840 raw), step 3 is full keyboard speed (327_680 raw), and step 4
    // is raw diagonal half deflection (163_835 budget -> 115_848 per axis).
    assert_eq!(first[0].0.used.dx.raw(), 163_840);
    assert_eq!(first[1].0.used.dx.raw(), 163_840);
    assert_eq!(first[2].0.used.dx.raw(), 81_920);
    assert_eq!(first[3].0.used.dx.raw(), 327_680);
    assert_ne!(first[0].0.used.dx.raw(), first[3].0.used.dx.raw());
    assert_eq!(first[4].0.used, vector_raw(115_848, 115_848));
    assert_eq!(first[5].0.used.dx.raw(), -163_840);
    assert!(!first[6].0.moved);
    assert_eq!(first[6].0.state.facing(), UnitVector::WEST);
}

#[test]
fn movement_error_display_and_unsupported_boundaries_are_explicit() {
    fn assert_error<E: std::error::Error>() {}
    assert_error::<MovementError>();
    assert_error::<InvalidMovementState>();

    let errors = [
        (
            MovementError::MotionBlocked(MotionEligibility::Paused),
            "paused",
        ),
        (MovementError::ZeroDirection, "zero direction"),
        (
            MovementError::PartialDirection,
            "partial direction vector is not a full-speed keyboard direction",
        ),
        (MovementError::InvalidDirection, "unit-length"),
        (
            MovementError::AnalogMagnitudeOutOfRange { raw: 65_537 },
            "outside [0, 65536]",
        ),
        (MovementError::Overflow, "exceeded the bounded world"),
        (MovementError::OutOfRange, "outside the bounded"),
        (
            MovementError::InvalidState(InvalidMovementState::ClickTargetWithinStopDistance),
            "stop distance",
        ),
        (
            MovementError::InvalidState(InvalidMovementState::ZeroAnalogMagnitude),
            "zero magnitude",
        ),
        (
            MovementError::UnsupportedSchema {
                found: 9,
                expected: 1,
            },
            "unsupported hero movement schema version 9 (expected 1)",
        ),
        (
            MovementError::Geometry(GeometryError::ZeroDenominator),
            "geometry",
        ),
    ];
    for (error, needle) in errors {
        let text = error.to_string();
        assert!(text.contains(needle), "display {text:?} lacks {needle:?}");
        let boxed: Box<dyn std::error::Error> = Box::new(error);
        assert!(!boxed.to_string().is_empty());
    }

    // Every deferred open-field rule is a named, visible unsupported outcome
    // (never silently invented collision, separation, pathfinding or clamping).
    for (rule, needle) in [
        (
            UnsupportedMovement::WallOrPropCollision,
            "wall or prop collision",
        ),
        (
            UnsupportedMovement::HeroMonsterSeparation,
            "hero-monster separation",
        ),
        (UnsupportedMovement::Pathfinding, "pathfinding"),
        (
            UnsupportedMovement::WorldBoundaryClamping,
            "world-boundary clamping",
        ),
    ] {
        let error = MovementError::Unsupported(rule);
        let text = error.to_string();
        assert!(text.contains("does not support"), "{text}");
        assert!(text.contains(needle), "{text}");
    }
}

#[test]
fn movement_modifiers_are_source_named_bounded_and_explicitly_unsupported() {
    // Pinned playerAfflictions.ts newPlayerAfflictions/chillSlow fields:
    // chill, frozen, webbed, decrepify, holyFreeze/holyFreezeLeft.
    assert_eq!(MovementModifier::ALL.len(), 5);
    assert_eq!(
        MovementModifier::ALL,
        [
            MovementModifier::Chilled,
            MovementModifier::Frozen,
            MovementModifier::Webbed,
            MovementModifier::Decrepify,
            MovementModifier::HolyFreeze,
        ]
    );
    let expected = [
        (MovementModifier::Chilled, "chilled", "chill"),
        (MovementModifier::Frozen, "frozen", "frozen"),
        (MovementModifier::Webbed, "webbed", "webbed"),
        (MovementModifier::Decrepify, "decrepify", "decrepify"),
        (
            MovementModifier::HolyFreeze,
            "holy_freeze",
            "holyFreeze/holyFreezeLeft",
        ),
    ];
    for (modifier, name, source_field) in expected {
        assert_eq!(modifier.name(), name);
        assert_eq!(modifier.source_field(), source_field);
        assert_eq!(modifier.to_string(), name);
        assert_eq!(MovementModifier::from_name(name), Some(modifier));
    }

    // Base profile: only an empty modifier list is accepted.
    assert_eq!(check_supported_modifiers(&[]), Ok(()));
    assert_eq!(
        SpeedModifierScope::from_modifiers(&[]),
        SpeedModifierScope::BaseNoModifiers
    );
    assert_eq!(SpeedModifierScope::BaseNoModifiers.check(), Ok(()));

    // Any present modifier fails typed with explicit source reason; never a
    // base-150 fallback or an invented chill amplitude (no 50% slow here).
    for (modifier, name, source_field) in expected {
        let expected = MovementError::Unsupported(UnsupportedMovement::MovementModifier(modifier));
        let expected_error = Err(expected);
        assert_eq!(check_supported_modifiers(&[modifier]), expected_error);
        assert_eq!(
            SpeedModifierScope::from_modifiers(&[modifier]),
            SpeedModifierScope::Unsupported {
                first: modifier,
                count: 1
            }
        );
        assert_eq!(
            SpeedModifierScope::from_modifiers(&[modifier]).check(),
            expected_error
        );
        let rule_text = UnsupportedMovement::MovementModifier(modifier).to_string();
        let text =
            MovementError::Unsupported(UnsupportedMovement::MovementModifier(modifier)).to_string();
        assert_eq!(
            text,
            format!("hero open-field movement does not support {rule_text}")
        );
        assert_eq!(text, expected.to_string());
        assert!(text.contains("source speed modifier"), "{text}");
        assert!(
            text.contains(&format!("source speed modifier {name}")),
            "{text}"
        );
        assert!(
            text.contains(&format!("source field {source_field}")),
            "{text}"
        );
        assert!(text.contains("explicitly not modelled"), "{text}");
        assert!(text.contains("base 150 units/s"), "{text}");
        assert!(
            text.contains("no invented slow or base-speed fallback"),
            "{text}"
        );
        // The error never names a numeric slow percentage or silently accepts
        // an amplitude: it names the status boundary only.
        assert!(!text.contains("0.5"), "{text}");
        assert!(!text.contains("50%"), "{text}");
    }

    // First supplied modifier is reported; total count retained without
    // deduplicating or reordering caller input.
    let active = [
        MovementModifier::Webbed,
        MovementModifier::Frozen,
        MovementModifier::HolyFreeze,
    ];
    let scope = SpeedModifierScope::from_modifiers(&active);
    assert_eq!(
        scope,
        SpeedModifierScope::Unsupported {
            first: MovementModifier::Webbed,
            count: 3,
        }
    );
    assert_eq!(
        check_supported_modifiers(&active),
        Err(MovementError::Unsupported(
            UnsupportedMovement::MovementModifier(MovementModifier::Webbed)
        ))
    );
}

#[test]
fn movement_modifier_serialization_is_strict_and_bounded() {
    let expected = [
        (MovementModifier::Chilled, "\"chilled\""),
        (MovementModifier::Frozen, "\"frozen\""),
        (MovementModifier::Webbed, "\"webbed\""),
        (MovementModifier::Decrepify, "\"decrepify\""),
        (MovementModifier::HolyFreeze, "\"holy_freeze\""),
    ];
    for (modifier, json) in expected {
        assert_eq!(serde_json::to_string(&modifier).expect("serialize"), json);
        assert_eq!(
            serde_json::from_str::<MovementModifier>(json).expect("restore"),
            modifier
        );
        let parsed: serde_json::Value = serde_json::from_str(json).expect("value");
        assert_json_integer_only(&parsed);
    }

    // Unknown, differently-cased, source-field alias, non-string and unbounded
    // inputs are rejected; never an unbounded free-string modifier variant.
    for bad in [
        r#""swift""#,
        r#""CHILLED""#,
        r#""Chilled""#,
        r#""chill""#,
        r#""holyFreeze""#,
        r#""""#,
        r#""frozen ""#,
        r#""\u0000""#,
        "0",
        "null",
        "true",
        "0.5",
        "[]",
        "{}",
        r#"{"chilled":true}"#,
        r#"["chilled"]"#,
    ] {
        assert!(
            serde_json::from_str::<MovementModifier>(bad).is_err(),
            "malformed modifier must fail: {bad}"
        );
        assert!(MovementModifier::from_name(bad.trim_matches('"')).is_none());
    }
    let unknown_error = serde_json::from_str::<MovementModifier>(r#""swift""#)
        .expect_err("unknown modifier")
        .to_string();
    assert!(
        unknown_error.contains("unknown source movement modifier"),
        "{unknown_error}"
    );
    assert!(
        unknown_error.contains("chilled, frozen, webbed, decrepify, holy_freeze"),
        "{unknown_error}"
    );
    assert!(
        serde_json::from_str::<MovementModifier>("1")
            .expect_err("number modifier")
            .to_string()
            .contains("invalid type")
    );

    // Modifiers are never part of persisted HeroMovement: adding them did not
    // change the schema version or the golden HeroMovement JSON payload.
    assert_eq!(HERO_MOVEMENT_SCHEMA_VERSION, 1);
    assert_eq!(
        serde_json::to_string(&HeroMovement::new()).expect("serialize"),
        r#"{"schema_version":1,"position":{"x":0,"y":0},"facing":{"x":65536,"y":0},"stage":"Idle"}"#
    );
}

#[test]
fn base_step_with_modifiers_rejects_present_modifiers_before_any_state_change() {
    let half = MoveIntent::analog_from_raw_vector(32_768, 0).expect("half analog");
    let initial = HeroMovement::new();
    let walking = advance_tick(&initial, MoveIntent::WalkTo(point_units(100, 0)), allowed())
        .expect("walk")
        .state;
    let analog = advance_tick(&initial, half, allowed()).expect("half").state;
    let directed = advance_tick(
        &initial,
        MoveIntent::Direction(UnitVector::SOUTH),
        allowed(),
    )
    .expect("direction")
    .state;

    let intents = [
        MoveIntent::KeepCurrent,
        MoveIntent::Direction(UnitVector::WEST),
        half,
        MoveIntent::analog_from_raw_vector(16_384, 0).expect("quarter"),
        MoveIntent::WalkTo(point_units(0, 100)),
        MoveIntent::Stop,
    ];
    for modifier in MovementModifier::ALL {
        let expected = Err(MovementError::Unsupported(
            UnsupportedMovement::MovementModifier(modifier),
        ));
        for state in [initial, walking, analog, directed] {
            let snapshot = state;
            for intent in intents {
                // Present modifier fails first: no MovementStep, no moved
                // flag, no displacement, no stage/position/facing change.
                assert_eq!(
                    base_step_with_modifiers(&state, intent, allowed(), &[modifier]),
                    expected
                );
                assert_eq!(state, snapshot);
                assert_eq!(state.position(), snapshot.position());
                assert_eq!(state.facing(), snapshot.facing());
                assert_eq!(state.stage(), snapshot.stage());
                assert_eq!(state.analog(), snapshot.analog());
                assert_eq!(state.click_target(), snapshot.click_target());
            }
            assert_eq!(
                base_step_with_modifiers(&state, MoveIntent::KeepCurrent, allowed(), &[modifier]),
                expected
            );
        }
        // Even a blocked state cannot hide an unmodelled modifier: the
        // modifier precondition is checked before eligibility/state logic.
        for eligibility in [
            MotionEligibility::Paused,
            MotionEligibility::LevelUp,
            MotionEligibility::Dead,
        ] {
            assert_eq!(
                base_step_with_modifiers(
                    &initial,
                    MoveIntent::WalkTo(point_units(100, 0)),
                    eligibility,
                    &[modifier]
                ),
                expected
            );
        }
        // Multiple modifiers report the first supplied and still fail before
        // any state computation.
        assert_eq!(
            base_step_with_modifiers(
                &walking,
                MoveIntent::KeepCurrent,
                allowed(),
                &[MovementModifier::Frozen, modifier],
            ),
            Err(MovementError::Unsupported(
                UnsupportedMovement::MovementModifier(MovementModifier::Frozen)
            ))
        );
    }

    // Empty modifier list is the verified base profile: exact delegation to
    // advance_tick for movement, arrival, analog and blocked-state semantics.
    assert_eq!(
        base_step_with_modifiers(
            &initial,
            MoveIntent::WalkTo(point_units(100, 0)),
            allowed(),
            &[]
        ),
        advance_tick(&initial, MoveIntent::WalkTo(point_units(100, 0)), allowed())
    );
    assert_eq!(
        base_step_with_modifiers(&analog, MoveIntent::KeepCurrent, allowed(), &[]),
        advance_tick(&analog, MoveIntent::KeepCurrent, allowed())
    );
    let base_half =
        base_step_with_modifiers(&initial, half, allowed(), &[]).expect("base half allowed");
    assert_eq!(base_half.used, vector_raw(163_840, 0));
    assert_eq!(base_half.state.position(), point_raw(163_840, 0));
    assert_eq!(base_half.state.facing(), UnitVector::EAST);
    assert_eq!(
        base_step_with_modifiers(&walking, MoveIntent::KeepCurrent, allowed(), &[]),
        advance_tick(&walking, MoveIntent::KeepCurrent, allowed())
    );
    for eligibility in [
        MotionEligibility::Paused,
        MotionEligibility::LevelUp,
        MotionEligibility::Dead,
    ] {
        assert_eq!(
            base_step_with_modifiers(&walking, MoveIntent::KeepCurrent, eligibility, &[]),
            Err(MovementError::MotionBlocked(eligibility))
        );
    }
}

#[test]
fn boundary_coordinate_helpers_match_geometry_bounds() {
    // Sanity guards for test constants used above: the boundary tests really
    // exercise the documented geometry limits.
    assert_eq!(
        WorldCoord::from_raw(MAX_WORLD_COORD_RAW)
            .expect("max")
            .raw(),
        MAX_WORLD_COORD_RAW
    );
    assert_eq!(
        WorldCoord::from_raw(MIN_WORLD_COORD_RAW)
            .expect("min")
            .raw(),
        MIN_WORLD_COORD_RAW
    );
    assert!(WorldCoord::from_raw(MAX_WORLD_COORD_RAW + 1).is_err());
    assert!(WorldCoord::from_raw(MIN_WORLD_COORD_RAW - 1).is_err());
    assert_eq!(coord_units(1).raw(), Q16_16_SCALE);
    assert_eq!(coord_raw(1).raw(), 1);
}
