//! Minimal synthetic local encounter for Gate 1 simulation proofs.
//!
//! **Everything numeric in this module is a synthetic test amount.** The values are chosen only to
//! exercise transitions (health changes, target eligibility, currency checks, cooldowns, pickups,
//! timers). They are not D2, D2 Survivors or Sorceress damage/rate/mana/XP formulas and must never
//! be presented as faithful game rules. Real mechanic values arrive with content/provenance.
//!
//! The model covers only what the Gate 1 foundation needs to prove:
//! - hero and local foe health state (foes die at zero health and stop being target-eligible);
//! - one named, chosen action with cooldown state (the chosen opening Sorceress skill);
//! - nearest eligible target selection (alive and within the synthetic range);
//! - synthetic cast currency checks;
//! - scheduled synthetic pickups and timers.

use std::fmt;

use serde::de::Error as DeError;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::cooldown::MAX_COOLDOWN_UNITS;
use crate::ids::{FoeId, PickupId, TIME_UNITS_PER_TICK, Tick, tick_checked_add};

/// Synthetic test starting health for a default hero. Not a game rule.
pub const SYNTHETIC_TEST_HERO_HEALTH: u32 = 100;
/// Synthetic test starting cast currency for a default hero. Not a game rule.
pub const SYNTHETIC_TEST_CURRENCY: u32 = 10;
/// Synthetic test damage per successful cast. Not a D2/Sorceress damage value.
pub const SYNTHETIC_TEST_CAST_DAMAGE: u32 = 7;
/// Synthetic test cast range (distance units). Not a Survivors target range.
pub const SYNTHETIC_TEST_CAST_RANGE: u32 = 60;
/// Synthetic test cast currency cost. Not a Sorceress mana cost.
pub const SYNTHETIC_TEST_CAST_CURRENCY_COST: u32 = 2;
/// Synthetic test base cooldown in integer time units (2.5 ticks). Not a Sorceress recharge formula.
pub const SYNTHETIC_TEST_BASE_COOLDOWN_UNITS: i64 = 2_500;
/// Synthetic test XP threshold for one pickup-triggered pending level-up. Not D2 XP.
pub const SYNTHETIC_TEST_LEVEL_UP_XP: u32 = 10;

/// Synthetic validation/configuration errors.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScenarioError {
    ZeroHeroHealth,
    ZeroRules { field: &'static str },
    InvalidBaseCooldownUnits(i64),
    DuplicateFoeId(FoeId),
    ZeroFoeHealth(FoeId),
    DuplicatePickupId(PickupId),
    ZeroPickupAmount(PickupId),
    PickupTickBeforeGameplay(PickupId),
    ZeroTimerAmount,
    TimerTickBeforeGameplay,
    TickOverflow,
}

impl fmt::Display for ScenarioError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ScenarioError::ZeroHeroHealth => f.write_str("synthetic hero health must be positive"),
            ScenarioError::ZeroRules { field } => {
                write!(f, "synthetic rule {field} must be positive")
            }
            ScenarioError::InvalidBaseCooldownUnits(units) => {
                write!(
                    f,
                    "synthetic base cooldown units must be in [1, {MAX_COOLDOWN_UNITS}], got {units}"
                )
            }
            ScenarioError::DuplicateFoeId(id) => {
                write!(f, "duplicate synthetic foe id {}", id.get())
            }
            ScenarioError::ZeroFoeHealth(id) => {
                write!(f, "synthetic foe {} health must be positive", id.get())
            }
            ScenarioError::DuplicatePickupId(id) => {
                write!(f, "duplicate synthetic pickup id {}", id.get())
            }
            ScenarioError::ZeroPickupAmount(id) => {
                write!(f, "synthetic pickup {} amount must be positive", id.get())
            }
            ScenarioError::PickupTickBeforeGameplay(id) => {
                write!(
                    f,
                    "synthetic pickup {} must be due at tick 1 or later",
                    id.get()
                )
            }
            ScenarioError::ZeroTimerAmount => {
                f.write_str("synthetic timer amount must be positive")
            }
            ScenarioError::TimerTickBeforeGameplay => {
                f.write_str("synthetic timer must be due at tick 1 or later")
            }
            ScenarioError::TickOverflow => f.write_str("synthetic schedule tick overflow"),
        }
    }
}

impl std::error::Error for ScenarioError {}

/// Bounded health state used by the synthetic hero/foes.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Health {
    current: u32,
    max: u32,
}

impl Health {
    /// Construct full health with a positive maximum.
    pub fn full(max: u32) -> Result<Health, ScenarioError> {
        if max == 0 {
            Err(ScenarioError::ZeroHeroHealth)
        } else {
            Ok(Health { current: max, max })
        }
    }

    pub const fn current(self) -> u32 {
        self.current
    }

    pub const fn max(self) -> u32 {
        self.max
    }

    pub const fn is_alive(self) -> bool {
        self.current > 0
    }

    /// Apply damage, returning the amount actually removed. Health never goes below zero.
    pub fn apply_damage(&mut self, amount: u32) -> u32 {
        let applied = amount.min(self.current);
        self.current -= applied;
        applied
    }

    /// Validate invariants required after loading saved health state.
    pub(crate) fn validate_saved(&self) -> Result<(), &'static str> {
        if self.max == 0 {
            return Err("saved health maximum must be positive");
        }
        if self.current > self.max {
            return Err("saved health current exceeds maximum");
        }
        Ok(())
    }
}

/// Synthetic numeric rules. See module docs: all defaults are synthetic test amounts.
///
/// Fields are private and validated on construction, deserialization, scenario validation,
/// save load/export and serialization. `base_cooldown_units` must be strictly positive and at
/// most [`MAX_COOLDOWN_UNITS`] (the canonical JSON-safe integer bound), so cooldown arithmetic
/// can never produce JSON-unsafe values or overflow.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyntheticRules {
    cast_damage: u32,
    cast_range: u32,
    cast_currency_cost: u32,
    base_cooldown_units: i64,
    level_up_xp: u32,
}

impl Default for SyntheticRules {
    fn default() -> SyntheticRules {
        SyntheticRules {
            cast_damage: SYNTHETIC_TEST_CAST_DAMAGE,
            cast_range: SYNTHETIC_TEST_CAST_RANGE,
            cast_currency_cost: SYNTHETIC_TEST_CAST_CURRENCY_COST,
            base_cooldown_units: SYNTHETIC_TEST_BASE_COOLDOWN_UNITS,
            level_up_xp: SYNTHETIC_TEST_LEVEL_UP_XP,
        }
    }
}

impl SyntheticRules {
    /// Construct validated synthetic numeric rules.
    ///
    /// Rejects zero rates/costs/thresholds and a non-positive, out-of-safe-bound, or
    /// `i64::MAX` base cooldown.
    pub fn new(
        cast_damage: u32,
        cast_range: u32,
        cast_currency_cost: u32,
        base_cooldown_units: i64,
        level_up_xp: u32,
    ) -> Result<SyntheticRules, ScenarioError> {
        let rules = SyntheticRules {
            cast_damage,
            cast_range,
            cast_currency_cost,
            base_cooldown_units,
            level_up_xp,
        };
        rules.validate()?;
        Ok(rules)
    }

    pub const fn cast_damage(&self) -> u32 {
        self.cast_damage
    }

    pub const fn cast_range(&self) -> u32 {
        self.cast_range
    }

    pub const fn cast_currency_cost(&self) -> u32 {
        self.cast_currency_cost
    }

    pub const fn base_cooldown_units(&self) -> i64 {
        self.base_cooldown_units
    }

    pub const fn level_up_xp(&self) -> u32 {
        self.level_up_xp
    }

    /// Validate positive/safe bounds; zero/negative/out-of-range configuration fails explicitly.
    pub fn validate(&self) -> Result<(), ScenarioError> {
        if self.cast_damage == 0 {
            return Err(ScenarioError::ZeroRules {
                field: "cast_damage",
            });
        }
        if self.cast_range == 0 {
            return Err(ScenarioError::ZeroRules {
                field: "cast_range",
            });
        }
        if self.cast_currency_cost == 0 {
            return Err(ScenarioError::ZeroRules {
                field: "cast_currency_cost",
            });
        }
        if self.base_cooldown_units <= 0 || self.base_cooldown_units > MAX_COOLDOWN_UNITS {
            return Err(ScenarioError::InvalidBaseCooldownUnits(
                self.base_cooldown_units,
            ));
        }
        if self.level_up_xp == 0 {
            return Err(ScenarioError::ZeroRules {
                field: "level_up_xp",
            });
        }
        Ok(())
    }

    /// Test-only unchecked constructor used to prove export/serialization boundaries reject
    /// out-of-range internal values rather than emitting unsafe JSON.
    #[cfg(test)]
    pub(crate) fn unchecked_base_cooldown_for_test(base_cooldown_units: i64) -> SyntheticRules {
        SyntheticRules {
            cast_damage: SYNTHETIC_TEST_CAST_DAMAGE,
            cast_range: SYNTHETIC_TEST_CAST_RANGE,
            cast_currency_cost: SYNTHETIC_TEST_CAST_CURRENCY_COST,
            base_cooldown_units,
            level_up_xp: SYNTHETIC_TEST_LEVEL_UP_XP,
        }
    }
}

impl Serialize for SyntheticRules {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        self.validate()
            .map_err(<S::Error as serde::ser::Error>::custom)?;
        use serde::ser::SerializeStruct;
        let mut state = serializer.serialize_struct("SyntheticRules", 5)?;
        state.serialize_field("cast_damage", &self.cast_damage)?;
        state.serialize_field("cast_range", &self.cast_range)?;
        state.serialize_field("cast_currency_cost", &self.cast_currency_cost)?;
        state.serialize_field("base_cooldown_units", &self.base_cooldown_units)?;
        state.serialize_field("level_up_xp", &self.level_up_xp)?;
        state.end()
    }
}

impl<'de> Deserialize<'de> for SyntheticRules {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct RawSyntheticRules {
            cast_damage: u32,
            cast_range: u32,
            cast_currency_cost: u32,
            base_cooldown_units: i64,
            level_up_xp: u32,
        }
        let raw = RawSyntheticRules::deserialize(deserializer)?;
        let rules = SyntheticRules {
            cast_damage: raw.cast_damage,
            cast_range: raw.cast_range,
            cast_currency_cost: raw.cast_currency_cost,
            base_cooldown_units: raw.base_cooldown_units,
            level_up_xp: raw.level_up_xp,
        };
        rules.validate().map_err(D::Error::custom)?;
        Ok(rules)
    }
}

/// Typed synthetic pickups collected in the pickups phase before the end-of-tick offer phase.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum PickupEffect {
    AddCurrency(u32),
    AddXp(u32),
}

/// Initial or intermediate synthetic foe state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyntheticFoe {
    pub id: FoeId,
    pub health: u32,
    pub distance: u32,
}

/// Runtime foe state, ordered by [`FoeId`] in `Game`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FoeState {
    pub id: FoeId,
    pub health: Health,
    pub distance: u32,
}

impl FoeState {
    /// Target eligibility: alive and within the synthetic range. This is a synthetic predicate,
    /// not a claim about Survivors AI/aggro.
    pub fn is_target_eligible(&self, cast_range: u32) -> bool {
        self.health.is_alive() && self.distance <= cast_range
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SyntheticPickup {
    pub id: PickupId,
    pub collect_tick: Tick,
    pub effect: PickupEffect,
}

/// Synthetic timer payload used by the Game timer phase.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum GameTimer {
    /// Record a deterministic trace tag when fired.
    Record(u32),
    /// When fired during the timer phase, schedule a Record timer after `delay_ticks`. The new
    /// timer is inserted through the timer-phase guard, so it is deferred to a later phase.
    ScheduleDeferred { delay_ticks: u32, tag: u32 },
    /// Add synthetic cast currency to the hero.
    AddCurrency { amount: u32 },
}

impl GameTimer {
    /// Trace tag for deterministic events (scheduling effects carry their target tag).
    pub const fn tag(&self) -> u32 {
        match self {
            GameTimer::Record(tag) => *tag,
            GameTimer::ScheduleDeferred { tag, .. } => *tag,
            GameTimer::AddCurrency { amount } => *amount,
        }
    }
}

/// A synthetic timer scheduled at construction (before tick 1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyntheticTimer {
    pub due_tick: Tick,
    pub effect: GameTimer,
}

/// Complete synthetic local encounter configuration passed to controller construction.
///
/// This is explicitly a test/prototype scenario, not a raw authoritative state injector for Act I.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyntheticScenario {
    pub rules: SyntheticRules,
    pub hero_health: u32,
    pub hero_currency: u32,
    /// Initial synthetic XP (any `u32`; overflow on pickup addition is a typed tick error).
    pub hero_xp: u32,
    pub foes: Vec<SyntheticFoe>,
    pub pickups: Vec<SyntheticPickup>,
    pub timers: Vec<SyntheticTimer>,
}

impl Default for SyntheticScenario {
    fn default() -> SyntheticScenario {
        SyntheticScenario {
            rules: SyntheticRules::default(),
            hero_health: SYNTHETIC_TEST_HERO_HEALTH,
            hero_currency: SYNTHETIC_TEST_CURRENCY,
            hero_xp: 0,
            foes: vec![SyntheticFoe {
                id: FoeId::new(1),
                health: 30,
                distance: 10,
            }],
            pickups: Vec::new(),
            timers: Vec::new(),
        }
    }
}

impl SyntheticScenario {
    /// Validate scenario bounds and ordering inputs before constructing a `Game`.
    pub fn validate(&self) -> Result<(), ScenarioError> {
        self.rules.validate()?;
        if self.hero_health == 0 {
            return Err(ScenarioError::ZeroHeroHealth);
        }
        let mut foe_ids = std::collections::BTreeSet::new();
        for foe in &self.foes {
            if !foe_ids.insert(foe.id) {
                return Err(ScenarioError::DuplicateFoeId(foe.id));
            }
            if foe.health == 0 {
                return Err(ScenarioError::ZeroFoeHealth(foe.id));
            }
        }
        let mut pickup_ids = std::collections::BTreeSet::new();
        for pickup in &self.pickups {
            if !pickup_ids.insert(pickup.id) {
                return Err(ScenarioError::DuplicatePickupId(pickup.id));
            }
            if pickup.collect_tick < Tick::FIRST {
                return Err(ScenarioError::PickupTickBeforeGameplay(pickup.id));
            }
            let amount = match pickup.effect {
                PickupEffect::AddCurrency(amount) | PickupEffect::AddXp(amount) => amount,
            };
            if amount == 0 {
                return Err(ScenarioError::ZeroPickupAmount(pickup.id));
            }
        }
        for timer in &self.timers {
            if timer.due_tick < Tick::FIRST {
                return Err(ScenarioError::TimerTickBeforeGameplay);
            }
            match &timer.effect {
                GameTimer::AddCurrency { amount } if *amount == 0 => {
                    return Err(ScenarioError::ZeroTimerAmount);
                }
                GameTimer::AddCurrency { .. } | GameTimer::Record(_) => {}
                GameTimer::ScheduleDeferred { .. } => {}
            }
            // Check due tick + delay overflow where a delay is present.
            if let GameTimer::ScheduleDeferred { delay_ticks, .. } = timer.effect {
                tick_checked_add(timer.due_tick, u64::from(delay_ticks))
                    .map_err(|_| ScenarioError::TickOverflow)?;
            }
        }
        // Base cooldown must be representable with the prototype's tick units and within the
        // canonical safe integer bound (already checked by `rules.validate`).
        if self.rules.base_cooldown_units <= 0
            || self.rules.base_cooldown_units > MAX_COOLDOWN_UNITS
        {
            return Err(ScenarioError::InvalidBaseCooldownUnits(
                self.rules.base_cooldown_units,
            ));
        }
        let _ = TIME_UNITS_PER_TICK;
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synthetic_rules_base_cooldown_is_safe_bounded_on_construct_and_serde() {
        let default = SyntheticRules::default();
        assert_eq!(
            SyntheticRules::new(
                default.cast_damage(),
                default.cast_range(),
                default.cast_currency_cost(),
                default.base_cooldown_units(),
                default.level_up_xp(),
            ),
            Ok(default.clone())
        );
        // MAX_SAFE is the inclusive safe base bound; MAX_SAFE + 1 and i64::MAX are rejected.
        assert_eq!(
            SyntheticRules::new(7, 60, 2, MAX_COOLDOWN_UNITS, 10)
                .unwrap()
                .base_cooldown_units(),
            MAX_COOLDOWN_UNITS
        );
        for bad_base in [0, -1, MAX_COOLDOWN_UNITS + 1, i64::MAX, i64::MIN] {
            assert_eq!(
                SyntheticRules::new(7, 60, 2, bad_base, 10),
                Err(ScenarioError::InvalidBaseCooldownUnits(bad_base))
            );
        }
        // Serde output stays in canonical safe integers; out-of-range/coerced/unknown fields fail.
        let json = serde_json::to_value(&default).unwrap();
        assert_eq!(json["base_cooldown_units"], 2_500);
        let mut bad = json.clone();
        bad["base_cooldown_units"] = serde_json::json!(MAX_COOLDOWN_UNITS + 1);
        assert!(serde_json::from_value::<SyntheticRules>(bad).is_err());
        let mut bad = json.clone();
        bad["base_cooldown_units"] = serde_json::json!(i64::MAX);
        assert!(serde_json::from_value::<SyntheticRules>(bad).is_err());
        let mut bad = json.clone();
        bad["base_cooldown_units"] = serde_json::json!("2500");
        assert!(serde_json::from_value::<SyntheticRules>(bad).is_err());
        let mut bad = json.clone();
        bad["base_cooldown_units"] = serde_json::json!(2500.5);
        assert!(serde_json::from_value::<SyntheticRules>(bad).is_err());
        let mut bad = json.clone();
        bad["base_cooldown_units"] = serde_json::json!(null);
        assert!(serde_json::from_value::<SyntheticRules>(bad).is_err());
        let mut bad = json.clone();
        bad["unrecognized"] = serde_json::json!(true);
        assert!(serde_json::from_value::<SyntheticRules>(bad).is_err());
        let mut bad = json.clone();
        bad.as_object_mut().unwrap().remove("base_cooldown_units");
        assert!(serde_json::from_value::<SyntheticRules>(bad).is_err());
        // Invalid internal rules fail serialization (no unsafe integer emitted).
        assert!(
            serde_json::to_string(&SyntheticRules::unchecked_base_cooldown_for_test(
                MAX_COOLDOWN_UNITS + 1
            ))
            .is_err()
        );
        assert!(
            serde_json::to_string(&SyntheticRules::unchecked_base_cooldown_for_test(i64::MAX))
                .is_err()
        );
        let _ = TIME_UNITS_PER_TICK;
    }

    #[test]
    fn scenario_timer_delay_tick_addition_is_bounded() {
        let max = Tick::new(crate::ids::MAX_SAFE_INTEGER).unwrap();
        let scenario = SyntheticScenario {
            timers: vec![SyntheticTimer {
                due_tick: max,
                effect: GameTimer::ScheduleDeferred {
                    delay_ticks: 1,
                    tag: 1,
                },
            }],
            ..SyntheticScenario::default()
        };
        assert_eq!(scenario.validate(), Err(ScenarioError::TickOverflow));
        // Concrete u64 accumulator values in GameTimer are u32 and safe; the representable
        // failure is the due tick + delay addition above.
        assert!(scenario.rules.base_cooldown_units() > 0);
    }
}
