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

use serde::{Deserialize, Serialize};

/// Cooldown arithmetic errors (typed, never silent wrapping).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CooldownError {
    /// A tick decrement must be strictly positive integer units.
    NonPositiveTickUnits,
    /// A base cooldown must be strictly positive integer units.
    InvalidBaseUnits,
    /// A successful cast cannot be recorded while the cooldown is still positive.
    NotReady,
    /// Integer time-unit arithmetic overflowed.
    Overflow,
}

impl fmt::Display for CooldownError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CooldownError::NonPositiveTickUnits => f.write_str("tick time units must be positive"),
            CooldownError::InvalidBaseUnits => f.write_str("base cooldown units must be positive"),
            CooldownError::NotReady => f.write_str("cooldown is not ready for a successful cast"),
            CooldownError::Overflow => f.write_str("cooldown integer arithmetic overflow"),
        }
    }
}

impl std::error::Error for CooldownError {}

/// Remaining cooldown in integer time units. `<= 0` means the action is ready to try casting.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[repr(transparent)]
#[serde(transparent)]
pub struct Cooldown {
    remaining_units: i64,
}

impl Cooldown {
    /// Ready with zero remaining units (the fresh-action state).
    pub const ZERO: Cooldown = Cooldown { remaining_units: 0 };

    /// Construct from an arbitrary remaining amount (used to model an in-progress negative ready
    /// state after failed attempts). Values are bounded integer units.
    pub const fn from_remaining_units(remaining_units: i64) -> Cooldown {
        Cooldown { remaining_units }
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
    pub fn decrement_for_tick(&mut self, tick_units: i64) -> Result<i64, CooldownError> {
        if tick_units <= 0 {
            return Err(CooldownError::NonPositiveTickUnits);
        }
        let after = self
            .remaining_units
            .checked_sub(tick_units)
            .ok_or(CooldownError::Overflow)?;
        self.remaining_units = after;
        Ok(after)
    }

    /// Record a successful cast after the tick's decrement. Uses the decremented value currently in
    /// `self` (which must be `<= 0`) to compute the overshoot capped at one tick.
    ///
    /// Generic numeric rule, not a Sorceress formula:
    /// `overshoot = min(tick_units, max(0, -remaining_after_decrement))`;
    /// `remaining = base_units - overshoot`.
    pub fn start_after_successful_cast(
        &mut self,
        base_units: i64,
        tick_units: i64,
    ) -> Result<i64, CooldownError> {
        if tick_units <= 0 {
            return Err(CooldownError::NonPositiveTickUnits);
        }
        if base_units <= 0 {
            return Err(CooldownError::InvalidBaseUnits);
        }
        let after = self.remaining_units;
        if after > 0 {
            return Err(CooldownError::NotReady);
        }
        let overshoot = after.saturating_neg().clamp(0, tick_units);
        let new_remaining = base_units
            .checked_sub(overshoot)
            .ok_or(CooldownError::Overflow)?;
        self.remaining_units = new_remaining;
        Ok(new_remaining)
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
        let mut c = Cooldown::from_remaining_units(500);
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
        let mut positive = Cooldown::from_remaining_units(1);
        assert_eq!(
            positive.start_after_successful_cast(TEST_BASE, 1_000),
            Err(CooldownError::NotReady)
        );
        let mut huge = Cooldown::from_remaining_units(i64::MIN);
        assert_eq!(huge.decrement_for_tick(1_000), Err(CooldownError::Overflow));
    }
}
