//! Generic cooldown numeric rule with explicit integer time units and overshoot carry.
//!
//! This is a synthetic numeric rule for the Gate 1 prototype, not a claimed Sorceress or D2 damage
//! or recharge formula. It follows the generic shape evidenced in `/src/game/skills.ts`
//! (`updateSkills`) without importing any reference code:
//!
//! 1. At the action phase of a tick, decrement the remaining cooldown by exactly one tick's integer
//!    time units (`TIME_UNITS_PER_TICK`).
//! 2. If the result is `<= 0` and the action is eligible and its cast succeeds, the amount it ran
//!    past zero within this tick is carried into the new cooldown:
//!    `overshoot = min(tick_units, max(0, -after_decrement))`;
//!    `new_remaining = base_cooldown_units - overshoot`.
//! 3. If the cast fails (no eligible target, insufficient currency, etc.), the cooldown is left at
//!    its decremented value and keeps decreasing on later ticks. When a cast later succeeds, the
//!    overshoot is still capped at one tick's units, so a long wait never carries more than one
//!    tick into the new cooldown.
//!
//! The rule is evaluated on integer units (1 tick = 1000 units, 1 s = 30,000 units), never by
//! repeatedly adding `f64 += 1/30`. The exact precision/unit choice is a game-rule decision
//! documented for this prototype and must be reviewed before being extended to real mechanics.

use std::fmt;

use serde::de::Error as DeError;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::ids::MAX_SAFE_INTEGER;

/// Largest magnitude of a cooldown amount in integer time units.
///
/// Cooldown values are serialized as JSON integers. JSON/JavaScript exact integers are bounded
/// by [`MAX_SAFE_INTEGER`], so both positive base/remaining amounts and negative overshoot are
/// bounded symmetrically instead of using `i64::MAX`/`i64::MIN` or `MAX_SAFE_INTEGER + 1`.
pub const MAX_COOLDOWN_UNITS: i64 = MAX_SAFE_INTEGER as i64;

/// Lower bound for `remaining_units`, including negative overshoot after failed cast attempts.
pub const MIN_COOLDOWN_UNITS: i64 = -MAX_COOLDOWN_UNITS;

/// Whether a remaining amount fits the explicit safe bounded range (including negative overshoot).
const fn remaining_in_bounds(value: i64) -> bool {
    matches!(value, MIN_COOLDOWN_UNITS..=MAX_COOLDOWN_UNITS)
}

/// Cooldown arithmetic errors (typed, never silent wrapping).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CooldownError {
    /// A tick decrement must be strictly positive integer units.
    NonPositiveTickUnits,
    /// A base cooldown must be strictly positive integer units.
    InvalidBaseUnits,
    /// A successful cast cannot be recorded while the cooldown is still positive.
    NotReady,
    /// A cooldown amount or tick/base unit is outside the safe bounded cooldown range.
    OutOfBounds,
    /// Integer time-unit arithmetic would leave the safe bounded cooldown range.
    Overflow,
}

impl fmt::Display for CooldownError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CooldownError::NonPositiveTickUnits => f.write_str("tick time units must be positive"),
            CooldownError::InvalidBaseUnits => f.write_str("base cooldown units must be positive"),
            CooldownError::NotReady => f.write_str("cooldown is not ready for a successful cast"),
            CooldownError::OutOfBounds => write!(
                f,
                "cooldown units outside safe bounded range [{MIN_COOLDOWN_UNITS}, {MAX_COOLDOWN_UNITS}] (base units must be in [1, {MAX_COOLDOWN_UNITS}])"
            ),
            CooldownError::Overflow => f.write_str("cooldown integer arithmetic overflow"),
        }
    }
}

impl std::error::Error for CooldownError {}

/// Remaining cooldown in integer time units. `<= 0` means the action is ready to try casting.
///
/// The remaining value is bounded to `[MIN_COOLDOWN_UNITS, MAX_COOLDOWN_UNITS]` on construction,
/// arithmetic and deserialization. The negative side is intentional: failed cast attempts keep
/// decrementing below zero, and the safe bound preserves that overshoot without allowing
/// JSON-unsafe integers or arithmetic overflow.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
#[repr(transparent)]
pub struct Cooldown {
    remaining_units: i64,
}

impl Cooldown {
    /// Ready with zero remaining units (the fresh-action state).
    pub const ZERO: Cooldown = Cooldown { remaining_units: 0 };

    /// Construct a bounded remaining cooldown amount (including negative overshoot states).
    ///
    /// Values outside `[MIN_COOLDOWN_UNITS, MAX_COOLDOWN_UNITS]` fail explicitly instead of
    /// being clamped or wrapped.
    pub const fn from_remaining_units(remaining_units: i64) -> Result<Cooldown, CooldownError> {
        if remaining_in_bounds(remaining_units) {
            Ok(Cooldown { remaining_units })
        } else {
            Err(CooldownError::OutOfBounds)
        }
    }

    /// Remaining integer units (`<= 0` means ready).
    pub const fn remaining_units(self) -> i64 {
        self.remaining_units
    }

    /// Whether the cooldown has reached/passed zero. The action still has to pass its target and
    /// currency checks before it casts.
    pub const fn is_ready(self) -> bool {
        self.remaining_units <= 0
    }

    /// Apply the repository's generic per-tick decrement. Returns the remaining units after the
    /// decrement, which is `<= 0` when a cast attempt is eligible this tick.
    ///
    /// The input and result are validated against the explicit safe bounds before mutating self.
    pub fn decrement_for_tick(&mut self, tick_units: i64) -> Result<i64, CooldownError> {
        if tick_units <= 0 {
            return Err(CooldownError::NonPositiveTickUnits);
        }
        if tick_units > MAX_COOLDOWN_UNITS {
            return Err(CooldownError::OutOfBounds);
        }
        if !remaining_in_bounds(self.remaining_units) {
            return Err(CooldownError::OutOfBounds);
        }
        let after = self
            .remaining_units
            .checked_sub(tick_units)
            .ok_or(CooldownError::Overflow)?;
        if !remaining_in_bounds(after) {
            return Err(CooldownError::Overflow);
        }
        self.remaining_units = after;
        Ok(after)
    }

    /// Record a successful cast after the tick's decrement. Uses the decremented value currently in
    /// `self` (which must be `<= 0`) to compute the overshoot capped at one tick.
    ///
    /// Generic numeric rule, not a Sorceress formula:
    /// `overshoot = min(tick_units, max(0, -remaining_after_decrement))`;
    /// `remaining = base_units - overshoot`.
    ///
    /// `base_units` must be in `[1, MAX_COOLDOWN_UNITS]`; the computed remaining value stays
    /// within the safe remaining bounds before self is mutated.
    pub fn start_after_successful_cast(
        &mut self,
        base_units: i64,
        tick_units: i64,
    ) -> Result<i64, CooldownError> {
        if tick_units <= 0 {
            return Err(CooldownError::NonPositiveTickUnits);
        }
        if tick_units > MAX_COOLDOWN_UNITS {
            return Err(CooldownError::OutOfBounds);
        }
        if base_units <= 0 {
            return Err(CooldownError::InvalidBaseUnits);
        }
        if base_units > MAX_COOLDOWN_UNITS {
            return Err(CooldownError::OutOfBounds);
        }
        let after = self.remaining_units;
        if after > 0 {
            return Err(CooldownError::NotReady);
        }
        let overshoot = (-after).min(tick_units);
        let new_remaining = base_units
            .checked_sub(overshoot)
            .ok_or(CooldownError::Overflow)?;
        if !remaining_in_bounds(new_remaining) {
            return Err(CooldownError::Overflow);
        }
        self.remaining_units = new_remaining;
        Ok(new_remaining)
    }

    /// Validate that the stored remaining amount is inside the safe bounded range.
    pub(crate) const fn validate_saved(&self) -> Result<(), &'static str> {
        if remaining_in_bounds(self.remaining_units) {
            Ok(())
        } else {
            Err("saved cooldown units exceed the safe bounded range")
        }
    }

    /// Test-only unchecked constructor used to prove export/serialization boundaries reject
    /// out-of-range internal values rather than emitting unsafe JSON.
    #[cfg(test)]
    pub(crate) const fn unchecked_for_test(remaining_units: i64) -> Cooldown {
        Cooldown { remaining_units }
    }
}

impl Serialize for Cooldown {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        self.validate_saved()
            .map_err(<S::Error as serde::ser::Error>::custom)?;
        serializer.serialize_i64(self.remaining_units)
    }
}

impl<'de> Deserialize<'de> for Cooldown {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = i64::deserialize(deserializer)?;
        Self::from_remaining_units(raw).map_err(D::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::TIME_UNITS_PER_TICK;

    const TEST_BASE: i64 = 2_500; // synthetic test amount, 2.5 ticks, not a game formula

    #[test]
    fn generic_overshoot_rule_with_synthetic_amounts() {
        let mut c = Cooldown::ZERO;
        // Tick 1: 0 -> -1000, ready; successful cast carries min(1000, 1000) = 1000 reverse
        // overshoot: 2500 - 1000 = 1500 remaining.
        let after = c.decrement_for_tick(TIME_UNITS_PER_TICK).unwrap();
        assert_eq!(after, -1000);
        assert!(c.is_ready());
        assert_eq!(
            c.start_after_successful_cast(TEST_BASE, TIME_UNITS_PER_TICK)
                .unwrap(),
            1_500
        );
        // Tick 2: 1500 -> 500, not ready.
        assert_eq!(c.decrement_for_tick(TIME_UNITS_PER_TICK).unwrap(), 500);
        assert!(!c.is_ready());
        // Tick 3: 500 -> -500, ready; overshoot is 500, so new remaining = 2000.
        assert_eq!(c.decrement_for_tick(TIME_UNITS_PER_TICK).unwrap(), -500);
        assert_eq!(
            c.start_after_successful_cast(TEST_BASE, TIME_UNITS_PER_TICK)
                .unwrap(),
            2_000
        );
        // Tick 4: 2000 -> 1000, not ready.
        assert_eq!(c.decrement_for_tick(TIME_UNITS_PER_TICK).unwrap(), 1_000);
        // Tick 5: 1000 -> 0, ready on inclusive expiry; overshoot 0 => full base 2500.
        assert_eq!(c.decrement_for_tick(TIME_UNITS_PER_TICK).unwrap(), 0);
        assert!(c.is_ready());
        assert_eq!(
            c.start_after_successful_cast(TEST_BASE, TIME_UNITS_PER_TICK)
                .unwrap(),
            2_500
        );
    }

    #[test]
    fn failed_attempts_keep_decrementing_and_overshoot_is_capped_at_one_tick() {
        // A ready action that cannot cast (e.g. no target/currency) keeps decrementing below zero.
        let mut c = Cooldown::from_remaining_units(500).unwrap();
        assert_eq!(c.decrement_for_tick(1_000).unwrap(), -500);
        assert!(c.is_ready());
        // Failed attempt: no reset.
        assert_eq!(c.remaining_units(), -500);
        assert_eq!(c.decrement_for_tick(1_000).unwrap(), -1_500);
        assert_eq!(c.decrement_for_tick(1_000).unwrap(), -2_500);
        // Later successful cast: overshoot is capped to one tick (1000), not -2500.
        assert_eq!(
            c.start_after_successful_cast(TEST_BASE, 1_000).unwrap(),
            1_500
        );
    }

    #[test]
    fn short_cooldown_less_than_a_tick_casts_each_tick() {
        let mut c = Cooldown::ZERO;
        for _ in 0..4 {
            let after = c.decrement_for_tick(1_000).unwrap();
            assert!(after <= 0);
            // base 500 - overshoot 1000 = -500 => remains ready next tick.
            assert_eq!(c.start_after_successful_cast(500, 1_000).unwrap(), -500);
        }
    }

    #[test]
    fn invalid_cooldown_bounds_are_typed_errors() {
        let mut c = Cooldown::ZERO;
        assert_eq!(
            c.decrement_for_tick(0),
            Err(CooldownError::NonPositiveTickUnits)
        );
        assert_eq!(
            c.decrement_for_tick(-5),
            Err(CooldownError::NonPositiveTickUnits)
        );
        assert_eq!(
            c.start_after_successful_cast(0, 1_000),
            Err(CooldownError::InvalidBaseUnits)
        );
        let mut positive = Cooldown::from_remaining_units(1).unwrap();
        assert_eq!(
            positive.start_after_successful_cast(TEST_BASE, 1_000),
            Err(CooldownError::NotReady)
        );
        assert_eq!(
            Cooldown::from_remaining_units(i64::MIN),
            Err(CooldownError::OutOfBounds)
        );
        assert_eq!(
            Cooldown::from_remaining_units(-(MAX_COOLDOWN_UNITS + 1)),
            Err(CooldownError::OutOfBounds)
        );
        assert_eq!(
            Cooldown::from_remaining_units(MAX_COOLDOWN_UNITS + 1),
            Err(CooldownError::OutOfBounds)
        );
        // The safe negative overshoot bound itself constructs, but decrementing below it fails
        // without mutating.
        let mut at_min = Cooldown::from_remaining_units(MIN_COOLDOWN_UNITS).unwrap();
        assert_eq!(
            at_min.decrement_for_tick(1_000),
            Err(CooldownError::Overflow)
        );
        assert_eq!(at_min.remaining_units(), MIN_COOLDOWN_UNITS);
        assert_eq!(
            Cooldown::from_remaining_units(MAX_COOLDOWN_UNITS)
                .unwrap()
                .decrement_for_tick(MAX_COOLDOWN_UNITS + 1),
            Err(CooldownError::OutOfBounds)
        );
        // Start-cast base bounds: MAX_SAFE - 1 is valid; MAX_SAFE + 1 / i64::MAX are not.
        let mut ready = Cooldown::ZERO;
        assert_eq!(
            ready.start_after_successful_cast(MAX_COOLDOWN_UNITS + 1, 1_000),
            Err(CooldownError::OutOfBounds)
        );
        assert_eq!(
            ready.start_after_successful_cast(i64::MAX, 1_000),
            Err(CooldownError::OutOfBounds)
        );
        assert_eq!(
            ready.start_after_successful_cast(MAX_COOLDOWN_UNITS, 1_000),
            Ok(MAX_COOLDOWN_UNITS)
        );
        // Negative overshoot path: remaining -1000 carries 1000 overshoot into the max base.
        let mut negative = Cooldown::from_remaining_units(-1_000).unwrap();
        assert_eq!(
            negative.start_after_successful_cast(MAX_COOLDOWN_UNITS, 1_000),
            Ok(MAX_COOLDOWN_UNITS - 1_000)
        );
    }

    #[test]
    fn cooldown_serde_is_safe_bounded_and_strict() {
        for valid in [0, MAX_COOLDOWN_UNITS, -1_000, MIN_COOLDOWN_UNITS, TEST_BASE] {
            let cooldown = Cooldown::from_remaining_units(valid).unwrap();
            let json = serde_json::to_string(&cooldown).unwrap();
            assert_eq!(json, valid.to_string());
            assert_eq!(serde_json::from_str::<Cooldown>(&json).unwrap(), cooldown);
        }
        for bad in [
            (MAX_COOLDOWN_UNITS + 1).to_string(),
            i64::MAX.to_string(),
            i64::MIN.to_string(),
            (MIN_COOLDOWN_UNITS - 1).to_string(),
            "\"10\"".to_owned(),
            "1.5".to_owned(),
            "null".to_owned(),
        ] {
            assert!(
                serde_json::from_str::<Cooldown>(&bad).is_err(),
                "cooldown must reject {bad}"
            );
        }
        // Serialization also rejects an unsafe internal value rather than emitting unsafe JSON.
        assert!(serde_json::to_string(&Cooldown::unchecked_for_test(i64::MAX)).is_err());
        assert!(
            serde_json::to_string(&Cooldown::unchecked_for_test(MAX_COOLDOWN_UNITS + 1)).is_err()
        );
    }
}
