//! Stable identities, ticks and safe integer bounds.
//!
//! Gate 1 stand-in module: these primitives are listed in `docs/INTERFACES.md` as model-owned
//! (`Tick`, `CommandId`, `SessionId`, `GenerationId`, seed primitives). They live here only until
//! `d2s-model` publishes its canonical types; `d2s-sim` should then import those types instead of
//! redefining them. See the delivery report for the exact API requested from `d2s-model`.

use std::fmt;

/// Largest exact integer accepted for externally represented identity/counter fields.
///
/// Mirrors the JavaScript safe-integer boundary referenced by `docs/CONTENT-IMPORT.md`:
/// `Number.MAX_SAFE_INTEGER` (`2^53 - 1`). Values above this are rejected rather than rounded.
pub const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;

/// Authoritative fixed simulation rate, from `/src/game/config.ts` (`TICK = 1/30`).
pub const TICKS_PER_SECOND: u32 = 30;

/// Integer authoritative time units per tick.
///
/// One tick is 1000 units, so one second is 30,000 units. The unit is a documented numeric rule
/// for this prototype and is intentionally not floating-point seconds. Per-mechanic precision is
/// recorded in `docs/DETERMINISM.md`; this crate documents its own `TimeUnit` choice.
pub const TIME_UNITS_PER_TICK: i64 = 1_000;

/// Integer authoritative time units per second (`TICKS_PER_SECOND * TIME_UNITS_PER_TICK`).
pub const TIME_UNITS_PER_SECOND: i64 = 30_000;

/// The host-visible rational tick duration, for presentation/tests only.
///
/// Authoritative systems act on [`Tick`] and integer time units; they never add `1/30` to a float.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct TickDuration {
    pub ticks_per_second: u32,
    pub time_units_per_tick: u32,
}

impl TickDuration {
    /// Exact 30 Hz metadata constant (matching the model API's `TickDuration::TICK`).
    pub const TICK: TickDuration = TickDuration {
        ticks_per_second: TICKS_PER_SECOND,
        time_units_per_tick: TIME_UNITS_PER_TICK as u32,
    };
}

/// Fixed 30 Hz tick duration metadata.
pub const TICK_DURATION: TickDuration = TickDuration {
    ticks_per_second: TICKS_PER_SECOND,
    time_units_per_tick: TIME_UNITS_PER_TICK as u32,
};

/// A post-step boundary. `Tick(0)` is initial construction; successful step `N` ends at `N / 30 s`.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(transparent)]
pub struct Tick(u64);

impl Tick {
    /// Initial construction/keyframe boundary (alias matching the model API's `INITIAL`).
    pub const INITIAL: Tick = Tick(0);
    /// First gameplay step boundary (alias matching the model API's `FIRST`).
    pub const FIRST: Tick = Tick(1);
    /// Initial construction/keyframe boundary.
    pub const ZERO: Tick = Tick(0);

    /// Build a tick from a safe integer.
    pub fn new(raw: u64) -> Result<Tick, SafeIntegerError> {
        if raw > MAX_SAFE_INTEGER {
            Err(SafeIntegerError::OutOfBounds)
        } else {
            Ok(Tick(raw))
        }
    }

    /// Internal unchecked constructor for compile-time constants already known in bounds.
    pub(crate) const fn from_raw(raw: u64) -> Tick {
        Tick(raw)
    }

    /// Raw tick number.
    pub const fn get(self) -> u64 {
        self.0
    }

    /// Next boundary, or a typed overflow rather than wrapping.
    pub fn checked_next(self) -> Result<Tick, TickOverflow> {
        if self.0 >= MAX_SAFE_INTEGER {
            Err(TickOverflow)
        } else {
            Ok(Tick(self.0 + 1))
        }
    }

    /// Add a non-negative number of ticks, returning a typed overflow.
    pub fn checked_add(self, ticks: u64) -> Result<Tick, TickOverflow> {
        let raw = self.0.checked_add(ticks).ok_or(TickOverflow)?;
        if raw > MAX_SAFE_INTEGER {
            Err(TickOverflow)
        } else {
            Ok(Tick(raw))
        }
    }

    /// Safe-integer text encoding: decimal digits only, bounded by [`MAX_SAFE_INTEGER`].
    pub fn parse_safe_integer(text: &str) -> Result<Tick, SafeIntegerError> {
        parse_safe_integer(text).map(Tick)
    }

    /// Exact integral seconds metadata for tests/presentation only; never used by authoritative
    /// systems (`docs/DETERMINISM.md`). The authoritative value is the integer tick number.
    pub fn as_seconds_metadata(self) -> f64 {
        self.0 as f64 / TICKS_PER_SECOND as f64
    }

    /// Integer time units at this boundary (`tick * 1000`), for deterministic scheduling if a
    /// mechanic needs sub-tick units.
    pub fn time_units(self) -> Result<i64, TickOverflow> {
        let units = self
            .0
            .checked_mul(TIME_UNITS_PER_TICK as u64)
            .ok_or(TickOverflow)?;
        i64::try_from(units).map_err(|_| TickOverflow)
    }
}

impl fmt::Display for Tick {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Typed tick/counter overflow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TickOverflow;

impl fmt::Display for TickOverflow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("tick/time counter overflow")
    }
}

impl std::error::Error for TickOverflow {}

/// Stable command identity, unique within a session.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(transparent)]
pub struct CommandId(u64);

impl CommandId {
    /// Build a command id from a value.
    pub fn new(raw: u64) -> Result<CommandId, SafeIntegerError> {
        if raw > MAX_SAFE_INTEGER {
            Err(SafeIntegerError::OutOfBounds)
        } else {
            Ok(CommandId(raw))
        }
    }

    pub const fn get(self) -> u64 {
        self.0
    }
}

/// Session identity for a command stream. A fresh game allocates a fresh id; resumable loads
/// preserve the saved id (controller-owned lifecycle metadata).
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(transparent)]
pub struct SessionId(u64);

impl SessionId {
    pub fn new(raw: u64) -> Result<SessionId, SafeIntegerError> {
        if raw > MAX_SAFE_INTEGER {
            Err(SafeIntegerError::OutOfBounds)
        } else {
            Ok(SessionId(raw))
        }
    }

    pub const fn get(self) -> u64 {
        self.0
    }
}

/// Authority-owned presentation lifecycle generation. Incremented only by authoritative lifecycle
/// transitions, never by a renderer reset.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(transparent)]
pub struct GenerationId(u32);

impl GenerationId {
    /// Initial generation for a newly constructed world/act.
    pub const INITIAL: GenerationId = GenerationId(1);

    pub const fn new(raw: u32) -> GenerationId {
        GenerationId(raw)
    }

    pub const fn get(self) -> u32 {
        self.0
    }

    /// Next generation, or typed overflow rather than wrapping.
    pub fn checked_next(self) -> Result<GenerationId, TickOverflow> {
        self.0.checked_add(1).map(GenerationId).ok_or(TickOverflow)
    }
}

/// Run seed input (`u32`, matching the reference's wrapping 32-bit seed domain).
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(transparent)]
pub struct RunSeed(u32);

impl RunSeed {
    pub const fn new(raw: u32) -> RunSeed {
        RunSeed(raw)
    }

    pub const fn get(self) -> u32 {
        self.0
    }

    /// Safe external decimal encoding: digits only, no sign/fraction/exponent, within `u32`.
    pub fn parse_decimal(text: &str) -> Result<RunSeed, SafeIntegerError> {
        let value = parse_safe_integer(text)?;
        u32::try_from(value)
            .map(RunSeed)
            .map_err(|_| SafeIntegerError::OutOfBounds)
    }
}

/// Stable local foe identity within the synthetic encounter.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(transparent)]
pub struct FoeId(u32);

impl FoeId {
    pub const fn new(raw: u32) -> FoeId {
        FoeId(raw)
    }

    pub const fn get(self) -> u32 {
        self.0
    }
}

/// Stable local pickup identity within the synthetic encounter.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(transparent)]
pub struct PickupId(u32);

impl PickupId {
    pub const fn new(raw: u32) -> PickupId {
        PickupId(raw)
    }

    pub const fn get(self) -> u32 {
        self.0
    }
}

/// Timer identity, monotonically allocated and never reused.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(transparent)]
pub struct TimerId(u64);

impl TimerId {
    pub const fn new(raw: u64) -> TimerId {
        TimerId(raw)
    }

    pub const fn get(self) -> u64 {
        self.0
    }
}

/// Safe-integer validation errors for external text encodings and bounds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SafeIntegerError {
    Empty,
    Negative,
    /// Fractional, exponent, sign/prefix or other non-decimal-digit form.
    NonInteger,
    /// Integer form outside the accepted safe bound.
    OutOfBounds,
}

impl fmt::Display for SafeIntegerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SafeIntegerError::Empty => f.write_str("empty integer field"),
            SafeIntegerError::Negative => f.write_str("negative integer field"),
            SafeIntegerError::NonInteger => f.write_str("non-integer field"),
            SafeIntegerError::OutOfBounds => f.write_str("integer field outside safe bounds"),
        }
    }
}

impl std::error::Error for SafeIntegerError {}

/// Parse a decimal safe integer: digits only, canonical (no leading zero unless `0`), bounded by
/// [`MAX_SAFE_INTEGER`]. Fractional, exponent, signed, whitespace and out-of-range forms fail
/// explicitly with distinct typed reasons.
pub fn parse_safe_integer(text: &str) -> Result<u64, SafeIntegerError> {
    if text.is_empty() {
        return Err(SafeIntegerError::Empty);
    }
    if text.starts_with('-') {
        return Err(SafeIntegerError::Negative);
    }
    if !text.bytes().all(|b| b.is_ascii_digit()) {
        return Err(SafeIntegerError::NonInteger);
    }
    if text.len() > 1 && text.starts_with('0') {
        return Err(SafeIntegerError::NonInteger);
    }
    let value = text
        .parse::<u64>()
        .map_err(|_| SafeIntegerError::OutOfBounds)?;
    if value > MAX_SAFE_INTEGER {
        Err(SafeIntegerError::OutOfBounds)
    } else {
        Ok(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticks_are_safe_integers_and_do_not_wrap() {
        let t0 = Tick::new(0).unwrap();
        assert_eq!(t0, Tick::ZERO);
        assert_eq!(Tick::new(1).unwrap().get(), 1);
        assert_eq!(Tick::new(MAX_SAFE_INTEGER).unwrap().get(), MAX_SAFE_INTEGER);
        assert_eq!(
            Tick::new(MAX_SAFE_INTEGER + 1),
            Err(SafeIntegerError::OutOfBounds)
        );
        assert_eq!(
            Tick::new(MAX_SAFE_INTEGER).unwrap().checked_next(),
            Err(TickOverflow)
        );
    }

    #[test]
    fn non_integer_and_out_of_bounds_identities_are_rejected() {
        assert_eq!(Tick::parse_safe_integer("0").unwrap(), Tick::ZERO);
        assert_eq!(
            Tick::parse_safe_integer("1").unwrap(),
            Tick::new(1).unwrap()
        );
        assert_eq!(
            Tick::parse_safe_integer("9007199254740991").unwrap().get(),
            MAX_SAFE_INTEGER
        );
        for text in ["1.0", "1.5", "1e3", "0x10", "+1", " 1", "1 ", "abc", "00"] {
            assert!(
                matches!(
                    Tick::parse_safe_integer(text),
                    Err(SafeIntegerError::NonInteger)
                ),
                "{text:?} should be rejected as non-integer"
            );
        }
        assert_eq!(
            Tick::parse_safe_integer("-1"),
            Err(SafeIntegerError::Negative)
        );
        assert_eq!(
            Tick::parse_safe_integer("-1.5"),
            Err(SafeIntegerError::Negative)
        );
        assert_eq!(Tick::parse_safe_integer(""), Err(SafeIntegerError::Empty));
        assert_eq!(
            Tick::parse_safe_integer("9007199254740992"),
            Err(SafeIntegerError::OutOfBounds)
        );
        assert_eq!(
            RunSeed::parse_decimal("4294967296"),
            Err(SafeIntegerError::OutOfBounds)
        );
        assert_eq!(
            RunSeed::parse_decimal("4294967295").unwrap().get(),
            u32::MAX
        );
        assert_eq!(
            RunSeed::parse_decimal("1.5"),
            Err(SafeIntegerError::NonInteger)
        );
    }

    #[test]
    fn tick_duration_is_metadata_and_integer_units_are_exact() {
        assert_eq!(TICK_DURATION.ticks_per_second, 30);
        assert_eq!(TIME_UNITS_PER_TICK, 1_000);
        assert_eq!(TIME_UNITS_PER_SECOND, 30_000);
        assert_eq!(Tick::new(30).unwrap().time_units().unwrap(), 30_000);
        assert_eq!(Tick::new(1).unwrap().as_seconds_metadata(), 1.0 / 30.0);
    }
}
