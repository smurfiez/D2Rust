//! Simulation identities, canonical model identity/time aliases and local numeric helpers.
//!
//! The canonical identities and time primitives (`Tick`, `SessionId`, `GenerationId`,
//! `CommandId`, `MAX_SAFE_INTEGER`, `TickDuration`, `NumericError`) are owned by `d2s-model`
//! and re-exported here unchanged. This module only adds simulation-local identities
//! (`RunSeed`, `FoeId`, `PickupId`, `TimerId`), the pinned 30 Hz/integer time-unit metadata,
//! and canonical decimal parsing helpers for external text encodings.

use std::fmt;

use serde::{Deserialize, Serialize};

pub use d2s_model::{
    CommandId, GenerationId, MAX_SAFE_INTEGER, NumericError, SessionId, Tick, TickDuration,
};

/// Initial authoritative generation for a fresh run.
///
/// The model deliberately accepts every `u32` generation value including zero, so the
/// simulation chooses zero as its documented initial lifecycle generation rather than treating
/// a valid model value as an error. A later authoritative lifecycle transition advances by
/// exactly one via `GenerationId::checked_next`.
pub const INITIAL_GENERATION: GenerationId = GenerationId::new(0);

/// Authoritative fixed simulation rate, from `/src/game/config.ts` (`TICK = 1/30`).
pub const TICKS_PER_SECOND: u32 = 30;

/// Canonical rational one-tick duration metadata (`1/30` second), owned by `d2s-model`.
///
/// This rational is presentation/test metadata for the tick rate. It is deliberately distinct
/// from [`TIME_UNITS_PER_TICK`], the integer sub-tick units used by synthetic cooldown rules.
pub const TICK_DURATION: TickDuration = TickDuration::TICK;

/// Integer authoritative time units per tick used by the synthetic cooldown rule.
///
/// One tick is 1000 integer units, so one second is 30,000 units. This is a documented
/// simulation-local numeric rule for the synthetic prototype, not a conversion of the rational
/// `1/30` `TickDuration` and not an estimate/rounding of floating seconds.
pub const TIME_UNITS_PER_TICK: i64 = 1_000;

/// Integer authoritative time units per second (`TICKS_PER_SECOND * TIME_UNITS_PER_TICK`).
pub const TIME_UNITS_PER_SECOND: i64 = 30_000;

/// Checked tick addition with the canonical safe-integer bound; overflow never wraps.
pub fn tick_checked_add(tick: Tick, ticks: u64) -> Result<Tick, NumericError> {
    let raw = tick
        .get()
        .checked_add(ticks)
        .ok_or(NumericError::Overflow)?;
    Tick::new(raw)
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
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[repr(transparent)]
#[serde(transparent)]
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
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[repr(transparent)]
#[serde(transparent)]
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
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[repr(transparent)]
#[serde(transparent)]
pub struct TimerId(u64);

impl TimerId {
    pub const fn new(raw: u64) -> TimerId {
        TimerId(raw)
    }

    pub const fn get(self) -> u64 {
        self.0
    }
}

/// Safe-integer validation errors for external decimal text encodings.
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

/// Parse a canonical [`Tick`] from external decimal text, preserving the safe-integer rules.
pub fn parse_tick_decimal(text: &str) -> Result<Tick, SafeIntegerError> {
    let raw = parse_safe_integer(text)?;
    Tick::new(raw).map_err(|_| SafeIntegerError::OutOfBounds)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_model_aliases_are_the_exact_types() {
        // The exported aliases are re-exports of the canonical model types, not local mirrors.
        let tick: Tick = d2s_model::Tick::INITIAL;
        assert!(tick.is_initial());
        let session: SessionId = d2s_model::SessionId::new(7).unwrap();
        assert_eq!(session.get(), 7);
        let generation: GenerationId = d2s_model::GenerationId::new(0);
        assert_eq!(generation.get(), 0);
        let command: CommandId = d2s_model::CommandId::new(9).unwrap();
        assert_eq!(command.get(), 9);
        assert_eq!(MAX_SAFE_INTEGER, d2s_model::MAX_SAFE_INTEGER);
        assert_eq!(TICK_DURATION, d2s_model::TickDuration::TICK);
    }

    #[test]
    fn ticks_are_safe_integers_and_do_not_wrap() {
        let t0 = Tick::new(0).unwrap();
        assert_eq!(t0, Tick::INITIAL);
        assert_eq!(Tick::new(1).unwrap().get(), 1);
        assert_eq!(Tick::new(MAX_SAFE_INTEGER).unwrap().get(), MAX_SAFE_INTEGER);
        assert_eq!(
            Tick::new(MAX_SAFE_INTEGER + 1),
            Err(NumericError::AboveMaxSafeInteger)
        );
        assert_eq!(
            Tick::new(MAX_SAFE_INTEGER).unwrap().checked_next(),
            Err(NumericError::Overflow)
        );
        assert_eq!(
            tick_checked_add(Tick::new(30).unwrap(), 0).unwrap().get(),
            30
        );
        assert_eq!(
            tick_checked_add(Tick::new(MAX_SAFE_INTEGER).unwrap(), 1),
            Err(NumericError::AboveMaxSafeInteger)
        );
        assert_eq!(tick_checked_add(Tick::INITIAL, 1).unwrap().get(), 1);
        assert_eq!(tick_checked_add(Tick::FIRST, 0).unwrap().get(), 1);
        assert_eq!(
            tick_checked_add(Tick::INITIAL, u64::MAX),
            Err(NumericError::AboveMaxSafeInteger)
        );
    }

    #[test]
    fn non_integer_and_out_of_bounds_identities_are_rejected() {
        assert_eq!(parse_tick_decimal("0").unwrap(), Tick::INITIAL);
        assert_eq!(parse_tick_decimal("1").unwrap().get(), 1);
        assert_eq!(
            parse_tick_decimal("9007199254740991").unwrap().get(),
            MAX_SAFE_INTEGER
        );
        for text in ["1.0", "1.5", "1e3", "0x10", "+1", " 1", "1 ", "abc", "00"] {
            assert!(
                matches!(parse_tick_decimal(text), Err(SafeIntegerError::NonInteger)),
                "{text:?} should be rejected as non-integer"
            );
        }
        assert_eq!(parse_tick_decimal("-1"), Err(SafeIntegerError::Negative));
        assert_eq!(parse_tick_decimal("-1.5"), Err(SafeIntegerError::Negative));
        assert_eq!(parse_tick_decimal(""), Err(SafeIntegerError::Empty));
        assert_eq!(
            parse_tick_decimal("9007199254740992"),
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
    fn tick_duration_metadata_and_integer_units_are_distinct_and_exact() {
        // Rational presentation metadata is the canonical model type: exactly 1/30 second.
        assert_eq!(TICK_DURATION.numerator_seconds(), 1);
        assert_eq!(TICK_DURATION.denominator_seconds(), 30);
        assert_eq!(TICK_DURATION.seconds_f64(), 1.0 / 30.0);
        assert_eq!(TICK_DURATION, TickDuration::new());

        // Synthetic cooldown integer units are a separate documented numeric rule.
        assert_eq!(TICKS_PER_SECOND, 30);
        assert_eq!(TIME_UNITS_PER_TICK, 1_000);
        assert_eq!(TIME_UNITS_PER_SECOND, 30_000);
        assert_eq!(
            i64::from(TICKS_PER_SECOND) * TIME_UNITS_PER_TICK,
            TIME_UNITS_PER_SECOND
        );
        // 30 ticks is exactly 1 second in rational metadata without f64 accumulation.
        assert_eq!(
            (
                TICK_DURATION.numerator_seconds() * u64::from(TICKS_PER_SECOND),
                TICK_DURATION.denominator_seconds()
            ),
            (30, 30)
        );
    }

    #[test]
    fn initial_generation_is_intentional_and_zero_is_a_valid_model_value() {
        assert_eq!(INITIAL_GENERATION, GenerationId::new(0));
        assert_eq!(GenerationId::new(0).checked_next().unwrap().get(), 1);
        assert_eq!(
            GenerationId::new(u32::MAX).checked_next(),
            Err(NumericError::Overflow)
        );
        // A save/controller using any valid u32 generation value (including zero) is preserved,
        // not rejected by a sim-local non-zero rule.
        assert_eq!(GenerationId::new(0).get(), 0);
        assert_eq!(GenerationId::new(7).get(), 7);
    }
}
