//! Authoritative fixed-point world geometry for the D2Rust simulation.
//!
//! # Policy: integers are an engine rule, not JavaScript emulation
//!
//! The simulation owns geometry as signed Q16.16 integer world units
//! (`1 world unit = 65_536 raw units`). This is a deliberate D2Rust rule under
//! the numeric policy in `docs/DETERMINISM.md`, not an attempt to reproduce
//! legacy JavaScript `f64` or `Math.*` bit patterns. No authoritative value
//! here is ever computed, serialized or generated through `f32`/`f64`; every
//! operation is checked integer arithmetic that produces identical results on
//! every native and WASM target. Presentation may consume the same raw
//! integers directly or convert them to display units at the boundary.
//!
//! Coordinate convention matches the pinned game source: `+x` is right, `+y`
//! is down, and positive turn increases clockwise. A [`Turn`] has 65_536
//! positions per full turn: turn `0` points `+x` (east), `16_384` points `+y`
//! (south/down), `32_768` points `-x`, and `49_152` points `-y`.
//!
//! # Bounds and explicit failure
//!
//! The raw wire value is a signed `i32`. The conservative gameplay absolute
//! coordinate bound is [`MAX_WORLD_COORD_RAW`] (`0x7FFE_0000`, i.e. 32_766
//! whole world units; note that 131_071 whole units would require the raw
//! value `0x1_FFFF_0000`, which does not fit in Q16.16 `i32`). Values outside
//! `[-MAX_WORLD_COORD_RAW, +MAX_WORLD_COORD_RAW]` — including `i32::MIN` and
//! `i32::MAX` — fail explicitly at construction, deserialization and checked
//! arithmetic instead of wrapping, saturating or silently widening. The
//! half-open headroom between the gameplay bound and `i32::MIN`/`i32::MAX`
//! exists so intermediate checked operations can be tested without ever
//! relying on release-mode wrapping.
//!
//! # Rounding and error bounds
//!
//! Signed integer division that rounds uses magnitude round-to-nearest with
//! ties away from zero, applied symmetrically to negative inputs: for a
//! non-negative magnitude division ties round up (`+1`), then the sign is
//! restored. Exact integer ratios such as `150 units/s * 1/30 s = 5 units`
//! are exact (`5 * 65_536 = 327_680` raw).
//!
//! * [`UnitVector::normalize`] uses a 128-bit squared norm, exact integer
//!   square root of `norm_sq << 32`, and a single rounded division per axis.
//!   The worst-case component error against the exact real-valued unit vector
//!   is bounded by 2 raw units (theoretical maximum is below 1.5 raw).
//! * [`sin_cos`] linearly interpolates a 257-entry quarter-wave table stored
//!   at Q32 precision. Rounding the interpolated result to Q16.16 has a proven
//!   maximum error of 1 raw unit against exact sine/cosine (measured bound
//!   over all 65_536 turns is below 0.81 raw). Quadrant symmetries are exact.
//! * [`UnitVector::rotated`] applies one rounded multiply-add per axis using
//!   the fixed-point sine/cosine, so its component error is bounded by 2 raw
//!   units for a unit vector. [`WorldVector::rotated`] scales that bound with
//!   the vector magnitude (one raw unit of sine/cosine error contributes at
//!   most `(|dx| + |dy|) / 65_536` raw units, plus at most 1 raw unit of
//!   final rounding).
//! * [`turn_from_vector`] reduces to the first quadrant and binary-searches
//!   the same deterministic sine/cosine table, then picks the nearer turn
//!   (ties choose the larger turn). Quantization error is at most 1 turn
//!   position, i.e. 1/65_536 of a full turn.
//! * Distance tests compare exact integer squared distances. Collision uses
//!   inclusive `squared_distance <= radius^2`; target selection uses strict
//!   `< range^2`; no repeated square roots are performed.
//! * Movement steps ([`advance_towards`], [`advance_towards_point`] and
//!   [`UnitVector::bounded_scaled`]) never exceed the requested maximum
//!   distance: `used.length_squared() <= max_delta^2` always holds. They use a
//!   conservative per-axis floor of `|direction_component| * max_delta` and,
//!   when the floored whole-vector length still exceeds `max_delta` because
//!   an approximate unit vector can be slightly over-long, proportionally
//!   floor-reduce both magnitudes by `ceil_sqrt(length_squared)` so the
//!   proof is exact integer arithmetic. Without the length cap, flooring
//!   differs from the rounded [`UnitVector::scaled`] velocity helper by at
//!   most 1 raw unit per axis; when the cap triggers, proportional floor
//!   reduction can reduce components further (deliberately, to enforce the
//!   exact length bound; at large magnitudes that can be many raw units
//!   relative to the over-long rounded step, and any unit-direction error is
//!   amplified by `magnitude / 65_536`). For example a 5-unit diagonal step
//!   is `(231_704, 231_704)` (exact ideal component 231_704.750 raw) rather
//!   than `(231_705, 231_705)`, because the latter's squared length exceeds
//!   `327_680^2`.
//!   Point advances then clamp each component to the remaining target
//!   displacement so no component can pass the target. If conservative
//!   flooring would produce no raw progress for a positive integer
//!   `max_delta` below one raw unit per axis, a deterministic single raw
//!   unit step is taken along the dominant direction component (tie: x),
//!   or along the dominant remaining target axis for point advances. That
//!   documented resolution policy keeps one-raw ticks from stalling forever
//!   while preserving `used.length_squared() = 1 <= max_delta^2` and the
//!   target quadrant/component bounds.
//! * Exact arrival (`distance_squared <= max_delta^2`) uses the unrounded
//!   exact displacement: `position == target` and `used == target - from`;
//!   its squared length is therefore also `<= max_delta^2`.
//!
//! # Sine table provenance and reproducibility
//!
//! [`SIN_QUARTER_Q32`] contains 257 deterministic numeric entries
//! `T[k] = round_half_up(sin(k * pi / 512) * 2^32)` for `k = 0..=256`,
//! computed offline with 80-digit decimal arithmetic (Machin formula for pi
//! and Taylor series for sine, rounding half away from zero). It is plain
//! numeric data, not game media or copied legacy source. Reproduce with:
//!
//! ```text
//! for k in 0..=256:
//!     x = Decimal(k) * pi / 512
//!     T[k] = round_half_away_from_zero(sin_decimal(x) * 2^32)
//! ```
//!
//! Runtime interpolation for an integer turn `a` in `0..=16_384` is
//! `q = a / 64`, `r = a % 64`,
//! `raw = round_half_up((T[q] * (64 - r) + T[q + 1] * r) / 2^22)`.
//! Tables are checked-in constants, never generated at runtime and never
//! dependent on host trigonometric functions.

use std::fmt;

use serde::de::{self, Deserializer, MapAccess, Visitor};
use serde::ser::SerializeStruct;
use serde::{Deserialize, Serialize, Serializer};

/// Number of fractional bits in authoritative world coordinates.
pub const Q16_16_FRACTIONAL_BITS: u32 = 16;
/// Raw Q16.16 value of one whole world unit.
pub const Q16_16_SCALE: i32 = 1 << Q16_16_FRACTIONAL_BITS;
/// `i64` form of [`Q16_16_SCALE`].
const Q16_16_SCALE_I64: i64 = Q16_16_SCALE as i64;

/// Largest absolute raw gameplay coordinate (`0x7FFE_0000` = 32_766 units).
pub const MAX_WORLD_COORD_RAW: i32 = 0x7FFE_0000;
/// Smallest raw gameplay coordinate (symmetric `-0x7FFE_0000`).
pub const MIN_WORLD_COORD_RAW: i32 = -MAX_WORLD_COORD_RAW;
/// Largest whole-world-unit coordinate exactly representable in bounds.
pub const MAX_WORLD_COORD_UNITS: i32 = MAX_WORLD_COORD_RAW / Q16_16_SCALE;

/// Number of distinct turn positions in a full turn (65_536).
pub const TURN_FULL: u32 = 1 << 16;
/// Turn positions in one quarter turn (16_384).
pub const TURN_QUARTER: u32 = TURN_FULL / 4;

/// Explicit squared-norm tolerance for [`UnitVector`]: +/- 2% around one
/// squared raw unit (`65_536^2`). A vector is accepted only when its exact
/// integer squared norm lies in this documented band; zero and obvious
/// non-unit vectors are rejected instead of silently accepted or reset.
pub const UNIT_NORM_TOLERANCE_PERMILLE: i64 = 20;

/// One squared raw Q16.16 unit (`65_536^2`), widened for overflow-free
/// validation of arbitrary `i32` component pairs.
const UNIT_ONE_SQUARED_I128: i128 = (Q16_16_SCALE as i128) * (Q16_16_SCALE as i128);

/// Typed geometry failure. Every failure is explicit and leaves caller state
/// untouched; no operation panics or relies on wrapping arithmetic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GeometryError {
    /// A raw coordinate, unit value or rational conversion is outside the
    /// documented bounded Q16.16 gameplay range.
    OutOfRange,
    /// Checked arithmetic crossed the bounded coordinate range.
    Overflow,
    /// A zero vector cannot define a facing/turn and is not treated as east.
    ZeroVector,
    /// A rational or scaling denominator was zero.
    ZeroDenominator,
    /// A speed, delta or radius was negative.
    NegativeValue,
    /// Components are not within the explicit approximate unit tolerance.
    NotUnitLength,
    /// A defensive invariant check failed before any value was returned.
    /// Well-formed bounded inputs never trigger this variant.
    InvariantViolation,
}

impl fmt::Display for GeometryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OutOfRange => write!(f, "geometry value is outside the bounded Q16.16 range"),
            Self::Overflow => write!(f, "checked geometry arithmetic exceeded the world bound"),
            Self::ZeroVector => write!(f, "zero vector cannot define a direction"),
            Self::ZeroDenominator => write!(f, "geometry denominator must be non-zero"),
            Self::NegativeValue => {
                write!(f, "geometry speed, delta or radius must be non-negative")
            }
            Self::NotUnitLength => write!(f, "vector is not approximately unit length"),
            Self::InvariantViolation => {
                write!(f, "bounded geometry step violated a documented invariant")
            }
        }
    }
}

impl std::error::Error for GeometryError {}

/// Signed Q16.16 world scalar/coordinate component with a bounded raw value.
///
/// Serialized as a bare signed integer raw value, never as a float or string.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct WorldCoord(i32);

impl WorldCoord {
    /// Zero coordinate (`0` raw).
    pub const ZERO: Self = Self(0);

    /// Construct from a raw Q16.16 value, enforcing the gameplay bound.
    pub const fn from_raw(raw: i32) -> Result<Self, GeometryError> {
        if raw >= MIN_WORLD_COORD_RAW && raw <= MAX_WORLD_COORD_RAW {
            Ok(Self(raw))
        } else {
            Err(GeometryError::OutOfRange)
        }
    }

    /// Return the raw Q16.16 integer, the canonical wire representation.
    pub const fn raw(self) -> i32 {
        self.0
    }

    /// Construct from whole world units, with checked multiplication.
    pub fn from_units(units: i32) -> Result<Self, GeometryError> {
        let raw = i64::from(units) * Q16_16_SCALE_I64;
        if raw < i64::from(MIN_WORLD_COORD_RAW) || raw > i64::from(MAX_WORLD_COORD_RAW) {
            return Err(GeometryError::OutOfRange);
        }
        Ok(Self(raw as i32))
    }

    /// Construct from whole units plus a non-negative raw fractional part.
    ///
    /// For negative whole units the fraction still adds toward positive
    /// infinity (for example `-1` units plus `32_768` fractional raw equals
    /// `-0.5` units), matching the floor/fract decomposition below.
    pub fn from_units_and_fract_raw(units: i32, fract_raw: u16) -> Result<Self, GeometryError> {
        let raw = i64::from(units) * Q16_16_SCALE_I64 + i64::from(fract_raw);
        if raw < i64::from(MIN_WORLD_COORD_RAW) || raw > i64::from(MAX_WORLD_COORD_RAW) {
            return Err(GeometryError::OutOfRange);
        }
        Ok(Self(raw as i32))
    }

    /// Construct from an exact rational number of whole world units.
    ///
    /// The result is rounded to the nearest raw unit with ties away from
    /// zero. A zero denominator fails explicitly; a value outside the
    /// bounded Q16.16 range fails explicitly. Example:
    /// `WorldCoord::from_ratio(150, 30)` is exactly 5 units (327_680 raw).
    pub fn from_ratio(numerator: i64, denominator: i64) -> Result<Self, GeometryError> {
        if denominator == 0 {
            return Err(GeometryError::ZeroDenominator);
        }
        let scaled = i128::from(numerator) * i128::from(Q16_16_SCALE);
        let den = i128::from(denominator);
        let negative = (scaled < 0) != (den < 0);
        let magnitude = scaled.unsigned_abs();
        let denominator_magnitude = den.unsigned_abs();
        let quotient = magnitude / denominator_magnitude;
        let remainder = magnitude % denominator_magnitude;
        let rounded = if remainder * 2 >= denominator_magnitude {
            quotient + 1
        } else {
            quotient
        };
        let value = if negative {
            -(rounded as i128)
        } else {
            rounded as i128
        };
        if value < i128::from(MIN_WORLD_COORD_RAW) || value > i128::from(MAX_WORLD_COORD_RAW) {
            return Err(GeometryError::OutOfRange);
        }
        Ok(Self(value as i32))
    }

    /// Checked addition within the bounded gameplay coordinate range.
    pub fn checked_add(self, rhs: Self) -> Result<Self, GeometryError> {
        let sum = i64::from(self.0) + i64::from(rhs.0);
        if sum < i64::from(MIN_WORLD_COORD_RAW) || sum > i64::from(MAX_WORLD_COORD_RAW) {
            return Err(GeometryError::Overflow);
        }
        Ok(Self(sum as i32))
    }

    /// Checked subtraction within the bounded gameplay coordinate range.
    pub fn checked_sub(self, rhs: Self) -> Result<Self, GeometryError> {
        let difference = i64::from(self.0) - i64::from(rhs.0);
        if difference < i64::from(MIN_WORLD_COORD_RAW)
            || difference > i64::from(MAX_WORLD_COORD_RAW)
        {
            return Err(GeometryError::Overflow);
        }
        Ok(Self(difference as i32))
    }

    /// Checked negation within the bounded gameplay coordinate range.
    pub fn checked_neg(self) -> Result<Self, GeometryError> {
        let negated = -i128::from(self.0);
        if negated < i128::from(MIN_WORLD_COORD_RAW) || negated > i128::from(MAX_WORLD_COORD_RAW) {
            return Err(GeometryError::Overflow);
        }
        Ok(Self(negated as i32))
    }

    /// Whole units truncated toward zero.
    pub const fn units_trunc(self) -> i32 {
        self.0 / Q16_16_SCALE
    }

    /// Whole units rounded toward negative infinity (floor decomposition).
    pub const fn units_floor(self) -> i32 {
        self.0.div_euclid(Q16_16_SCALE)
    }

    /// Fractional raw part in `0..=65_535` paired with [`Self::units_floor`].
    pub const fn fract_raw(self) -> u16 {
        self.0.rem_euclid(Q16_16_SCALE) as u16
    }
}

impl Serialize for WorldCoord {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_i32(self.0)
    }
}

impl<'de> Deserialize<'de> for WorldCoord {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = i32::deserialize(deserializer)?;
        Self::from_raw(raw).map_err(de::Error::custom)
    }
}

/// Authoritative world position as two bounded Q16.16 components.
///
/// Serializes as `{"x": <raw i32>, "y": <raw i32>}` with raw integer values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct WorldPoint {
    pub x: WorldCoord,
    pub y: WorldCoord,
}

impl WorldPoint {
    /// Origin `(0, 0)`.
    pub const ZERO: Self = Self {
        x: WorldCoord::ZERO,
        y: WorldCoord::ZERO,
    };

    /// Construct from already validated coordinates.
    pub const fn new(x: WorldCoord, y: WorldCoord) -> Self {
        Self { x, y }
    }

    /// Construct from raw Q16.16 values, validating both axes.
    pub fn from_raw(x: i32, y: i32) -> Result<Self, GeometryError> {
        Ok(Self {
            x: WorldCoord::from_raw(x)?,
            y: WorldCoord::from_raw(y)?,
        })
    }

    /// Construct from whole world units, validating both axes.
    pub fn from_units(x: i32, y: i32) -> Result<Self, GeometryError> {
        Ok(Self {
            x: WorldCoord::from_units(x)?,
            y: WorldCoord::from_units(y)?,
        })
    }

    /// Checked translation by a bounded vector.
    pub fn checked_add_vector(self, vector: WorldVector) -> Result<Self, GeometryError> {
        Ok(Self {
            x: self.x.checked_add(vector.dx)?,
            y: self.y.checked_add(vector.dy)?,
        })
    }

    /// Checked translation by the negation of a bounded vector.
    pub fn checked_sub_vector(self, vector: WorldVector) -> Result<Self, GeometryError> {
        Ok(Self {
            x: self.x.checked_sub(vector.dx)?,
            y: self.y.checked_sub(vector.dy)?,
        })
    }

    /// Exact displacement `target - self`, failing if it exceeds the
    /// bounded vector range.
    pub fn checked_displacement_to(self, target: Self) -> Result<WorldVector, GeometryError> {
        let dx = i64::from(target.x.raw()) - i64::from(self.x.raw());
        let dy = i64::from(target.y.raw()) - i64::from(self.y.raw());
        Ok(WorldVector {
            dx: checked_coord_from_i64(dx)?,
            dy: checked_coord_from_i64(dy)?,
        })
    }

    /// Exact integer squared distance in raw units squared.
    ///
    /// Uses 128-bit intermediates so even opposite gameplay-bound corners
    /// cannot overflow.
    pub fn squared_distance(self, other: Self) -> u128 {
        let dx = i128::from(other.x.raw()) - i128::from(self.x.raw());
        let dy = i128::from(other.y.raw()) - i128::from(self.y.raw());
        (dx * dx + dy * dy) as u128
    }

    /// Inclusive collision test `distance <= radius` using exact squared
    /// comparison (no square root). Negative radius fails explicitly.
    pub fn distance_le(self, other: Self, radius: WorldCoord) -> Result<bool, GeometryError> {
        if radius.raw() < 0 {
            return Err(GeometryError::NegativeValue);
        }
        let radius_squared = i128::from(radius.raw()) * i128::from(radius.raw());
        Ok(i128::try_from(self.squared_distance(other)).unwrap_or(i128::MAX) <= radius_squared)
    }

    /// Strict target-range test `distance < range` using exact squared
    /// comparison (`squared_distance < range^2`). A target at exactly the
    /// range boundary is excluded. Negative range fails explicitly.
    pub fn distance_less_than(self, other: Self, range: WorldCoord) -> Result<bool, GeometryError> {
        if range.raw() < 0 {
            return Err(GeometryError::NegativeValue);
        }
        let range_squared = i128::from(range.raw()) * i128::from(range.raw());
        Ok(i128::try_from(self.squared_distance(other)).unwrap_or(i128::MAX) < range_squared)
    }

    /// Strict squared threshold `squared_distance < range_squared`.
    pub fn distance_less_than_squared(self, other: Self, range_squared: u128) -> bool {
        self.squared_distance(other) < range_squared
    }

    /// Inclusive squared threshold `squared_distance <= radius_squared`.
    pub fn distance_le_squared(self, other: Self, radius_squared: u128) -> bool {
        self.squared_distance(other) <= radius_squared
    }

    /// Advance along an explicit direction by at most `max_delta`.
    ///
    /// A zero delta returns the original point and a zero used vector.
    /// Negative deltas fail explicitly. The returned used vector is the
    /// conservative bounded step actually applied, with
    /// `used.length_squared() <= max_delta^2` guaranteed; see
    /// [`advance_towards`].
    pub fn advance_towards(
        self,
        direction: UnitVector,
        max_delta: WorldCoord,
    ) -> Result<Advance, GeometryError> {
        advance_towards(self, direction, max_delta)
    }

    /// Advance toward `target` by at most `max_delta` without overshooting.
    ///
    /// Guarantees `used.length_squared() <= max_delta^2`, exact arrival when
    /// `distance_squared <= max_delta^2`, no target-component crossing and
    /// no reversal; see [`advance_towards_point`] for the full policy.
    pub fn advance_towards_point(
        self,
        target: Self,
        max_delta: WorldCoord,
    ) -> Result<Advance, GeometryError> {
        advance_towards_point(self, target, max_delta)
    }
}

impl Serialize for WorldPoint {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let mut state = serializer.serialize_struct("WorldPoint", 2)?;
        state.serialize_field("x", &self.x.raw())?;
        state.serialize_field("y", &self.y.raw())?;
        state.end()
    }
}

impl<'de> Deserialize<'de> for WorldPoint {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct WorldPointVisitor;

        impl<'de> Visitor<'de> for WorldPointVisitor {
            type Value = WorldPoint;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a JSON object with exactly the integer fields x and y")
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut x: Option<i32> = None;
                let mut y: Option<i32> = None;
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "x" => {
                            if x.is_some() {
                                return Err(de::Error::duplicate_field("x"));
                            }
                            x = Some(map.next_value::<i32>()?);
                        }
                        "y" => {
                            if y.is_some() {
                                return Err(de::Error::duplicate_field("y"));
                            }
                            y = Some(map.next_value::<i32>()?);
                        }
                        other => {
                            return Err(de::Error::unknown_field(other, &["x", "y"]));
                        }
                    }
                }
                let x = x.ok_or_else(|| de::Error::missing_field("x"))?;
                let y = y.ok_or_else(|| de::Error::missing_field("y"))?;
                WorldPoint::from_raw(x, y).map_err(de::Error::custom)
            }
        }

        deserializer.deserialize_map(WorldPointVisitor)
    }
}

/// Bounded Q16.16 displacement, velocity or used-movement vector.
///
/// Serializes as `{"dx": <raw i32>, "dy": <raw i32>}` with raw integers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct WorldVector {
    pub dx: WorldCoord,
    pub dy: WorldCoord,
}

impl WorldVector {
    /// Zero vector.
    pub const ZERO: Self = Self {
        dx: WorldCoord::ZERO,
        dy: WorldCoord::ZERO,
    };

    /// Construct from already validated components.
    pub const fn new(dx: WorldCoord, dy: WorldCoord) -> Self {
        Self { dx, dy }
    }

    /// Construct from raw Q16.16 components, validating both axes.
    pub fn from_raw(dx: i32, dy: i32) -> Result<Self, GeometryError> {
        Ok(Self {
            dx: WorldCoord::from_raw(dx)?,
            dy: WorldCoord::from_raw(dy)?,
        })
    }

    /// Construct from whole world units, validating both axes.
    pub fn from_units(dx: i32, dy: i32) -> Result<Self, GeometryError> {
        Ok(Self {
            dx: WorldCoord::from_units(dx)?,
            dy: WorldCoord::from_units(dy)?,
        })
    }

    /// Checked component-wise addition.
    pub fn checked_add(self, rhs: Self) -> Result<Self, GeometryError> {
        Ok(Self {
            dx: self.dx.checked_add(rhs.dx)?,
            dy: self.dy.checked_add(rhs.dy)?,
        })
    }

    /// Checked component-wise subtraction.
    pub fn checked_sub(self, rhs: Self) -> Result<Self, GeometryError> {
        Ok(Self {
            dx: self.dx.checked_sub(rhs.dx)?,
            dy: self.dy.checked_sub(rhs.dy)?,
        })
    }

    /// Checked component-wise negation.
    pub fn checked_neg(self) -> Result<Self, GeometryError> {
        Ok(Self {
            dx: self.dx.checked_neg()?,
            dy: self.dy.checked_neg()?,
        })
    }

    /// Exact integer squared length in raw units squared.
    pub fn length_squared(self) -> u128 {
        let dx = i128::from(self.dx.raw());
        let dy = i128::from(self.dy.raw());
        (dx * dx + dy * dy) as u128
    }

    /// Integer normalize this vector into an approximate unit vector.
    ///
    /// A zero vector fails explicitly and never resets a facing to east.
    pub fn normalized(self) -> Result<UnitVector, GeometryError> {
        UnitVector::normalize(self)
    }

    /// Deterministic clockwise turn of this vector from `+x`.
    ///
    /// Zero vector fails explicitly.
    pub fn turn(self) -> Result<Turn, GeometryError> {
        turn_from_vector(self)
    }

    /// Rotate this vector clockwise by a fixed turn delta.
    ///
    /// Suitable for projectile velocities; checked for bounds and rounded
    /// once per component with ties away from zero.
    pub fn rotated(self, delta: Turn) -> Result<Self, GeometryError> {
        let (x, y) = rotate_components(i64::from(self.dx.raw()), i64::from(self.dy.raw()), delta);
        Ok(Self {
            dx: checked_coord_from_i64(x)?,
            dy: checked_coord_from_i64(y)?,
        })
    }

    /// Build a velocity/vector from a deterministic turn and non-negative
    /// integer magnitude. Equivalent to `turn.unit_vector().scaled(speed)`.
    pub fn from_polar(turn: Turn, speed: WorldCoord) -> Result<Self, GeometryError> {
        UnitVector::from_turn(turn).scaled(speed)
    }
}

impl Serialize for WorldVector {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let mut state = serializer.serialize_struct("WorldVector", 2)?;
        state.serialize_field("dx", &self.dx.raw())?;
        state.serialize_field("dy", &self.dy.raw())?;
        state.end()
    }
}

impl<'de> Deserialize<'de> for WorldVector {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct WorldVectorVisitor;

        impl<'de> Visitor<'de> for WorldVectorVisitor {
            type Value = WorldVector;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a JSON object with exactly the integer fields dx and dy")
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut dx: Option<i32> = None;
                let mut dy: Option<i32> = None;
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "dx" => {
                            if dx.is_some() {
                                return Err(de::Error::duplicate_field("dx"));
                            }
                            dx = Some(map.next_value::<i32>()?);
                        }
                        "dy" => {
                            if dy.is_some() {
                                return Err(de::Error::duplicate_field("dy"));
                            }
                            dy = Some(map.next_value::<i32>()?);
                        }
                        other => {
                            return Err(de::Error::unknown_field(other, &["dx", "dy"]));
                        }
                    }
                }
                let dx = dx.ok_or_else(|| de::Error::missing_field("dx"))?;
                let dy = dy.ok_or_else(|| de::Error::missing_field("dy"))?;
                WorldVector::from_raw(dx, dy).map_err(de::Error::custom)
            }
        }

        deserializer.deserialize_map(WorldVectorVisitor)
    }
}

/// Signed Q16.16 direction preserved as a bounded, approximately unit vector.
///
/// This is the authoritative facing/direction primitive; there is no
/// cardinal `ScreenFacing` enum in simulation state. Zero normalizes to a
/// typed [`GeometryError::ZeroVector`], never a silent east reset. Wire form
/// is `{"x": <raw i32>, "y": <raw i32>}` and deserialization enforces the
/// same explicit squared-norm tolerance as [`Self::from_raw`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct UnitVector {
    x: i32,
    y: i32,
}

impl UnitVector {
    /// East (`+x`) unit direction.
    pub const EAST: Self = Self {
        x: Q16_16_SCALE,
        y: 0,
    };
    /// South (`+y`, down in screen coordinates).
    pub const SOUTH: Self = Self {
        x: 0,
        y: Q16_16_SCALE,
    };
    /// West (`-x`).
    pub const WEST: Self = Self {
        x: -Q16_16_SCALE,
        y: 0,
    };
    /// North (`-y`).
    pub const NORTH: Self = Self {
        x: 0,
        y: -Q16_16_SCALE,
    };

    /// Construct from already normalized raw components.
    ///
    /// Rejects the zero vector, and accepts only vectors whose exact integer
    /// squared norm is within [`UNIT_NORM_TOLERANCE_PERMILLE`] (+/- 2%) of
    /// `65_536^2`. There is no per-component clamp; the squared tolerance
    /// itself bounds every component.
    pub fn from_raw(x: i32, y: i32) -> Result<Self, GeometryError> {
        if x == 0 && y == 0 {
            return Err(GeometryError::ZeroVector);
        }
        // Widen before squaring: `i32::MIN` squared is 2^62, so the sum of
        // two extremes is 2^63 and would overflow `i64`. Every `i32` pair
        // must produce a deterministic typed result in debug and release.
        let nx = i128::from(x);
        let ny = i128::from(y);
        let norm_sq = nx * nx + ny * ny;
        let min_sq =
            UNIT_ONE_SQUARED_I128 * (1000 - i128::from(UNIT_NORM_TOLERANCE_PERMILLE)) / 1000;
        let max_sq =
            UNIT_ONE_SQUARED_I128 * (1000 + i128::from(UNIT_NORM_TOLERANCE_PERMILLE)) / 1000;
        if norm_sq < min_sq || norm_sq > max_sq {
            return Err(GeometryError::NotUnitLength);
        }
        Ok(Self { x, y })
    }

    /// Integer normalize a bounded delta into an approximate unit vector.
    pub fn normalize(delta: WorldVector) -> Result<Self, GeometryError> {
        normalize_components(i64::from(delta.dx.raw()), i64::from(delta.dy.raw()))
    }

    /// Integer normalize raw components directly.
    pub fn normalize_raw(dx: i32, dy: i32) -> Result<Self, GeometryError> {
        normalize_components(i64::from(dx), i64::from(dy))
    }

    /// Deterministic unit vector for a fixed turn (exact quadrant symmetries).
    pub fn from_turn(turn: Turn) -> Self {
        let (sin, cos) = sin_cos(turn);
        Self { x: cos, y: sin }
    }

    /// Raw Q16.16 x component.
    pub const fn raw_x(self) -> i32 {
        self.x
    }

    /// Raw Q16.16 y component.
    pub const fn raw_y(self) -> i32 {
        self.y
    }

    /// Raw Q16.16 `(x, y)` components.
    pub const fn raw_components(self) -> (i32, i32) {
        (self.x, self.y)
    }

    /// Convert to a bounded displacement vector.
    pub fn to_world_vector(self) -> WorldVector {
        WorldVector {
            dx: WorldCoord(self.x),
            dy: WorldCoord(self.y),
        }
    }

    /// Deterministic clockwise turn of this unit vector.
    pub fn turn(self) -> Turn {
        match turn_from_components(i64::from(self.x), i64::from(self.y)) {
            Some(raw) => Turn(raw),
            // A validated UnitVector is never zero; this branch is
            // unreachable defensively and avoids panic-style unwrapping.
            None => Turn::ZERO,
        }
    }

    /// Multiply this direction by a non-negative integer magnitude.
    ///
    /// Each component is rounded once, ties away from zero. Negative
    /// magnitudes fail explicitly. For the Act I diagonal unit vector
    /// `(46_341, 46_341)` scaled by 5 units the result is exactly
    /// `(231_705, 231_705)`, within 1 raw unit of the exact diagonal speed
    /// magnitude per axis.
    ///
    /// This is the rounded velocity/vector scaling helper: each output
    /// component is within 0.5 raw of the stored unit component scaled by
    /// `magnitude / 65_536`, but the stored unit vector's own angular error
    /// is amplified by `magnitude / 65_536`, and rounded components of an
    /// arbitrary approximately-unit input can have squared length slightly
    /// above `magnitude^2`. Movement that must never exceed its maximum
    /// distance uses [`Self::bounded_scaled`] instead (and both advance
    /// functions do).
    pub fn scaled(self, magnitude: WorldCoord) -> Result<WorldVector, GeometryError> {
        if magnitude.raw() < 0 {
            return Err(GeometryError::NegativeValue);
        }
        let mag = i64::from(magnitude.raw());
        let dx = div_round_half_away_i64(i64::from(self.x) * mag, Q16_16_SCALE_I64);
        let dy = div_round_half_away_i64(i64::from(self.y) * mag, Q16_16_SCALE_I64);
        Ok(WorldVector {
            dx: checked_coord_from_i64(dx)?,
            dy: checked_coord_from_i64(dy)?,
        })
    }

    /// Conservative bounded step scaling by a non-negative magnitude.
    ///
    /// Guarantees `result.length_squared() <= magnitude^2` and that each
    /// component has the direction's sign (or zero). The magnitude on each
    /// axis is first floored from `|component| * magnitude / 65_536`. If the
    /// resulting whole-vector squared length still exceeds `magnitude^2`
    /// (possible because [`Self::from_raw`] accepts an explicit 2% squared
    /// norm tolerance and rounding), both magnitudes are proportionally
    /// floor-reduced by `ceil_sqrt(length_squared)`, which makes the bound
    /// exact:
    /// `floor(a * m / L)^2 + floor(b * m / L)^2 <= (m/L)^2 * (a^2+b^2) <= m^2`.
    ///
    /// If flooring leaves both components zero for a positive integer
    /// `magnitude` (below one raw unit per axis, e.g. a diagonal direction
    /// with `magnitude = 1`), the documented resolution policy takes one
    /// raw unit along the dominant direction component (tie: x). That
    /// preserves the direction quadrant and still satisfies
    /// `length_squared() = 1 <= magnitude^2`.
    ///
    /// Compared with rounded [`Self::scaled`], conservative flooring
    /// rounds each component toward zero (at most 1 raw below the rounded
    /// value when no whole-length cap is needed). When the whole-length cap
    /// triggers, the proportional reduce can lower components further; this
    /// is required to keep the exact length bound, and at large magnitude the
    /// reduction relative to the over-long rounded value is proportional to
    /// the excess. Scaling also amplifies any unit-direction component error
    /// by `magnitude / 65_536` (for normalized vectors the unit component
    /// error itself is bounded by 2 raw), so callers needing a hard movement
    /// bound must use this method's squared-length guarantee rather than a
    /// fixed raw component-error allowance. Negative magnitudes fail
    /// explicitly; zero magnitude returns the zero vector.
    pub fn bounded_scaled(self, magnitude: WorldCoord) -> Result<WorldVector, GeometryError> {
        if magnitude.raw() < 0 {
            return Err(GeometryError::NegativeValue);
        }
        let max_raw = i128::from(magnitude.raw());
        if max_raw == 0 {
            return Ok(WorldVector::ZERO);
        }
        let ux = i128::from(self.x);
        let uy = i128::from(self.y);
        if ux == 0 && uy == 0 {
            return Err(GeometryError::InvariantViolation);
        }
        let scale = i128::from(Q16_16_SCALE);
        let ax = (ux.abs() * max_raw) / scale;
        let ay = (uy.abs() * max_raw) / scale;
        let (mut sx, mut sy) = cap_signed_magnitudes_to_length(ax, ay, max_raw);
        if sx == 0 && sy == 0 {
            // Documented tiny-magnitude resolution policy: one raw unit
            // along the dominant direction component, tie x, same signs.
            if ux.abs() >= uy.abs() && ux != 0 {
                sx = 1;
            } else if uy != 0 {
                sy = 1;
            } else {
                return Err(GeometryError::InvariantViolation);
            }
        }
        let dx = if ux < 0 { -sx } else { sx };
        let dy = if uy < 0 { -sy } else { sy };
        Ok(WorldVector {
            dx: checked_coord_from_i64(i64::try_from(dx).map_err(|_| GeometryError::Overflow)?)?,
            dy: checked_coord_from_i64(i64::try_from(dy).map_err(|_| GeometryError::Overflow)?)?,
        })
    }

    /// Rotate this unit direction clockwise by a fixed turn delta.
    ///
    /// Output must still satisfy the explicit unit squared-norm tolerance;
    /// invalid results fail explicitly rather than escaping the invariant.
    pub fn rotated(self, delta: Turn) -> Result<Self, GeometryError> {
        let (x, y) = rotate_components(i64::from(self.x), i64::from(self.y), delta);
        if x < i64::from(i32::MIN)
            || x > i64::from(i32::MAX)
            || y < i64::from(i32::MIN)
            || y > i64::from(i32::MAX)
        {
            return Err(GeometryError::Overflow);
        }
        Self::from_raw(x as i32, y as i32)
    }
}

impl Serialize for UnitVector {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let mut state = serializer.serialize_struct("UnitVector", 2)?;
        state.serialize_field("x", &self.x)?;
        state.serialize_field("y", &self.y)?;
        state.end()
    }
}

impl<'de> Deserialize<'de> for UnitVector {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct UnitVectorVisitor;

        impl<'de> Visitor<'de> for UnitVectorVisitor {
            type Value = UnitVector;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(
                    "a JSON object with exactly the integer fields x and y forming an approximate unit vector",
                )
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut x: Option<i32> = None;
                let mut y: Option<i32> = None;
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "x" => {
                            if x.is_some() {
                                return Err(de::Error::duplicate_field("x"));
                            }
                            x = Some(map.next_value::<i32>()?);
                        }
                        "y" => {
                            if y.is_some() {
                                return Err(de::Error::duplicate_field("y"));
                            }
                            y = Some(map.next_value::<i32>()?);
                        }
                        other => {
                            return Err(de::Error::unknown_field(other, &["x", "y"]));
                        }
                    }
                }
                let x = x.ok_or_else(|| de::Error::missing_field("x"))?;
                let y = y.ok_or_else(|| de::Error::missing_field("y"))?;
                UnitVector::from_raw(x, y).map_err(de::Error::custom)
            }
        }

        deserializer.deserialize_map(UnitVectorVisitor)
    }
}

/// Fixed full-turn angle with 65_536 positions (`u16` raw, wrapping).
///
/// Turn `0` is `+x`, increasing clockwise in `x` right / `y` down screen
/// coordinates. Serialized as an integer in `0..=65_535`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Turn(u16);

impl Turn {
    /// Zero turn (`+x` / east).
    pub const ZERO: Self = Self(0);
    /// Quarter turn clockwise (`+y` / south in screen coordinates).
    pub const QUARTER: Self = Self(TURN_QUARTER as u16);
    /// Half turn (`-x` / west).
    pub const HALF: Self = Self((TURN_QUARTER * 2) as u16);
    /// Three-quarter turn (`-y` / north).
    pub const THREE_QUARTERS: Self = Self((TURN_QUARTER * 3) as u16);

    /// Construct from any `u16` raw turn position (`0..=65_535`).
    pub const fn from_raw(raw: u16) -> Self {
        Self(raw)
    }

    /// Construct from a `u32` turn position, rejecting values at or above
    /// one full turn (`65_536`) instead of wrapping silently.
    pub const fn from_u32(raw: u32) -> Result<Self, GeometryError> {
        if raw < TURN_FULL {
            Ok(Self(raw as u16))
        } else {
            Err(GeometryError::OutOfRange)
        }
    }

    /// Raw turn position in `0..=65_535`.
    pub const fn raw(self) -> u16 {
        self.0
    }

    /// Wrapping turn addition modulo one full turn (65_536 positions).
    pub const fn wrapping_add(self, delta: Self) -> Self {
        Self(self.0.wrapping_add(delta.0))
    }

    /// Wrapping turn subtraction modulo one full turn.
    pub const fn wrapping_sub(self, delta: Self) -> Self {
        Self(self.0.wrapping_sub(delta.0))
    }

    /// Wrapping negation modulo one full turn.
    pub const fn wrapping_neg(self) -> Self {
        Self(0u16.wrapping_sub(self.0))
    }

    /// Deterministic `(sin_raw, cos_raw)` Q16.16 values for this turn.
    pub fn sin_cos(self) -> (i32, i32) {
        sin_cos(self)
    }

    /// Deterministic approximate unit vector for this turn.
    pub fn unit_vector(self) -> UnitVector {
        UnitVector::from_turn(self)
    }
}

impl Serialize for Turn {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_u16(self.0)
    }
}

impl<'de> Deserialize<'de> for Turn {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = u16::deserialize(deserializer)?;
        Ok(Self(raw))
    }
}

/// Result of an advance: checked new position and the rounded vector used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Advance {
    /// New world position after the checked move.
    pub position: WorldPoint,
    /// Exact rounded displacement applied to produce `position`.
    pub used: WorldVector,
}

/// Deterministic `(sin_raw, cos_raw)` Q16.16 values for a fixed turn.
///
/// Exact quadrant symmetries: quarter turns return exact cardinal values;
/// `sin(t + 16_384) = cos(t)` and `cos(t + 16_384) = -sin(t)` hold exactly.
/// Error is bounded by 1 raw unit per component.
pub fn sin_cos(turn: Turn) -> (i32, i32) {
    let raw = u32::from(turn.raw());
    let quadrant = raw / TURN_QUARTER;
    let within = raw % TURN_QUARTER;
    let sin_within = sin_quarter_raw(within);
    let cos_within = sin_quarter_raw(TURN_QUARTER - within);
    match quadrant {
        0 => (sin_within, cos_within),
        1 => (cos_within, -sin_within),
        2 => (-sin_within, -cos_within),
        _ => (-cos_within, sin_within),
    }
}

/// Deterministic nearest-turn quantization of a vector (`atan2` analog).
///
/// Zero vector fails explicitly. Clockwise from `+x`, matching [`Turn`].
/// Ties in the nearest-turn choice select the larger turn (cross-magnitude
/// comparison of the two bracketing integer turns). Error is bounded
/// by 1 turn position (1/65_536 of a full turn).
pub fn turn_from_vector(vector: WorldVector) -> Result<Turn, GeometryError> {
    match turn_from_components(i64::from(vector.dx.raw()), i64::from(vector.dy.raw())) {
        Some(raw) => Ok(Turn(raw)),
        None => Err(GeometryError::ZeroVector),
    }
}

/// Advance along an explicit direction by at most `max_delta`.
///
/// Zero delta returns the original position and a zero used vector. Negative
/// delta fails before any computation. The applied vector is produced by
/// [`UnitVector::bounded_scaled`], so `used.length_squared() <=
/// max_delta^2` and each component has the direction's sign (or zero).
/// For an exact east direction at 150 units/s over one 1/30 s tick the step
/// is exactly 5 units (`327_680` raw). For the diagonal unit vector at the
/// same magnitude conservative flooring produces `(231_704, 231_704)` raw
/// (within 1 raw per axis of the exact 231_704.750 component) and satisfies
/// the maximum-distance bound; rounded [`UnitVector::scaled`] remains the
/// distinct velocity-scaling helper. Tiny positive magnitudes use the
/// documented one-raw dominant-axis resolution policy and never stall.
/// This primitive does not implement the simulation's click-target stop
/// threshold; target selection belongs to the caller. See also
/// [`advance_towards_point`] for exact arrival without overshoot.
pub fn advance_towards(
    from: WorldPoint,
    direction: UnitVector,
    max_delta: WorldCoord,
) -> Result<Advance, GeometryError> {
    if max_delta.raw() < 0 {
        return Err(GeometryError::NegativeValue);
    }
    if max_delta.raw() == 0 {
        return Ok(Advance {
            position: from,
            used: WorldVector::ZERO,
        });
    }
    let used = direction.bounded_scaled(max_delta)?;
    let max_squared = u128_squared_i32(max_delta.raw());
    if used.length_squared() > max_squared {
        return Err(GeometryError::InvariantViolation);
    }
    let position = from.checked_add_vector(used)?;
    Ok(Advance { position, used })
}

/// Advance from `from` toward `target` by at most `max_delta`, never
/// overshooting the target.
///
/// * If `max_delta == 0` or `from == target`, returns `from` unchanged with a
///   zero used vector and no error (no direction reset occurs).
/// * If `distance_squared(from, target) <= max_delta^2`, arrives exactly at
///   `target` and reports the exact unrounded displacement `target - from`
///   as `used` (`position == target`, `used.length_squared() <= max_delta^2`).
/// * Otherwise produces a conservative bounded integer step toward the
///   target with all of these guarantees:
///   - `used.length_squared() <= max_delta^2` (whole-vector maximum distance,
///     not just per-axis);
///   - each component of `position` lies strictly or exactly between `from`
///     and `target`, so no component passes the target and the position
///     never reverses;
///   - every nonzero component of `used` has the sign of the corresponding
///     remaining target displacement (no artificial reversed velocity);
///   - if the conservative floored step would be zero (only possible for
///     tiny positive `max_delta` below one raw unit per axis), a
///     deterministic single raw unit step is taken along the dominant
///     remaining target axis (tie: x), preserving `length_squared() == 1 <=
///     max_delta^2` and component bounds. This prevents a one-raw click
///     from stalling forever; the first call makes progress and the next
///     call either makes further progress or reaches exact arrival.
///
/// Negative delta fails explicitly before any computation. A simulation
/// click-stop threshold (for example `< 6` world units) is deliberately not
/// built in here; it is a controller rule tested in the simulation.
/// Geometry only provides exact strict/inclusive range predicates above.
pub fn advance_towards_point(
    from: WorldPoint,
    target: WorldPoint,
    max_delta: WorldCoord,
) -> Result<Advance, GeometryError> {
    if max_delta.raw() < 0 {
        return Err(GeometryError::NegativeValue);
    }
    if max_delta.raw() == 0 || from == target {
        return Ok(Advance {
            position: from,
            used: WorldVector::ZERO,
        });
    }
    let dx = i128::from(target.x.raw()) - i128::from(from.x.raw());
    let dy = i128::from(target.y.raw()) - i128::from(from.y.raw());
    let distance_squared = dx * dx + dy * dy;
    let max_raw = i128::from(max_delta.raw());
    let max_squared = max_raw * max_raw;
    if distance_squared <= max_squared {
        let used = from.checked_displacement_to(target)?;
        // Exact arrival must satisfy the maximum-distance bound without
        // rounding; this check is exact and defensive.
        if used.length_squared() > u128_squared_i32(max_delta.raw()) {
            return Err(GeometryError::InvariantViolation);
        }
        return Ok(Advance {
            position: target,
            used,
        });
    }
    // `dx`/`dy` are differences of two bounded coordinates and fit in i64.
    let dx_i64 = i64::try_from(dx).map_err(|_| GeometryError::Overflow)?;
    let dy_i64 = i64::try_from(dy).map_err(|_| GeometryError::Overflow)?;
    let direction = normalize_components(dx_i64, dy_i64)?;
    let proposed = direction.bounded_scaled(max_delta)?;
    let sx = i128::from(proposed.dx.raw());
    let sy = i128::from(proposed.dy.raw());
    let mut step_x = clamp_step_to_target(sx, dx);
    let mut step_y = clamp_step_to_target(sy, dy);
    // Clamping only reduces magnitudes, so the bound already holds; apply
    // the exact cap defensively in case an invariant changes later.
    let (capped_x, capped_y) = cap_signed_magnitudes_to_length(step_x, step_y, max_raw);
    step_x = capped_x;
    step_y = capped_y;
    if step_x == 0 && step_y == 0 {
        // Documented tiny-magnitude resolution policy: one raw unit along
        // the dominant remaining target component, tie x. `max_delta` is a
        // positive integer here, so `max_squared >= 1`.
        if dx != 0 && (dy == 0 || dx.abs() >= dy.abs()) {
            step_x = if dx > 0 { 1 } else { -1 };
        } else if dy != 0 {
            step_y = if dy > 0 { 1 } else { -1 };
        } else {
            return Err(GeometryError::InvariantViolation);
        }
    }
    let step_squared = step_x * step_x + step_y * step_y;
    if step_squared > max_squared {
        return Err(GeometryError::InvariantViolation);
    }
    if !step_within_target(step_x, dx) || !step_within_target(step_y, dy) {
        return Err(GeometryError::InvariantViolation);
    }
    let used = WorldVector {
        dx: checked_coord_from_i128(step_x)?,
        dy: checked_coord_from_i128(step_y)?,
    };
    let position = from.checked_add_vector(used)?;
    // Final exact postcondition checks before returning.
    if position.squared_distance(target) > from.squared_distance(target) {
        return Err(GeometryError::InvariantViolation);
    }
    if used.length_squared() > u128_squared_i32(max_delta.raw()) {
        return Err(GeometryError::InvariantViolation);
    }
    Ok(Advance { position, used })
}

/// Checked conversion of an `i64` arithmetic result to a bounded coordinate.
fn checked_coord_from_i64(raw: i64) -> Result<WorldCoord, GeometryError> {
    if raw < i64::from(MIN_WORLD_COORD_RAW) || raw > i64::from(MAX_WORLD_COORD_RAW) {
        return Err(GeometryError::Overflow);
    }
    Ok(WorldCoord(raw as i32))
}

/// Checked conversion of an `i128` arithmetic result to a bounded coordinate.
fn checked_coord_from_i128(raw: i128) -> Result<WorldCoord, GeometryError> {
    if raw < i128::from(MIN_WORLD_COORD_RAW) || raw > i128::from(MAX_WORLD_COORD_RAW) {
        return Err(GeometryError::Overflow);
    }
    Ok(WorldCoord(raw as i32))
}

/// Squared `i32` raw coordinate as an exact `u128`.
fn u128_squared_i32(raw: i32) -> u128 {
    let magnitude = u128::from(raw.unsigned_abs());
    magnitude * magnitude
}

/// Exact ceiling square root of a `u128` (`ceil(sqrt(value))`).
fn ceil_sqrt_u128(value: u128) -> u128 {
    let root = isqrt_u128(value);
    if root * root == value { root } else { root + 1 }
}

/// Cap signed component magnitudes so their squared length is at most
/// `max_raw^2`, using one exact integer floor rescale when needed and
/// preserving each component's sign.
///
/// Proof: if `L = ceil(sqrt(a^2 + b^2)) > m`, then
/// `floor(a*m/L)^2 + floor(b*m/L)^2 <= (m/L)^2 * (a^2+b^2) <= m^2`.
/// For the bounded callers `a^2 + b^2 <= 9.4e18`, so it fits both `i128`
/// and `u128` exactly and `L <= 3.1e9` fits `i128` trivially.
fn cap_signed_magnitudes_to_length(x: i128, y: i128, max_raw: i128) -> (i128, i128) {
    let length_squared = x * x + y * y;
    let max_squared = max_raw * max_raw;
    if length_squared <= max_squared {
        return (x, y);
    }
    let length_squared_u128 = length_squared.unsigned_abs();
    let denominator = ceil_sqrt_u128(length_squared_u128) as i128;
    let ax = (x.abs() * max_raw) / denominator;
    let ay = (y.abs() * max_raw) / denominator;
    let capped_x = if x < 0 { -ax } else { ax };
    let capped_y = if y < 0 { -ay } else { ay };
    (capped_x, capped_y)
}

/// Clamp a proposed signed step component toward the remaining target delta.
///
/// Opposite-sign proposals clamp to zero (never reverse); same-sign steps
/// clamp to `|delta|` (never pass the target component).
fn clamp_step_to_target(step: i128, delta: i128) -> i128 {
    if delta == 0 {
        0
    } else if delta > 0 {
        if step <= 0 { 0 } else { step.min(delta) }
    } else if step >= 0 {
        0
    } else {
        step.max(delta)
    }
}

/// Whether a step component stays between zero and the remaining delta.
fn step_within_target(step: i128, delta: i128) -> bool {
    if delta == 0 {
        step == 0
    } else if delta > 0 {
        step >= 0 && step <= delta
    } else {
        step <= 0 && step >= delta
    }
}

/// Exact floor integer square root of a `u128`.
fn isqrt_u128(value: u128) -> u128 {
    if value < 2 {
        return value;
    }
    let bits = 128 - value.leading_zeros();
    let mut x = 1u128 << bits.div_ceil(2);
    loop {
        let next = (x + value / x) / 2;
        if next >= x {
            return x;
        }
        x = next;
    }
}

/// Signed magnitude division rounded to nearest with ties away from zero.
///
/// Symmetric signed behavior: the non-negative magnitude quotient rounds up
/// on a tie, then the sign of the numerator is restored.
fn div_round_half_away_i64(numerator: i64, denominator: i64) -> i64 {
    let negative = numerator < 0;
    let magnitude = numerator.unsigned_abs();
    let denominator_magnitude = denominator.unsigned_abs();
    let quotient = magnitude / denominator_magnitude;
    let remainder = magnitude % denominator_magnitude;
    let rounded = if remainder * 2 >= denominator_magnitude {
        quotient + 1
    } else {
        quotient
    };
    let rounded = rounded as i64;
    if negative { -rounded } else { rounded }
}

/// Signed 128-bit numerator over unsigned denominator, ties away from zero.
fn div_round_half_away_i128(numerator: i128, denominator: u128) -> i128 {
    let negative = numerator < 0;
    let magnitude = numerator.unsigned_abs();
    let quotient = magnitude / denominator;
    let remainder = magnitude % denominator;
    let rounded = if remainder * 2 >= denominator {
        quotient + 1
    } else {
        quotient
    };
    let rounded = rounded as i128;
    if negative { -rounded } else { rounded }
}

/// Integer normalization shared by public constructors and point advances.
fn normalize_components(dx: i64, dy: i64) -> Result<UnitVector, GeometryError> {
    if dx == 0 && dy == 0 {
        return Err(GeometryError::ZeroVector);
    }
    let dx_wide = i128::from(dx);
    let dy_wide = i128::from(dy);
    let norm_squared = (dx_wide * dx_wide + dy_wide * dy_wide) as u128;
    // floor(sqrt(norm_squared) * 2^16), computed exactly.
    let length_scaled = isqrt_u128(norm_squared << 32);
    let numerator_scale = 1i128 << 32; // 65_536 * 65_536
    let x = div_round_half_away_i128(dx_wide * numerator_scale, length_scaled);
    let y = div_round_half_away_i128(dy_wide * numerator_scale, length_scaled);
    if x < i128::from(i32::MIN)
        || x > i128::from(i32::MAX)
        || y < i128::from(i32::MIN)
        || y > i128::from(i32::MAX)
    {
        return Err(GeometryError::OutOfRange);
    }
    UnitVector::from_raw(x as i32, y as i32)
}

/// Fixed-point clockwise rotation shared by UnitVector and WorldVector.
///
/// Formula for `x` right / `y` down with clockwise angle:
/// `x' = (x * cos - y * sin) / 2^16`, `y' = (x * sin + y * cos) / 2^16`,
/// each rounded once with ties away from zero.
fn rotate_components(dx: i64, dy: i64, delta: Turn) -> (i64, i64) {
    let (sin, cos) = sin_cos(delta);
    let sin = i64::from(sin);
    let cos = i64::from(cos);
    let x = div_round_half_away_i64(dx * cos - dy * sin, Q16_16_SCALE_I64);
    let y = div_round_half_away_i64(dx * sin + dy * cos, Q16_16_SCALE_I64);
    (x, y)
}

/// Deterministic integer direction-to-turn conversion; `None` only for zero.
fn turn_from_components(dx: i64, dy: i64) -> Option<u16> {
    if dx == 0 && dy == 0 {
        return None;
    }
    let (quadrant, ax, ay) = if dx >= 0 && dy >= 0 {
        (0u32, dx, dy)
    } else if dx < 0 && dy >= 0 {
        (1u32, -dx, dy)
    } else if dx < 0 && dy < 0 {
        (2u32, -dx, -dy)
    } else {
        (3u32, dx, -dy)
    };
    let within = i64::from(first_quadrant_turn(ax, ay));
    let raw = match quadrant {
        0 => within,
        1 => 32_768 - within,
        2 => 32_768 + within,
        _ => 65_536 - within,
    };
    Some((raw % 65_536) as u16)
}

/// Nearest turn in `0..=16_384` for a non-negative first-quadrant vector.
fn first_quadrant_turn(ax: i64, ay: i64) -> u32 {
    if ax == 0 {
        return TURN_QUARTER;
    }
    if ay == 0 {
        return 0;
    }
    let ax = i128::from(ax);
    let ay = i128::from(ay);
    let cross = |turn: u32| -> i128 {
        let (sin, cos) = sin_cos(Turn(turn as u16));
        ax * i128::from(sin) - ay * i128::from(cos)
    };
    // Find the smallest turn whose direction is clockwise at or past the
    // vector: cross(turn) >= 0. Cross is monotonic over this quadrant.
    let mut lo = 1u32;
    let mut hi = TURN_QUARTER;
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if cross(mid) >= 0 {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    let candidate = lo;
    // `candidate - 1` and `candidate` bracket the vector; choose the one
    // with smaller |cross| (proportional to angular distance here). Ties
    // choose the larger turn deterministically.
    if candidate > 0 && cross(candidate - 1).abs() < cross(candidate).abs() {
        candidate - 1
    } else {
        candidate
    }
}

/// Interpolated Q16.16 sine for an integer quarter-turn angle `0..=16_384`.
fn sin_quarter_raw(angle: u32) -> i32 {
    let q = (angle / 64) as usize;
    let r = i64::from(angle % 64);
    if q == 256 {
        return Q16_16_SCALE;
    }
    let a = SIN_QUARTER_Q32[q];
    let b = SIN_QUARTER_Q32[q + 1];
    let numerator = a * (64 - r) + b * r;
    // Q32 times 64 divided by (64 * 65_536) = 2^22, round half up
    // (non-negative values, so half up equals half away from zero).
    ((numerator + (1 << 21)) >> 22) as i32
}

/// Quarter-wave table: `round_half_up(sin(k * pi / 512) * 2^32)`, k=0..=256.
///
/// Deterministic checked-in numeric data generated offline with 80-digit
/// decimal arithmetic; see the module documentation for reproducibility.
#[rustfmt::skip]
const SIN_QUARTER_Q32: [i64; 257] = [
    0, 26353424, 52705856, 79056303,
    105403774, 131747276, 158085819, 184418409,
    210744057, 237061769, 263370557, 289669429,
    315957395, 342233465, 368496651, 394745962,
    420980412, 447199012, 473400776, 499584716,
    525749847, 551895183, 578019742, 604122538,
    630202589, 656258914, 682290530, 708296459,
    734275721, 760227338, 786150333, 812043729,
    837906553, 863737830, 889536587, 915301854,
    941032661, 966728038, 992387019, 1018008636,
    1043591926, 1069135926, 1094639673, 1120102207,
    1145522571, 1170899806, 1196232957, 1221521071,
    1246763195, 1271958380, 1297105676, 1322204136,
    1347252816, 1372250773, 1397197066, 1422090755,
    1446930903, 1471716574, 1496446837, 1521120759,
    1545737412, 1570295869, 1594795204, 1619234497,
    1643612827, 1667929275, 1692182927, 1716372869,
    1740498191, 1764557983, 1788551342, 1812477362,
    1836335144, 1860123788, 1883842400, 1907490086,
    1931065957, 1954569124, 1977998702, 2001353810,
    2024633568, 2047837100, 2070963532, 2094011993,
    2116981616, 2139871536, 2162680890, 2185408821,
    2208054473, 2230616993, 2253095531, 2275489241,
    2297797281, 2320018810, 2342152991, 2364198992,
    2386155981, 2408023134, 2429799626, 2451484637,
    2473077351, 2494576955, 2515982640, 2537293599,
    2558509031, 2579628136, 2600650120, 2621574191,
    2642399561, 2663125446, 2683751066, 2704275644,
    2724698408, 2745018589, 2765235421, 2785348143,
    2805355999, 2825258235, 2845054101, 2864742853,
    2884323748, 2903796051, 2923159027, 2942411948,
    2961554089, 2980584729, 2999503152, 3018308645,
    3037000500, 3055578014, 3074040487, 3092387225,
    3110617535, 3128730733, 3146726136, 3164603066,
    3182360851, 3199998822, 3217516315, 3234912670,
    3252187232, 3269339351, 3286368382, 3303273682,
    3320054617, 3336710553, 3353240863, 3369644927,
    3385922125, 3402071844, 3418093478, 3433986423,
    3449750080, 3465383855, 3480887161, 3496259414,
    3511500034, 3526608449, 3541584088, 3556426389,
    3571134792, 3585708745, 3600147697, 3614451106,
    3628618433, 3642649144, 3656542712, 3670298613,
    3683916329, 3697395348, 3710735162, 3723935269,
    3736995171, 3749914379, 3762692404, 3775328765,
    3787822988, 3800174601, 3812383140, 3824448145,
    3836369162, 3848145741, 3859777440, 3871263820,
    3882604450, 3893798902, 3904846754, 3915747591,
    3926501002, 3937106583, 3947563934, 3957872662,
    3968032378, 3978042699, 3987903250, 3997613658,
    4007173558, 4016582591, 4025840401, 4034946641,
    4043900968, 4052703044, 4061352537, 4069849124,
    4078192482, 4086382299, 4094418266, 4102300081,
    4110027446, 4117600071, 4125017671, 4132279966,
    4139386683, 4146337555, 4153132319, 4159770720,
    4166252509, 4172577440, 4178745276, 4184755784,
    4190608739, 4196303920, 4201841112, 4207220108,
    4212440704, 4217502704, 4222405917, 4227150159,
    4231735252, 4236161021, 4240427302, 4244533933,
    4248480760, 4252267634, 4255894413, 4259360959,
    4262667143, 4265812840, 4268797931, 4271622305,
    4274285855, 4276788480, 4279130086, 4281310585,
    4283329896, 4285187942, 4286884652, 4288419964,
    4289793820, 4291006167, 4292056960, 4292946160,
    4293673732, 4294239650, 4294643893, 4294886444,
    4294967296,
];
