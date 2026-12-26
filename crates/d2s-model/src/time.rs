//! Authoritative tick boundary and exact rational tick duration.

use std::fmt;

use serde::de::{Deserializer, Error as DeError};
use serde::{Deserialize, Serialize, Serializer};

use crate::numeric::{NumericError, check_u64, next_u64, safe_u64};

/// A post-step tick boundary.
///
/// `Tick(0)` is the initial construction/keyframe state. Successful step `N`
/// ends at `N / 30` seconds, and the first step produces `Tick(1)`. The value
/// is a bounded, non-wrapping identity in JSON.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Tick(u64);

impl Tick {
    /// Initial construction/keyframe boundary before any step.
    pub const INITIAL: Self = Self(0);
    /// First gameplay step boundary.
    pub const FIRST: Self = Self(1);

    /// Construct a tick boundary from a raw bounded value.
    pub fn new(raw: u64) -> Result<Self, NumericError> {
        check_u64(raw).map(Self)
    }

    /// Return the raw tick index.
    pub const fn get(self) -> u64 {
        self.0
    }

    /// Advance to the next tick, rejecting overflow instead of wrapping.
    pub fn checked_next(self) -> Result<Self, NumericError> {
        next_u64(self.0).map(Self)
    }

    /// Whether this is the initial `Tick(0)` boundary.
    pub const fn is_initial(self) -> bool {
        self.0 == 0
    }
}

impl From<Tick> for u64 {
    fn from(tick: Tick) -> Self {
        tick.0
    }
}

impl Serialize for Tick {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        safe_u64::serialize(&self.0, serializer)
    }
}

impl<'de> Deserialize<'de> for Tick {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = safe_u64::deserialize(deserializer)?;
        Self::new(raw).map_err(D::Error::custom)
    }
}

/// Exact rational duration of one authoritative tick: 1/30 second.
///
/// This is metadata for presentation and tests. Authoritative simulation
/// state advances by `Tick` and integer units per mechanic; it never
/// accumulates `f64 += 1/30`. [`TickDuration::seconds_f64`] is provided only
/// for presentation/tests and must not feed authoritative state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TickDuration {
    numerator_seconds: u64,
    denominator_seconds: u64,
}

impl TickDuration {
    /// The pinned 30 Hz tick duration, exactly `1/30` second.
    pub const TICK: Self = Self {
        numerator_seconds: 1,
        denominator_seconds: 30,
    };

    /// Construct the exact one-tick duration.
    pub const fn new() -> Self {
        Self::TICK
    }

    /// Numerator of the exact rational duration in seconds (always 1).
    pub const fn numerator_seconds(self) -> u64 {
        self.numerator_seconds
    }

    /// Denominator of the exact rational duration in seconds (always 30).
    pub const fn denominator_seconds(self) -> u64 {
        self.denominator_seconds
    }

    /// Presentation/tests-only approximation. Never accumulate this in
    /// authoritative state; use tick indices or documented integer units.
    pub fn seconds_f64(self) -> f64 {
        self.numerator_seconds as f64 / self.denominator_seconds as f64
    }
}

impl Default for TickDuration {
    fn default() -> Self {
        Self::TICK
    }
}

impl fmt::Display for TickDuration {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}/{} s",
            self.numerator_seconds, self.denominator_seconds
        )
    }
}

impl Serialize for TickDuration {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut state = serializer.serialize_struct("TickDuration", 2)?;
        state.serialize_field("numerator_seconds", &self.numerator_seconds)?;
        state.serialize_field("denominator_seconds", &self.denominator_seconds)?;
        state.end()
    }
}

impl<'de> Deserialize<'de> for TickDuration {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct RawTickDuration {
            #[serde(with = "crate::numeric::safe_u64")]
            numerator_seconds: u64,
            #[serde(with = "crate::numeric::safe_u64")]
            denominator_seconds: u64,
        }

        let raw = RawTickDuration::deserialize(deserializer)?;
        if raw.numerator_seconds == Self::TICK.numerator_seconds
            && raw.denominator_seconds == Self::TICK.denominator_seconds
        {
            Ok(Self::TICK)
        } else {
            Err(D::Error::custom(
                "TickDuration must be exactly the canonical 1/30 second rational",
            ))
        }
    }
}

// Compile-time relation for the reported metadata: 30 ticks = 1 second.
const _: () = assert!(TickDuration::TICK.numerator_seconds == 1);
const _: () = assert!(TickDuration::TICK.denominator_seconds == 30);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::numeric::MAX_SAFE_INTEGER;

    #[test]
    fn tick_start_and_overflow_are_exact() {
        assert_eq!(Tick::INITIAL.get(), 0);
        assert!(Tick::INITIAL.is_initial());
        assert_eq!(Tick::INITIAL.checked_next().unwrap(), Tick::FIRST);
        assert_eq!(Tick::FIRST.get(), 1);
        assert!(!Tick::FIRST.is_initial());
        assert_eq!(Tick::new(MAX_SAFE_INTEGER).unwrap().get(), MAX_SAFE_INTEGER);
        assert_eq!(
            Tick::new(MAX_SAFE_INTEGER + 1),
            Err(NumericError::AboveMaxSafeInteger)
        );
        assert_eq!(
            Tick::new(MAX_SAFE_INTEGER).unwrap().checked_next(),
            Err(NumericError::Overflow)
        );
    }

    #[test]
    fn tick_json_rejects_unsafe_values() {
        assert_eq!(
            serde_json::from_str::<Tick>("9007199254740991")
                .unwrap()
                .get(),
            MAX_SAFE_INTEGER
        );
        for bad in ["9007199254740992", "-1", "1.5", "\"1\""] {
            assert!(
                serde_json::from_str::<Tick>(bad).is_err(),
                "Tick must reject {bad}"
            );
        }
        assert_eq!(serde_json::to_string(&Tick::new(0).unwrap()).unwrap(), "0");
    }

    #[test]
    fn tick_duration_is_exactly_one_thirtieth_second() {
        let duration = TickDuration::new();
        assert_eq!(duration.numerator_seconds(), 1);
        assert_eq!(duration.denominator_seconds(), 30);
        assert_eq!(duration, TickDuration::TICK);
        assert_eq!(duration.seconds_f64(), 1.0 / 30.0);
        // Exact rational check: 30 ticks make 30/30 = 1 second without f64
        // accumulation.
        assert_eq!(
            (
                duration.numerator_seconds() * 30,
                duration.denominator_seconds()
            ),
            (30, 30)
        );
    }

    #[test]
    fn tick_duration_serialization_is_canonical_and_strict() {
        let duration = TickDuration::TICK;
        assert_eq!(
            serde_json::to_string(&duration).unwrap(),
            r#"{"numerator_seconds":1,"denominator_seconds":30}"#
        );
        assert_eq!(
            serde_json::from_str::<TickDuration>(
                r#"{"numerator_seconds":1,"denominator_seconds":30}"#
            )
            .unwrap(),
            duration
        );
        for bad in [
            r#"{"numerator_seconds":1,"denominator_seconds":60}"#,
            r#"{"numerator_seconds":2,"denominator_seconds":60}"#,
            r#"{"numerator_seconds":0,"denominator_seconds":30}"#,
            r#"{"numerator_seconds":1,"denominator_seconds":30,"extra":1}"#,
            r#""1/30""#,
            "30",
        ] {
            assert!(
                serde_json::from_str::<TickDuration>(bad).is_err(),
                "TickDuration must reject {bad}"
            );
        }
    }
}
