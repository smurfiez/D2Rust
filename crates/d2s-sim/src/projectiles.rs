//! Source-backed friendly projectile update for the Sorceress opening skills.
//!
//! # Evidence
//!
//! Pinned build `20261224.1` (`b9cdbd537`), read-only modules
//! `/src/game/effects.ts`, `/src/game/classes/sorceress.ts`,
//! `/src/game/combat.ts` and `/src/game/skills.ts`:
//!
//! - `shoot()` spawns at the hero point with no muzzle offset, `timer = 0`,
//!   `hits = new Set()`, `pierce = o.pierce ?? 0`, and velocity
//!   `(cos(angle) * speed, sin(angle) * speed)`.
//! - `updateProjectiles(world, dt)` iterates projectiles in stable spawn
//!   order, and for each live projectile first does `p.life -= dt`,
//!   `p.timer -= dt`, `p.age += dt`, `p.onFly?.(...)`, then checks
//!   `if (p.life <= 0) remove; continue;` (expiry happens before any motion
//!   and collision). `onFly` is Charged Bolt's `jitter`: `if (p.timer > 0)
//!   return; p.timer = .08; rotateVelocity(p, (simRandom() - .5) * 2 *
//!   0.5)`. With `timer = 0` the first projectile update draws immediately
//!   (`0 - dt <= 0`, then reset to `0.08 s = 2400` units, discarding the
//!   tick overshoot), so at 30 Hz the jitter draw cadence is every three
//!   ticks (`2400 - 1000 = 1400`, `400`, then `-600 -> reset 2400`).
//! - A 30 Hz tick moves a projectile in `sweeps(dt) = 2` half steps of
//!   `dt / 2 = 1/60 s`; after each half-step `hitEnemies` checks every body
//!   with inclusive `(e.x - p.x)^2 + (e.y - p.y)^2 <= (p.radius + e.radius)^2`.
//!   `hitEnemy` skips dead actors and actors already in `p.hits`, adds the
//!   target id before damage, and removes the projectile when
//!   `p.pierce-- <= 0` (equivalently: `hits_remaining = pierce + 1` starts at
//!   1 for Fire/Charged and 2 for Ice, decrements per distinct hit, and
//!   removes at 0). Ice Bolt therefore pierces once (survives the first
//!   distinct hit, expires on the second), and separate Charged Bolt sparks
//!   can each hit the same actor because each keeps its own hit-id set.
//! - `damageEnemy` receives the integer level-1 hit damage, element and
//!   `chill` (Ice Bolt `1.2 s`). This module never mutates actor health; it
//!   returns ordered [`DamageRecord`] hits and [`ChillMetadata`] for the
//!   actor phase (`LIFE_PER_HP`/Rat Health and resistance/chill rules belong
//!   to that phase). No fractional HP or unknown-skill default damage exists.
//!
//! # Determinism and precision policy
//!
//! - One authoritative update is one fixed 30 Hz tick with two half steps.
//!   No Bevy time, asset frame or wall clock enters.
//! - Direction is a quantized `Turn`; the velocity direction is
//!   `UnitVector::from_turn` from the owned `d2s_model::geometry` Q16.16
//!   sine/cosine table (component error at most 1 raw unit; angle error at
//!   most 1/65_536 turn). Charged Bolt fan/veer deltas are wrapped `Turn`
//!   additions computed by [`crate::skill_casts`] integer quantization.
//! - A half-step displacement is exact rational raw `unit_component_raw *
//!   speed / 60` per axis. A per-projectile remainder in `0..60` carries the
//!   fractional `.2`/`.333...` raw numerator between half steps using
//!   Euclidean division, so the long-term rate is exact (for an east
//!   projectile, 60 half steps advance exactly `speed_units_per_second` world
//!   units) and no per-step remainder is discarded. The bounded remainder is
//!   part of the snapshot for faithful continuation. For an integral
//!   per-halfstep magnitude such as Fire Bolt's `7` units this equals the
//!   model's intentional nearest `UnitVector::scaled` velocity; the residual
//!   is required only where the exact velocity has a fractional raw subunit
//!   (Charged Bolt `.2`, Ice Bolt `.333...`), where per-call nearest rounding
//!   would discard the remainder. `UnitVector::bounded_scaled` is a static
//!   movement gate for hero click/keyboard motion, not a velocity integrator,
//!   and is deliberately not used here.
//! - Every arithmetic result is checked. Overflow or leaving the bounded
//!   Q16.16 world range fails with [`ProjectileError::Bounds`] or
//!   [`ProjectileError::Math`] and rolls back the entire update (storage, RNG
//!   and emitted events). Nothing is clamped, wrapped or truncated
//!   silently. The timer decrement is bounds-checked before assignment or
//!   any jitter draw, so a valid stored timer at the lower bound
//!   `-MAX_PROJECTILE_TIME_UNITS` fails typedly with full rollback instead of
//!   committing an unserializable timer; `-MAX + 1000` still decrements to
//!   `-MAX` normally. Snapshot timer bounds compare both ends without
//!   `i64::abs`, so `i64::MIN` is a typed rejection in debug and release
//!   (never a panic or wrapped acceptance).
//! - Per-skill invariants from the verified level-1 content are enforced on
//!   [`ProjectileSpawn`], on snapshot deserialization/validation and before
//!   each update step: Fire Bolt has no jitter, zero chill, pierce 0 and one
//!   remaining hit with an empty hit history; Charged Bolt requires the one
//!   verified jitter rule (one draw, `2400`-unit reset, 0.5-rad veer), zero
//!   chill, pierce 0 and one remaining hit with empty history; Ice Bolt has
//!   no jitter, the verified `36_000`-unit chill, pierce 1 and a history of
//!   `2 - hits_remaining` distinct hit ids (`hits_remaining` in `1..=2`).
//!   Invalid state fails with [`ProjectileError::Bounds`] before id
//!   allocation/RNG/position mutation or [`ProjectileError::InvalidSnapshot`]
//!   on stored JSON; no public spawn helper can override pierce or hit ids.
//! - Gameplay RNG draws use the named `gameplay` stream's raw `u32` payload
//!   directly (no float conversion). One update is transactional: all RNG
//!   advances are staged on a clone and committed only after every projectile
//!   completes, so a failure mid-jitter does not double-consume or partially
//!   consume RNG.
//!
//! # Snapshot
//!
//! [`ProjectileStore`] serializes strictly (`deny_unknown_fields`) with an
//! explicit schema version, bounded integer fields and all per-projectile
//! continuation state (position, direction, speed/damage/radius/lifetime,
//! life/timer units, remaining hits, sorted deduplicated hit ids, motion
//! remainders and jitter parameters). Deserialization validates the schema,
//! ordered unique ids, `id < next_id`, positive remaining life, remaining
//! hits, hit-id order, bounded time values, remainders within `0..60` and
//! jitter bounds; malformed or out-of-range snapshots fail explicitly.
//!
//! # Integration boundary
//!
//! The integration parent calls [`crate::skill_casts::step_skill_casts`] in
//! the skills phase and then [`step_projectiles`] in the same tick's friendly
//! projectile phase. Actor HP/chill application, timers, enemy AI, drops and
//! saves are outside this module.

use std::collections::BTreeSet;
use std::fmt;

use d2s_model::geometry::{GeometryError, TURN_FULL, Turn, UnitVector, WorldCoord, WorldPoint};
use serde::de::Error as DeError;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::ids::{FoeId, MAX_SAFE_INTEGER, TIME_UNITS_PER_TICK, Tick};
use crate::rng::{RngError, RngStreams};
use crate::skill_casts::{
    Element, PipelinePhase, SkillKind, TargetActor, apply_turn_delta, centered_u32_to_turn_offset,
    draw_gameplay_raw,
};

/// Schema version of the serialized [`ProjectileStore`] snapshot.
pub const PROJECTILE_SCHEMA_VERSION: u32 = 1;

/// Number of half-step collision sweeps per fixed 30 Hz tick (`sweeps(dt) = 2`).
pub const HALF_STEPS_PER_TICK: u8 = 2;

/// Denominator of the exact half-step motion rate:
/// `raw_step = unit_component_raw * speed_units_per_second / 60` where
/// `60 = 30 ticks/s * 2 half steps/tick`.
pub const HALF_STEP_DENOMINATOR: i64 = 60;

/// Largest bounded projectile time value in integer units (`MAX_SAFE_INTEGER`).
pub const MAX_PROJECTILE_TIME_UNITS: i64 = MAX_SAFE_INTEGER as i64;

/// Verified level-1 Fire Bolt projectile count (`projectile_count_at_level_1`).
pub const FIRE_BOLT_PROJECTILE_COUNT: u32 = 1;
/// Verified level-1 Ice Bolt projectile count (`projectile_count_at_level_1`).
pub const ICE_BOLT_PROJECTILE_COUNT: u32 = 1;
/// Verified level-1 Fire Bolt pierce count (`pierce_count = 0`).
pub const FIRE_BOLT_PIERCE_COUNT: u32 = 0;
/// Verified level-1 Charged Bolt pierce count (`pierce_count = 0`).
pub const CHARGED_BOLT_PIERCE_COUNT: u32 = 0;
/// Verified level-1 Ice Bolt pierce count (`pierce_count = 1`).
pub const ICE_BOLT_PIERCE_COUNT: u32 = 1;
/// Fire Bolt carries no chill (`chill_units = 0`).
pub const FIRE_BOLT_CHILL_UNITS: i64 = 0;
/// Charged Bolt carries no chill (`chill_units = 0`).
pub const CHARGED_BOLT_CHILL_UNITS: i64 = 0;
/// Verified Ice Bolt chill duration in integer time units (`1.2 s = 36_000`).
pub const ICE_BOLT_CHILL_UNITS: i64 = 36_000;
/// Verified Charged Bolt fan half-angle in turn positions (`0.6 rad`).
pub const CHARGED_BOLT_FAN_HALF_TURN: u32 = 6_258;
/// Verified Charged Bolt jitter veer half-angle in turn positions (`0.5 rad`).
pub const CHARGED_BOLT_VEER_HALF_TURN: u32 = 5_215;
/// Verified Charged Bolt jitter draws per live spark when the timer expires.
pub const CHARGED_BOLT_JITTER_DRAWS_PER_TICK: u32 = 1;
/// Verified Charged Bolt jitter timer reset in integer time units (`0.08 s`).
pub const CHARGED_BOLT_JITTER_RESET_UNITS: i64 = 2_400;

/// Stable monotonic projectile identity allocated by [`ProjectileStore`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[repr(transparent)]
#[serde(transparent)]
pub struct ProjectileId(u64);

impl ProjectileId {
    pub const fn new(raw: u64) -> ProjectileId {
        ProjectileId(raw)
    }

    pub const fn get(self) -> u64 {
        self.0
    }
}

/// Charged Bolt's per-projectile jitter rule stored on each projectile for
/// faithful continuation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JitterSpec {
    /// Draws per live spark when the timer expires; pinned source uses 1.
    pub draws_per_tick: u32,
    /// Reset to `2400` units (`0.08 s`) when the timer reaches zero.
    pub timer_reset_units: i64,
    /// Veer half-angle quantized to turn positions (`5215` for `0.5 rad`).
    pub veer_half_turn: u32,
}

/// The one verified Charged Bolt jitter rule for this opening slice.
pub const CHARGED_BOLT_JITTER: JitterSpec = JitterSpec {
    draws_per_tick: CHARGED_BOLT_JITTER_DRAWS_PER_TICK,
    timer_reset_units: CHARGED_BOLT_JITTER_RESET_UNITS,
    veer_half_turn: CHARGED_BOLT_VEER_HALF_TURN,
};

/// Verified per-skill pierce count for the three opening projectiles.
const fn expected_pierce_count(skill: SkillKind) -> u32 {
    match skill {
        SkillKind::FireBolt => FIRE_BOLT_PIERCE_COUNT,
        SkillKind::ChargedBolt => CHARGED_BOLT_PIERCE_COUNT,
        SkillKind::IceBolt => ICE_BOLT_PIERCE_COUNT,
    }
}

/// Verified per-skill chill time units for the three opening projectiles.
const fn expected_chill_units(skill: SkillKind) -> i64 {
    match skill {
        SkillKind::FireBolt => FIRE_BOLT_CHILL_UNITS,
        SkillKind::ChargedBolt => CHARGED_BOLT_CHILL_UNITS,
        SkillKind::IceBolt => ICE_BOLT_CHILL_UNITS,
    }
}

/// Verified per-skill jitter rule: only Charged Bolt jitters in this slice.
const fn expected_jitter(skill: SkillKind) -> Option<JitterSpec> {
    match skill {
        SkillKind::ChargedBolt => Some(CHARGED_BOLT_JITTER),
        SkillKind::FireBolt | SkillKind::IceBolt => None,
    }
}

/// Typed projectile failure. Every variant is returned before caller-visible
/// mutation; the public update/ spawn transaction rolls everything back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProjectileError {
    /// A requested piece of projectile state/content was missing.
    Missing { field: &'static str },
    /// A named gameplay RNG draw failed at its boundary.
    Rng(RngError),
    /// Owned-geometry arithmetic failed explicitly.
    Math(GeometryError),
    /// A bounded integer field was outside its documented range.
    Bounds { field: &'static str, detail: String },
    /// Snapshot schema version did not match.
    Schema { expected: u32, found: u32 },
    /// A serialized/provided snapshot violated an invariant.
    InvalidSnapshot(String),
}

impl fmt::Display for ProjectileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ProjectileError::Missing { field } => {
                write!(f, "missing projectile field or state: {field}")
            }
            ProjectileError::Rng(error) => write!(f, "projectile RNG error: {error}"),
            ProjectileError::Math(error) => write!(f, "projectile geometry error: {error}"),
            ProjectileError::Bounds { field, detail } => {
                write!(f, "projectile value {field} is out of bounds: {detail}")
            }
            ProjectileError::Schema { expected, found } => write!(
                f,
                "projectile snapshot schema mismatch: expected {expected}, found {found}"
            ),
            ProjectileError::InvalidSnapshot(detail) => {
                write!(f, "invalid projectile snapshot: {detail}")
            }
        }
    }
}

impl std::error::Error for ProjectileError {}

impl From<RngError> for ProjectileError {
    fn from(error: RngError) -> Self {
        ProjectileError::Rng(error)
    }
}

impl From<GeometryError> for ProjectileError {
    fn from(error: GeometryError) -> Self {
        ProjectileError::Math(error)
    }
}

fn bounds(field: &'static str, detail: impl Into<String>) -> ProjectileError {
    ProjectileError::Bounds {
        field,
        detail: detail.into(),
    }
}

/// Command payload for spawning one projectile from the skills phase.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectileSpawn {
    pub skill: SkillKind,
    pub element: Element,
    /// Exact hero point at cast time (no muzzle offset).
    pub origin: WorldPoint,
    pub direction: Turn,
    pub speed_units_per_second: u32,
    /// Integer level-1 damage from the verified opening-skill record.
    pub damage: u32,
    pub radius: WorldCoord,
    pub lifetime_units: i64,
    pub pierce_count: u32,
    pub chill_units: i64,
    pub jitter: Option<JitterSpec>,
}

/// Authoritative live projectile state with private invariants.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Projectile {
    id: ProjectileId,
    skill: SkillKind,
    element: Element,
    position: WorldPoint,
    direction: Turn,
    speed_units_per_second: u32,
    damage: u32,
    radius: WorldCoord,
    life_units: i64,
    timer_units: i64,
    hits_remaining: u32,
    chill_units: i64,
    hit_ids: Vec<FoeId>,
    residual_x: u16,
    residual_y: u16,
    jitter: Option<JitterSpec>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawProjectile {
    id: ProjectileId,
    skill: SkillKind,
    element: Element,
    position: WorldPoint,
    direction: Turn,
    speed_units_per_second: u32,
    damage: u32,
    radius: WorldCoord,
    life_units: i64,
    timer_units: i64,
    hits_remaining: u32,
    chill_units: i64,
    hit_ids: Vec<FoeId>,
    residual_x: u16,
    residual_y: u16,
    jitter: Option<JitterSpec>,
}

impl Projectile {
    pub const fn id(&self) -> ProjectileId {
        self.id
    }

    pub const fn skill(&self) -> SkillKind {
        self.skill
    }

    pub const fn element(&self) -> Element {
        self.element
    }

    pub const fn position(&self) -> WorldPoint {
        self.position
    }

    pub const fn direction(&self) -> Turn {
        self.direction
    }

    pub const fn speed_units_per_second(&self) -> u32 {
        self.speed_units_per_second
    }

    pub const fn damage(&self) -> u32 {
        self.damage
    }

    pub const fn radius(&self) -> WorldCoord {
        self.radius
    }

    pub const fn life_units(&self) -> i64 {
        self.life_units
    }

    pub const fn timer_units(&self) -> i64 {
        self.timer_units
    }

    /// Remaining distinct-target hits before removal (`pierce + 1` at spawn;
    /// Ice Bolt drains 2 -> 1 -> 0, Fire/Charged 1 -> 0).
    pub const fn hits_remaining(&self) -> u32 {
        self.hits_remaining
    }

    pub const fn chill_units(&self) -> i64 {
        self.chill_units
    }

    /// Stable sorted, deduplicated target ids already hit by this projectile.
    pub fn hit_ids(&self) -> &[FoeId] {
        &self.hit_ids
    }

    pub const fn residual_x(&self) -> u16 {
        self.residual_x
    }

    pub const fn residual_y(&self) -> u16 {
        self.residual_y
    }

    pub const fn jitter(&self) -> Option<JitterSpec> {
        self.jitter
    }

    fn validate_fields(&self) -> Result<(), ProjectileError> {
        let invalid = |detail: String| ProjectileError::InvalidSnapshot(detail);
        if self.id.get() == 0 {
            return Err(invalid("projectile id must be non-zero".to_owned()));
        }
        if self.element != self.skill.element() {
            return Err(invalid(format!(
                "projectile element {:?} does not match skill {:?}",
                self.element, self.skill
            )));
        }
        if self.damage == 0 {
            return Err(invalid("projectile damage must be positive".to_owned()));
        }
        if self.speed_units_per_second == 0 {
            return Err(invalid("projectile speed must be positive".to_owned()));
        }
        if self.radius.raw() < 0 {
            return Err(invalid("projectile radius must be non-negative".to_owned()));
        }
        if self.life_units <= 0 || self.life_units > MAX_PROJECTILE_TIME_UNITS {
            return Err(invalid(format!(
                "projectile life units {} outside (0, {MAX_PROJECTILE_TIME_UNITS}]",
                self.life_units
            )));
        }
        // Compare both ends directly: `i64::MIN.abs()` panics in debug and
        // wraps in release, while this rejects both `i64::MIN` and
        // `i64::MAX` as typed snapshot errors on every profile.
        if self.timer_units < -MAX_PROJECTILE_TIME_UNITS
            || self.timer_units > MAX_PROJECTILE_TIME_UNITS
        {
            return Err(invalid(format!(
                "projectile timer units {} outside [-{MAX_PROJECTILE_TIME_UNITS}, {MAX_PROJECTILE_TIME_UNITS}]",
                self.timer_units
            )));
        }
        if self.hits_remaining == 0 {
            return Err(invalid(
                "live projectile must have at least one remaining hit".to_owned(),
            ));
        }
        if self.chill_units < 0 || self.chill_units > MAX_PROJECTILE_TIME_UNITS {
            return Err(invalid(format!(
                "projectile chill units {} outside [0, {MAX_PROJECTILE_TIME_UNITS}]",
                self.chill_units
            )));
        }
        if i64::from(self.residual_x) >= HALF_STEP_DENOMINATOR
            || i64::from(self.residual_y) >= HALF_STEP_DENOMINATOR
        {
            return Err(invalid(format!(
                "projectile motion remainders ({}, {}) must be in 0..{HALF_STEP_DENOMINATOR}",
                self.residual_x, self.residual_y
            )));
        }
        for pair in self.hit_ids.windows(2) {
            if pair[0] >= pair[1] {
                return Err(invalid(
                    "projectile hit ids must be strictly ascending and unique".to_owned(),
                ));
            }
        }
        if let Some(jitter) = self.jitter {
            validate_jitter(&jitter)
                .map_err(|error| invalid(format!("projectile jitter rule is invalid: {error}")))?;
        }
        let expected_pierce = expected_pierce_count(self.skill);
        let total_strikes = expected_pierce
            .checked_add(1)
            .ok_or_else(|| invalid("skill strike total overflow".to_owned()))?;
        if self.chill_units != expected_chill_units(self.skill) {
            return Err(invalid(format!(
                "projectile {:?} chill units {} do not match the verified {} units",
                self.skill,
                self.chill_units,
                expected_chill_units(self.skill)
            )));
        }
        if self.hits_remaining > total_strikes {
            return Err(invalid(format!(
                "projectile {:?} hits_remaining {} exceeds the verified total of {total_strikes} strikes",
                self.skill, self.hits_remaining
            )));
        }
        let history_len = u32::try_from(self.hit_ids.len())
            .map_err(|_| invalid("projectile hit id history length overflow".to_owned()))?;
        if history_len.checked_add(self.hits_remaining) != Some(total_strikes) {
            return Err(invalid(format!(
                "projectile {:?} hit history length {history_len} plus remaining hits {} must equal the verified total of {total_strikes} strikes",
                self.skill, self.hits_remaining
            )));
        }
        if self.jitter != expected_jitter(self.skill) {
            return Err(invalid(format!(
                "projectile {:?} jitter rule does not match its verified skill rule",
                self.skill
            )));
        }
        Ok(())
    }
}

impl<'de> Deserialize<'de> for Projectile {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = RawProjectile::deserialize(deserializer)?;
        let projectile = Projectile {
            id: raw.id,
            skill: raw.skill,
            element: raw.element,
            position: raw.position,
            direction: raw.direction,
            speed_units_per_second: raw.speed_units_per_second,
            damage: raw.damage,
            radius: raw.radius,
            life_units: raw.life_units,
            timer_units: raw.timer_units,
            hits_remaining: raw.hits_remaining,
            chill_units: raw.chill_units,
            hit_ids: raw.hit_ids,
            residual_x: raw.residual_x,
            residual_y: raw.residual_y,
            jitter: raw.jitter,
        };
        projectile.validate_fields().map_err(D::Error::custom)?;
        Ok(projectile)
    }
}

fn validate_jitter(jitter: &JitterSpec) -> Result<(), ProjectileError> {
    if jitter.draws_per_tick != 1 {
        return Err(bounds(
            "jitter.draws_per_tick",
            format!(
                "pinned Charged Bolt jitter draws once per live spark, found {}",
                jitter.draws_per_tick
            ),
        ));
    }
    if jitter.timer_reset_units <= 0 || jitter.timer_reset_units > MAX_PROJECTILE_TIME_UNITS {
        return Err(bounds(
            "jitter.timer_reset_units",
            format!(
                "jitter reset units {} outside (0, {MAX_PROJECTILE_TIME_UNITS}]",
                jitter.timer_reset_units
            ),
        ));
    }
    if jitter.veer_half_turn > TURN_FULL / 2 {
        return Err(bounds(
            "jitter.veer_half_turn",
            format!(
                "jitter half turn {} exceeds half a turn ({})",
                jitter.veer_half_turn,
                TURN_FULL / 2
            ),
        ));
    }
    Ok(())
}

fn validate_spawn(spawn: &ProjectileSpawn) -> Result<u32, ProjectileError> {
    if spawn.element != spawn.skill.element() {
        return Err(bounds(
            "spawn.element",
            format!(
                "element {:?} does not match skill {:?}",
                spawn.element, spawn.skill
            ),
        ));
    }
    if spawn.damage == 0 {
        return Err(bounds("spawn.damage", "damage must be positive"));
    }
    if spawn.speed_units_per_second == 0 {
        return Err(bounds(
            "spawn.speed_units_per_second",
            "speed must be positive",
        ));
    }
    if spawn.radius.raw() < 0 {
        return Err(bounds("spawn.radius", "radius must be non-negative"));
    }
    if spawn.lifetime_units <= 0 || spawn.lifetime_units > MAX_PROJECTILE_TIME_UNITS {
        return Err(bounds(
            "spawn.lifetime_units",
            format!(
                "lifetime {} outside (0, {MAX_PROJECTILE_TIME_UNITS}]",
                spawn.lifetime_units
            ),
        ));
    }
    if spawn.chill_units < 0 || spawn.chill_units > MAX_PROJECTILE_TIME_UNITS {
        return Err(bounds(
            "spawn.chill_units",
            format!(
                "chill {} outside [0, {MAX_PROJECTILE_TIME_UNITS}]",
                spawn.chill_units
            ),
        ));
    }
    if let Some(jitter) = spawn.jitter {
        validate_jitter(&jitter)?;
    }
    // Per-skill projectile invariants from the verified level-1 opening
    // record. A custom fixture cannot smuggle a Fire jitter/chill/pierce,
    // a Charged chill/non-jitter form or an Ice extra pierce/chill through
    // `ProjectileSpawn`; invalid input fails before any id allocation or
    // state change.
    match spawn.skill {
        SkillKind::FireBolt => {
            if spawn.jitter.is_some() {
                return Err(bounds("spawn.jitter", "Fire Bolt has no jitter rule"));
            }
            if spawn.chill_units != FIRE_BOLT_CHILL_UNITS {
                return Err(bounds(
                    "spawn.chill_units",
                    format!(
                        "Fire Bolt chill units must be {FIRE_BOLT_CHILL_UNITS}, found {}",
                        spawn.chill_units
                    ),
                ));
            }
            if spawn.pierce_count != FIRE_BOLT_PIERCE_COUNT {
                return Err(bounds(
                    "spawn.pierce_count",
                    format!(
                        "Fire Bolt pierce count must be {FIRE_BOLT_PIERCE_COUNT}, found {}",
                        spawn.pierce_count
                    ),
                ));
            }
        }
        SkillKind::ChargedBolt => {
            if spawn.jitter != Some(CHARGED_BOLT_JITTER) {
                return Err(bounds(
                    "spawn.jitter",
                    "Charged Bolt requires the verified fan/jitter rule",
                ));
            }
            if spawn.chill_units != CHARGED_BOLT_CHILL_UNITS {
                return Err(bounds(
                    "spawn.chill_units",
                    format!(
                        "Charged Bolt chill units must be {CHARGED_BOLT_CHILL_UNITS}, found {}",
                        spawn.chill_units
                    ),
                ));
            }
            if spawn.pierce_count != CHARGED_BOLT_PIERCE_COUNT {
                return Err(bounds(
                    "spawn.pierce_count",
                    format!(
                        "Charged Bolt pierce count must be {CHARGED_BOLT_PIERCE_COUNT}, found {}",
                        spawn.pierce_count
                    ),
                ));
            }
        }
        SkillKind::IceBolt => {
            if spawn.jitter.is_some() {
                return Err(bounds("spawn.jitter", "Ice Bolt has no jitter rule"));
            }
            if spawn.chill_units != ICE_BOLT_CHILL_UNITS {
                return Err(bounds(
                    "spawn.chill_units",
                    format!(
                        "Ice Bolt chill units must be {ICE_BOLT_CHILL_UNITS}, found {}",
                        spawn.chill_units
                    ),
                ));
            }
            if spawn.pierce_count != ICE_BOLT_PIERCE_COUNT {
                return Err(bounds(
                    "spawn.pierce_count",
                    format!(
                        "Ice Bolt pierce count must be {ICE_BOLT_PIERCE_COUNT}, found {}",
                        spawn.pierce_count
                    ),
                ));
            }
        }
    }
    spawn.pierce_count.checked_add(1).ok_or_else(|| {
        bounds(
            "spawn.pierce_count",
            "pierce count overflows remaining hits",
        )
    })
}

/// Stable creation event for one spawned projectile.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectileCreated {
    pub id: ProjectileId,
    pub skill: SkillKind,
    pub element: Element,
    pub position: WorldPoint,
    pub direction: Turn,
    pub speed_units_per_second: u32,
    pub damage: u32,
    pub radius: WorldCoord,
    pub lifetime_units: i64,
    pub hits_remaining: u32,
    pub chill_units: i64,
    pub jitter: Option<JitterSpec>,
}

/// Stable ordered store of live projectiles with monotonic ids.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectileStore {
    next_id: u64,
    projectiles: Vec<Projectile>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawProjectileStore {
    schema_version: u32,
    next_id: u64,
    projectiles: Vec<Projectile>,
}

impl Default for ProjectileStore {
    fn default() -> Self {
        Self::new()
    }
}

impl ProjectileStore {
    /// Empty store; the first allocated id is `1`.
    pub const fn new() -> Self {
        Self {
            next_id: 1,
            projectiles: Vec::new(),
        }
    }

    pub fn projectiles(&self) -> &[Projectile] {
        &self.projectiles
    }

    pub fn len(&self) -> usize {
        self.projectiles.len()
    }

    pub fn is_empty(&self) -> bool {
        self.projectiles.is_empty()
    }

    pub const fn next_id(&self) -> u64 {
        self.next_id
    }

    pub fn get(&self, id: ProjectileId) -> Option<&Projectile> {
        self.projectiles
            .binary_search_by_key(&id.get(), |projectile| projectile.id.get())
            .ok()
            .map(|index| &self.projectiles[index])
    }

    /// Typed missing-projectile lookup for callers that need an error.
    pub fn get_required(&self, id: ProjectileId) -> Result<&Projectile, ProjectileError> {
        self.get(id).ok_or(ProjectileError::Missing {
            field: "projectile",
        })
    }

    /// Allocate the next stable id and spawn one projectile at `spawn.origin`
    /// with zero residual and timer. Validation happens before any mutation;
    /// an error leaves the store unchanged.
    pub fn spawn(&mut self, spawn: ProjectileSpawn) -> Result<ProjectileCreated, ProjectileError> {
        let hits_remaining = validate_spawn(&spawn)?;
        if self.next_id >= MAX_SAFE_INTEGER {
            return Err(bounds(
                "next_projectile_id",
                "projectile id space exhausted at the exact safe-integer bound",
            ));
        }
        let id = ProjectileId::new(self.next_id);
        let projectile = Projectile {
            id,
            skill: spawn.skill,
            element: spawn.element,
            position: spawn.origin,
            direction: spawn.direction,
            speed_units_per_second: spawn.speed_units_per_second,
            damage: spawn.damage,
            radius: spawn.radius,
            life_units: spawn.lifetime_units,
            timer_units: 0,
            hits_remaining,
            chill_units: spawn.chill_units,
            hit_ids: Vec::new(),
            residual_x: 0,
            residual_y: 0,
            jitter: spawn.jitter,
        };
        // Re-check every per-skill invariant on the constructed fresh
        // projectile before consuming the stable id or mutating the store.
        projectile.validate_fields()?;
        let created = ProjectileCreated {
            id,
            skill: projectile.skill,
            element: projectile.element,
            position: projectile.position,
            direction: projectile.direction,
            speed_units_per_second: projectile.speed_units_per_second,
            damage: projectile.damage,
            radius: projectile.radius,
            lifetime_units: projectile.life_units,
            hits_remaining,
            chill_units: projectile.chill_units,
            jitter: projectile.jitter,
        };
        self.next_id = self
            .next_id
            .checked_add(1)
            .ok_or_else(|| bounds("next_projectile_id", "projectile id counter overflow"))?;
        self.projectiles.push(projectile);
        Ok(created)
    }

    /// Validate all persisted invariants (schema is validated by
    /// deserialization; ids and per-projectile fields are validated here).
    pub fn validate_snapshot(&self) -> Result<(), ProjectileError> {
        if self.next_id == 0 || self.next_id > MAX_SAFE_INTEGER {
            return Err(bounds(
                "next_id",
                format!("next_id {} outside [1, {MAX_SAFE_INTEGER}]", self.next_id),
            ));
        }
        let mut previous: Option<u64> = None;
        for projectile in &self.projectiles {
            if let Some(previous) = previous
                && projectile.id.get() <= previous
            {
                return Err(ProjectileError::InvalidSnapshot(
                    "projectile ids must be strictly ascending and unique".to_owned(),
                ));
            }
            previous = Some(projectile.id.get());
            if projectile.id.get() >= self.next_id {
                return Err(ProjectileError::InvalidSnapshot(format!(
                    "projectile id {} is not below next_id {}",
                    projectile.id.get(),
                    self.next_id
                )));
            }
            projectile.validate_fields()?;
        }
        Ok(())
    }
}

impl Serialize for ProjectileStore {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        self.validate_snapshot()
            .map_err(<S::Error as serde::ser::Error>::custom)?;
        use serde::ser::SerializeStruct;
        let mut state = serializer.serialize_struct("ProjectileStore", 3)?;
        state.serialize_field("schema_version", &PROJECTILE_SCHEMA_VERSION)?;
        state.serialize_field("next_id", &self.next_id)?;
        state.serialize_field("projectiles", &self.projectiles)?;
        state.end()
    }
}

impl<'de> Deserialize<'de> for ProjectileStore {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = RawProjectileStore::deserialize(deserializer)?;
        if raw.schema_version != PROJECTILE_SCHEMA_VERSION {
            return Err(D::Error::custom(ProjectileError::Schema {
                expected: PROJECTILE_SCHEMA_VERSION,
                found: raw.schema_version,
            }));
        }
        let store = ProjectileStore {
            next_id: raw.next_id,
            projectiles: raw.projectiles,
        };
        store.validate_snapshot().map_err(D::Error::custom)?;
        Ok(store)
    }
}

/// One jitter RNG draw applied to a live Charged Bolt spark before motion.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JitterEvent {
    pub projectile_id: ProjectileId,
    pub raw_draw: u32,
    pub turn_offset: i32,
    pub timer_reset_units: i64,
    pub direction: Turn,
}

/// One half-step movement trace entry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MovementTrace {
    pub projectile_id: ProjectileId,
    pub half_step: u8,
    pub position: WorldPoint,
    pub life_remaining_units: i64,
}

/// Ordinary integer damage result from the three known opening skills.
/// Fractional HP is deliberately not invented here; the actor/health phase
/// owns Rat Health (`LIFE_PER_HP`) conversion and application.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum DamageResult {
    Ordinary { amount: u32 },
}

impl DamageResult {
    pub const fn amount(&self) -> u32 {
        match self {
            DamageResult::Ordinary { amount } => *amount,
        }
    }
}

/// Ice Bolt chill metadata handed to the actor phase; duration is exact
/// integer time units (`1.2 s = 36_000`). The actor phase owns applying it
/// to a surviving target and enforcing cold immunity/death rules; this module
/// never mutates target health or chill state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChillMetadata {
    pub duration_units: i64,
    /// Whether the target's cold immunity flag blocks chill application.
    pub target_cold_immune: bool,
}

/// One ordered hit effect produced by a projectile collision.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DamageRecord {
    pub projectile_id: ProjectileId,
    pub target: FoeId,
    pub skill: SkillKind,
    pub element: Element,
    pub damage: DamageResult,
    pub chill: Option<ChillMetadata>,
    /// Whether the target is immune to the projectile's active element;
    /// source `hitEnemy` still bursts/consumes the projectile on it.
    pub target_immune: bool,
    /// Remaining distinct-target hits after this hit (resource hit
    /// remaining): `0` for Fire/Charged, `1` for Ice Bolt's first hit.
    pub hits_remaining: u32,
    pub projectile_removed: bool,
    pub half_step: u8,
    pub projectile_position: WorldPoint,
    pub target_position: WorldPoint,
    pub life_remaining_units: i64,
}

/// Why a projectile left the live store during an update.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExpiryReason {
    /// `life <= 0` before motion/collision in this tick.
    Lifetime,
    /// Its remaining distinct-target hit resource reached zero.
    HitConsumed,
}

/// Projectile removal event with stable id and location.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectileExpiry {
    pub projectile_id: ProjectileId,
    pub reason: ExpiryReason,
    pub position: WorldPoint,
}

/// Ordered authoritative projectile event.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProjectileEvent {
    Jitter(JitterEvent),
    Moved(MovementTrace),
    Hit(DamageRecord),
    Expired(ProjectileExpiry),
}

/// Context for one fixed-tick friendly projectile phase update.
#[derive(Clone, Copy, Debug)]
pub struct ProjectileUpdateContext<'a> {
    /// Authoritative tick boundary for event correlation.
    pub tick: Tick,
    /// Explicit ordered target snapshot for collision tests.
    pub targets: &'a [TargetActor],
}

/// Complete output of one projectile phase update: stable events, ordered
/// alive projectiles and ordered hit effects for the actor phase.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ProjectileStepResult {
    pub phase: PipelinePhase,
    pub tick: Tick,
    pub events: Vec<ProjectileEvent>,
    pub alive: Vec<Projectile>,
    pub hits: Vec<DamageRecord>,
}

fn validate_targets(targets: &[TargetActor]) -> Result<(), ProjectileError> {
    let mut seen = BTreeSet::new();
    for target in targets {
        if target.radius.raw() < 0 {
            return Err(bounds(
                "target.radius",
                format!(
                    "target {} radius {} must be non-negative",
                    target.id.get(),
                    target.radius.raw()
                ),
            ));
        }
        if !seen.insert(target.id) {
            return Err(bounds(
                "targets",
                format!("duplicate target id {}", target.id.get()),
            ));
        }
    }
    Ok(())
}

fn apply_half_step(projectile: &mut Projectile) -> Result<(), ProjectileError> {
    let unit = UnitVector::from_turn(projectile.direction);
    let (unit_x, unit_y) = unit.raw_components();
    let speed = i64::from(projectile.speed_units_per_second);
    let velocity_x = i64::from(unit_x)
        .checked_mul(speed)
        .ok_or_else(|| bounds("velocity_x", "Q16 velocity numerator overflow"))?;
    let velocity_y = i64::from(unit_y)
        .checked_mul(speed)
        .ok_or_else(|| bounds("velocity_y", "Q16 velocity numerator overflow"))?;
    let total_x = velocity_x
        .checked_add(i64::from(projectile.residual_x))
        .ok_or_else(|| bounds("residual_x", "Q16 motion accumulator overflow"))?;
    let total_y = velocity_y
        .checked_add(i64::from(projectile.residual_y))
        .ok_or_else(|| bounds("residual_y", "Q16 motion accumulator overflow"))?;
    let step_x = total_x.div_euclid(HALF_STEP_DENOMINATOR);
    let step_y = total_y.div_euclid(HALF_STEP_DENOMINATOR);
    let residual_x = total_x.rem_euclid(HALF_STEP_DENOMINATOR);
    let residual_y = total_y.rem_euclid(HALF_STEP_DENOMINATOR);

    let next_x_raw = i64::from(projectile.position.x.raw())
        .checked_add(step_x)
        .ok_or_else(|| bounds("position.x", "projectile x coordinate overflow"))?;
    let next_y_raw = i64::from(projectile.position.y.raw())
        .checked_add(step_y)
        .ok_or_else(|| bounds("position.y", "projectile y coordinate overflow"))?;
    let next_x_i32 = i32::try_from(next_x_raw)
        .map_err(|_| bounds("position.x", "projectile x does not fit Q16.16 raw"))?;
    let next_y_i32 = i32::try_from(next_y_raw)
        .map_err(|_| bounds("position.y", "projectile y does not fit Q16.16 raw"))?;
    let next_x = WorldCoord::from_raw(next_x_i32)?;
    let next_y = WorldCoord::from_raw(next_y_i32)?;
    projectile.position = WorldPoint::new(next_x, next_y);
    projectile.residual_x = u16::try_from(residual_x)
        .map_err(|_| bounds("residual_x", "motion remainder does not fit u16"))?;
    projectile.residual_y = u16::try_from(residual_y)
        .map_err(|_| bounds("residual_y", "motion remainder does not fit u16"))?;
    Ok(())
}

fn collide_in_half_step(
    projectile: &mut Projectile,
    half_step: u8,
    targets: &[TargetActor],
    events: &mut Vec<ProjectileEvent>,
    hits: &mut Vec<DamageRecord>,
) -> Result<bool, ProjectileError> {
    for target in targets {
        if !target.is_hit_body() {
            continue;
        }
        match projectile.hit_ids.binary_search(&target.id) {
            Ok(_) => continue,
            Err(index) => {
                let radius_sum = projectile
                    .radius
                    .checked_add(target.radius)
                    .map_err(ProjectileError::Math)?;
                if radius_sum.raw() < 0 {
                    return Err(bounds(
                        "collision.radius",
                        "combined collision radius must be non-negative",
                    ));
                }
                let radius_raw = i128::from(radius_sum.raw());
                let radius_squared = (radius_raw * radius_raw) as u128;
                if projectile.position.squared_distance(target.position) > radius_squared {
                    continue;
                }
                projectile.hit_ids.insert(index, target.id);
            }
        }
        let remaining_before = projectile.hits_remaining;
        if remaining_before == 0 {
            return Err(bounds(
                "projectile.hits_remaining",
                "live projectile has no remaining hits",
            ));
        }
        projectile.hits_remaining = remaining_before - 1;
        let removed = projectile.hits_remaining == 0;
        let damage = DamageResult::Ordinary {
            amount: projectile.damage,
        };
        let chill = if projectile.chill_units > 0 {
            Some(ChillMetadata {
                duration_units: projectile.chill_units,
                target_cold_immune: target.immunities.cold,
            })
        } else {
            None
        };
        let record = DamageRecord {
            projectile_id: projectile.id,
            target: target.id,
            skill: projectile.skill,
            element: projectile.element,
            damage,
            chill,
            target_immune: projectile.element.is_immune(target.immunities),
            hits_remaining: projectile.hits_remaining,
            projectile_removed: removed,
            half_step,
            projectile_position: projectile.position,
            target_position: target.position,
            life_remaining_units: projectile.life_units,
        };
        events.push(ProjectileEvent::Hit(record.clone()));
        hits.push(record);
        if removed {
            events.push(ProjectileEvent::Expired(ProjectileExpiry {
                projectile_id: projectile.id,
                reason: ExpiryReason::HitConsumed,
                position: projectile.position,
            }));
            return Ok(true);
        }
    }
    Ok(false)
}

fn process_projectile(
    projectile: &mut Projectile,
    rng: &mut RngStreams,
    targets: &[TargetActor],
    events: &mut Vec<ProjectileEvent>,
    hits: &mut Vec<DamageRecord>,
) -> Result<bool, ProjectileError> {
    projectile.validate_fields()?;
    let next_life = projectile
        .life_units
        .checked_sub(TIME_UNITS_PER_TICK)
        .ok_or_else(|| bounds("life_units", "life decrement overflow"))?;
    let next_timer = projectile
        .timer_units
        .checked_sub(TIME_UNITS_PER_TICK)
        .ok_or_else(|| bounds("timer_units", "timer decrement overflow"))?;
    // Check the decremented timer before assigning it or drawing any jitter
    // RNG: a valid stored timer at `-MAX_PROJECTILE_TIME_UNITS` would
    // otherwise step one tick below the bounded snapshot range and commit an
    // unserializable live state. Failure rolls back the whole update.
    if !(-MAX_PROJECTILE_TIME_UNITS..=MAX_PROJECTILE_TIME_UNITS).contains(&next_timer) {
        return Err(bounds(
            "timer_units",
            format!(
                "decremented projectile timer units {next_timer} outside [-{MAX_PROJECTILE_TIME_UNITS}, {MAX_PROJECTILE_TIME_UNITS}]"
            ),
        ));
    }
    projectile.timer_units = next_timer;
    // Source updateProjectiles calls p.onFly before the life <= 0 check.
    if let Some(jitter) = projectile.jitter
        && projectile.timer_units <= 0
    {
        validate_jitter(&jitter)?;
        let raw = draw_gameplay_raw(rng)?;
        let turn_offset =
            centered_u32_to_turn_offset(raw, jitter.veer_half_turn).map_err(|_| {
                bounds(
                    "jitter.veer_half_turn",
                    "centered jitter turn offset is outside the bounded turn domain",
                )
            })?;
        projectile.direction = apply_turn_delta(projectile.direction, turn_offset);
        // `.08` reset replaces the timer, discarding tick overshoot.
        projectile.timer_units = jitter.timer_reset_units;
        events.push(ProjectileEvent::Jitter(JitterEvent {
            projectile_id: projectile.id,
            raw_draw: raw,
            turn_offset,
            timer_reset_units: jitter.timer_reset_units,
            direction: projectile.direction,
        }));
    }
    if next_life <= 0 {
        events.push(ProjectileEvent::Expired(ProjectileExpiry {
            projectile_id: projectile.id,
            reason: ExpiryReason::Lifetime,
            position: projectile.position,
        }));
        return Ok(false);
    }
    projectile.life_units = next_life;
    for half_step in 0..HALF_STEPS_PER_TICK {
        apply_half_step(projectile)?;
        events.push(ProjectileEvent::Moved(MovementTrace {
            projectile_id: projectile.id,
            half_step,
            position: projectile.position,
            life_remaining_units: projectile.life_units,
        }));
        if projectile.damage > 0
            && collide_in_half_step(projectile, half_step, targets, events, hits)?
        {
            return Ok(false);
        }
    }
    Ok(true)
}

fn step_projectiles_inner(
    store: &mut ProjectileStore,
    rng: &mut RngStreams,
    context: ProjectileUpdateContext<'_>,
) -> Result<ProjectileStepResult, ProjectileError> {
    // Validate every live projectile's ids, time bounds and per-skill
    // history/jitter/chill invariants before any tick decrement, RNG draw or
    // motion side effect.
    store.validate_snapshot()?;
    let existing = std::mem::take(&mut store.projectiles);
    let mut alive = Vec::with_capacity(existing.len());
    let mut events = Vec::new();
    let mut hits = Vec::new();
    for mut projectile in existing {
        if process_projectile(
            &mut projectile,
            rng,
            context.targets,
            &mut events,
            &mut hits,
        )? {
            alive.push(projectile);
        }
    }
    store.projectiles = alive;
    // No update may produce a live state that a snapshot cannot serialize.
    store.validate_snapshot()?;
    Ok(ProjectileStepResult {
        phase: PipelinePhase::Projectiles,
        tick: context.tick,
        events,
        alive: store.projectiles.clone(),
        hits,
    })
}

/// Advance the friendly projectile phase by one fixed 30 Hz tick.
///
/// Every live projectile in stable id order: decrement life and timer by
/// exactly [`TIME_UNITS_PER_TICK`]; run Charged Bolt jitter if its timer is
/// `<= 0` (drawing one gameplay `u32` per live spark, resetting the timer to
/// `2400` units, jitter before motion); expire before motion when
/// `life <= 0`; otherwise move in two half steps with exact rational motion
/// remainders, testing inclusive `distance^2 <= (radius sum)^2` collisions in
/// explicit target order after each half step. Output retains ordered alive
/// projectiles and ordered hit effects. The whole update is transactional: on
/// any error, store and RNG streams are exactly restored and no partial draw
/// is consumed.
pub fn step_projectiles(
    store: &mut ProjectileStore,
    rng: &mut RngStreams,
    context: ProjectileUpdateContext<'_>,
) -> Result<ProjectileStepResult, ProjectileError> {
    validate_targets(context.targets)?;
    let mut staged_store = store.clone();
    let mut staged_rng = rng.clone();
    let result = step_projectiles_inner(&mut staged_store, &mut staged_rng, context)?;
    *store = staged_store;
    *rng = staged_rng;
    Ok(result)
}

/// Re-exported helper for callers that need the 60 Hz half-step sweep count.
pub const fn half_steps_per_tick() -> u8 {
    HALF_STEPS_PER_TICK
}

/// The rational motion denominator shared with tests and documentation.
pub const fn half_step_denominator() -> i64 {
    HALF_STEP_DENOMINATOR
}
