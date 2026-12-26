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

    /// Convert a finite presentation coordinate into Q16.16 using round-to-
    /// nearest, ties-to-even. Non-finite values and values whose rounded raw
    /// value does not fit in `i32` are rejected.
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

    /// Convert a presentation-space vector to a normalized facing. The input is
    /// normalized before fixed-point conversion so callers may supply raw
    /// velocity or aim vectors. Non-finite values and near-zero vectors are
    /// rejected.
    pub fn from_f64(dx: f64, dy: f64) -> Result<Self, FacingError> {
        if !dx.is_finite() || !dy.is_finite() {
            return Err(FacingError::NotFinite);
        }
        let length = dx.hypot(dy);
        if !length.is_finite() || length <= 1.0e-12 {
            return Err(FacingError::ZeroVector);
        }
        let nx = dx / length;
        let ny = dy / length;
        let x = FixedCoord::from_f64(nx).map_err(|_| FacingError::OutOfRange)?;
        let y = FixedCoord::from_f64(ny).map_err(|_| FacingError::OutOfRange)?;
        Self::from_fixed(x, y)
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
}
