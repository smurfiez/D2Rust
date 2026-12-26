//! Authoritative Q16.16 world geometry contract tests.
//!
//! The module is included by path because `geometry.rs` is owned by this
//! task while `crates/d2s-model/src/lib.rs` registration is integration-owned.
//! Once the parent adds `pub mod geometry;`, the same API is exercised.

#[path = "../src/geometry.rs"]
mod geometry;

use geometry::{
    Advance, GeometryError, MAX_WORLD_COORD_RAW, MAX_WORLD_COORD_UNITS, MIN_WORLD_COORD_RAW,
    Q16_16_SCALE, TURN_FULL, TURN_QUARTER, Turn, UNIT_NORM_TOLERANCE_PERMILLE, UnitVector,
    WorldCoord, WorldPoint, WorldVector, advance_towards, advance_towards_point, sin_cos,
    turn_from_vector,
};

fn coord_units(units: i32) -> WorldCoord {
    WorldCoord::from_units(units).unwrap()
}

fn coord_raw(raw: i32) -> WorldCoord {
    WorldCoord::from_raw(raw).unwrap()
}

fn point_units(x: i32, y: i32) -> WorldPoint {
    WorldPoint::from_units(x, y).unwrap()
}

fn point_raw(x: i32, y: i32) -> WorldPoint {
    WorldPoint::from_raw(x, y).unwrap()
}

fn vector_units(dx: i32, dy: i32) -> WorldVector {
    WorldVector::from_units(dx, dy).unwrap()
}

fn vector_raw(dx: i32, dy: i32) -> WorldVector {
    WorldVector::from_raw(dx, dy).unwrap()
}

#[test]
fn zero_one_neg_one_and_quadrants() {
    assert_eq!(Q16_16_SCALE, 65_536);
    assert_eq!(WorldCoord::ZERO.raw(), 0);
    assert_eq!(coord_raw(0), WorldCoord::ZERO);
    assert_eq!(coord_units(0), WorldCoord::ZERO);
    assert_eq!(coord_units(1).raw(), 65_536);
    assert_eq!(coord_units(-1).raw(), -65_536);
    assert_eq!(WorldCoord::from_ratio(1, 2).unwrap().raw(), 32_768);
    assert_eq!(WorldCoord::from_ratio(-1, 2).unwrap().raw(), -32_768);
    assert_eq!(
        WorldCoord::from_units_and_fract_raw(1, 16_384)
            .unwrap()
            .raw(),
        81_920
    );
    assert_eq!(
        WorldCoord::from_units_and_fract_raw(-1, 32_768)
            .unwrap()
            .raw(),
        -32_768
    );

    // Floor/fract decomposition for negative coordinates.
    let negative_half = coord_raw(-32_768);
    assert_eq!(negative_half.units_floor(), -1);
    assert_eq!(negative_half.fract_raw(), 32_768);
    assert_eq!(negative_half.units_trunc(), 0);
    let positive = coord_raw(98_304);
    assert_eq!(positive.units_floor(), 1);
    assert_eq!(positive.fract_raw(), 32_768);
    assert_eq!(positive.units_trunc(), 1);

    assert_eq!(
        coord_units(1).checked_add(coord_units(-1)),
        Ok(WorldCoord::ZERO)
    );
    assert_eq!(
        coord_units(-1).checked_sub(coord_units(1)),
        Ok(WorldCoord::from_units(-2).unwrap())
    );
    assert_eq!(
        coord_units(1).checked_neg(),
        Ok(WorldCoord::from_units(-1).unwrap())
    );
    assert_eq!(
        coord_units(-1).checked_neg(),
        Ok(WorldCoord::from_units(1).unwrap())
    );
    assert_eq!(WorldCoord::ZERO.checked_neg(), Ok(WorldCoord::ZERO));

    // The quadrant coordinates round-trip primitive constructors.
    assert_eq!(WorldPoint::ZERO, point_raw(0, 0));
    assert_eq!(WorldPoint::new(coord_raw(1), coord_raw(2)), point_raw(1, 2));
    assert_eq!(
        point_raw(5, 7).checked_sub_vector(vector_raw(1, 2)),
        Ok(point_raw(4, 5))
    );
    assert_eq!(point_units(1, -1).x.raw(), 65_536);
    assert_eq!(point_units(1, -1).y.raw(), -65_536);
    assert_eq!(vector_units(-2, 3).dx.raw(), -131_072);
    assert_eq!(vector_units(-2, 3).dy.raw(), 196_608);
}

#[test]
fn q16_raw_rounding_and_exact_ratios() {
    // Source movement rule: 150 units/s for one 1/30 s tick is exactly 5 units.
    let five_units = WorldCoord::from_ratio(150, 30).unwrap();
    assert_eq!(five_units, coord_units(5));
    assert_eq!(five_units.raw(), 327_680);

    assert_eq!(WorldCoord::from_ratio(1, 3).unwrap().raw(), 21_845);
    assert_eq!(WorldCoord::from_ratio(2, 3).unwrap().raw(), 43_691);

    // Ties away from zero, symmetric for negative values.
    assert_eq!(WorldCoord::from_ratio(1, 131_072).unwrap().raw(), 1);
    assert_eq!(WorldCoord::from_ratio(-1, 131_072).unwrap().raw(), -1);
    assert_eq!(WorldCoord::from_ratio(3, 131_072).unwrap().raw(), 2);
    assert_eq!(WorldCoord::from_ratio(-3, 131_072).unwrap().raw(), -2);

    // Negative denominators are normalized by sign.
    assert_eq!(WorldCoord::from_ratio(1, -2).unwrap().raw(), -32_768);
    assert_eq!(WorldCoord::from_ratio(-1, -2).unwrap().raw(), 32_768);

    assert_eq!(
        WorldCoord::from_ratio(1, 0),
        Err(GeometryError::ZeroDenominator)
    );
    assert_eq!(
        WorldCoord::from_ratio(i64::MAX, 1),
        Err(GeometryError::OutOfRange)
    );
    assert_eq!(
        WorldCoord::from_ratio(i64::MIN, 1),
        Err(GeometryError::OutOfRange)
    );
    assert_eq!(
        WorldCoord::from_ratio(i64::MIN, -1),
        Err(GeometryError::OutOfRange)
    );
}

#[test]
fn bounds_fail_explicitly_without_wrapping() {
    assert_eq!(MAX_WORLD_COORD_UNITS, 32_766);
    assert_eq!(MAX_WORLD_COORD_RAW, 0x7FFE_0000);
    assert_eq!(coord_raw(MAX_WORLD_COORD_RAW).raw(), MAX_WORLD_COORD_RAW);
    assert_eq!(coord_raw(MIN_WORLD_COORD_RAW).raw(), MIN_WORLD_COORD_RAW);

    // Exact gameplay boundary and one raw beyond on both sides.
    assert_eq!(
        WorldCoord::from_raw(MAX_WORLD_COORD_RAW + 1),
        Err(GeometryError::OutOfRange)
    );
    assert_eq!(
        WorldCoord::from_raw(MIN_WORLD_COORD_RAW - 1),
        Err(GeometryError::OutOfRange)
    );
    // Type extremes are rejected rather than wrapping or accepted silently.
    assert!(WorldCoord::from_raw(i32::MIN).is_err());
    assert!(WorldCoord::from_raw(i32::MAX).is_err());
    assert_eq!(coord_units(32_766).raw(), MAX_WORLD_COORD_RAW);
    assert_eq!(
        WorldCoord::from_units(32_767),
        Err(GeometryError::OutOfRange)
    );
    assert_eq!(coord_units(-32_766).raw(), MIN_WORLD_COORD_RAW);
    assert_eq!(
        WorldCoord::from_units(-32_767),
        Err(GeometryError::OutOfRange)
    );
    assert_eq!(
        WorldCoord::from_units_and_fract_raw(32_766, 1),
        Err(GeometryError::OutOfRange)
    );

    let max = coord_raw(MAX_WORLD_COORD_RAW);
    let min = coord_raw(MIN_WORLD_COORD_RAW);
    assert_eq!(
        max.checked_add(WorldCoord::from_raw(1).unwrap()),
        Err(GeometryError::Overflow)
    );
    assert_eq!(
        min.checked_sub(WorldCoord::from_raw(1).unwrap()),
        Err(GeometryError::Overflow)
    );
    assert_eq!(max.checked_sub(min), Err(GeometryError::Overflow));
    assert_eq!(min.checked_neg(), Ok(max));
    assert_eq!(max.checked_neg(), Ok(min));

    // Points and vectors enforce the same bound on every constructor.
    assert_eq!(
        WorldPoint::from_raw(0, MAX_WORLD_COORD_RAW + 1),
        Err(GeometryError::OutOfRange)
    );
    assert_eq!(
        WorldPoint::from_units(32_767, 0),
        Err(GeometryError::OutOfRange)
    );
    assert_eq!(
        WorldVector::from_raw(MIN_WORLD_COORD_RAW - 1, 0),
        Err(GeometryError::OutOfRange)
    );
    assert_eq!(
        WorldVector::from_units(0, -32_767),
        Err(GeometryError::OutOfRange)
    );

    // Point arithmetic crossing the bound fails before mutating anything.
    let max_point = point_raw(MAX_WORLD_COORD_RAW, 0);
    assert_eq!(
        max_point.checked_add_vector(vector_units(1, 0)),
        Err(GeometryError::Overflow)
    );
    assert_eq!(
        point_raw(MIN_WORLD_COORD_RAW, 0).checked_add_vector(vector_units(-1, 0)),
        Err(GeometryError::Overflow)
    );
    assert_eq!(
        max_point.checked_displacement_to(point_raw(MIN_WORLD_COORD_RAW, 0)),
        Err(GeometryError::Overflow)
    );

    // Extreme squared distance computes exactly in 128 bits.
    let opposite = point_raw(MIN_WORLD_COORD_RAW, 0).squared_distance(max_point);
    assert_eq!(opposite, 18_444_492_342_615_343_104);
    let corner = point_raw(MIN_WORLD_COORD_RAW, MIN_WORLD_COORD_RAW)
        .squared_distance(point_raw(MAX_WORLD_COORD_RAW, MAX_WORLD_COORD_RAW));
    assert_eq!(corner, opposite * 2);

    // Vector checked operations at both extremes.
    let max_vector = vector_raw(MAX_WORLD_COORD_RAW, MAX_WORLD_COORD_RAW);
    let min_vector = vector_raw(MIN_WORLD_COORD_RAW, MIN_WORLD_COORD_RAW);
    assert_eq!(
        max_vector.checked_add(vector_raw(1, 0)),
        Err(GeometryError::Overflow)
    );
    assert_eq!(
        min_vector.checked_sub(vector_raw(1, 0)),
        Err(GeometryError::Overflow)
    );
    assert_eq!(min_vector.checked_neg(), Ok(max_vector));
    assert_eq!(max_vector.checked_neg(), Ok(min_vector));

    // A huge vector's squared length still fits 128 bits.
    assert_eq!(
        max_vector.length_squared(),
        2 * (MAX_WORLD_COORD_RAW as u128) * (MAX_WORLD_COORD_RAW as u128)
    );
}

#[test]
fn cardinal_directions_and_turn_units() {
    assert_eq!(TURN_FULL, 65_536);
    assert_eq!(TURN_QUARTER, 16_384);
    assert_eq!(UnitVector::EAST.raw_components(), (65_536, 0));
    assert_eq!(UnitVector::SOUTH.raw_components(), (0, 65_536));
    assert_eq!(UnitVector::WEST.raw_components(), (-65_536, 0));
    assert_eq!(UnitVector::NORTH.raw_components(), (0, -65_536));

    assert_eq!(Turn::ZERO.raw(), 0);
    assert_eq!(Turn::QUARTER.raw(), 16_384);
    assert_eq!(Turn::HALF.raw(), 32_768);
    assert_eq!(Turn::THREE_QUARTERS.raw(), 49_152);
    assert_eq!(Turn::from_u32(65_535).unwrap().raw(), 65_535);
    assert_eq!(Turn::from_u32(65_536), Err(GeometryError::OutOfRange));
    assert_eq!(
        Turn::from_raw(u16::MAX).wrapping_add(Turn::from_raw(1)),
        Turn::ZERO
    );
    assert_eq!(Turn::ZERO.wrapping_sub(Turn::from_raw(1)).raw(), 65_535);
    assert_eq!(Turn::QUARTER.wrapping_neg().raw(), 49_152);

    assert_eq!(Turn::ZERO.sin_cos(), (0, 65_536));
    assert_eq!(sin_cos(Turn::ZERO), (0, 65_536));
    assert_eq!(sin_cos(Turn::QUARTER), (65_536, 0));
    assert_eq!(sin_cos(Turn::HALF), (0, -65_536));
    assert_eq!(sin_cos(Turn::THREE_QUARTERS), (-65_536, 0));

    assert_eq!(Turn::ZERO.unit_vector(), UnitVector::EAST);
    assert_eq!(Turn::QUARTER.unit_vector(), UnitVector::SOUTH);
    assert_eq!(Turn::HALF.unit_vector(), UnitVector::WEST);
    assert_eq!(Turn::THREE_QUARTERS.unit_vector(), UnitVector::NORTH);
    assert_eq!(UnitVector::from_turn(Turn::QUARTER), UnitVector::SOUTH);

    // Cardinal bounds include the explicit near-unit tolerance band.
    assert_eq!(UnitVector::from_raw(65_536, 0), Ok(UnitVector::EAST));
    assert_eq!(UnitVector::from_raw(-65_536, 0), Ok(UnitVector::WEST));
    assert_eq!(UnitVector::from_raw(0, 65_536), Ok(UnitVector::SOUTH));
    assert_eq!(UnitVector::from_raw(0, -65_536), Ok(UnitVector::NORTH));
}

#[test]
fn unit_vector_tolerance_is_explicit_and_bounded() {
    assert_eq!(UNIT_NORM_TOLERANCE_PERMILLE, 20);
    // Slightly over/under unit but within the explicit 2% squared tolerance.
    assert!(UnitVector::from_raw(65_536, 1).is_ok());
    assert!(UnitVector::from_raw(65_536, 5_000).is_ok());
    assert!(UnitVector::from_raw(65_535, 0).is_ok());
    assert!(UnitVector::from_raw(65_600, 0).is_ok());

    // Zero and near-zero fail explicitly; no silent east reset exists.
    assert_eq!(UnitVector::from_raw(0, 0), Err(GeometryError::ZeroVector));
    assert_eq!(
        UnitVector::from_raw(1, 0),
        Err(GeometryError::NotUnitLength)
    );
    assert_eq!(
        UnitVector::from_raw(1_000, 1_000),
        Err(GeometryError::NotUnitLength)
    );
    // Obvious over-unit or out-of-range values fail.
    assert_eq!(
        UnitVector::from_raw(65_536, 10_000),
        Err(GeometryError::NotUnitLength)
    );
    assert_eq!(
        UnitVector::from_raw(65_536, 65_536),
        Err(GeometryError::NotUnitLength)
    );
    assert_eq!(
        UnitVector::from_raw(70_000, 0),
        Err(GeometryError::NotUnitLength)
    );
    assert_eq!(
        UnitVector::from_raw(0, -70_000),
        Err(GeometryError::NotUnitLength)
    );
    assert_eq!(
        UnitVector::from_raw(i32::MIN, 0),
        Err(GeometryError::NotUnitLength)
    );
}

#[test]
fn signed_diagonals_and_normalization() {
    let diag = UnitVector::from_raw(46_341, 46_341).unwrap();
    assert_eq!(UnitVector::normalize(vector_units(1, 1)).unwrap(), diag);
    assert_eq!(
        UnitVector::normalize(vector_units(-1, 1))
            .unwrap()
            .raw_components(),
        (-46_341, 46_341)
    );
    assert_eq!(
        UnitVector::normalize(vector_units(-1, -1))
            .unwrap()
            .raw_components(),
        (-46_341, -46_341)
    );
    assert_eq!(
        UnitVector::normalize(vector_units(1, -1))
            .unwrap()
            .raw_components(),
        (46_341, -46_341)
    );

    // Exact 3-4-5 normalization and signed variants.
    assert_eq!(
        UnitVector::normalize(vector_units(3, 4))
            .unwrap()
            .raw_components(),
        (39_322, 52_429)
    );
    assert_eq!(
        UnitVector::normalize(vector_units(4, -3))
            .unwrap()
            .raw_components(),
        (52_429, -39_322)
    );
    assert_eq!(
        UnitVector::normalize(vector_units(-3, -4))
            .unwrap()
            .raw_components(),
        (-39_322, -52_429)
    );
    assert_eq!(
        UnitVector::normalize(vector_units(-4, 3))
            .unwrap()
            .raw_components(),
        (-52_429, 39_322)
    );
    assert_eq!(
        UnitVector::normalize_raw(3, 4).unwrap().raw_components(),
        (39_322, 52_429)
    );

    // Axes normalize exactly even for huge raw inputs.
    let max = MAX_WORLD_COORD_RAW;
    let min = MIN_WORLD_COORD_RAW;
    assert_eq!(UnitVector::normalize_raw(max, 0).unwrap(), UnitVector::EAST);
    assert_eq!(UnitVector::normalize_raw(min, 0).unwrap(), UnitVector::WEST);
    assert_eq!(
        UnitVector::normalize_raw(0, max).unwrap(),
        UnitVector::SOUTH
    );
    assert_eq!(
        UnitVector::normalize_raw(0, min).unwrap(),
        UnitVector::NORTH
    );
    assert_eq!(UnitVector::normalize_raw(max, 1).unwrap(), UnitVector::EAST);

    assert_eq!(
        vector_raw(3, 4).normalized().unwrap().raw_components(),
        (39_322, 52_429)
    );
    assert_eq!(WorldVector::new(coord_raw(1), coord_raw(-1)).dx.raw(), 1);
    // Huge vectors remain stable and scale-invariant.
    assert_eq!(UnitVector::normalize_raw(max, max).unwrap(), diag);
    assert_eq!(
        UnitVector::normalize_raw(min, min)
            .unwrap()
            .raw_components(),
        (-46_341, -46_341)
    );
    assert_eq!(
        UnitVector::normalize_raw(max, min)
            .unwrap()
            .raw_components(),
        (46_341, -46_341)
    );
    assert_eq!(
        UnitVector::normalize(vector_raw(max, max)).unwrap(),
        UnitVector::normalize(vector_raw(65_536, 65_536)).unwrap()
    );
    assert_eq!(
        UnitVector::normalize_raw(max, max).unwrap(),
        UnitVector::normalize_raw(1, 1).unwrap()
    );

    // Diagonal magnitude error is bounded below 1 raw unit per axis.
    let diagonal_norm_sq = 2i64 * 46_341 * 46_341;
    let one_sq = i64::from(Q16_16_SCALE) * i64::from(Q16_16_SCALE);
    let delta = (diagonal_norm_sq - one_sq).abs();
    assert!(
        delta < 65_536,
        "diagonal squared error {delta} must stay tiny"
    );

    // Zero never resets a facing; explicit error only.
    assert_eq!(
        UnitVector::normalize(WorldVector::ZERO),
        Err(GeometryError::ZeroVector)
    );
    assert_eq!(
        UnitVector::normalize_raw(0, 0),
        Err(GeometryError::ZeroVector)
    );
    assert_eq!(
        UnitVector::normalize_raw(i32::MIN, i32::MIN)
            .unwrap()
            .raw_components(),
        (-46_341, -46_341)
    );
}

#[test]
fn east_displacement_is_exactly_five_units_per_tick() {
    let speed = WorldCoord::from_ratio(150, 30).unwrap();
    assert_eq!(speed.raw(), 5 * Q16_16_SCALE);

    let moved = advance_towards(WorldPoint::ZERO, UnitVector::EAST, speed).unwrap();
    assert_eq!(
        moved,
        Advance {
            position: point_raw(327_680, 0),
            used: vector_raw(327_680, 0),
        }
    );
    assert_eq!(moved.position, point_units(5, 0));
    assert_eq!(moved.used, vector_raw(327_680, 0));

    // Zero movement returns the original point and a zero used vector.
    let origin = point_raw(12_345, -67_890);
    let still = advance_towards(origin, UnitVector::EAST, WorldCoord::ZERO).unwrap();
    assert_eq!(still.position, origin);
    assert_eq!(still.used, WorldVector::ZERO);
    assert_eq!(
        origin
            .advance_towards(UnitVector::EAST, WorldCoord::ZERO)
            .unwrap(),
        still
    );

    // Negative delta fails explicitly.
    assert_eq!(
        advance_towards(origin, UnitVector::EAST, coord_units(-1)),
        Err(GeometryError::NegativeValue)
    );

    // Diagonal movement preserves speed within 1 raw unit per axis after
    // scaling by the exact 5-unit tick step.
    for (dx, dy, sx, sy) in [
        (1, 1, 1, 1),
        (-1, 1, -1, 1),
        (-1, -1, -1, -1),
        (1, -1, 1, -1),
    ] {
        let direction = UnitVector::normalize(vector_units(dx, dy)).unwrap();
        let diagonal = advance_towards(WorldPoint::ZERO, direction, speed).unwrap();
        assert_eq!(diagonal.used.dx.raw(), sx * 231_705);
        assert_eq!(diagonal.used.dy.raw(), sy * 231_705);
        assert_eq!(diagonal.position, point_raw(sx * 231_705, sy * 231_705));

        // Exact squared-speed difference in 128-bit integers; each axis is
        // within 1 raw unit of the ideal 5/sqrt(2) units (231_704.75).
        let used_sq = 2u128 * 231_705u128 * 231_705u128;
        let ideal_sq = 327_680u128 * 327_680u128;
        let difference = used_sq.abs_diff(ideal_sq);
        assert!(
            difference < 2 * 327_680,
            "diagonal speed drift too large: {difference}"
        );
    }
}

#[test]
fn advance_towards_point_never_overshoots() {
    // Arrival exactly at target when within max delta.
    let arrival =
        advance_towards_point(WorldPoint::ZERO, point_units(3, 4), coord_units(5)).unwrap();
    assert_eq!(
        WorldPoint::ZERO
            .advance_towards_point(point_units(3, 4), coord_units(5))
            .unwrap(),
        arrival
    );
    assert_eq!(arrival.position, point_units(3, 4));
    assert_eq!(arrival.used, vector_units(3, 4));

    let clamped =
        advance_towards_point(WorldPoint::ZERO, point_units(3, 4), coord_units(4)).unwrap();
    assert_eq!(clamped.used, vector_raw(157_288, 209_716));
    assert_eq!(clamped.position, point_raw(157_288, 209_716));
    assert!(clamped.position.x.raw() < 3 * Q16_16_SCALE);
    assert!(clamped.position.y.raw() < 4 * Q16_16_SCALE);

    // Target at or behind the start: no movement, no direction reset error.
    let origin = point_raw(7, -9);
    let same = advance_towards_point(origin, origin, coord_units(5)).unwrap();
    assert_eq!(same.position, origin);
    assert_eq!(same.used, WorldVector::ZERO);
    let zero_delta = advance_towards_point(origin, point_units(10, 10), WorldCoord::ZERO).unwrap();
    assert_eq!(zero_delta.position, origin);
    assert_eq!(zero_delta.used, WorldVector::ZERO);
    assert_eq!(
        advance_towards_point(origin, point_units(10, 10), coord_units(-1)),
        Err(GeometryError::NegativeValue)
    );

    // Small raw diagonal near arrival: rounding lands on the target and
    // never past it.
    let tiny = advance_towards_point(WorldPoint::ZERO, point_raw(1, 1), coord_raw(1)).unwrap();
    assert_eq!(tiny.position, point_raw(1, 1));
    assert_eq!(tiny.used, vector_raw(1, 1));

    // Exhaustive small-grid property: each coordinate stays between start
    // and target, and exact arrival matches the target.
    let start = point_raw(17, -11);
    for tx in -20i32..=20 {
        for ty in -20i32..=20 {
            let target = point_raw(start.x.raw() + tx, start.y.raw() + ty);
            let distance_sq = start.squared_distance(target);
            for delta in 0i32..=12 {
                let max_delta = coord_raw(delta);
                let moved = advance_towards_point(start, target, max_delta).unwrap();
                let dx = moved.position.x.raw() - start.x.raw();
                let dy = moved.position.y.raw() - start.y.raw();
                assert_eq!(
                    moved.used,
                    moved
                        .position
                        .checked_displacement_to(start)
                        .unwrap()
                        .checked_neg()
                        .unwrap()
                );
                if tx >= 0 {
                    assert!(dx >= 0 && dx <= tx, "x overshoot: dx={dx} tx={tx}");
                } else {
                    assert!(dx <= 0 && dx >= tx, "x overshoot: dx={dx} tx={tx}");
                }
                if ty >= 0 {
                    assert!(dy >= 0 && dy <= ty, "y overshoot: dy={dy} ty={ty}");
                } else {
                    assert!(dy <= 0 && dy >= ty, "y overshoot: dy={dy} ty={ty}");
                }
                if distance_sq <= (delta as u128) * (delta as u128) {
                    assert_eq!(moved.position, target);
                }
            }
        }
    }

    // Extreme far target does not overflow intermediate normalization.
    let far = advance_towards_point(
        point_raw(MIN_WORLD_COORD_RAW, 0),
        point_raw(MAX_WORLD_COORD_RAW, 0),
        coord_units(1),
    )
    .unwrap();
    assert_eq!(
        far.position,
        point_raw(MIN_WORLD_COORD_RAW + Q16_16_SCALE, 0)
    );
    assert_eq!(far.used, vector_units(1, 0));

    // Advance out of the bounded world fails before returning a position.
    assert_eq!(
        advance_towards(
            point_raw(MAX_WORLD_COORD_RAW, 0),
            UnitVector::EAST,
            coord_units(1)
        ),
        Err(GeometryError::Overflow)
    );
    // Exact reach of the maximum bound succeeds.
    let edge = advance_towards(
        point_raw(MAX_WORLD_COORD_RAW - Q16_16_SCALE, 0),
        UnitVector::EAST,
        coord_units(1),
    )
    .unwrap();
    assert_eq!(edge.position, point_raw(MAX_WORLD_COORD_RAW, 0));
}

#[test]
fn collision_and_target_selection_use_exact_integer_squares() {
    let origin = WorldPoint::ZERO;
    let at_three_four = point_units(3, 4);
    let radius_five = coord_units(5);
    assert_eq!(
        origin.squared_distance(at_three_four),
        sq_raw(5 * Q16_16_SCALE)
    );

    // Inclusive collision boundary.
    assert!(origin.distance_le(at_three_four, radius_five).unwrap());
    assert!(origin.distance_le(point_units(5, 0), radius_five).unwrap());
    assert!(
        !origin
            .distance_le(point_raw(5 * Q16_16_SCALE + 1, 0), radius_five)
            .unwrap()
    );
    assert!(origin.distance_le_squared(point_raw(5 * Q16_16_SCALE, 0), sq_raw(5 * Q16_16_SCALE)));
    assert!(
        !origin.distance_le_squared(point_raw(5 * Q16_16_SCALE + 1, 0), sq_raw(5 * Q16_16_SCALE))
    );
    assert_eq!(
        origin.distance_le(origin, coord_units(-1)),
        Err(GeometryError::NegativeValue)
    );

    // Strict target range: source uses distance < range^2.
    let target_449_999 = point_raw(WorldCoord::from_ratio(449_999, 1_000).unwrap().raw(), 0);
    let range_450 = coord_units(450);
    let range_450_sq = sq_raw(450 * Q16_16_SCALE);
    assert!(
        origin
            .distance_less_than(target_449_999, range_450)
            .unwrap()
    );
    assert!(origin.distance_less_than_squared(target_449_999, range_450_sq));
    // Collision inclusive is true at 449.999 (which is < 450).
    assert!(origin.distance_le(target_449_999, range_450).unwrap());

    // Exactly 450 is excluded by strict range but included by <= radius.
    let exactly_450 = point_units(450, 0);
    assert!(!origin.distance_less_than(exactly_450, range_450).unwrap());
    assert!(!origin.distance_less_than_squared(exactly_450, range_450_sq));
    assert!(origin.distance_le(exactly_450, range_450).unwrap());
    let beyond_450 = point_raw(450 * Q16_16_SCALE + 1, 0);
    assert!(!origin.distance_less_than(beyond_450, range_450).unwrap());
    assert!(!origin.distance_le(beyond_450, range_450).unwrap());

    // Strict threshold at the same point with zero range is false.
    assert!(!origin.distance_less_than(origin, WorldCoord::ZERO).unwrap());
    assert!(origin.distance_le(origin, WorldCoord::ZERO).unwrap());
    assert_eq!(
        origin.distance_less_than(origin, coord_units(-1)),
        Err(GeometryError::NegativeValue)
    );

    // A non-square squared threshold is compared exactly.
    let x = point_raw(3, 0);
    let sq = origin.squared_distance(x);
    assert!(origin.distance_less_than_squared(x, sq + 1));
    assert!(!origin.distance_less_than_squared(x, sq));
}

fn sq_raw(raw: i32) -> u128 {
    let value = u128::from(raw.unsigned_abs());
    value * value
}

#[test]
fn click_stop_threshold_is_simulation_policy_not_geometry() {
    // Geometry has no hidden "< 6 world units" stop constant. The strict
    // target-range predicate is exact, so the simulation can compose its
    // own click-stop rule with tested geometry primitives.
    let origin = WorldPoint::ZERO;
    let six_units = coord_units(6);
    let just_inside = point_raw(WorldCoord::from_ratio(5_999, 1_000).unwrap().raw(), 0);
    assert!(origin.distance_less_than(just_inside, six_units).unwrap());
    assert!(
        !origin
            .distance_less_than(point_units(6, 0), six_units)
            .unwrap()
    );
    assert!(
        !origin
            .distance_less_than(point_units(7, 0), six_units)
            .unwrap()
    );

    // A single unit move toward a target 5 units away advances normally;
    // stopping early for a click threshold is the controller's decision.
    let moved = advance_towards_point(origin, point_units(5, 0), coord_units(1)).unwrap();
    assert_eq!(moved.position, point_units(1, 0));
    assert_eq!(moved.used, vector_units(1, 0));
}

#[test]
fn turn_goldens_determinism_and_quadrant_symmetry() {
    // Golden sin/cos raw outputs from the checked-in deterministic table.
    for (raw, expected) in [
        (0u16, (0, 65_536)),
        (1, (6, 65_536)),
        (7, (44, 65_536)),
        (123, (773, 65_531)),
        (4_096, (25_080, 60_547)),
        (8_192, (46_341, 46_341)),
        (8_193, (46_345, 46_336)),
        (12_345, (60_683, 24_748)),
        (20_000, (61_637, -22_268)),
        (32_767, (6, -65_536)),
        (49_153, (-65_536, 6)),
        (65_535, (-6, 65_536)),
    ] {
        assert_eq!(sin_cos(Turn::from_raw(raw)), expected, "turn {raw}");
    }

    let one_sq = sq_raw(Q16_16_SCALE);
    for raw in 0..=u16::MAX {
        let turn = Turn::from_raw(raw);
        let (sin, cos) = sin_cos(turn);
        let norm_sq = sq_raw(sin) + sq_raw(cos);
        let low = one_sq * (1000 - 20) / 1000;
        let high = one_sq * (1000 + 20) / 1000;
        assert!(
            norm_sq >= low && norm_sq <= high,
            "turn {raw} norm out of band"
        );

        // Exact quarter-turn symmetry: sin(t + 1/4) = cos(t),
        // cos(t + 1/4) = -sin(t).
        let shifted = turn.wrapping_add(Turn::QUARTER);
        assert_eq!(sin_cos(shifted), (cos, -sin), "quarter symmetry at {raw}");
        // Exact half-turn symmetry.
        let half = turn.wrapping_add(Turn::HALF);
        assert_eq!(sin_cos(half), (-sin, -cos), "half symmetry at {raw}");
        // Exact reflection symmetry about east.
        let negated = turn.wrapping_neg();
        assert_eq!(sin_cos(negated), (-sin, cos), "east reflection at {raw}");

        let unit = UnitVector::from_turn(turn);
        assert_eq!(unit.raw_components(), (cos, sin));
        assert!(UnitVector::from_raw(cos, sin).is_ok());
    }
}

#[test]
fn rotation_wrap_delta4_delta8_and_determinant() {
    let east = UnitVector::EAST;
    // Exact cardinal quarter turns.
    assert_eq!(east.rotated(Turn::QUARTER).unwrap(), UnitVector::SOUTH);
    assert_eq!(east.rotated(Turn::HALF).unwrap(), UnitVector::WEST);
    assert_eq!(
        east.rotated(Turn::THREE_QUARTERS).unwrap(),
        UnitVector::NORTH
    );
    assert_eq!(
        UnitVector::NORTH.rotated(Turn::QUARTER).unwrap(),
        UnitVector::EAST
    );
    assert_eq!(east.rotated(Turn::ZERO).unwrap(), east);

    // Four quarter turns (delta 4) and eight quarter turns (delta 8) wrap
    // back to the original direction with exact cardinal symmetry.
    let mut turned = UnitVector::normalize(vector_units(3, 4)).unwrap();
    let original = turned;
    for _ in 0..4 {
        turned = turned.rotated(Turn::QUARTER).unwrap();
    }
    assert_eq!(turned, original);
    for _ in 0..8 {
        turned = turned.rotated(Turn::QUARTER).unwrap();
    }
    assert_eq!(turned, original);
    let mut wrapped = Turn::ZERO;
    for _ in 0..4 {
        wrapped = wrapped.wrapping_add(Turn::QUARTER);
    }
    assert_eq!(wrapped, Turn::ZERO);
    let mut wrapped = Turn::ZERO;
    for _ in 0..8 {
        wrapped = wrapped.wrapping_add(Turn::QUARTER);
    }
    assert_eq!(wrapped, Turn::ZERO);

    // Golden arbitrary delta: east rotated by 12_345 equals the unit vector
    // for turn 12_345 exactly (single multiply by one unit).
    assert_eq!(
        east.rotated(Turn::from_raw(12_345))
            .unwrap()
            .raw_components(),
        (24_748, 60_683)
    );
    // Rotating by a delta wraps through 65_535/0 consistently.
    let delta = Turn::from_raw(65_535);
    let rotated = east.rotated(delta).unwrap();
    assert_eq!(rotated.raw_components(), (65_536, -6));

    // Determinant and orthogonality for every turn: the two rotated basis
    // vectors stay orthonormal within the documented unit tolerance.
    let one_sq = i128::from(Q16_16_SCALE) * i128::from(Q16_16_SCALE);
    for raw in 0..=u16::MAX {
        let delta = Turn::from_raw(raw);
        let e1 = UnitVector::EAST.rotated(delta).unwrap();
        let e2 = UnitVector::SOUTH.rotated(delta).unwrap();
        let (x1, y1) = (i128::from(e1.raw_x()), i128::from(e1.raw_y()));
        let (x2, y2) = (i128::from(e2.raw_x()), i128::from(e2.raw_y()));
        let determinant = x1 * y2 - y1 * x2;
        let dot = x1 * x2 + y1 * y2;
        assert!(
            (determinant - one_sq).abs() <= one_sq / 100,
            "determinant drift at turn {raw}: {determinant}"
        );
        assert!(
            dot.abs() <= one_sq / 100,
            "orthogonality drift at turn {raw}: {dot}"
        );
    }

    // Rotating the same UnitVector twice matches rotating once by the
    // wrapped sum within the 2-raw rotation error budget (composition can
    // accumulate at most two roundings).
    for raw in [1u16, 123, 8_192, 12_345, 40_000, 65_535] {
        let a = Turn::from_raw(raw);
        let b = Turn::from_raw(30_000);
        let direction = UnitVector::normalize(vector_units(5, -2)).unwrap();
        let chained = direction.rotated(a).unwrap().rotated(b).unwrap();
        let combined = direction.rotated(a.wrapping_add(b)).unwrap();
        assert!(
            (chained.raw_x() - combined.raw_x()).abs() <= 4
                && (chained.raw_y() - combined.raw_y()).abs() <= 4,
            "rotation composition drift at {raw}"
        );
    }

    // Projectile-style velocity helpers: unit * speed and vector rotation.
    let velocity = WorldVector::from_polar(Turn::QUARTER, coord_units(10)).unwrap();
    assert_eq!(velocity, vector_units(0, 10));
    let rotated_velocity = velocity.rotated(Turn::QUARTER).unwrap();
    assert_eq!(rotated_velocity, vector_units(-10, 0));
    let diagonal_velocity = WorldVector::from_polar(Turn::from_raw(8_192), coord_units(5)).unwrap();
    assert_eq!(diagonal_velocity, vector_raw(231_705, 231_705));

    // Rotation of an out-of-bound velocity fails explicitly instead of
    // wrapping (45 degrees of a maximum diagonal exceeds the world bound).
    let max_vector = vector_raw(MAX_WORLD_COORD_RAW, MAX_WORLD_COORD_RAW);
    assert_eq!(
        max_vector.rotated(Turn::from_raw(8_192)),
        Err(GeometryError::Overflow)
    );
    assert_eq!(
        vector_raw(MAX_WORLD_COORD_RAW, 0).rotated(Turn::QUARTER),
        Ok(vector_raw(0, MAX_WORLD_COORD_RAW))
    );
}

#[test]
fn turn_from_vector_is_deterministic_and_quantized() {
    // Cardinal vectors map to exact turns.
    assert_eq!(turn_from_vector(vector_units(1, 0)).unwrap(), Turn::ZERO);
    assert_eq!(turn_from_vector(vector_units(0, 1)).unwrap(), Turn::QUARTER);
    assert_eq!(turn_from_vector(vector_units(-1, 0)).unwrap(), Turn::HALF);
    assert_eq!(
        turn_from_vector(vector_units(0, -1)).unwrap(),
        Turn::THREE_QUARTERS
    );
    assert_eq!(
        turn_from_vector(vector_units(1, 1)).unwrap(),
        Turn::from_raw(8_192)
    );
    assert_eq!(
        turn_from_vector(vector_units(-1, 1)).unwrap(),
        Turn::from_raw(24_576)
    );
    assert_eq!(
        turn_from_vector(vector_units(-1, -1)).unwrap(),
        Turn::from_raw(40_960)
    );
    assert_eq!(
        turn_from_vector(vector_units(1, -1)).unwrap(),
        Turn::from_raw(57_344)
    );
    assert_eq!(vector_units(3, 4).turn().unwrap().raw(), 9_672);
    assert_eq!(vector_units(4, -3).turn().unwrap().raw(), 58_824);

    // Zero fails explicitly; it never becomes east.
    assert_eq!(
        turn_from_vector(WorldVector::ZERO),
        Err(GeometryError::ZeroVector)
    );

    // Every turn round-trips through its unit vector within quantization.
    for raw in 0..=u16::MAX {
        let turn = Turn::from_raw(raw);
        let unit = UnitVector::from_turn(turn);
        assert_eq!(turn_from_vector(unit.to_world_vector()).unwrap(), turn);
        assert_eq!(unit.turn(), turn);
    }

    // Huge scaled vectors quantize identically to their small counterparts.
    let max = MAX_WORLD_COORD_RAW;
    assert_eq!(
        turn_from_vector(vector_raw(max, max)).unwrap(),
        turn_from_vector(vector_units(1, 1)).unwrap()
    );
    assert_eq!(
        turn_from_vector(vector_raw(-max, 1)).unwrap(),
        Turn::from_raw(32_768)
    );
}

#[test]
fn serialization_is_strict_integer_only() {
    // Wire values are raw integers, never floats.
    assert_eq!(
        serde_json::to_string(&coord_raw(327_680)).unwrap(),
        "327680"
    );
    assert_eq!(
        serde_json::to_string(&coord_raw(-32_768)).unwrap(),
        "-32768"
    );
    assert_eq!(serde_json::to_string(&WorldCoord::ZERO).unwrap(), "0");
    assert_eq!(
        serde_json::to_string(&point_raw(327_680, 0)).unwrap(),
        r#"{"x":327680,"y":0}"#
    );
    assert_eq!(
        serde_json::to_string(&vector_raw(-1, 2)).unwrap(),
        r#"{"dx":-1,"dy":2}"#
    );
    assert_eq!(
        serde_json::to_string(&UnitVector::EAST).unwrap(),
        r#"{"x":65536,"y":0}"#
    );
    assert_eq!(serde_json::to_string(&Turn::QUARTER).unwrap(), "16384");
    let advance = Advance {
        position: point_raw(327_680, 0),
        used: vector_raw(327_680, 0),
    };
    let advance_json = serde_json::to_string(&advance).unwrap();
    assert_eq!(
        advance_json,
        r#"{"position":{"x":327680,"y":0},"used":{"dx":327680,"dy":0}}"#
    );
    assert_eq!(
        serde_json::from_str::<Advance>(&advance_json).unwrap(),
        advance
    );

    // Round trips preserve raw values exactly.
    for raw in [
        0,
        1,
        -1,
        65_536,
        -65_536,
        MAX_WORLD_COORD_RAW,
        MIN_WORLD_COORD_RAW,
    ] {
        let value = coord_raw(raw);
        let json = serde_json::to_string(&value).unwrap();
        assert_eq!(serde_json::from_str::<WorldCoord>(&json).unwrap(), value);
    }
    let point = point_raw(-12_345, 67_890);
    assert_eq!(
        serde_json::from_str::<WorldPoint>(&serde_json::to_string(&point).unwrap()).unwrap(),
        point
    );
    let vector = vector_raw(-12_345, 67_890);
    assert_eq!(
        serde_json::from_str::<WorldVector>(&serde_json::to_string(&vector).unwrap()).unwrap(),
        vector
    );
    for turn in [Turn::ZERO, Turn::from_raw(65_535), Turn::from_raw(12_345)] {
        assert_eq!(
            serde_json::from_str::<Turn>(&serde_json::to_string(&turn).unwrap()).unwrap(),
            turn
        );
    }
    let near_unit = UnitVector::from_raw(65_536, 1).unwrap();
    assert_eq!(
        serde_json::from_str::<UnitVector>(&serde_json::to_string(&near_unit).unwrap()).unwrap(),
        near_unit
    );

    // WorldCoord rejection matrix: floats, strings, booleans, null, arrays,
    // out-of-i32-range and outside the gameplay bound.
    for bad in [
        "1.0",
        "1.5",
        "\"1\"",
        "true",
        "null",
        "[]",
        "{}",
        "2147483648",
        "-2147483649",
        "2147483647",
        "-2147483648",
        "2147352577",
        "-2147352577",
    ] {
        assert!(
            serde_json::from_str::<WorldCoord>(bad).is_err(),
            "WorldCoord must reject {bad}"
        );
    }

    // WorldPoint unknown field, missing field, duplicate, float, string,
    // wrong shape and out-of-range.
    for bad in [
        r#"{"x":1.0,"y":2}"#,
        r#"{"x":1,"y":2.5}"#,
        r#"{"x":"1","y":2}"#,
        r#"{"x":1,"y":"2"}"#,
        r#"{"x":1,"y":2,"z":3}"#,
        r#"{"x":1}"#,
        r#"{"x":1,"x":2,"y":3}"#,
        r#"{"dx":1,"dy":2}"#,
        r#"[1,2]"#,
        r#"1"#,
        r#"null"#,
        r#"{"x":2147483648,"y":0}"#,
        r#"{"x":2147352577,"y":0}"#,
    ] {
        assert!(
            serde_json::from_str::<WorldPoint>(bad).is_err(),
            "WorldPoint must reject {bad}"
        );
    }

    // WorldVector strictness.
    for bad in [
        r#"{"dx":1.0,"dy":2}"#,
        r#"{"dx":1,"dy":2.5}"#,
        r#"{"dx":"1","dy":2}"#,
        r#"{"dx":1,"dy":2,"extra":3}"#,
        r#"{"dx":1}"#,
        r#"{"dy":1}"#,
        r#"{"dx":1,"dx":2,"dy":3}"#,
        r#"{"x":1,"y":2}"#,
        r#"[1,2]"#,
        r#"{"dx":2147352577,"dy":0}"#,
    ] {
        assert!(
            serde_json::from_str::<WorldVector>(bad).is_err(),
            "WorldVector must reject {bad}"
        );
    }

    // UnitVector enforces integer wire type, known fields and unit invariant.
    for bad in [
        r#"{"x":0,"y":0}"#,
        r#"{"x":1,"y":0}"#,
        r#"{"x":65536,"y":65536}"#,
        r#"{"x":65536,"y":10000}"#,
        r#"{"x":70000,"y":0}"#,
        r#"{"x":65536.0,"y":0}"#,
        r#"{"x":"65536","y":0}"#,
        r#"{"x":65536,"y":0,"z":1}"#,
        r#"{"x":65536}"#,
        r#"{"x":65536,"x":65536,"y":0}"#,
        r#"{"dx":65536,"dy":0}"#,
        r#"[65536,0]"#,
        r#"{"x":2147483648,"y":0}"#,
    ] {
        assert!(
            serde_json::from_str::<UnitVector>(bad).is_err(),
            "UnitVector must reject {bad}"
        );
    }
    assert_eq!(
        serde_json::from_str::<UnitVector>(r#"{"x":65536,"y":1}"#).unwrap(),
        near_unit
    );

    // Turn serialization rejects floats, strings, non-0..=65535 values and
    // object forms.
    for bad in [
        "\"1\"",
        "1.0",
        "1.5",
        "-1",
        "65536",
        "70000",
        "true",
        "null",
        "[]",
        "{}",
        r#"{"raw":1}"#,
    ] {
        assert!(
            serde_json::from_str::<Turn>(bad).is_err(),
            "Turn must reject {bad}"
        );
    }
    assert_eq!(serde_json::from_str::<Turn>("65535").unwrap().raw(), 65_535);
    for bad in [
        r#"{"position":{"x":0,"y":0},"used":{"dx":0,"dy":0},"extra":1}"#,
        r#"{"position":{"x":0.0,"y":0},"used":{"dx":0,"dy":0}}"#,
        r#"{"position":{"x":0,"y":0}}"#,
        r#"{"position":{"x":0,"y":0},"used":{"dx":0,"dy":0,"z":1}}"#,
    ] {
        assert!(
            serde_json::from_str::<Advance>(bad).is_err(),
            "Advance must reject {bad}"
        );
    }
}

#[test]
fn deterministic_movement_sequence_golden() {
    // Deterministic command sequence used by native tests and the external
    // WASM smoke harness: three east ticks at 5 units, then two diagonal
    // ticks at the same 5-unit speed.
    let speed = WorldCoord::from_ratio(150, 30).unwrap();
    let mut position = WorldPoint::ZERO;
    let mut history = Vec::with_capacity(5);
    for _ in 0..3 {
        let step = advance_towards(position, UnitVector::EAST, speed).unwrap();
        assert_eq!(step.used, vector_units(5, 0));
        position = step.position;
        history.push(position);
    }
    assert_eq!(position, point_units(15, 0));
    let diagonal = UnitVector::normalize(vector_units(1, 1)).unwrap();
    for _ in 0..2 {
        let step = advance_towards(position, diagonal, speed).unwrap();
        assert_eq!(step.used, vector_raw(231_705, 231_705));
        position = step.position;
        history.push(position);
    }
    assert_eq!(position, point_raw(1_446_450, 463_410));
    assert_eq!(history.last(), Some(&position));

    // Recomputing the same copied commands is bit-identical.
    let mut repeat = WorldPoint::ZERO;
    for _ in 0..3 {
        repeat = advance_towards(repeat, UnitVector::EAST, speed)
            .unwrap()
            .position;
    }
    for _ in 0..2 {
        repeat = advance_towards(repeat, diagonal, speed).unwrap().position;
    }
    assert_eq!(repeat, position);

    // Fixed velocity rotation golden for projectiles.
    let projectile = WorldVector::from_polar(Turn::from_raw(12_345), coord_units(20)).unwrap();
    let rotated = projectile.rotated(Turn::QUARTER).unwrap();
    assert_eq!(projectile, vector_raw(494_960, 1_213_660));
    assert_eq!(rotated, vector_raw(-1_213_660, 494_960));
}
