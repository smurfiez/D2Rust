//! Bounded integer primitives shared by identity, time and save contracts.
//!
//! External JSON representations of identity/counter fields must stay within
//! the JSON schema bound `Number.MAX_SAFE_INTEGER` (`2^53 - 1`). Values above
//! that bound alias in IEEE-754 JSON numbers, so D2Rust rejects them rather
//! than silently normalizing them.

use std::fmt;

use serde::de::{self, Deserializer, Visitor};
use serde::ser::Error as SerError;
use serde::{Deserialize, Serializer};

/// The largest integer that JSON/JavaScript represents exactly.
pub const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;

/// Error for a numeric identity/time value outside the supported contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NumericError {
    /// The value is greater than [`MAX_SAFE_INTEGER`].
    AboveMaxSafeInteger,
    /// A checked increment would pass the type or safe-integer bound.
    Overflow,
}

impl fmt::Display for NumericError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AboveMaxSafeInteger => {
                write!(f, "value exceeds MAX_SAFE_INTEGER ({MAX_SAFE_INTEGER})")
            }
            Self::Overflow => write!(f, "identity or sequence increment would overflow"),
        }
    }
}

impl std::error::Error for NumericError {}

/// Validate a `u64` against the JSON exact-integer bound.
pub(crate) const fn check_u64(value: u64) -> Result<u64, NumericError> {
    if value <= MAX_SAFE_INTEGER {
        Ok(value)
    } else {
        Err(NumericError::AboveMaxSafeInteger)
    }
}

/// Checked increment for a safe-integer `u64` counter.
pub(crate) const fn next_u64(value: u64) -> Result<u64, NumericError> {
    if value >= MAX_SAFE_INTEGER {
        Err(NumericError::Overflow)
    } else {
        Ok(value + 1)
    }
}

/// Checked increment for a `u32` identity/sequence counter.
pub(crate) const fn next_u32(value: u32) -> Result<u32, NumericError> {
    match value.checked_add(1) {
        Some(next) => Ok(next),
        None => Err(NumericError::Overflow),
    }
}

/// Deserialization helper for one exact safe `u64`.
pub(crate) struct BoundedU64(u64);

impl<'de> serde::Deserialize<'de> for BoundedU64 {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct SafeU64Visitor;

        impl Visitor<'_> for SafeU64Visitor {
            type Value = u64;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "an integer between 0 and {MAX_SAFE_INTEGER}")
            }

            fn visit_u64<E>(self, value: u64) -> Result<u64, E>
            where
                E: de::Error,
            {
                check_u64(value).map_err(E::custom)
            }

            fn visit_i64<E>(self, value: i64) -> Result<u64, E>
            where
                E: de::Error,
            {
                if value < 0 {
                    Err(E::custom("negative integer is not a safe unsigned value"))
                } else {
                    check_u64(value as u64).map_err(E::custom)
                }
            }
        }

        deserializer.deserialize_u64(SafeU64Visitor).map(BoundedU64)
    }
}

/// Serde module for a mandatory safe `u64` field.
pub(crate) mod safe_u64 {
    use super::*;

    pub(crate) fn serialize<S>(value: &u64, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        check_u64(*value).map_err(S::Error::custom)?;
        serializer.serialize_u64(*value)
    }

    pub(crate) fn deserialize<'de, D>(deserializer: D) -> Result<u64, D::Error>
    where
        D: Deserializer<'de>,
    {
        BoundedU64::deserialize(deserializer).map(|value| value.0)
    }
}

/// Implementation detail: a `u64` that is validated through the exact
/// safe-integer visitor when deserializing.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SafeU64(pub(crate) u64);

impl<'de> serde::Deserialize<'de> for SafeU64 {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        safe_u64::deserialize(deserializer).map(Self)
    }
}

/// Implementation detail: an optional `u64` validated through the exact
/// safe-integer visitor when deserializing.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SafeOptionU64(pub(crate) Option<u64>);

impl<'de> serde::Deserialize<'de> for SafeOptionU64 {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        Option::<BoundedU64>::deserialize(deserializer)
            .map(|value| Self(value.map(|inner| inner.0)))
    }
}

/// Deserialize a concrete struct only from a JSON object (map), rejecting
/// non-canonical array/sequence representations, duplicate fields, unknown
/// fields and missing fields with typed serde errors.
macro_rules! deserialize_map_object {
    ($deserializer:expr, $raw:ident, {
        $($key:literal => $field:ident : $ty:ty),+ $(,)?
    }) => {{
        struct MapObjectVisitor;

        impl<'de> serde::de::Visitor<'de> for MapObjectVisitor {
            type Value = $raw;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(concat!(
                    "a JSON object containing exactly the fields ",
                    $($key, " "),+
                ))
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: serde::de::MapAccess<'de>,
            {
                $(let mut $field: Option<$ty> = None;)+
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        $($key => {
                            if $field.is_some() {
                                return Err(<A::Error as serde::de::Error>::duplicate_field($key));
                            }
                            $field = Some(map.next_value::<$ty>()?);
                        })+,
                        other => return Err(
                            <A::Error as serde::de::Error>::unknown_field(other, &[$($key),+])
                        ),
                    }
                }
                Ok($raw {
                    $(
                        $field: match $field {
                            Some(value) => value,
                            None => return Err(
                                <A::Error as serde::de::Error>::missing_field($key)
                            ),
                        }
                    ),+
                })
            }
        }

        $deserializer.deserialize_map(MapObjectVisitor)?
    }};
}

pub(crate) use deserialize_map_object;

/// Serde module for a mandatory safe `u32` field.
///
/// `u32` values are always at most `MAX_SAFE_INTEGER`; this helper still
/// routes parsing through the exact safe-integer visitor so negative, string
/// and fractional inputs fail consistently.
pub(crate) mod safe_u32 {
    use super::*;

    pub(crate) fn serialize<S>(value: &u32, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_u32(*value)
    }

    pub(crate) fn deserialize<'de, D>(deserializer: D) -> Result<u32, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = BoundedU64::deserialize(deserializer)?.0;
        u32::try_from(raw)
            .map_err(|_| <D::Error as serde::de::Error>::custom("value exceeds u32 range"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_integer_boundaries_are_consistent() {
        assert_eq!(MAX_SAFE_INTEGER, 9_007_199_254_740_991);
        assert_eq!(check_u64(MAX_SAFE_INTEGER), Ok(MAX_SAFE_INTEGER));
        assert_eq!(
            check_u64(MAX_SAFE_INTEGER + 1),
            Err(NumericError::AboveMaxSafeInteger)
        );
        assert_eq!(next_u64(MAX_SAFE_INTEGER - 1), Ok(MAX_SAFE_INTEGER));
        assert_eq!(next_u64(MAX_SAFE_INTEGER), Err(NumericError::Overflow));
        assert_eq!(next_u32(u32::MAX), Err(NumericError::Overflow));
    }
}
