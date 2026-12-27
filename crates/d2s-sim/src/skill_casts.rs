//! Source-backed Sorceress opening-skill targeting, cooldowns and cast spawning.
//!
//! # Bounded skill ranks
//!
//! [`SkillCastState`] stores explicit bounded ranks (`0` unknown, `1`, `2`) separately from the
//! character experience level, while serialized schema v2 keeps a validated legacy `known`
//! mirror and migrates v1 `known` maps deterministically to rank 1. The only supported rank-2
//! effect is the held Fire Bolt / Ice Bolt level-2 card (exact catalog damage/recharge, existing
//! cooldown preserved); Charged Bolt's seventh-root recharge stays explicitly unsupported.
//!
//! # Evidence
//!
//! Pinned build `20261224.1` (`b9cdbd537`), read-only modules
//! `/src/game/classes/sorceress.ts`, `/src/game/classes/kit.ts`,
//! `/src/game/combat.ts`, `/src/game/effects.ts`, `/src/game/skills.ts` and
//! `/src/game/simMath.ts`:
//!
//! - `nearestEnemies(world, count, range, ...)` filters live, non-breakable
//!   targets (`isTarget`: `!dead && rank !== "breakable"`), requires strict
//!   `(e.x - from.x)^2 + (e.y - from.y)^2 < range^2` with `TARGET_RANGE = 450`,
//!   skips targets that shrug off the active element (`shrugsOff`), and keeps
//!   the first target on equal squared distance (the `count === 1` scan only
//!   replaces `best` when `d < bestD2`; the stable sort keeps earlier world
//!   order).
//! - `angleTo(from, to)` is `SimMath.atan2(to.y - from.y, to.x - from.x)`.
//!   The pinned `SimMath.atan2` returns `+0` for `(0, 0)`, so the source aims
//!   east when the target stands on the hero point. This module implements
//!   that explicitly as [`Turn::ZERO`] rather than letting an owned-geometry
//!   `ZeroVector` error escape.
//! - `updateSkills` decrements every learned skill's cooldown by one tick
//!   (`skill.cooldown -= dt`), attempts a cast when `cooldown <= 0`, leaves
//!   the decremented (possibly negative) value on a failed cast, and on a
//!   successful cast sets `cooldown = base - over` with
//!   `over = Math.min(dt, Math.max(0, -skill.cooldown))`. The existing typed
//!   [`Cooldown`] owns the bounded integer arithmetic.
//! - Plain opening casts: Fire Bolt one bolt, Charged Bolt `5` sparks with
//!   one `simRandom()` fan draw per spark (`angle = aim + (draw - .5) * 2 *
//!   0.6`), Ice Bolt one bolt. Fire and Ice consume no RNG. Ordinary casts
//!   share `1` and spend no mana: the verified `sorceress.initial_mana` rule
//!   has `regular_cast_mana_cost = 0` (`globe_behavior = "stays_full"`); no
//!   Diablo II `skills.txt` mana-cost formula is used.
//! - Build values come only from the typed, hash-verified
//!   `sorceress.opening_skills` record through
//!   [`d2s_content::SorceressOpeningContent`] or
//!   [`d2s_content::ContentManifest::sorceress_opening`]. There is no
//!   untyped default-stat fallback: conversion of sourced decimal strings,
//!   projectile counts, radii and speeds fails explicitly with
//!   [`SkillCastError`] when a value is not exactly representable.
//!
//! # Determinism and precision policy
//!
//! - Seconds are converted to the repository's integer time units
//!   (`1 tick = 1000 units`, `1 s = 30_000 units`) by exact bounded rational
//!   decimal parsing. Non-integral results fail with
//!   [`SkillCastError::UnsupportedDecimal`]; nothing is rounded or clamped.
//!   Pinned record conversions are Fire Bolt recharge `0.85 s = 25_500`,
//!   Charged Bolt `1.36 s = 40_800`, Ice Bolt `1.2 s = 36_000`; lifetimes
//!   `1.4 s = 42_000`, `2.744 s = 82_320`; Ice chill `1.2 s = 36_000`;
//!   Charged jitter reset `0.08 s = 2_400`.
//! - Target aim is a `d2s_model::geometry::Turn` obtained from
//!   `turn_from_vector` (nearest turn, ties select the larger turn; at most
//!   one turn position of error). No host `f64`, `sin`, `cos` or `atan2` is
//!   used for authoritative state.
//! - Radians from the sourced record are quantized to signed half-angle turn
//!   deltas with the fixed rational approximation
//!   `2*pi ~= 6_283_185_307 / 1_000_000_000` and nearest-turn rounding
//!   (error below 0.5 turn plus the rational approximation's <1e-6 turn):
//!   `0.6 rad -> 6258` turns, `0.5 rad -> 5215` turns.
//! - A gameplay RNG `u32` draw payload maps to a centered signed turn offset
//!   by `round((raw - 2^31) * half_turn / 2^31)` with ties away from zero.
//!   It spans `[-half_turn, +half_turn]` with at most 0.5 turn of
//!   quantization error, using integer arithmetic only. Draws come from the
//!   named `gameplay` stream's raw `u32` generator (no `f64` conversion and no
//!   reimplementation of mulberry32).
//! - A cast attempt, including every RNG fan draw and every spawned
//!   projectile id, is staged on clones and committed only after the whole
//!   skill phase succeeds. Any failure leaves caller state, projectile storage
//!   and RNG streams exactly unchanged.
//!
//! # Integration boundary
//!
//! This module does not own `Game`, enemy AI, health, timers, pickups or
//! save files. The integration parent registers `skill_casts`/`projectiles`
//! in `d2s-sim` and calls, in the ordered play-step pipeline:
//!
//! 1. [`step_skill_casts`] in the skills phase (creates projectiles in
//!    [`ProjectileStore`] and returns [`SkillsCast`] + [`ProjectileCreated`]
//!    events with stable target and projectile ids);
//! 2. [`crate::projectiles::step_projectiles`] in the friendly projectile
//!    phase of the same tick, consuming the returned damage/chill records in
//!    the actor phase.
//!
//! No caller can obtain a [`SkillRules`] without verified content, and no
//! unknown skill damage default exists.
//!
//! # Scoped canonical iteration order
//!
//! The skills phase iterates the three known opening skills in the fixed
//! canonical [`SkillKind::ALL`] order (Fire Bolt, Charged Bolt, Ice Bolt),
//! matching the evidenced opening hand for this slice. It does not yet
//! model later learned-card ordering or card-order metadata that the full
//! game's `learned.skills` sequence carries; that ordering must be introduced
//! with typed new-card fields before multi-skill order can be claimed. This
//! is a scoped D2Rust rule, not a claim of legacy replay/state ordering.
//!
//! # Volley boundary
//!
//! Fire Bolt and Ice Bolt casts are single-projectile at verified level 1
//! (`projectile_count_at_level_1 == 1`). If a future verified record declares
//! a different Fire/Ice count, rule conversion rejects it with
//! [`SkillCastError::UnsupportedContent`] rather than aiming several bolts at
//! the one selected target; per-bolt volley target selection is separate
//! future work. Charged Bolt's five-spark fan remains supported and uses its
//! verified one-draw-per-spark count.

use std::fmt;

use d2s_content::{
    CastRng, CollisionRule, ContentError, ContentManifest, OpeningSkillData, OpeningSkillId,
    SimulationStream, SkillTree, SorceressOpeningContent, TargetRangeComparison,
};
use d2s_model::geometry::{GeometryError, Turn, WorldCoord, WorldPoint, turn_from_vector};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::cooldown::{Cooldown, CooldownError};
use crate::ids::{FoeId, MAX_SAFE_INTEGER, TIME_UNITS_PER_SECOND, TIME_UNITS_PER_TICK};
use crate::normal_upgrades::{CardEffect, RechargeEffect, UpgradeSkillId, level_two_pool};
use crate::projectiles::{
    CHARGED_BOLT_FAN_HALF_TURN, CHARGED_BOLT_JITTER, CHARGED_BOLT_JITTER_RESET_UNITS,
    CHARGED_BOLT_PIERCE_COUNT, CHARGED_BOLT_VEER_HALF_TURN, FIRE_BOLT_CHILL_UNITS,
    FIRE_BOLT_PIERCE_COUNT, FIRE_BOLT_PROJECTILE_COUNT, ICE_BOLT_CHILL_UNITS,
    ICE_BOLT_PIERCE_COUNT, ICE_BOLT_PROJECTILE_COUNT, JitterSpec, ProjectileCreated,
    ProjectileError, ProjectileId, ProjectileSpawn, ProjectileStore,
};
use crate::rng::{RngError, RngStreams, StreamId};

/// Default strict target-acquisition range in world units (`TARGET_RANGE = 450`).
pub const TARGET_RANGE_UNITS: i64 = 450;

/// Ordinary bare cast share (no cast-rate modifiers in the fresh-run scope).
pub const NORMAL_CAST_SHARE: u32 = 1;

/// Ordinary bare cast mana cost. Verified `sorceress.initial_mana` records
/// `regular_cast_mana_cost = 0` and `stays_full`; skills never deduct mana.
pub const NORMAL_MANA_COST: u32 = 0;

/// Schema version of the serialized [`SkillCastState`] snapshot.
///
/// Version 2 adds explicit bounded skill ranks while keeping the legacy `known` mirror so a
/// reader can verify legacy maps; version 1 snapshots migrate deterministically (known -> rank
/// 1, unknown -> rank 0). Higher/unknown ranks fail typed, never silently clamp.
///
/// Rank 2 is supported only for the held Fire Bolt / Ice Bolt level-2 upgrade (exact catalog
/// damage/recharge; existing cooldown preserved). Charged Bolt's level-2 seventh-root recharge
/// is not an exact integer time-unit value and stays explicitly unsupported.
pub const SKILL_CAST_SCHEMA_VERSION: u32 = 2;

/// Full turn positions (matches `d2s_model::geometry::TURN_FULL`).
const TURN_FULL: i64 = 65_536;

/// Rational approximation denominator scale for `2*pi` (see module docs).
const TWO_PI_APPROX_NUM: i128 = 6_283_185_307;
const TWO_PI_APPROX_DEN: i128 = 1_000_000_000;

/// Largest signed half-angle delta in turn positions (half a turn).
const MAX_HALF_TURN: u32 = 32_768;

/// Damage element of an ordinary opening skill or projectile.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Element {
    Fire,
    Lightning,
    Cold,
}

impl Element {
    pub const fn name(self) -> &'static str {
        match self {
            Element::Fire => "fire",
            Element::Lightning => "lightning",
            Element::Cold => "cold",
        }
    }

    pub const fn is_immune(self, immunities: ElementImmunities) -> bool {
        match self {
            Element::Fire => immunities.fire,
            Element::Lightning => immunities.lightning,
            Element::Cold => immunities.cold,
        }
    }

    fn from_content(tree: SkillTree) -> Element {
        match tree {
            SkillTree::Fire => Element::Fire,
            SkillTree::Lightning => Element::Lightning,
            SkillTree::Cold => Element::Cold,
        }
    }
}

/// Per-element immunity flags needed by target acquisition.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(deny_unknown_fields)]
pub struct ElementImmunities {
    pub fire: bool,
    pub lightning: bool,
    pub cold: bool,
}

impl ElementImmunities {
    pub const NONE: Self = Self {
        fire: false,
        lightning: false,
        cold: false,
    };
}

/// The three ordinary Sorceress opening skills in canonical hand order.
///
/// The shared `Bolt` suffix mirrors the verified canonical names in
/// `d2s_content::OpeningSkillId` (`FireBolt`, `ChargedBolt`, `IceBolt`); it
/// is deliberate source vocabulary, not accidental duplication.
#[allow(clippy::enum_variant_names)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum SkillKind {
    FireBolt,
    ChargedBolt,
    IceBolt,
}

impl SkillKind {
    pub const ALL: [SkillKind; 3] = [
        SkillKind::FireBolt,
        SkillKind::ChargedBolt,
        SkillKind::IceBolt,
    ];

    pub const fn index(self) -> usize {
        match self {
            SkillKind::FireBolt => 0,
            SkillKind::ChargedBolt => 1,
            SkillKind::IceBolt => 2,
        }
    }

    pub const fn element(self) -> Element {
        match self {
            SkillKind::FireBolt => Element::Fire,
            SkillKind::ChargedBolt => Element::Lightning,
            SkillKind::IceBolt => Element::Cold,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            SkillKind::FireBolt => "Fire Bolt",
            SkillKind::ChargedBolt => "Charged Bolt",
            SkillKind::IceBolt => "Ice Bolt",
        }
    }

    pub const fn opening_skill_id(self) -> OpeningSkillId {
        match self {
            SkillKind::FireBolt => OpeningSkillId::FireBolt,
            SkillKind::ChargedBolt => OpeningSkillId::ChargedBolt,
            SkillKind::IceBolt => OpeningSkillId::IceBolt,
        }
    }
}

/// Ordered pipeline phase label carried by authoritative events.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum PipelinePhase {
    Skills,
    Projectiles,
}

/// Narrow typed target snapshot passed by the caller in explicit world order.
///
/// `alive`, `breakable`, `skipped`, `invisible` and `immunities` model target
/// acquisition filters. Source `hitEnemy` still hits an element-immune actor
/// that lies in a projectile's path, while breakables are absent from the
/// enemy grid; see [`TargetActor::is_hit_body`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TargetActor {
    pub id: FoeId,
    pub position: WorldPoint,
    pub radius: WorldCoord,
    pub alive: bool,
    pub breakable: bool,
    pub skipped: bool,
    pub invisible: bool,
    pub immunities: ElementImmunities,
}

impl TargetActor {
    pub fn new(id: FoeId, position: WorldPoint, radius: WorldCoord) -> Self {
        Self {
            id,
            position,
            radius,
            alive: true,
            breakable: false,
            skipped: false,
            invisible: false,
            immunities: ElementImmunities::NONE,
        }
    }

    /// Whether the actor can be selected by target acquisition for `element`.
    pub const fn is_acquirable(&self, element: Element) -> bool {
        self.alive
            && !self.breakable
            && !self.skipped
            && !self.invisible
            && !element.is_immune(self.immunities)
    }

    /// Whether a passing projectile collides with this actor: live, not a
    /// breakable prop. Immunity, acquisition skip and invisibility do not
    /// remove the collision body (source `hitEnemy` only rejects dead and
    /// already-hit actors).
    pub const fn is_hit_body(&self) -> bool {
        self.alive && !self.breakable
    }
}

/// Stable selected target identity and cast-time aim for a cast.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CastingTarget {
    pub id: FoeId,
    pub position: WorldPoint,
    pub radius: WorldCoord,
    pub aim: Turn,
}

/// Typed skill-cast failure. Every variant leaves caller state untouched.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SkillCastError {
    /// Verified content was missing, unverified or otherwise rejected.
    Content(ContentError),
    /// Content was verified but outside the implemented opening-skill rules.
    UnsupportedContent { detail: String },
    /// A sourced decimal is not exactly representable in integer time units
    /// or bounded turn quantization.
    UnsupportedDecimal {
        field: &'static str,
        decimal: String,
    },
    /// Owned-geometry arithmetic failed explicitly.
    Math(GeometryError),
    /// A gameplay RNG draw failed (boundary or stream error).
    Rng(RngError),
    /// A bounded integer field was outside its documented range.
    Bounds { field: &'static str, detail: String },
    /// Cooldown arithmetic failed explicitly.
    Cooldown(CooldownError),
    /// Projectile spawning failed; the whole skill phase rolls back.
    Projectile(ProjectileError),
    /// Snapshot schema version did not match.
    Schema { expected: u32, found: u32 },
    /// Serialized snapshot violated an invariant.
    InvalidSnapshot(String),
    /// Skill rank outside the bounded `{1, 2}` domain.
    InvalidSkillRank(u8),
    /// A skill rank/cast rule outside the supported bounded ranks.
    UnsupportedSkillRank { kind: SkillKind, rank: u8 },
    /// An upgrade was requested for a skill that is not currently known.
    SkillNotKnown { kind: SkillKind },
    /// The bounded level-two upgrade only applies while the held skill is at level 1.
    SkillRankNotLevelOne { kind: SkillKind, found: u8 },
}

impl fmt::Display for SkillCastError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SkillCastError::Content(error) => write!(f, "verified content error: {error}"),
            SkillCastError::UnsupportedContent { detail } => {
                write!(f, "unsupported opening-skill content: {detail}")
            }
            SkillCastError::UnsupportedDecimal { field, decimal } => write!(
                f,
                "sourced decimal {field}={decimal:?} is not exactly representable"
            ),
            SkillCastError::Math(error) => write!(f, "skill cast geometry error: {error}"),
            SkillCastError::Rng(error) => write!(f, "skill cast RNG error: {error}"),
            SkillCastError::Bounds { field, detail } => {
                write!(f, "skill cast value {field} is out of bounds: {detail}")
            }
            SkillCastError::Cooldown(error) => write!(f, "skill cast cooldown error: {error}"),
            SkillCastError::Projectile(error) => {
                write!(f, "skill cast projectile error: {error}")
            }
            SkillCastError::Schema { expected, found } => write!(
                f,
                "skill cast snapshot schema mismatch: expected {expected}, found {found}"
            ),
            SkillCastError::InvalidSnapshot(detail) => {
                write!(f, "invalid skill cast snapshot: {detail}")
            }
            SkillCastError::InvalidSkillRank(rank) => {
                write!(
                    f,
                    "unsupported skill rank {rank}; expected bounded rank 1 or 2"
                )
            }
            SkillCastError::UnsupportedSkillRank { kind, rank } => write!(
                f,
                "skill {kind:?} rank {rank} is outside the supported bounded level-two upgrade rule"
            ),
            SkillCastError::SkillNotKnown { kind } => {
                write!(f, "skill {kind:?} is not known")
            }
            SkillCastError::SkillRankNotLevelOne { kind, found } => write!(
                f,
                "skill {kind:?} is at rank {found}; the bounded upgrade requires level-one rank"
            ),
        }
    }
}

impl std::error::Error for SkillCastError {}

impl From<ContentError> for SkillCastError {
    fn from(error: ContentError) -> Self {
        SkillCastError::Content(error)
    }
}

impl From<GeometryError> for SkillCastError {
    fn from(error: GeometryError) -> Self {
        SkillCastError::Math(error)
    }
}

impl From<RngError> for SkillCastError {
    fn from(error: RngError) -> Self {
        SkillCastError::Rng(error)
    }
}

impl From<CooldownError> for SkillCastError {
    fn from(error: CooldownError) -> Self {
        SkillCastError::Cooldown(error)
    }
}

impl From<ProjectileError> for SkillCastError {
    fn from(error: ProjectileError) -> Self {
        SkillCastError::Projectile(error)
    }
}

/// Parse a canonical non-negative decimal string into an exact `(num, den)`
/// rational. Signs, exponents, empty/trailing parts and excessive length fail
/// explicitly instead of being rounded or clamped.
fn decimal_ratio(decimal: &str, field: &'static str) -> Result<(i128, i128), SkillCastError> {
    let invalid = |detail: &str| SkillCastError::UnsupportedDecimal {
        field,
        decimal: format!("{decimal:?} ({detail})"),
    };
    if decimal.is_empty() || decimal.len() > 24 {
        return Err(invalid("empty or over-long decimal"));
    }
    let (integer_part, fraction_part) = match decimal.split_once('.') {
        Some((integer, fraction)) => (integer, Some(fraction)),
        None => (decimal, None),
    };
    if integer_part.is_empty() || !integer_part.bytes().all(|b| b.is_ascii_digit()) {
        return Err(invalid("non-digit integer part"));
    }
    let fraction = match fraction_part {
        Some(fraction) => {
            if fraction.is_empty() || !fraction.bytes().all(|b| b.is_ascii_digit()) {
                return Err(invalid("non-digit fraction part"));
            }
            fraction
        }
        None => "",
    };
    let integer = integer_part
        .parse::<i128>()
        .map_err(|_| invalid("integer part overflow"))?;
    let mut numerator = integer;
    let mut denominator = 1i128;
    for byte in fraction.bytes() {
        numerator = numerator
            .checked_mul(10)
            .and_then(|value| value.checked_add(i128::from(byte - b'0')))
            .ok_or_else(|| invalid("fraction overflow"))?;
        denominator = denominator
            .checked_mul(10)
            .ok_or_else(|| invalid("denominator overflow"))?;
    }
    Ok((numerator, denominator))
}

/// Convert a canonical non-negative seconds decimal string to exact integer
/// time units (`1 s = 30_000` units). A fractional result fails with
/// [`SkillCastError::UnsupportedDecimal`] rather than rounding or clamping.
pub fn seconds_decimal_to_time_units(decimal: &str) -> Result<i64, SkillCastError> {
    seconds_decimal_to_time_units_named("seconds", decimal)
}

fn seconds_decimal_to_time_units_named(
    field: &'static str,
    decimal: &str,
) -> Result<i64, SkillCastError> {
    let (numerator, denominator) = decimal_ratio(decimal, field)?;
    let scaled = numerator
        .checked_mul(i128::from(TIME_UNITS_PER_SECOND))
        .ok_or_else(|| SkillCastError::Bounds {
            field,
            detail: format!("seconds decimal {decimal:?} overflows time units"),
        })?;
    if scaled % denominator != 0 {
        return Err(SkillCastError::UnsupportedDecimal {
            field,
            decimal: decimal.to_owned(),
        });
    }
    let units = scaled / denominator;
    if units < 0 || units > i128::from(MAX_SAFE_INTEGER as i64) {
        return Err(SkillCastError::Bounds {
            field,
            detail: format!("time units {units} outside the safe integer range"),
        });
    }
    i64::try_from(units).map_err(|_| SkillCastError::Bounds {
        field,
        detail: "time units do not fit i64".to_owned(),
    })
}

/// Quantize a canonical non-negative radians decimal string to a nearest
/// unsigned turn delta (half-angles only; must not exceed half a turn).
///
/// Uses the fixed rational `2*pi ~= 6_283_185_307 / 1_000_000_000` and
/// nearest-turn rounding, never a host float or trigonometric function.
pub fn radians_decimal_to_turns(decimal: &str) -> Result<u32, SkillCastError> {
    let field = "radians";
    let (numerator, denominator) = decimal_ratio(decimal, field)?;
    let scaled = numerator
        .checked_mul(i128::from(TURN_FULL))
        .and_then(|value| value.checked_mul(TWO_PI_APPROX_DEN))
        .ok_or_else(|| SkillCastError::Bounds {
            field,
            detail: format!("radians {decimal:?} overflows turn quantization"),
        })?;
    let divisor =
        denominator
            .checked_mul(TWO_PI_APPROX_NUM)
            .ok_or_else(|| SkillCastError::Bounds {
                field,
                detail: format!("radians {decimal:?} overflows turn denominator"),
            })?;
    let rounded = scaled
        .checked_add(divisor / 2)
        .ok_or_else(|| SkillCastError::Bounds {
            field,
            detail: format!("radians {decimal:?} overflows turn rounding"),
        })?
        / divisor;
    if rounded < 0 || rounded > i128::from(MAX_HALF_TURN) {
        return Err(SkillCastError::UnsupportedDecimal {
            field,
            decimal: decimal.to_owned(),
        });
    }
    u32::try_from(rounded).map_err(|_| SkillCastError::Bounds {
        field,
        detail: "turn delta does not fit u32".to_owned(),
    })
}

/// Map one gameplay `u32` draw payload to a centered signed turn offset in
/// `[-half_turn, +half_turn]`, matching `(random - .5) * 2 * half_angle`
/// with nearest-turn rounding and ties away from zero.
///
/// The half-angle must fit the bounded signed turn domain
/// (`<= 32_768`, half a turn); larger values fail explicitly instead of
/// clamping or wrapping.
pub fn centered_u32_to_turn_offset(raw: u32, half_turn: u32) -> Result<i32, SkillCastError> {
    if half_turn > MAX_HALF_TURN {
        return Err(SkillCastError::Bounds {
            field: "half_turn",
            detail: format!("half turn {half_turn} exceeds {MAX_HALF_TURN}"),
        });
    }
    if half_turn == 0 {
        return Ok(0);
    }
    let signed = i128::from(raw) - (1i128 << 31);
    let numerator = signed * i128::from(half_turn);
    let denominator = 1i128 << 31;
    let quotient = (numerator.abs() + denominator / 2) / denominator;
    let rounded = if numerator < 0 { -quotient } else { quotient };
    i32::try_from(rounded).map_err(|_| SkillCastError::Bounds {
        field: "half_turn",
        detail: "centered turn offset does not fit i32".to_owned(),
    })
}

/// Apply a signed turn delta using the owned geometry's wrapping `Turn`
/// arithmetic (deterministic quantization, no host float).
pub fn apply_turn_delta(base: Turn, delta: i32) -> Turn {
    let wrapped = i64::from(delta).rem_euclid(TURN_FULL);
    base.wrapping_add(Turn::from_raw(wrapped as u16))
}

/// Draw one raw `u32` from the named gameplay stream without any float
/// conversion. Boundary failures report the named `gameplay` stream and leave
/// the stream unchanged, matching [`RngStreams::draw_gameplay`].
pub(crate) fn draw_gameplay_raw(rng: &mut RngStreams) -> Result<u32, RngError> {
    match rng.gameplay_mut().next_raw() {
        Ok(raw) => Ok(raw),
        Err(RngError::CounterOutOfBounds { .. }) => Err(RngError::CounterOutOfBounds {
            stream: StreamId::Gameplay.name(),
        }),
        Err(other) => Err(other),
    }
}

/// Deterministic cast-time aim from `origin` toward `target`.
///
/// The displacement zero case returns east (`Turn::ZERO`) explicitly,
/// matching pinned `SimMath.atan2(0, 0) == +0`; a non-zero displacement is
/// quantized by owned geometry `turn_from_vector` (nearest turn, ties larger,
/// at most one turn position of error).
pub fn aim_turn(origin: WorldPoint, target: WorldPoint) -> Result<Turn, SkillCastError> {
    if origin == target {
        return Ok(Turn::ZERO);
    }
    let displacement = origin.checked_displacement_to(target)?;
    Ok(turn_from_vector(displacement)?)
}

/// Select the nearest acquirable target strictly inside `range` for `element`
/// using exact integer squared distance (`distance^2 < range^2`).
///
/// Targets are scanned in their explicit caller order; equal squared
/// distances retain the earlier target. Radius does not affect acquisition;
/// dead, breakable, skipped, invisible and active-element-immune actors are
/// excluded. The returned [`CastingTarget`] preserves the stable target id and
/// cast-time aim.
pub fn cast_eligible_nearest(
    origin: WorldPoint,
    targets: &[TargetActor],
    range: WorldCoord,
    element: Element,
) -> Result<Option<CastingTarget>, SkillCastError> {
    if range.raw() < 0 {
        return Err(SkillCastError::Math(GeometryError::NegativeValue));
    }
    let range_raw = i128::from(range.raw());
    let range_squared = (range_raw * range_raw) as u128;
    let mut best: Option<(usize, u128)> = None;
    for (index, target) in targets.iter().enumerate() {
        if !target.is_acquirable(element) {
            continue;
        }
        let distance_squared = origin.squared_distance(target.position);
        if distance_squared >= range_squared {
            continue;
        }
        match best {
            None => best = Some((index, distance_squared)),
            Some((_, best_distance)) if distance_squared < best_distance => {
                best = Some((index, distance_squared));
            }
            Some(_) => {}
        }
    }
    let Some((index, _)) = best else {
        return Ok(None);
    };
    let target = &targets[index];
    let aim = aim_turn(origin, target.position)?;
    Ok(Some(CastingTarget {
        id: target.id,
        position: target.position,
        radius: target.radius,
        aim,
    }))
}

/// Bounded skill rank (`1` or `2`; unknown is represented by `Option::None` on the state).
///
/// This is distinct from the player character's experience level: an upgrade changes only the
/// held skill's rank/effect, never the character level, XP, maximum life or pending count.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SkillRank(u8);

impl SkillRank {
    pub const LEVEL_ONE: SkillRank = SkillRank(1);
    pub const LEVEL_TWO: SkillRank = SkillRank(2);

    /// Construct a bounded supported rank; 0, 3+ and all other values fail typed.
    pub fn try_new(raw: u8) -> Result<SkillRank, SkillCastError> {
        match raw {
            1 => Ok(SkillRank::LEVEL_ONE),
            2 => Ok(SkillRank::LEVEL_TWO),
            other => Err(SkillCastError::InvalidSkillRank(other)),
        }
    }

    pub const fn get(self) -> u8 {
        self.0
    }
}

/// Build values for one opening skill, converted from its verified content
/// record. Fields are private; only [`SkillRules`] constructors create them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkillRule {
    kind: SkillKind,
    element: Element,
    damage: u32,
    projectile_count: u32,
    speed_units_per_second: u32,
    radius: WorldCoord,
    lifetime_units: i64,
    pierce_count: u32,
    chill_units: Option<i64>,
    recharge_units: i64,
    fan_half_turn: u32,
    fan_draws_per_spark: u32,
    flight_draws_per_live_spark: u32,
    jitter_timer_reset_units: i64,
    veer_half_turn: u32,
}

impl SkillRule {
    pub const fn kind(&self) -> SkillKind {
        self.kind
    }

    pub const fn element(&self) -> Element {
        self.element
    }

    /// Integer per-projectile level-1 hit damage from the verified record.
    pub const fn damage(&self) -> u32 {
        self.damage
    }

    pub const fn projectile_count(&self) -> u32 {
        self.projectile_count
    }

    pub const fn speed_units_per_second(&self) -> u32 {
        self.speed_units_per_second
    }

    pub const fn radius(&self) -> WorldCoord {
        self.radius
    }

    /// Exact bounded lifetime in integer time units (`1 s = 30_000`).
    pub const fn lifetime_units(&self) -> i64 {
        self.lifetime_units
    }

    pub const fn pierce_count(&self) -> u32 {
        self.pierce_count
    }

    /// Chill duration in integer time units for Ice Bolt, `None` otherwise.
    pub const fn chill_units(&self) -> Option<i64> {
        self.chill_units
    }

    /// Exact base recharge in integer time units.
    pub const fn recharge_units(&self) -> i64 {
        self.recharge_units
    }

    /// Quantized fan half-angle in turn positions (0 for Fire/Ice).
    pub const fn fan_half_turn(&self) -> u32 {
        self.fan_half_turn
    }

    pub const fn fan_draws_per_spark(&self) -> u32 {
        self.fan_draws_per_spark
    }

    pub const fn flight_draws_per_live_spark(&self) -> u32 {
        self.flight_draws_per_live_spark
    }

    /// Quantized veer half-angle in turn positions (0 when no jitter).
    pub const fn veer_half_turn(&self) -> u32 {
        self.veer_half_turn
    }

    /// Exact jitter timer reset in integer time units (0 when no jitter).
    pub const fn jitter_timer_reset_units(&self) -> i64 {
        self.jitter_timer_reset_units
    }

    fn jitter_spec(&self) -> Option<JitterSpec> {
        if self.flight_draws_per_live_spark == 0 {
            None
        } else {
            Some(JitterSpec {
                draws_per_tick: self.flight_draws_per_live_spark,
                timer_reset_units: self.jitter_timer_reset_units,
                veer_half_turn: self.veer_half_turn,
            })
        }
    }
}

/// Verified rules for the Sorceress's three ordinary opening skills.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkillRules {
    skills: [SkillRule; 3],
    target_range: WorldCoord,
    target_range_units: i64,
    cast_share: u32,
    mana_cost: u32,
}

impl SkillRules {
    /// Build rules from a verified manifest via `sorceress_opening()`
    /// (which itself requires a fully verified manifest and exact typed
    /// records). Missing/unverified content fails explicitly.
    pub fn from_manifest(manifest: &ContentManifest) -> Result<SkillRules, SkillCastError> {
        let content = manifest.sorceress_opening()?;
        Self::from_sorceress_opening(content)
    }

    /// Build rules from typed verified Sorceress opening content. Every
    /// numeric value is converted from the typed record; unsupported decimal
    /// or range conversions fail instead of defaulting.
    pub fn from_sorceress_opening(
        content: SorceressOpeningContent<'_>,
    ) -> Result<SkillRules, SkillCastError> {
        let mana = content.mana();
        if mana.regular_cast_mana_cost() != u64::from(NORMAL_MANA_COST) {
            return Err(SkillCastError::UnsupportedContent {
                detail: format!(
                    "verified mana rule declares regular_cast_mana_cost={} but ordinary opening casts spend no mana",
                    mana.regular_cast_mana_cost()
                ),
            });
        }
        if mana.globe_behavior().as_str() != "stays_full" {
            return Err(SkillCastError::UnsupportedContent {
                detail: format!(
                    "verified mana rule declares globe_behavior={:?}, expected stays_full",
                    mana.globe_behavior().as_str()
                ),
            });
        }
        let opening = content.opening_skills();
        if !opening.cast_requires_target()
            || opening.target_range_comparison() != TargetRangeComparison::StrictlyLessThan
            || opening.collision_rule() != CollisionRule::LessOrEqualSumRadii
        {
            return Err(SkillCastError::UnsupportedContent {
                detail: "opening-skill targeting/collision rules differ from the implemented strict-range / inclusive-sum-radii rules"
                    .to_owned(),
            });
        }
        let range_units =
            i64::try_from(opening.target_range_units()).map_err(|_| SkillCastError::Bounds {
                field: "target_range_units",
                detail: "target range does not fit i64".to_owned(),
            })?;
        if range_units != TARGET_RANGE_UNITS {
            return Err(SkillCastError::UnsupportedContent {
                detail: format!(
                    "opening-skill target range {range_units} differs from evidenced {TARGET_RANGE_UNITS}"
                ),
            });
        }
        let range_i32 = i32::try_from(range_units).map_err(|_| SkillCastError::Bounds {
            field: "target_range_units",
            detail: "target range does not fit i32".to_owned(),
        })?;
        let target_range = WorldCoord::from_units(range_i32).map_err(SkillCastError::Math)?;

        let mut skills = Vec::with_capacity(3);
        for id in OpeningSkillId::ALL {
            let data = opening.skill(id);
            skills.push(convert_skill_rule(id, data)?);
        }
        let skills: [SkillRule; 3] =
            skills
                .try_into()
                .map_err(|_| SkillCastError::UnsupportedContent {
                    detail: "opening skills did not convert to exactly three entries".to_owned(),
                })?;
        Ok(SkillRules {
            skills,
            target_range,
            target_range_units: range_units,
            cast_share: NORMAL_CAST_SHARE,
            mana_cost: NORMAL_MANA_COST,
        })
    }

    pub fn skill(&self, kind: SkillKind) -> &SkillRule {
        &self.skills[kind.index()]
    }

    /// Effective cast rule for a held skill at its bounded rank.
    ///
    /// Rank 1 is exactly the verified opening-manifest rule. Rank 2 is derived from the published
    /// `normal_upgrades` catalog/effect evidence (Fire Bolt: damage 25, recharge 23_460 units;
    /// Ice Bolt: damage 21, recharge 33_480 units, pierce 1) while keeping every other field
    /// verified equal to the level-1 rule. Charged Bolt's level-2 recharge is a seventh-root
    /// source expression with no exact integral time-unit value, so rank 2 fails typed instead of
    /// guessing a truncation; ranks outside `{1,2}` also fail typed.
    pub fn rule_for_rank(
        &self,
        kind: SkillKind,
        rank: SkillRank,
    ) -> Result<SkillRule, SkillCastError> {
        let base = self.skill(kind);
        match rank.get() {
            1 => Ok(base.clone()),
            2 => {
                let upgrade = match kind {
                    SkillKind::FireBolt => UpgradeSkillId::FireBolt,
                    SkillKind::IceBolt => UpgradeSkillId::IceBolt,
                    SkillKind::ChargedBolt => {
                        return Err(SkillCastError::UnsupportedSkillRank { kind, rank: 2 });
                    }
                };
                let opener = match kind {
                    SkillKind::FireBolt => crate::opening::OpeningSkill::FireBolt,
                    SkillKind::IceBolt => crate::opening::OpeningSkill::IceBolt,
                    SkillKind::ChargedBolt => unreachable!("handled above"),
                };
                let Some(card) = level_two_pool(opener)
                    .iter()
                    .find(|card| card.key == crate::normal_upgrades::CardKey::Skill(upgrade))
                else {
                    return Err(SkillCastError::UnsupportedContent {
                        detail: format!("published catalog has no rank-two {kind:?} card"),
                    });
                };
                let effect = match card.effect {
                    CardEffect::ProjectileSkill(effect) => effect,
                    _ => {
                        return Err(SkillCastError::UnsupportedContent {
                            detail: format!(
                                "published rank-two {kind:?} card is not a projectile effect"
                            ),
                        });
                    }
                };
                let recharge_units = match effect.recharge {
                    RechargeEffect::ExactUnits(units) => units,
                    RechargeEffect::UnsupportedExactFormula(_) => {
                        return Err(SkillCastError::UnsupportedSkillRank { kind, rank: 2 });
                    }
                };
                let radius =
                    WorldCoord::from_units(i32::try_from(effect.radius_units).map_err(|_| {
                        SkillCastError::Bounds {
                            field: "rank_two_radius_units",
                            detail: "rank-two radius does not fit i32".to_owned(),
                        }
                    })?)
                    .map_err(SkillCastError::Math)?;
                if effect.projectile_count != base.projectile_count
                    || effect.pierce_count != base.pierce_count
                    || effect.chill_units != base.chill_units
                    || effect.lifetime_units != base.lifetime_units
                    || radius != base.radius
                    || effect.speed_units_per_second != base.speed_units_per_second
                    || effect.fan_half_angle_radians.is_some()
                {
                    return Err(SkillCastError::UnsupportedContent {
                        detail: format!(
                            "published rank-two {kind:?} effect differs from the verified level-one non-damage/non-recharge rule fields"
                        ),
                    });
                }
                let mut rule = base.clone();
                rule.damage = effect.damage_per_projectile;
                rule.recharge_units = recharge_units;
                validate_rule_invariants(&rule)?;
                Ok(rule)
            }
            other => Err(SkillCastError::UnsupportedSkillRank { kind, rank: other }),
        }
    }

    pub fn fire_bolt(&self) -> &SkillRule {
        self.skill(SkillKind::FireBolt)
    }

    pub fn charged_bolt(&self) -> &SkillRule {
        self.skill(SkillKind::ChargedBolt)
    }

    pub fn ice_bolt(&self) -> &SkillRule {
        self.skill(SkillKind::IceBolt)
    }

    pub const fn target_range(&self) -> WorldCoord {
        self.target_range
    }

    pub const fn target_range_units(&self) -> i64 {
        self.target_range_units
    }

    /// Ordinary bare cast share (`1`).
    pub const fn cast_share(&self) -> u32 {
        self.cast_share
    }

    /// Ordinary bare cast mana cost (`0`).
    pub const fn mana_cost(&self) -> u32 {
        self.mana_cost
    }
}

fn convert_u32(value: u64, field: &'static str) -> Result<u32, SkillCastError> {
    u32::try_from(value).map_err(|_| SkillCastError::Bounds {
        field,
        detail: format!("value {value} does not fit u32"),
    })
}

fn positive_units(
    field: &'static str,
    decimal: &d2s_content::SourcedDecimal,
) -> Result<i64, SkillCastError> {
    let units = seconds_decimal_to_time_units_named(field, decimal.decimal())?;
    if units <= 0 {
        return Err(SkillCastError::Bounds {
            field,
            detail: format!("converted time units {units} must be positive"),
        });
    }
    Ok(units)
}

fn convert_skill_rule(
    id: OpeningSkillId,
    data: &OpeningSkillData,
) -> Result<SkillRule, SkillCastError> {
    let kind = match id {
        OpeningSkillId::FireBolt => SkillKind::FireBolt,
        OpeningSkillId::ChargedBolt => SkillKind::ChargedBolt,
        OpeningSkillId::IceBolt => SkillKind::IceBolt,
    };
    if data.skill() != id {
        return Err(SkillCastError::UnsupportedContent {
            detail: format!(
                "opening-skill record order mismatch: expected {}, found {}",
                id.as_str(),
                data.skill().as_str()
            ),
        });
    }
    let element = Element::from_content(data.element());
    if element != kind.element() {
        return Err(SkillCastError::UnsupportedContent {
            detail: format!(
                "{} element {:?} differs from opening-skill kind element",
                id.display_name(),
                data.element()
            ),
        });
    }
    let damage = convert_u32(
        data.damage_per_projectile_at_level_1(),
        "damage_per_projectile_at_level_1",
    )?;
    if damage == 0 {
        return Err(SkillCastError::Bounds {
            field: "damage_per_projectile_at_level_1",
            detail: "ordinary opening-skill damage must be positive".to_owned(),
        });
    }
    let projectile_count = convert_u32(
        data.projectile_count_at_level_1(),
        "projectile_count_at_level_1",
    )?;
    if projectile_count == 0 {
        return Err(SkillCastError::Bounds {
            field: "projectile_count_at_level_1",
            detail: "projectile count must be positive".to_owned(),
        });
    }
    // This opening slice implements only the single-target Fire/Ice bolt
    // (verified count 1). A verified record with more Fire/Ice bolts is a
    // volley requiring per-bolt target selection outside this slice, never
    // silently aimed at the one target.
    let single_projectile_expected = match kind {
        SkillKind::FireBolt => Some(FIRE_BOLT_PROJECTILE_COUNT),
        SkillKind::IceBolt => Some(ICE_BOLT_PROJECTILE_COUNT),
        SkillKind::ChargedBolt => None,
    };
    if let Some(expected) = single_projectile_expected
        && projectile_count != expected
    {
        return Err(SkillCastError::UnsupportedContent {
            detail: format!(
                "{} projectile_count_at_level_1={projectile_count} is not the supported single-projectile count {expected}; multi-bolt volley targeting is outside this opening slice",
                id.display_name()
            ),
        });
    }
    let speed = convert_u32(data.speed_units_per_second(), "speed_units_per_second")?;
    if speed == 0 {
        return Err(SkillCastError::Bounds {
            field: "speed_units_per_second",
            detail: "projectile speed must be positive".to_owned(),
        });
    }
    let radius_units = i32::try_from(data.radius_units()).map_err(|_| SkillCastError::Bounds {
        field: "radius_units",
        detail: format!("radius {} does not fit i32", data.radius_units()),
    })?;
    let radius = WorldCoord::from_units(radius_units).map_err(SkillCastError::Math)?;
    if radius.raw() < 0 {
        return Err(SkillCastError::Bounds {
            field: "radius_units",
            detail: "projectile radius must be non-negative".to_owned(),
        });
    }
    let lifetime_units = positive_units("lifetime_seconds", data.lifetime_seconds())?;
    let pierce_count = convert_u32(data.pierce_count(), "pierce_count")?;
    let chill_units = match data.chill_seconds() {
        Some(decimal) => Some(positive_units("chill_seconds", decimal)?),
        None => None,
    };
    let recharge_units = positive_units("recharge_seconds", data.recharge_seconds())?;

    let (
        fan_half_turn,
        fan_draws_per_spark,
        flight_draws_per_live_spark,
        veer_half_turn,
        jitter_reset,
    ) = match data.cast_rng() {
        CastRng::None => {
            if kind == SkillKind::ChargedBolt {
                return Err(SkillCastError::UnsupportedContent {
                    detail: "Charged Bolt record lacks its fan/jitter RNG rule".to_owned(),
                });
            }
            (0, 0, 0, 0, 0)
        }
        CastRng::ChargedBoltFanAndJitter(rng) => {
            if kind != SkillKind::ChargedBolt {
                return Err(SkillCastError::UnsupportedContent {
                    detail: format!(
                        "{} record unexpectedly carries Charged Bolt RNG",
                        id.as_str()
                    ),
                });
            }
            if rng.stream() != SimulationStream::SimWorld {
                return Err(SkillCastError::UnsupportedContent {
                    detail: format!(
                        "Charged Bolt RNG stream {} is not the gameplay sim.world stream",
                        rng.stream().as_str()
                    ),
                });
            }
            let fan_draws_per_spark =
                convert_u32(rng.fan_draws_per_spark(), "fan_draws_per_spark")?;
            let fan_draws_at_level_1 =
                convert_u32(rng.fan_draws_at_level_1(), "fan_draws_at_level_1")?;
            let flight_draws = convert_u32(
                rng.flight_draws_per_live_spark(),
                "flight_draws_per_live_spark",
            )?;
            let flight_initial = convert_u32(
                rng.flight_initial_draws_same_tick_at_level_1(),
                "flight_initial_draws_same_tick_at_level_1",
            )?;
            if fan_draws_per_spark != 1
                || flight_draws != 1
                || fan_draws_at_level_1 != projectile_count
                || flight_initial != projectile_count
            {
                return Err(SkillCastError::UnsupportedContent {
                    detail: format!(
                        "Charged Bolt RNG draws (fan per spark {fan_draws_per_spark}, fan total {fan_draws_at_level_1}, flight per spark {flight_draws}, flight initial {flight_initial}) do not match the implemented one-draw-per-spark rule for {projectile_count} sparks"
                    ),
                });
            }
            let fan_half_turn = radians_decimal_to_turns(rng.fan_half_angle_radians().decimal())?;
            let veer_half_turn =
                radians_decimal_to_turns(rng.flight_veer_half_angle_radians().decimal())?;
            let jitter_reset = positive_units(
                "flight_timer_reset_seconds",
                rng.flight_timer_reset_seconds(),
            )?;
            (
                fan_half_turn,
                fan_draws_per_spark,
                flight_draws,
                veer_half_turn,
                jitter_reset,
            )
        }
    };

    let rule = SkillRule {
        kind,
        element,
        damage,
        projectile_count,
        speed_units_per_second: speed,
        radius,
        lifetime_units,
        pierce_count,
        chill_units,
        recharge_units,
        fan_half_turn,
        fan_draws_per_spark,
        flight_draws_per_live_spark,
        jitter_timer_reset_units: jitter_reset,
        veer_half_turn,
    };
    validate_rule_invariants(&rule)?;
    Ok(rule)
}

/// Reject verified records whose converted per-skill invariants differ from
/// the projectile rules this opening slice enforces, rather than producing a
/// [`SkillRule`] that cannot spawn a valid [`ProjectileSpawn`].
fn validate_rule_invariants(rule: &SkillRule) -> Result<(), SkillCastError> {
    let unsupported = |detail: String| SkillCastError::UnsupportedContent { detail };
    match rule.kind {
        SkillKind::FireBolt => {
            if rule.projectile_count != FIRE_BOLT_PROJECTILE_COUNT {
                return Err(unsupported(format!(
                    "Fire Bolt projectile count {} differs from supported {}",
                    rule.projectile_count, FIRE_BOLT_PROJECTILE_COUNT
                )));
            }
            if rule.pierce_count != FIRE_BOLT_PIERCE_COUNT {
                return Err(unsupported(format!(
                    "Fire Bolt pierce count {} differs from verified {FIRE_BOLT_PIERCE_COUNT}",
                    rule.pierce_count
                )));
            }
            if rule.chill_units.unwrap_or(FIRE_BOLT_CHILL_UNITS) != FIRE_BOLT_CHILL_UNITS
                || rule.chill_units.is_some()
            {
                return Err(unsupported(
                    "Fire Bolt unexpectedly declares a chill duration".to_owned(),
                ));
            }
            if rule.fan_half_turn != 0
                || rule.fan_draws_per_spark != 0
                || rule.flight_draws_per_live_spark != 0
                || rule.veer_half_turn != 0
                || rule.jitter_timer_reset_units != 0
            {
                return Err(unsupported(
                    "Fire Bolt unexpectedly declares fan/jitter RNG".to_owned(),
                ));
            }
        }
        SkillKind::ChargedBolt => {
            if rule.pierce_count != CHARGED_BOLT_PIERCE_COUNT {
                return Err(unsupported(format!(
                    "Charged Bolt pierce count {} differs from verified {CHARGED_BOLT_PIERCE_COUNT}",
                    rule.pierce_count
                )));
            }
            if rule.chill_units.is_some() {
                return Err(unsupported(
                    "Charged Bolt unexpectedly declares a chill duration".to_owned(),
                ));
            }
            if rule.fan_half_turn != CHARGED_BOLT_FAN_HALF_TURN
                || rule.veer_half_turn != CHARGED_BOLT_VEER_HALF_TURN
                || rule.jitter_timer_reset_units != CHARGED_BOLT_JITTER_RESET_UNITS
                || rule.jitter_spec() != Some(CHARGED_BOLT_JITTER)
            {
                return Err(unsupported(
                    "Charged Bolt fan/jitter quantization differs from the verified 0.6/0.5-radian rule"
                        .to_owned(),
                ));
            }
            if rule.chill_units.is_some() {
                return Err(unsupported(
                    "Charged Bolt chill units differ from verified zero".to_owned(),
                ));
            }
        }
        SkillKind::IceBolt => {
            if rule.projectile_count != ICE_BOLT_PROJECTILE_COUNT {
                return Err(unsupported(format!(
                    "Ice Bolt projectile count {} differs from supported {}",
                    rule.projectile_count, ICE_BOLT_PROJECTILE_COUNT
                )));
            }
            if rule.pierce_count != ICE_BOLT_PIERCE_COUNT {
                return Err(unsupported(format!(
                    "Ice Bolt pierce count {} differs from verified {ICE_BOLT_PIERCE_COUNT}",
                    rule.pierce_count
                )));
            }
            if rule.chill_units != Some(ICE_BOLT_CHILL_UNITS) {
                return Err(unsupported(format!(
                    "Ice Bolt chill {:?} differs from verified {ICE_BOLT_CHILL_UNITS} units",
                    rule.chill_units
                )));
            }
            if rule.fan_half_turn != 0
                || rule.fan_draws_per_spark != 0
                || rule.flight_draws_per_live_spark != 0
                || rule.veer_half_turn != 0
                || rule.jitter_timer_reset_units != 0
            {
                return Err(unsupported(
                    "Ice Bolt unexpectedly declares fan/jitter RNG".to_owned(),
                ));
            }
        }
    }
    Ok(())
}

/// Per-skill bounded rank/cooldown state for the three opening skills.
///
/// Internally stores explicit ranks (`0` = unknown, `1` = level one, `2` = level two); the
/// legacy serialized `known` boolean map is kept as a validated compatibility mirror in schema
/// version 2 and migrated deterministically from version 1 (known -> rank 1). Rank 2 is
/// supported only for Fire Bolt and Ice Bolt; Charged Bolt rank 2 and all ranks outside `{1,2}`
/// fail typed.
#[derive(Clone, Debug)]
pub struct SkillCastState {
    ranks: [u8; 3],
    cooldowns: [Cooldown; 3],
    /// Non-serialized decode provenance: true only when this state was read from a legacy
    /// schema-1 `known` map and migrated to rank 1 in memory. Used by the enclosing Normal
    /// world save validator so an outer current schema (v3) can reject a mixed legacy nested
    /// skill record instead of silently downgrading rank 2. Never serialized and excluded from
    /// semantic equality.
    legacy_v1_source: bool,
}

impl PartialEq for SkillCastState {
    fn eq(&self, other: &Self) -> bool {
        self.ranks == other.ranks && self.cooldowns == other.cooldowns
    }
}

impl Eq for SkillCastState {}

fn rank_to_known(ranks: [u8; 3]) -> [bool; 3] {
    [ranks[0] != 0, ranks[1] != 0, ranks[2] != 0]
}

impl SkillCastState {
    /// Fresh state with exactly the three ordinary opening skills known at rank 1 and ready
    /// cooldowns.
    pub const fn opening_three() -> Self {
        Self {
            ranks: [1, 1, 1],
            cooldowns: [Cooldown::ZERO, Cooldown::ZERO, Cooldown::ZERO],
            legacy_v1_source: false,
        }
    }

    /// Fresh state with an explicit known mask in canonical Fire Bolt / Charged Bolt / Ice Bolt
    /// order. Known entries start at rank 1 and ready cooldowns.
    pub const fn new(known: [bool; 3]) -> Self {
        Self {
            ranks: [
                if known[0] { 1 } else { 0 },
                if known[1] { 1 } else { 0 },
                if known[2] { 1 } else { 0 },
            ],
            cooldowns: [Cooldown::ZERO, Cooldown::ZERO, Cooldown::ZERO],
            legacy_v1_source: false,
        }
    }

    pub const fn is_known(&self, kind: SkillKind) -> bool {
        self.ranks[kind.index()] != 0
    }

    /// Bounded rank of `kind`, or `None` when the skill is unknown. Never conflates skill rank
    /// with character experience level.
    pub const fn rank_of_skill(&self, kind: SkillKind) -> Option<SkillRank> {
        match self.ranks[kind.index()] {
            1 => Some(SkillRank::LEVEL_ONE),
            2 => Some(SkillRank::LEVEL_TWO),
            _ => None,
        }
    }

    /// Legacy compatibility helper: known toggles rank 0 <-> rank 1 while preserving cooldowns.
    /// It never turns an existing rank-2 skill back into rank 1.
    pub fn set_known(&mut self, kind: SkillKind, known: bool) {
        let index = kind.index();
        if known {
            if self.ranks[index] == 0 {
                self.ranks[index] = 1;
            }
        } else {
            self.ranks[index] = 0;
        }
    }

    /// Apply the single bounded level-two rank upgrade: held Fire/Ice skill at rank 1 becomes
    /// rank 2. The existing cooldown value is preserved exactly (source `applyChoice` preserves
    /// the held skill's cooldown; no reset/clamp/refund). Unknown/rank-2/other-rank/Charged
    /// requests fail typed before mutation.
    pub fn upgrade_level_one_to_two(
        &mut self,
        kind: SkillKind,
    ) -> Result<SkillRank, SkillCastError> {
        let index = kind.index();
        match self.ranks[index] {
            1 => {
                if !matches!(kind, SkillKind::FireBolt | SkillKind::IceBolt) {
                    return Err(SkillCastError::UnsupportedSkillRank { kind, rank: 2 });
                }
                self.ranks[index] = 2;
                Ok(SkillRank::LEVEL_TWO)
            }
            2 => Err(SkillCastError::SkillRankNotLevelOne { kind, found: 2 }),
            0 => Err(SkillCastError::SkillNotKnown { kind }),
            other => Err(SkillCastError::InvalidSkillRank(other)),
        }
    }

    pub const fn cooldown(&self, kind: SkillKind) -> Cooldown {
        self.cooldowns[kind.index()]
    }

    pub const fn cooldowns(&self) -> [Cooldown; 3] {
        self.cooldowns
    }

    /// Validate persisted bounds: cooldown values within the bounded range, ranks within
    /// `{0,1,2}`, and rank 2 only for the supported Fire/Ice bolts.
    /// Whether this state was decoded from a legacy schema-1 nested skill record. Used by the
    /// enclosing save loader to reject a current-outer-schema mixed record.
    pub(crate) const fn decoded_from_legacy_v1(&self) -> bool {
        self.legacy_v1_source
    }

    /// Normalize an explicitly migrated legacy payload to the current schema representation
    /// (only meaningful for outer legacy migration paths); emitted records are always v2.
    pub(crate) fn normalize_to_current_schema(&mut self) {
        self.legacy_v1_source = false;
    }

    pub fn validate_saved(&self) -> Result<(), SkillCastError> {
        for (idx, cooldown) in self.cooldowns.iter().enumerate() {
            if cooldown.remaining_units() < crate::cooldown::MIN_COOLDOWN_UNITS
                || cooldown.remaining_units() > crate::cooldown::MAX_COOLDOWN_UNITS
            {
                return Err(SkillCastError::InvalidSnapshot(format!(
                    "cooldown {idx} exceeds the safe bounded range"
                )));
            }
        }
        for (ranks_index, kind) in SkillKind::ALL.iter().enumerate() {
            let rank = self.ranks[ranks_index];
            if rank > 2 {
                return Err(SkillCastError::InvalidSkillRank(rank));
            }
            if rank == 2 && *kind == SkillKind::ChargedBolt {
                return Err(SkillCastError::UnsupportedSkillRank {
                    kind: *kind,
                    rank: 2,
                });
            }
        }
        Ok(())
    }
}

#[derive(Serialize)]
struct RawSkillCastState {
    schema_version: u32,
    known: [bool; 3],
    ranks: [u8; 3],
    cooldowns: [Cooldown; 3],
}

impl Serialize for SkillCastState {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        self.validate_saved()
            .map_err(<S::Error as serde::ser::Error>::custom)?;
        RawSkillCastState {
            schema_version: SKILL_CAST_SCHEMA_VERSION,
            known: rank_to_known(self.ranks),
            ranks: self.ranks,
            cooldowns: self.cooldowns,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for SkillCastState {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct StateVisitor;
        const FIELDS: &[&str] = &["schema_version", "known", "ranks", "cooldowns"];
        impl<'de> serde::de::Visitor<'de> for StateVisitor {
            type Value = SkillCastState;
            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a strict skill-cast state object")
            }
            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: serde::de::MapAccess<'de>,
            {
                let mut schema_version: Option<u32> = None;
                let mut known: Option<[bool; 3]> = None;
                let mut ranks: Option<[u8; 3]> = None;
                let mut cooldowns: Option<[Cooldown; 3]> = None;
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "schema_version" => {
                            if schema_version.is_some() {
                                return Err(serde::de::Error::duplicate_field("schema_version"));
                            }
                            schema_version = Some(map.next_value()?);
                        }
                        "known" => {
                            if known.is_some() {
                                return Err(serde::de::Error::duplicate_field("known"));
                            }
                            known = Some(map.next_value()?);
                        }
                        "ranks" => {
                            if ranks.is_some() {
                                return Err(serde::de::Error::duplicate_field("ranks"));
                            }
                            ranks = Some(map.next_value()?);
                        }
                        "cooldowns" => {
                            if cooldowns.is_some() {
                                return Err(serde::de::Error::duplicate_field("cooldowns"));
                            }
                            cooldowns = Some(map.next_value()?);
                        }
                        other => {
                            return Err(serde::de::Error::unknown_field(other, FIELDS));
                        }
                    }
                }
                let schema_version = schema_version
                    .ok_or_else(|| serde::de::Error::missing_field("schema_version"))?;
                let cooldowns =
                    cooldowns.ok_or_else(|| serde::de::Error::missing_field("cooldowns"))?;
                let ranks = match schema_version {
                    1 => {
                        if ranks.is_some() {
                            return Err(serde::de::Error::custom(SkillCastError::Schema {
                                expected: 1,
                                found: 2,
                            }));
                        }
                        let known =
                            known.ok_or_else(|| serde::de::Error::missing_field("known"))?;
                        [
                            if known[0] { 1 } else { 0 },
                            if known[1] { 1 } else { 0 },
                            if known[2] { 1 } else { 0 },
                        ]
                    }
                    2 => {
                        let ranks =
                            ranks.ok_or_else(|| serde::de::Error::missing_field("ranks"))?;
                        let known =
                            known.ok_or_else(|| serde::de::Error::missing_field("known"))?;
                        for (index, rank) in ranks.iter().enumerate() {
                            if *rank > 2 {
                                return Err(serde::de::Error::custom(
                                    SkillCastError::InvalidSkillRank(*rank),
                                ));
                            }
                            if known[index] != (*rank != 0) {
                                return Err(serde::de::Error::custom(
                                    SkillCastError::InvalidSnapshot(format!(
                                        "skill {index} known mirror disagrees with rank {rank}"
                                    )),
                                ));
                            }
                        }
                        ranks
                    }
                    other => {
                        return Err(serde::de::Error::custom(SkillCastError::Schema {
                            expected: SKILL_CAST_SCHEMA_VERSION,
                            found: other,
                        }));
                    }
                };
                let state = SkillCastState {
                    ranks,
                    cooldowns,
                    legacy_v1_source: schema_version == 1,
                };
                state.validate_saved().map_err(serde::de::Error::custom)?;
                Ok(state)
            }
        }
        deserializer.deserialize_map(StateVisitor)
    }
}

/// One raw gameplay draw used by a Charged Bolt fan, with the integer turn
/// offset it produced. Kept as integer payload/counter evidence only.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CastRngDraw {
    pub raw_draw: u32,
    pub turn_offset: i32,
}

/// Authoritative record of one successful opening-skill cast in the skills
/// phase. Carries the actual selected target, skill kind, stable projectile
/// ids, pipeline phase and cooldown remaining after the cast.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkillsCast {
    pub skill: SkillKind,
    pub target: CastingTarget,
    pub projectile_ids: Vec<ProjectileId>,
    pub phase: PipelinePhase,
    pub cooldown_remaining_units: i64,
    pub cast_share: u32,
    pub mana_spent: u32,
    pub rng_draws: Vec<CastRngDraw>,
}

impl SkillsCast {
    /// Stable identity of the actual target selected for this cast.
    pub const fn target_id(&self) -> FoeId {
        self.target.id
    }

    /// Cooldown remaining after the successful cast in integer time units.
    pub const fn cooldown_remaining_units(&self) -> i64 {
        self.cooldown_remaining_units
    }
}

/// Output of one skills phase: casts in canonical skill order and created
/// projectiles in spawn/id order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkillPhaseResult {
    pub phase: PipelinePhase,
    pub casts: Vec<SkillsCast>,
    pub created: Vec<ProjectileCreated>,
}

fn step_skill_casts_inner(
    rules: &SkillRules,
    state: &mut SkillCastState,
    projectiles: &mut ProjectileStore,
    rng: &mut RngStreams,
    origin: WorldPoint,
    targets: &[TargetActor],
) -> Result<SkillPhaseResult, SkillCastError> {
    let mut casts = Vec::new();
    let mut created = Vec::new();
    for kind in SkillKind::ALL {
        let index = kind.index();
        if !state.is_known(kind) {
            continue;
        }
        let Some(rank) = state.rank_of_skill(kind) else {
            return Err(SkillCastError::InvalidSnapshot(format!(
                "known skill {kind:?} has no valid bounded rank"
            )));
        };
        let rule = rules.rule_for_rank(kind, rank)?;
        let after = state.cooldowns[index].decrement_for_tick(TIME_UNITS_PER_TICK)?;
        if after > 0 {
            continue;
        }
        let Some(target) =
            cast_eligible_nearest(origin, targets, rules.target_range(), rule.element())?
        else {
            // A miss leaves the decremented (possibly negative) cooldown and
            // consumes no RNG or projectile ids.
            continue;
        };

        let mut projectile_ids = Vec::new();
        let mut rng_draws = Vec::new();
        let count = rule.projectile_count();
        for _ in 0..count {
            let direction = if rule.fan_draws_per_spark() > 0 {
                let raw = draw_gameplay_raw(rng)?;
                let offset = centered_u32_to_turn_offset(raw, rule.fan_half_turn())?;
                rng_draws.push(CastRngDraw {
                    raw_draw: raw,
                    turn_offset: offset,
                });
                apply_turn_delta(target.aim, offset)
            } else {
                target.aim
            };
            let spawn = ProjectileSpawn {
                skill: kind,
                element: rule.element(),
                origin,
                direction,
                speed_units_per_second: rule.speed_units_per_second(),
                damage: rule.damage(),
                radius: rule.radius(),
                lifetime_units: rule.lifetime_units(),
                pierce_count: rule.pierce_count(),
                chill_units: rule.chill_units().unwrap_or(0),
                jitter: rule.jitter_spec(),
            };
            let created_event = projectiles.spawn(spawn)?;
            projectile_ids.push(created_event.id);
            created.push(created_event);
        }
        state.cooldowns[index]
            .start_after_successful_cast(rule.recharge_units(), TIME_UNITS_PER_TICK)?;
        let cooldown_remaining_units = state.cooldowns[index].remaining_units();
        casts.push(SkillsCast {
            skill: kind,
            target,
            projectile_ids,
            phase: PipelinePhase::Skills,
            cooldown_remaining_units,
            cast_share: rules.cast_share,
            mana_spent: rules.mana_cost,
            rng_draws,
        });
    }
    Ok(SkillPhaseResult {
        phase: PipelinePhase::Skills,
        casts,
        created,
    })
}

/// Advance the skills phase by one fixed tick.
///
/// For each known skill in canonical Fire Bolt / Charged Bolt / Ice Bolt
/// order: decrement its cooldown by exactly [`TIME_UNITS_PER_TICK`]; when
/// ready, acquire the nearest eligible target with strict range; if found,
/// spawn that skill's projectiles (Charged Bolt draws one gameplay fan draw
/// per spark), reset the cooldown to
/// `base - min(tick_units, max(0, -after_decrement))`, and record a
/// [`SkillsCast`] event. A miss leaves the decremented cooldown untouched and
/// consumes no RNG. The complete phase is transactional: on any error the
/// passed state, projectile store and RNG streams are exactly restored.
pub fn step_skill_casts(
    rules: &SkillRules,
    state: &mut SkillCastState,
    projectiles: &mut ProjectileStore,
    rng: &mut RngStreams,
    origin: WorldPoint,
    targets: &[TargetActor],
) -> Result<SkillPhaseResult, SkillCastError> {
    let mut staged_state = state.clone();
    let mut staged_projectiles = projectiles.clone();
    let mut staged_rng = rng.clone();
    let result = step_skill_casts_inner(
        rules,
        &mut staged_state,
        &mut staged_projectiles,
        &mut staged_rng,
        origin,
        targets,
    )?;
    *state = staged_state;
    *projectiles = staged_projectiles;
    *rng = staged_rng;
    Ok(result)
}
