//! Presentation-space geometry transport.
//!
//! Coordinates and facing are presentation wire values, not authoritative
//! simulation arithmetic. Transport uses signed Q16.16 fixed point so every
//! consumer sees the same bounded integer value on native and WASM.

use core::fmt;

/// Number of fractional bits in [`FixedCoord`].
pub const FIXED_FRACTIONAL_BITS: u32 = 16;
/// Raw value representing one whole world unit.
pub const FIXED_ONE_RAW: i32 = 1 << FIXED_FRACTIONAL_BITS;

/// Errors converting an `f64` presentation value to fixed point.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum CoordinateError {
    NotFinite,
    OutOfRange,
}

impl fmt::Display for CoordinateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFinite => write!(f, "coordinate is not finite"),
            Self::OutOfRange => write!(f, "coordinate is outside Q16.16 range"),
        }
    }
}

impl std::error::Error for CoordinateError {}

/// Signed Q16.16 fixed-point coordinate.
///
/// `from_f64` rounds to nearest with ties to even. The integer raw value is the
/// canonical transport representation.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FixedCoord(i32);

impl FixedCoord {
    pub const ZERO: Self = Self(0);
    pub const ONE: Self = Self(FIXED_ONE_RAW);

    pub const fn from_raw(raw: i32) -> Self {
        Self(raw)
    }

    pub const fn raw(self) -> i32 {
        self.0
    }

    /// Host-side convenience converting a finite presentation coordinate into
    /// Q16.16 using platform float math with round-to-nearest, ties-to-even.
    /// Non-finite values and values whose rounded raw value does not fit in
    /// `i32` are rejected. For cross-platform identical wire/digest values,
    /// transport the canonical raw integer via [`Self::from_raw`] (or use
    /// [`Position::from_raw`]).
    pub fn from_f64(value: f64) -> Result<Self, CoordinateError> {
        if !value.is_finite() {
            return Err(CoordinateError::NotFinite);
        }
        let scaled = value * f64::from(1u32 << FIXED_FRACTIONAL_BITS);
        if !scaled.is_finite() {
            return Err(CoordinateError::OutOfRange);
        }
        let rounded = scaled.round_ties_even();
        if rounded < f64::from(i32::MIN) || rounded > f64::from(i32::MAX) {
            return Err(CoordinateError::OutOfRange);
        }
        Ok(Self(rounded as i32))
    }

    pub fn to_f64(self) -> f64 {
        f64::from(self.0) / f64::from(1u32 << FIXED_FRACTIONAL_BITS)
    }
}

/// Presentation-space position in fixed point.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Position {
    pub x: FixedCoord,
    pub y: FixedCoord,
}

impl Position {
    pub const ZERO: Self = Self {
        x: FixedCoord::ZERO,
        y: FixedCoord::ZERO,
    };

    pub const fn new(x: FixedCoord, y: FixedCoord) -> Self {
        Self { x, y }
    }

    pub const fn from_raw(x: i32, y: i32) -> Self {
        Self {
            x: FixedCoord::from_raw(x),
            y: FixedCoord::from_raw(y),
        }
    }

    pub fn from_f64(x: f64, y: f64) -> Result<Self, CoordinateError> {
        Ok(Self {
            x: FixedCoord::from_f64(x)?,
            y: FixedCoord::from_f64(y)?,
        })
    }
}

/// Errors constructing a presentation facing vector.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum FacingError {
    NotFinite,
    ZeroVector,
    OutOfRange,
    NotUnitLength,
}

impl fmt::Display for FacingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFinite => write!(f, "facing component is not finite"),
            Self::ZeroVector => write!(f, "facing vector must be non-zero"),
            Self::OutOfRange => write!(f, "facing component is outside [-1, 1]"),
            Self::NotUnitLength => write!(f, "facing vector is not approximately unit length"),
        }
    }
}

impl std::error::Error for FacingError {}

/// Maximum accepted squared-length deviation from one (2%). Q16.16 rounding
/// error for a converted unit vector is far below this.
const FACING_NORM_TOLERANCE_PERCENT: i64 = 2;

/// Semantic facing direction as a bounded, approximately unit Q16.16 vector.
///
/// The vector points in presentation space. Mapping it to a Classic sprite
/// direction or a 3D yaw belongs to presentation asset resolution, not here.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Facing {
    x: FixedCoord,
    y: FixedCoord,
}

impl Facing {
    /// Canonical default (`+x`) for newly spawned entities whose projection has
    /// no separate turn history yet.
    pub const EAST: Self = Self {
        x: FixedCoord::ONE,
        y: FixedCoord::ZERO,
    };

    /// Build a facing from already fixed-point components, enforcing the
    /// nonzero, bounded, approximately unit-vector invariant.
    pub fn from_fixed(x: FixedCoord, y: FixedCoord) -> Result<Self, FacingError> {
        let raw_x = i64::from(x.raw());
        let raw_y = i64::from(y.raw());
        if raw_x == 0 && raw_y == 0 {
            return Err(FacingError::ZeroVector);
        }
        let one = i64::from(FIXED_ONE_RAW);
        if raw_x.abs() > one || raw_y.abs() > one {
            return Err(FacingError::OutOfRange);
        }
        let norm_sq = raw_x * raw_x + raw_y * raw_y;
        let one_sq = one * one;
        let min_sq = one_sq * (100 - FACING_NORM_TOLERANCE_PERCENT) / 100;
        let max_sq = one_sq * (100 + FACING_NORM_TOLERANCE_PERCENT) / 100;
        if norm_sq < min_sq || norm_sq > max_sq {
            return Err(FacingError::NotUnitLength);
        }
        Ok(Self { x, y })
    }

    /// Convert a presentation-space `f64` vector to a normalized facing.
    ///
    /// This is a host-side convenience only. It uses platform floating-point
    /// `hypot`/division, whose last-bit behavior may differ between native and
    /// WASM at rounding boundaries, so it is **not** claimed to produce
    /// cross-platform identical wire/digest values for arbitrary inputs. Use
    /// [`Self::from_fixed_vector`] (canonical fixed-point integer input with
    /// deterministic integer normalization) or [`Self::from_cardinal`]
    /// (constant table) when a facing crosses a platform boundary or enters a
    /// payload digest.
    ///
    /// Non-finite components return `NotFinite`; finite values whose magnitude
    /// or norm overflows (`f64::MAX`, or `hypot` overflowing to infinity)
    /// return `OutOfRange`; near-zero vectors return `ZeroVector`.
    pub fn from_f64(dx: f64, dy: f64) -> Result<Self, FacingError> {
        if !dx.is_finite() || !dy.is_finite() {
            return Err(FacingError::NotFinite);
        }
        if dx.abs() >= f64::MAX || dy.abs() >= f64::MAX {
            return Err(FacingError::OutOfRange);
        }
        let length = dx.hypot(dy);
        if !length.is_finite() {
            return Err(FacingError::OutOfRange);
        }
        if length <= 1.0e-12 {
            return Err(FacingError::ZeroVector);
        }
        let nx = dx / length;
        let ny = dy / length;
        let x = FixedCoord::from_f64(nx).map_err(|_| FacingError::OutOfRange)?;
        let y = FixedCoord::from_f64(ny).map_err(|_| FacingError::OutOfRange)?;
        Self::from_fixed(x, y)
    }

    /// Canonical cross-platform normalization from fixed-point integer input.
    ///
    /// `dx_raw`/`dy_raw` are Q16.16 raw direction components (the same integer
    /// representation used in frame payloads). Normalization uses only exact
    /// integer arithmetic: `127`-bit norm, deterministic integer square root and
    /// round-to-nearest division. The result is the same on every platform and
    /// therefore safe for payload digests. Zero input returns `ZeroVector`.
    pub fn from_fixed_vector(dx_raw: i32, dy_raw: i32) -> Result<Self, FacingError> {
        if dx_raw == 0 && dy_raw == 0 {
            return Err(FacingError::ZeroVector);
        }
        let dx = i128::from(dx_raw);
        let dy = i128::from(dy_raw);
        let norm_sq = (dx * dx + dy * dy) as u128;
        // len_scaled = round(sqrt(norm_sq) * 2^16)
        let scaled_sq = norm_sq << 32;
        let mut len_scaled = isqrt_u128(scaled_sq);
        let next = len_scaled + 1;
        if next * next <= scaled_sq {
            len_scaled = next;
        }
        if len_scaled == 0 {
            return Err(FacingError::ZeroVector);
        }
        let numerator_scale: i128 = 1i128 << 32; // 65536 * 65536
        let x_raw = div_round_nearest(dx * numerator_scale, len_scaled);
        let y_raw = div_round_nearest(dy * numerator_scale, len_scaled);
        if x_raw < i128::from(i32::MIN)
            || x_raw > i128::from(i32::MAX)
            || y_raw < i128::from(i32::MIN)
            || y_raw > i128::from(i32::MAX)
        {
            return Err(FacingError::OutOfRange);
        }
        Self::from_fixed(
            FixedCoord::from_raw(x_raw as i32),
            FixedCoord::from_raw(y_raw as i32),
        )
    }

    /// Constant-table canonical facing for an 8-way direction index
    /// (0 = +x/east, increasing counter-clockwise: NE, N, NW, W, SW, S, SE).
    /// These are known-scaled integer constants, independent of platform float
    /// math and safe for digests.
    pub fn from_cardinal(index: u8) -> Option<Self> {
        const D: i32 = 46_341; // round(65536 / sqrt(2)) within norm tolerance
        const ONE: i32 = FIXED_ONE_RAW;
        let (x, y) = match index {
            0 => (ONE, 0),
            1 => (D, D),
            2 => (0, ONE),
            3 => (-D, D),
            4 => (-ONE, 0),
            5 => (-D, -D),
            6 => (0, -ONE),
            7 => (D, -D),
            _ => return None,
        };
        Self::from_fixed(FixedCoord::from_raw(x), FixedCoord::from_raw(y)).ok()
    }

    pub const fn x(self) -> FixedCoord {
        self.x
    }

    pub const fn y(self) -> FixedCoord {
        self.y
    }
}

impl Default for Facing {
    fn default() -> Self {
        Self::EAST
    }
}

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

fn div_round_nearest(numerator: i128, denominator: u128) -> i128 {
    let denominator = denominator as i128;
    let negative = numerator < 0;
    let magnitude = numerator.unsigned_abs();
    let denominator_magnitude = denominator.unsigned_abs();
    let mut quotient = magnitude / denominator_magnitude;
    let remainder = magnitude % denominator_magnitude;
    if remainder * 2 >= denominator_magnitude {
        quotient += 1;
    }
    let quotient = quotient as i128;
    if negative { -quotient } else { quotient }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_conversion_rounds_ties_to_even_and_is_bounded() {
        assert_eq!(FixedCoord::from_f64(0.0).unwrap().raw(), 0);
        assert_eq!(FixedCoord::from_f64(1.0).unwrap().raw(), 65_536);
        assert_eq!(FixedCoord::from_f64(-1.0).unwrap().raw(), -65_536);
        // 0.5 raw unit ties-to-even toward zero; 1.5 ties-to-even to 2.
        let half = 0.5 / 65_536.0;
        let one_and_half = 1.5 / 65_536.0;
        assert_eq!(FixedCoord::from_f64(half).unwrap().raw(), 0);
        assert_eq!(FixedCoord::from_f64(-half).unwrap().raw(), 0);
        assert_eq!(FixedCoord::from_f64(one_and_half).unwrap().raw(), 2);
        assert_eq!(FixedCoord::from_f64(-one_and_half).unwrap().raw(), -2);

        assert_eq!(
            FixedCoord::from_f64(f64::NAN),
            Err(CoordinateError::NotFinite)
        );
        assert_eq!(
            FixedCoord::from_f64(f64::INFINITY),
            Err(CoordinateError::NotFinite)
        );
        assert_eq!(
            FixedCoord::from_f64(f64::from(i32::MAX) / 65_536.0 + 1.0),
            Err(CoordinateError::OutOfRange)
        );
    }

    #[test]
    fn position_round_trips_fixed_point() {
        let p = Position::from_f64(12.25, -0.5).unwrap();
        assert_eq!(p.x.raw(), 12 * 65_536 + 16_384);
        assert_eq!(p.y.raw(), -32_768);
        assert_eq!(p.x.to_f64(), 12.25);
        assert_eq!(
            Position::from_raw(7, 9),
            Position::new(FixedCoord::from_raw(7), FixedCoord::from_raw(9))
        );
    }

    #[test]
    fn facing_normalizes_inputs_and_rejects_invalid_vectors() {
        let east = Facing::from_f64(5.0, 0.0).unwrap();
        assert_eq!(east, Facing::EAST);
        let diag = Facing::from_f64(1.0, 1.0).unwrap();
        assert!(diag.x().raw() > 46_000 && diag.y().raw() > 46_000);

        assert_eq!(Facing::from_f64(0.0, 0.0), Err(FacingError::ZeroVector));
        assert_eq!(Facing::from_f64(f64::NAN, 1.0), Err(FacingError::NotFinite));
        // Finite f64::MAX and overflowing finite pairs are OutOfRange, not
        // misclassified as ZeroVector.
        assert_eq!(
            Facing::from_f64(f64::MAX, f64::MAX),
            Err(FacingError::OutOfRange)
        );
        assert_eq!(
            Facing::from_f64(f64::MAX, 0.0),
            Err(FacingError::OutOfRange)
        );
        // Large but non-overflowing finite vectors still normalize normally.
        assert!(Facing::from_f64(1.0e308, 1.0e308).is_ok());
        assert_eq!(
            Facing::from_fixed(FixedCoord::from_raw(0), FixedCoord::from_raw(0)),
            Err(FacingError::ZeroVector)
        );
        assert_eq!(
            Facing::from_fixed(FixedCoord::from_raw(65_536), FixedCoord::from_raw(65_536)),
            Err(FacingError::NotUnitLength)
        );
        assert_eq!(
            Facing::from_fixed(FixedCoord::from_raw(131_072), FixedCoord::from_raw(0)),
            Err(FacingError::OutOfRange)
        );
    }

    #[test]
    fn fixed_vector_normalization_is_exact_and_platform_independent() {
        assert_eq!(
            Facing::from_fixed_vector(0, 0),
            Err(FacingError::ZeroVector)
        );
        assert_eq!(Facing::from_fixed_vector(65_536, 0).unwrap(), Facing::EAST);
        assert_eq!(
            Facing::from_fixed_vector(0, -65_536).unwrap(),
            Facing::from_cardinal(6).unwrap()
        );
        let diag = Facing::from_fixed_vector(65_536, 65_536).unwrap();
        assert_eq!(diag, Facing::from_cardinal(1).unwrap());
        assert_eq!(diag.x().raw(), 46_341);
        assert_eq!(diag.y().raw(), 46_341);
        let scaled = Facing::from_fixed_vector(1_000_000, 0).unwrap();
        assert_eq!(scaled, Facing::EAST);
        let max = Facing::from_fixed_vector(i32::MAX, i32::MAX).unwrap();
        assert_eq!(max, diag);
        // All 8 cardinal constants are valid and unique; index > 7 is None.
        let mut seen = std::collections::BTreeSet::new();
        for index in 0..8u8 {
            let facing = Facing::from_cardinal(index).unwrap();
            assert!(seen.insert(facing));
            assert!(Facing::from_cardinal(index).is_some());
        }
        assert!(Facing::from_cardinal(8).is_none());
    }
}
