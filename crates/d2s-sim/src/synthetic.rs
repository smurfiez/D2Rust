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

use serde::{Deserialize, Serialize};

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
                    "synthetic base cooldown units must be positive, got {units}"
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
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SyntheticRules {
    pub cast_damage: u32,
    pub cast_range: u32,
    pub cast_currency_cost: u32,
    pub base_cooldown_units: i64,
    pub level_up_xp: u32,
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
    /// Validate positive bounds; zero/negative configuration fails explicitly.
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
        if self.base_cooldown_units <= 0 {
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
        // Base cooldown must be representable with the prototype's tick units.
        if self.rules.base_cooldown_units <= 0 {
            return Err(ScenarioError::InvalidBaseCooldownUnits(
                self.rules.base_cooldown_units,
            ));
        }
        let _ = TIME_UNITS_PER_TICK;
        Ok(())
    }
}
