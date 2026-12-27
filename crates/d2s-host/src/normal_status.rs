//! Bounded, strictly read-only Normal opening combat status.
//!
//! This module is a pure data-type/accessor layer over the existing
//! authoritative [`d2s_sim::GameView`] public views. It owns no simulation,
//! no second tick pipeline, no RNG, no wall clock, no asset lookup and no
//! mutable escape hatch: every value is read from the real Normal controller
//! state (`GameView::normal()`, the active bounded `normal_world()` state and
//! its verified skill rules). Querying status cannot step the game, advance
//! cooldowns, cast, award XP, consume RNG or alter a save/export fingerprint.
//!
//! Honest bounded scope:
//! - only the active bounded Normal staged-combat world is supported; the
//!   movement-only Normal slice and synthetic mode fail typed rather than
//!   inventing combat cooldown, half-health or skill facts;
//! - there is no cast input, selected-enemy target, mana spending rule or
//!   manual cooldown throttle here. The player learns an opening card through
//!   the existing `PickOpeningCard` command flow, and the world's normal
//!   skills phase auto-casts a known ready opening skill;
//! - the closed opening skill is exactly [`OpeningSkill`] (`FireBolt`,
//!   `ChargedBolt` or `IceBolt`). No known skill state is explicit
//!   [`NormalSkillStatus::NotLearned`]; more than one known skill is a typed
//!   error, never a silent Fire Bolt fallback;
//! - cooldown remaining units use the authoritative integer source
//!   convention (`1 s = 30_000` units, `1 tick = 1_000` units). Ready is
//!   exactly `remaining_units <= 0` for an actually known skill. The optional
//!   ceiling-tick value is an exact endpoint display
//!   (`ceil(max(remaining, 0) / 1_000)`), never a pause/resume rounding or
//!   timer-numerator rule;
//! - life exposes the authoritative half-point values plus the existing exact
//!   `lifeShown` display semantics (`ceil(current_half / 2)` and
//!   `floor(max_half / 2)`);
//! - mana is only the bounded display meaning represented by
//!   [`NormalManaStatus`] and produced when the authoritative ordinary mana
//!   current equals max and the verified global ordinary-cast rule is zero.
//!   Its fields are private so external callers can only read the validated
//!   values through getters. Its meaning is display-only
//!   [`NormalManaGlobeMeaning::FullManaGlobeNotConsumed`]: the ordinary globe
//!   stays full and automatic spells do not drain it. It is not a cast budget,
//!   a mana-spend model or a growing/dropping percentage pool;
//! - kills/gold/progress come only from the Normal-mode substate and the
//!   bounded world (never synthetic hero currency or synthetic XP mirrors);
//!   status only reports them and never awards XP or opens a level-up token.
//!
//! All values are integers or static display text. No floats, serialization
//! wire protocol or Bevy/web dependency is introduced here; native and WASM
//! consumers share the exact same Rust values and labels.

use std::fmt;

use d2s_sim::cooldown::{MAX_COOLDOWN_UNITS, MIN_COOLDOWN_UNITS};
use d2s_sim::game::{GameModeKind, GameView};
use d2s_sim::ids::{TIME_UNITS_PER_SECOND, TIME_UNITS_PER_TICK};
use d2s_sim::monster::HealthHalf;
use d2s_sim::normal_world::{NormalCombatWorld, skill_kind_for_opening};
use d2s_sim::opening::OpeningSkill;
use d2s_sim::projection::{NormalLifeShown, normal_life_shown};
use d2s_sim::skill_casts::{SkillCastState, SkillKind, SkillRules};

/// Bounded display label for the ordinary full mana globe.
///
/// It deliberately describes only the ordinary display behavior: ordinary
/// automatic spells do not spend mana and the globe stays full. It makes no
/// claim that arbitrary future or manual skills are free.
pub const NORMAL_MANA_GLOBE_INFO_LABEL: &str = "Full mana; no automatic spend";

/// Source integer time-unit convention exposed by the status contract
/// (`1 s = 30_000` units, matching the authoritative cooldown arithmetic).
pub const NORMAL_STATUS_TIME_UNITS_PER_SECOND: i64 = TIME_UNITS_PER_SECOND;

/// Typed error boundary for the bounded read-only Normal combat status.
///
/// Every variant is explicit; no invalid or unsupported state is clamped,
/// guessed or filled from asset/synthetic data.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NormalStatusError {
    /// The view is synthetic, not the verified Normal controller slice.
    WrongMode { found: GameModeKind },
    /// A Normal view unexpectedly lacks its authoritative Normal substate.
    MissingNormalState,
    /// The legacy movement-only Normal slice has no bounded combat world, so
    /// cooldown, half-health, kill and world-XP combat status is unsupported.
    NoActiveBoundedWorld,
    /// The existing authoritative Normal substate validation failed.
    InvalidNormalState { reason: &'static str },
    /// Ordinary mana display is only supported while authoritative current
    /// equals max; it is never presented as a spendable pool.
    ManaNotFull { current: u32, max: u32 },
    /// The verified global ordinary-cast mana rule was not the bounded zero
    /// cost required for the full-globe display status.
    OrdinaryCastManaCostNotZero { cost: u32 },
    /// More than one opening skill is known. The bounded world supports only
    /// none or one selected opening skill; no skill is silently chosen.
    AmbiguousKnownSkills { known: Vec<OpeningSkill> },
    /// A skill that is not known carried a nonzero cooldown; bounded
    /// unselected cooldowns are exactly zero.
    UnselectedSkillCooldown {
        skill: OpeningSkill,
        remaining_units: i64,
    },
    /// A verified skill rule recharge value was not a bounded positive base.
    InvalidRecharge {
        skill: OpeningSkill,
        recharge_units: i64,
    },
    /// A known skill's remaining cooldown was outside the bounded reachable
    /// range `[MIN_COOLDOWN_UNITS, recharge_units]`.
    InvalidCooldown {
        skill: OpeningSkill,
        remaining_units: i64,
        recharge_units: i64,
    },
    /// The verified rule lookup did not return the requested opening skill.
    SkillRuleMismatch { skill: OpeningSkill },
    /// Authoritative half-point life values did not satisfy the exact display
    /// invariants (`max > 0`, `current <= max`, positive displayed maximum).
    InvalidLife {
        current_half: u32,
        max_half: u32,
        reason: &'static str,
    },
    /// Dead-actor count exceeded the bounded `u32` kill counter.
    KillsOverflow,
    /// The Normal-mode mirror kill count disagreed with the authoritative
    /// dead-actor count in the active bounded world.
    KillsMismatch { world_kills: u32, view_kills: u32 },
    /// The Normal-mode mirror level disagreed with the authoritative world
    /// experience level.
    LevelMismatch { world_level: u32, view_level: u32 },
    /// Bounded experience/progress fields were not internally consistent.
    InvalidProgress {
        level: u32,
        total_xp: u64,
        xp_into_level: u64,
        pending_level_ups: u32,
    },
}

impl fmt::Display for NormalStatusError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WrongMode { found } => write!(
                f,
                "Normal combat status requires Normal mode, found {} mode",
                found.name()
            ),
            Self::MissingNormalState => {
                f.write_str("Normal combat status requires authoritative Normal substate")
            }
            Self::NoActiveBoundedWorld => {
                f.write_str("Normal combat status requires an active bounded Normal combat world")
            }
            Self::InvalidNormalState { reason } => {
                write!(f, "invalid authoritative Normal state: {reason}")
            }
            Self::ManaNotFull { current, max } => write!(
                f,
                "ordinary mana display requires current == max, found {current}/{max}"
            ),
            Self::OrdinaryCastManaCostNotZero { cost } => write!(
                f,
                "ordinary automatic spells must have zero verified mana cost, found {cost}"
            ),
            Self::AmbiguousKnownSkills { known } => write!(
                f,
                "bounded Normal status does not choose among {} known opening skills: {known:?}",
                known.len()
            ),
            Self::UnselectedSkillCooldown {
                skill,
                remaining_units,
            } => write!(
                f,
                "unselected opening skill {} has nonzero cooldown {remaining_units}",
                skill.name()
            ),
            Self::InvalidRecharge {
                skill,
                recharge_units,
            } => write!(
                f,
                "opening skill {} recharge {recharge_units} is not a bounded positive base",
                skill.name()
            ),
            Self::InvalidCooldown {
                skill,
                remaining_units,
                recharge_units,
            } => write!(
                f,
                "opening skill {} cooldown {remaining_units} is outside bounded [min, {recharge_units}]",
                skill.name()
            ),
            Self::SkillRuleMismatch { skill } => write!(
                f,
                "verified rule lookup did not return opening skill {}",
                skill.name()
            ),
            Self::InvalidLife {
                current_half,
                max_half,
                reason,
            } => write!(
                f,
                "invalid authoritative half life {current_half}/{max_half}: {reason}"
            ),
            Self::KillsOverflow => f.write_str("bounded Normal kill count overflowed u32"),
            Self::KillsMismatch {
                world_kills,
                view_kills,
            } => write!(
                f,
                "Normal view kill count {view_kills} differs from authoritative dead-actor count {world_kills}"
            ),
            Self::LevelMismatch {
                world_level,
                view_level,
            } => write!(
                f,
                "Normal view level {view_level} differs from authoritative world level {world_level}"
            ),
            Self::InvalidProgress {
                level,
                total_xp,
                xp_into_level,
                pending_level_ups,
            } => write!(
                f,
                "invalid bounded progress level {level}, total_xp {total_xp}, xp_into_level {xp_into_level}, pending_level_ups {pending_level_ups}"
            ),
        }
    }
}

impl std::error::Error for NormalStatusError {}

/// Display meaning of the current ordinary full mana globe.
///
/// This is presentation meaning only, not a cast budget or resource pool.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum NormalManaGlobeMeaning {
    /// The authoritative ordinary globe is full (current == max) and ordinary
    /// automatic spells do not drain it.
    FullManaGlobeNotConsumed,
}

/// Bounded ordinary mana display status.
///
/// Fields are private and there is no public constructor: the only way to
/// obtain a value is the validated [`NormalCombatStatus::from_view`] path
/// (or [`normal_combat_status`]), which requires authoritative ordinary mana
/// current == max, verified zero profile ordinary-cast mana cost and zero
/// world skill-rule mana cost. The values are ordinary display numbers only;
/// there is no mana spend, cast cost, percentage growth, useable resource
/// pool or cast-budget model here.
///
/// External code cannot forge the old public tuple constructor or initialize
/// private fields directly:
///
/// ```compile_fail
/// use d2s_host::NormalManaStatus;
/// let forged = NormalManaStatus::ManaNotConsumedByAutomaticSpells(0, 0);
/// ```
///
/// ```compile_fail
/// use d2s_host::NormalManaStatus;
/// let forged = NormalManaStatus { current: 34, max: 35 };
/// ```
///
/// ```compile_fail
/// use d2s_host::NormalManaStatus;
/// // The private constructor cannot be reached from an external crate.
/// let forged = NormalManaStatus::from_validated_full_globe(34, 35);
/// ```
///
/// The legitimate bounded values are read through [`Self::current`],
/// [`Self::max`], [`Self::is_full_globe_not_consumed`],
/// [`Self::globe_meaning`] and [`Self::info_label`].
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct NormalManaStatus {
    current: u32,
    max: u32,
}

impl NormalManaStatus {
    /// Private construction after the caller validated source full-globe and
    /// zero-cost rules in [`mana_status_from`].
    const fn from_validated_full_globe(current: u32, max: u32) -> Self {
        Self { current, max }
    }

    /// Ordinary displayed current mana.
    pub const fn current(self) -> u32 {
        self.current
    }

    /// Ordinary displayed maximum mana.
    pub const fn max(self) -> u32 {
        self.max
    }

    /// The bounded display meaning of this full ordinary globe.
    pub const fn globe_meaning(self) -> NormalManaGlobeMeaning {
        NormalManaGlobeMeaning::FullManaGlobeNotConsumed
    }

    /// Whether this validated status is the full globe that automatic spells
    /// do not consume. This is re-derived from the private validated display
    /// fields; source validation guarantees `current == max` at construction.
    pub const fn is_full_globe_not_consumed(self) -> bool {
        self.current == self.max
    }

    /// Optional display info-label wording for this bounded mana display.
    /// It is a short ASCII byte label (at most 31 bytes) saying only that the
    /// full globe has no automatic spell spend.
    pub const fn info_label(self) -> &'static str {
        NORMAL_MANA_GLOBE_INFO_LABEL
    }
}

/// Exact cooldown view for the one known opening skill.
///
/// `remaining_units` is the raw authoritative integer unit value using the
/// source `30_000` units/second convention. `ready` is exactly
/// `remaining_units <= 0` for this actually known spell. The ceiling-tick
/// value is an exact display endpoint only and is `0` when ready.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct NormalCooldownStatus {
    remaining_units: i64,
    recharge_units: i64,
    ready: bool,
    remaining_ticks_ceiling: u64,
}

impl NormalCooldownStatus {
    fn new(
        skill: OpeningSkill,
        remaining_units: i64,
        recharge_units: i64,
    ) -> Result<Self, NormalStatusError> {
        if recharge_units <= 0 || recharge_units > MAX_COOLDOWN_UNITS {
            return Err(NormalStatusError::InvalidRecharge {
                skill,
                recharge_units,
            });
        }
        if !(MIN_COOLDOWN_UNITS..=MAX_COOLDOWN_UNITS).contains(&remaining_units)
            || remaining_units > recharge_units
        {
            return Err(NormalStatusError::InvalidCooldown {
                skill,
                remaining_units,
                recharge_units,
            });
        }
        let ready = remaining_units <= 0;
        let remaining_ticks_ceiling = if ready {
            0
        } else {
            let positive = remaining_units as u64;
            let tick_units = TIME_UNITS_PER_TICK as u64;
            positive
                .checked_add(tick_units - 1)
                .and_then(|value| value.checked_div(tick_units))
                .ok_or(NormalStatusError::InvalidCooldown {
                    skill,
                    remaining_units,
                    recharge_units,
                })?
        };
        Ok(Self {
            remaining_units,
            recharge_units,
            ready,
            remaining_ticks_ceiling,
        })
    }

    /// Raw authoritative remaining cooldown units (`<= 0` means ready).
    pub const fn remaining_units(self) -> i64 {
        self.remaining_units
    }

    /// Verified exact base recharge units for this opening skill.
    pub const fn recharge_units(self) -> i64 {
        self.recharge_units
    }

    /// Whether this known spell is ready (`remaining_units <= 0`).
    pub const fn ready(self) -> bool {
        self.ready
    }

    /// Exact endpoint display in ticks: `ceil(max(remaining_units, 0) / 1000)`.
    /// This is not a timer numerator/residue and never models pause/resume
    /// rounding.
    pub const fn remaining_ticks_ceiling(self) -> u64 {
        self.remaining_ticks_ceiling
    }

    /// Source integer time units per second (`30_000`) for informational
    /// conversion only; no floating-point seconds or linear rounding is
    /// exposed as an authoritative rule.
    pub const fn time_units_per_second(self) -> i64 {
        NORMAL_STATUS_TIME_UNITS_PER_SECOND
    }
}

/// One actually known opening skill and its real cooldown status.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct NormalKnownSkillStatus {
    skill: OpeningSkill,
    cooldown: NormalCooldownStatus,
}

impl NormalKnownSkillStatus {
    const fn new(skill: OpeningSkill, cooldown: NormalCooldownStatus) -> Self {
        Self { skill, cooldown }
    }

    /// The closed opening skill actually known and auto-cast by this world.
    pub const fn skill(&self) -> OpeningSkill {
        self.skill
    }

    /// Exact read-only cooldown status for the known opening skill.
    pub const fn cooldown(&self) -> NormalCooldownStatus {
        self.cooldown
    }

    /// Evidenced skill display name (`"Fire Bolt"`, `"Charged Bolt"`,
    /// `"Ice Bolt"`), shared identically by native and WASM consumers.
    pub const fn display_name(&self) -> &'static str {
        self.skill.name()
    }
}

/// Bounded opening skill state: explicitly not learned, or exactly one
/// known opening skill.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum NormalSkillStatus {
    /// The opening card has not been picked yet: no opening skill is known and
    /// no selected Fire Bolt/other fallback is inferred.
    NotLearned,
    /// Exactly one opening skill is known and auto-casts during the world's
    /// skills phase when ready and a valid target exists.
    Known(NormalKnownSkillStatus),
}

impl NormalSkillStatus {
    /// The actually known opening skill, or `None` in the explicit
    /// [`Self::NotLearned`] state.
    pub const fn known_skill(&self) -> Option<OpeningSkill> {
        match self {
            Self::NotLearned => None,
            Self::Known(known) => Some(known.skill()),
        }
    }

    /// Cooldown status of the known opening skill, or `None` when not learned.
    pub const fn cooldown(&self) -> Option<NormalCooldownStatus> {
        match self {
            Self::NotLearned => None,
            Self::Known(known) => Some(known.cooldown()),
        }
    }

    /// Whether an opening skill is actually known.
    pub const fn is_learned(&self) -> bool {
        matches!(self, Self::Known(_))
    }
}

/// Bounded hero life status: authoritative half-point values plus the exact
/// existing `lifeShown` whole-life display pair.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct NormalLifeStatus {
    current_half: u32,
    max_half: u32,
    shown: NormalLifeShown,
}

impl NormalLifeStatus {
    fn from_health(health: HealthHalf) -> Result<Self, NormalStatusError> {
        let current_half = health.current();
        let max_half = health.max();
        if max_half == 0 || current_half > max_half {
            return Err(NormalStatusError::InvalidLife {
                current_half,
                max_half,
                reason: "half health must satisfy 0 <= current <= max and max > 0",
            });
        }
        let shown = normal_life_shown(current_half, max_half);
        if shown.max == 0 || shown.current > shown.max {
            return Err(NormalStatusError::InvalidLife {
                current_half,
                max_half,
                reason: "shown life maximum must be positive and shown current within it",
            });
        }
        Ok(Self {
            current_half,
            max_half,
            shown,
        })
    }

    /// Authoritative current life in half-point units.
    pub const fn current_half(&self) -> u32 {
        self.current_half
    }

    /// Authoritative maximum life in half-point units.
    pub const fn max_half(&self) -> u32 {
        self.max_half
    }

    /// Exact existing display pair: `ceil(current_half / 2)` and
    /// `floor(max_half / 2)`.
    pub const fn shown(&self) -> NormalLifeShown {
        self.shown
    }

    /// Displayed whole life count (`ceil(current_half / 2)`, clamped to max).
    pub const fn current_shown(&self) -> u32 {
        self.shown.current
    }

    /// Displayed whole maximum life (`floor(max_half / 2)`).
    pub const fn max_shown(&self) -> u32 {
        self.shown.max
    }

    /// Whether authoritative half-point current life is positive.
    pub const fn is_alive(&self) -> bool {
        self.current_half > 0
    }
}

/// Bounded world level/experience progress read directly from the active
/// Normal world. Reporting never awards XP or opens a level-up token.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct NormalProgressStatus {
    level: u32,
    total_xp: u64,
    xp_into_level: u64,
    pending_level_ups: u32,
}

impl NormalProgressStatus {
    fn from_world(world: &NormalCombatWorld) -> Result<Self, NormalStatusError> {
        let level = world.level();
        let total_xp = world.total_xp();
        let xp_into_level = world.xp_into_level();
        let pending_level_ups = world.pending_level_ups();
        if level == 0 || xp_into_level > total_xp || pending_level_ups > level.saturating_sub(1) {
            return Err(NormalStatusError::InvalidProgress {
                level,
                total_xp,
                xp_into_level,
                pending_level_ups,
            });
        }
        Ok(Self {
            level,
            total_xp,
            xp_into_level,
            pending_level_ups,
        })
    }

    /// Current bounded hero level.
    pub const fn level(&self) -> u32 {
        self.level
    }

    /// Cumulative collected XP from the authoritative world.
    pub const fn total_xp(&self) -> u64 {
        self.total_xp
    }

    /// XP accumulated into the current level.
    pub const fn xp_into_level(&self) -> u64 {
        self.xp_into_level
    }

    /// Pending level-ups already authoritative in the world; status never
    /// consumes or opens one.
    pub const fn pending_level_ups(&self) -> u32 {
        self.pending_level_ups
    }
}

/// Read-only bounded Normal opening combat status for native/web HUD use.
///
/// All fields are private and only validated values from
/// [`NormalCombatStatus::from_view`] (or [`normal_combat_status`]) can be
/// obtained. It carries only bounded opening facts, not a full class HUD.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct NormalCombatStatus {
    skill: NormalSkillStatus,
    life: NormalLifeStatus,
    kills: u32,
    gold: u64,
    progress: NormalProgressStatus,
    mana: NormalManaStatus,
}

impl NormalCombatStatus {
    /// Read the bounded Normal opening combat status from the real
    /// authoritative [`GameView`]. This performs only immutable reads and
    /// validation; it never mutates state, advances time, consumes RNG or
    /// inspects assets.
    pub fn from_view(view: &GameView<'_>) -> Result<Self, NormalStatusError> {
        if view.mode() != GameModeKind::Normal || !view.is_normal() {
            return Err(NormalStatusError::WrongMode { found: view.mode() });
        }
        let normal = view.normal().ok_or(NormalStatusError::MissingNormalState)?;
        normal
            .validate()
            .map_err(|reason| NormalStatusError::InvalidNormalState { reason })?;
        let world = view
            .normal_world()
            .ok_or(NormalStatusError::NoActiveBoundedWorld)?;

        let skill = skill_status_from(world.skills(), world.rules())?;
        let life = NormalLifeStatus::from_health(world.hero_health())?;

        // Kills are derived from the authoritative bounded world actors and
        // cross-checked against the existing Normal-view mirror; no synthetic
        // global kill counter is consulted.
        let world_kills = world
            .actors()
            .iter()
            .filter(|actor| !actor.health().is_alive())
            .count();
        let world_kills =
            u32::try_from(world_kills).map_err(|_| NormalStatusError::KillsOverflow)?;
        if world_kills != normal.kills {
            return Err(NormalStatusError::KillsMismatch {
                world_kills,
                view_kills: normal.kills,
            });
        }

        let world_level = world.level();
        if world_level != normal.level {
            return Err(NormalStatusError::LevelMismatch {
                world_level,
                view_level: normal.level,
            });
        }
        let progress = NormalProgressStatus::from_world(world)?;

        let mana = mana_status_from(
            normal.mana_current,
            normal.mana_max,
            normal.profile.regular_cast_mana_cost,
            world.rules().mana_cost(),
        )?;

        Ok(Self {
            skill,
            life,
            kills: world_kills,
            gold: normal.run_gold,
            progress,
            mana,
        })
    }

    /// Closed opening skill status: explicit not-learned or exactly one known
    /// skill with its real cooldown.
    pub const fn skill(&self) -> &NormalSkillStatus {
        &self.skill
    }

    /// Bounded half-point life plus exact displayed whole-life pair.
    pub const fn life(&self) -> &NormalLifeStatus {
        &self.life
    }

    /// Bounded Normal run kills (authoritative dead-actor count, cross-checked
    /// with the Normal view mirror).
    pub const fn kills(&self) -> u32 {
        self.kills
    }

    /// Bounded Normal run gold from the Normal substate (zero in this slice;
    /// never synthetic hero currency).
    pub const fn gold(&self) -> u64 {
        self.gold
    }

    /// Bounded world level/experience progress; querying awards nothing.
    pub const fn progress(&self) -> &NormalProgressStatus {
        &self.progress
    }

    /// Bounded ordinary full mana globe display status.
    pub const fn mana(&self) -> NormalManaStatus {
        self.mana
    }

    /// Bounded display meaning of the ordinary full mana globe.
    pub const fn mana_globe_meaning(&self) -> NormalManaGlobeMeaning {
        self.mana.globe_meaning()
    }

    /// Optional info-label wording explaining that ordinary automatic spells
    /// do not drain the displayed full globe.
    pub const fn mana_info_label(&self) -> &'static str {
        self.mana.info_label()
    }
}

/// Free-function entry point equivalent to [`NormalCombatStatus::from_view`].
pub fn normal_combat_status(view: &GameView<'_>) -> Result<NormalCombatStatus, NormalStatusError> {
    NormalCombatStatus::from_view(view)
}

const fn opening_skill_from_kind(kind: SkillKind) -> OpeningSkill {
    match kind {
        SkillKind::FireBolt => OpeningSkill::FireBolt,
        SkillKind::ChargedBolt => OpeningSkill::ChargedBolt,
        SkillKind::IceBolt => OpeningSkill::IceBolt,
    }
}

fn skill_status_from(
    skills: &SkillCastState,
    rules: &SkillRules,
) -> Result<NormalSkillStatus, NormalStatusError> {
    let mut known = Vec::new();
    for kind in SkillKind::ALL {
        let opening = opening_skill_from_kind(kind);
        // Preserve the public mapping as the single closed-skill relation.
        debug_assert_eq!(skill_kind_for_opening(opening), kind);
        let remaining_units = skills.cooldown(kind).remaining_units();
        if !skills.is_known(kind) {
            if remaining_units != 0 {
                return Err(NormalStatusError::UnselectedSkillCooldown {
                    skill: opening,
                    remaining_units,
                });
            }
            continue;
        }
        known.push((opening, kind, remaining_units));
    }

    match known.len() {
        0 => Ok(NormalSkillStatus::NotLearned),
        1 => {
            let (skill, kind, remaining_units) = known[0];
            let rule = rules.skill(kind);
            if rule.kind() != kind {
                return Err(NormalStatusError::SkillRuleMismatch { skill });
            }
            let cooldown =
                NormalCooldownStatus::new(skill, remaining_units, rule.recharge_units())?;
            Ok(NormalSkillStatus::Known(NormalKnownSkillStatus::new(
                skill, cooldown,
            )))
        }
        _ => Err(NormalStatusError::AmbiguousKnownSkills {
            known: known.into_iter().map(|(skill, _, _)| skill).collect(),
        }),
    }
}

fn mana_status_from(
    current: u32,
    max: u32,
    regular_cast_mana_cost: u32,
    rules_mana_cost: u32,
) -> Result<NormalManaStatus, NormalStatusError> {
    if max == 0 {
        return Err(NormalStatusError::InvalidNormalState {
            reason: "ordinary mana maximum must be positive",
        });
    }
    if current != max {
        return Err(NormalStatusError::ManaNotFull { current, max });
    }
    if regular_cast_mana_cost != 0 {
        return Err(NormalStatusError::OrdinaryCastManaCostNotZero {
            cost: regular_cast_mana_cost,
        });
    }
    if rules_mana_cost != 0 {
        return Err(NormalStatusError::OrdinaryCastManaCostNotZero {
            cost: rules_mana_cost,
        });
    }
    Ok(NormalManaStatus::from_validated_full_globe(current, max))
}

#[cfg(test)]
mod tests {
    use super::*;
    use d2s_content::normal_runtime::normal_static_content;

    #[test]
    fn life_status_preserves_exact_half_precision_and_ceil_floor_display() {
        let full = NormalLifeStatus::from_health(HealthHalf::full_life_units(80).unwrap()).unwrap();
        assert_eq!(full.current_half(), 160);
        assert_eq!(full.max_half(), 160);
        assert_eq!(full.current_shown(), 80);
        assert_eq!(full.max_shown(), 80);
        assert!(full.is_alive());

        // Odd half health: ceil(current/2), floor(max/2). A living 1 half is
        // displayed as 1 life, never floored to 0.
        let odd = NormalLifeStatus::from_health(HealthHalf::from_parts(151, 160).unwrap()).unwrap();
        assert_eq!(odd.current_half(), 151);
        assert_eq!(odd.max_half(), 160);
        assert_eq!(odd.current_shown(), 76);
        assert_eq!(odd.max_shown(), 80);
        assert_eq!(odd.shown(), normal_life_shown(151, 160));

        let near_full =
            NormalLifeStatus::from_health(HealthHalf::from_parts(159, 160).unwrap()).unwrap();
        assert_eq!(near_full.current_shown(), 80);
        assert_eq!(near_full.max_shown(), 80);

        let half_point =
            NormalLifeStatus::from_health(HealthHalf::from_parts(1, 160).unwrap()).unwrap();
        assert_eq!(half_point.current_shown(), 1);
        assert_eq!(half_point.max_shown(), 80);
        assert!(half_point.is_alive());

        let dead = NormalLifeStatus::from_health(HealthHalf::from_parts(0, 160).unwrap()).unwrap();
        assert_eq!(dead.current_shown(), 0);
        assert_eq!(dead.max_shown(), 80);
        assert!(!dead.is_alive());

        // Odd maximum floors the displayed max rather than rounding up.
        let odd_max = NormalLifeStatus::from_health(HealthHalf::from_parts(3, 3).unwrap()).unwrap();
        assert_eq!(odd_max.current_shown(), 1);
        assert_eq!(odd_max.max_shown(), 1);
    }

    #[test]
    fn cooldown_status_validates_bounds_and_exact_ceiling_endpoint() {
        let positive = NormalCooldownStatus::new(OpeningSkill::FireBolt, 24_500, 25_500).unwrap();
        assert_eq!(positive.remaining_units(), 24_500);
        assert_eq!(positive.recharge_units(), 25_500);
        assert!(!positive.ready());
        assert_eq!(positive.remaining_ticks_ceiling(), 25);
        assert_eq!(positive.time_units_per_second(), 30_000);

        let exact_multiple =
            NormalCooldownStatus::new(OpeningSkill::ChargedBolt, 40_000, 40_800).unwrap();
        assert_eq!(exact_multiple.remaining_ticks_ceiling(), 40);

        let ready = NormalCooldownStatus::new(OpeningSkill::IceBolt, 0, 36_000).unwrap();
        assert!(ready.ready());
        assert_eq!(ready.remaining_ticks_ceiling(), 0);

        let ready_negative =
            NormalCooldownStatus::new(OpeningSkill::IceBolt, -2_000, 36_000).unwrap();
        assert!(ready_negative.ready());
        assert_eq!(ready_negative.remaining_ticks_ceiling(), 0);

        assert_eq!(
            NormalCooldownStatus::new(OpeningSkill::FireBolt, 0, 0),
            Err(NormalStatusError::InvalidRecharge {
                skill: OpeningSkill::FireBolt,
                recharge_units: 0
            })
        );
        assert_eq!(
            NormalCooldownStatus::new(OpeningSkill::FireBolt, 30_000, 25_500),
            Err(NormalStatusError::InvalidCooldown {
                skill: OpeningSkill::FireBolt,
                remaining_units: 30_000,
                recharge_units: 25_500
            })
        );
        assert_eq!(
            NormalCooldownStatus::new(OpeningSkill::FireBolt, MAX_COOLDOWN_UNITS + 1, 25_500),
            Err(NormalStatusError::InvalidCooldown {
                skill: OpeningSkill::FireBolt,
                remaining_units: MAX_COOLDOWN_UNITS + 1,
                recharge_units: 25_500
            })
        );
    }

    #[test]
    fn skill_status_reads_actual_known_mask_rules_and_rejects_ambiguity() {
        let content = normal_static_content().expect("verified normal runtime bundle");
        let rules = SkillRules::from_manifest(content.opening_manifest()).unwrap();

        let none = SkillCastState::new([false, false, false]);
        assert_eq!(
            skill_status_from(&none, &rules).unwrap(),
            NormalSkillStatus::NotLearned
        );

        for (kind, opening, recharge) in [
            (SkillKind::FireBolt, OpeningSkill::FireBolt, 25_500),
            (SkillKind::ChargedBolt, OpeningSkill::ChargedBolt, 40_800),
            (SkillKind::IceBolt, OpeningSkill::IceBolt, 36_000),
        ] {
            let mut known = [false; 3];
            known[kind.index()] = true;
            let status = skill_status_from(&SkillCastState::new(known), &rules).unwrap();
            let NormalSkillStatus::Known(known_status) = status else {
                panic!("expected exactly one known opening skill");
            };
            assert_eq!(known_status.skill(), opening);
            assert_eq!(known_status.display_name(), opening.name());
            let cooldown = known_status.cooldown();
            assert_eq!(cooldown.remaining_units(), 0);
            assert_eq!(cooldown.recharge_units(), recharge);
            assert!(cooldown.ready());
            assert_eq!(cooldown.remaining_ticks_ceiling(), 0);
        }

        let ambiguous = SkillCastState::new([true, true, false]);
        assert_eq!(
            skill_status_from(&ambiguous, &rules),
            Err(NormalStatusError::AmbiguousKnownSkills {
                known: vec![OpeningSkill::FireBolt, OpeningSkill::ChargedBolt]
            })
        );
    }

    #[test]
    fn mana_status_requires_authoritative_full_globe_and_zero_cost_rule() {
        let status = mana_status_from(35, 35, 0, 0).unwrap();
        assert_eq!(status.current(), 35);
        assert_eq!(status.max(), 35);
        assert_eq!(status.current(), status.max());
        assert_eq!(
            status.globe_meaning(),
            NormalManaGlobeMeaning::FullManaGlobeNotConsumed
        );
        assert!(status.is_full_globe_not_consumed());
        assert_eq!(
            status.is_full_globe_not_consumed(),
            status.current() == status.max()
        );
        assert_eq!(status.info_label(), NORMAL_MANA_GLOBE_INFO_LABEL);

        assert_eq!(
            mana_status_from(0, 0, 0, 0),
            Err(NormalStatusError::InvalidNormalState {
                reason: "ordinary mana maximum must be positive"
            })
        );
        assert_eq!(
            mana_status_from(34, 35, 0, 0),
            Err(NormalStatusError::ManaNotFull {
                current: 34,
                max: 35
            })
        );
        assert_eq!(
            mana_status_from(35, 35, 1, 0),
            Err(NormalStatusError::OrdinaryCastManaCostNotZero { cost: 1 })
        );
        assert_eq!(
            mana_status_from(35, 35, 0, 1),
            Err(NormalStatusError::OrdinaryCastManaCostNotZero { cost: 1 })
        );
    }

    #[test]
    fn mana_globe_info_label_stays_bounded_short_ascii_shape() {
        let label = NORMAL_MANA_GLOBE_INFO_LABEL;
        assert_eq!(label, "Full mana; no automatic spend");
        assert_eq!(label.len(), 29);
        assert!(
            label.len() <= 31,
            "label must fit the bounded 31-byte contract"
        );
        assert!(
            label.is_ascii(),
            "byte label must be ASCII-safe for renderers"
        );
        assert_eq!(label.chars().count(), label.len());
        assert_eq!(
            std::str::from_utf8(label.as_bytes()).expect("UTF-8 label"),
            label
        );
        assert!(!label.chars().any(char::is_control));
        assert_eq!(label.trim(), label);
        assert!(!label.contains('%'));
        assert!(!label.contains('/'));
        assert!(!label.contains("mana:"));
        assert!(!label.contains("MP"));
    }
}
