//! Source-backed Sorceress normal open-field hero movement state.
//!
//! # Source evidence
//!
//! Read-only evidence is pinned build `20261224.1`, commit `b9cdbd537`, modules
//! `player.ts`, `config.ts` and `Game.ts`:
//!
//! - `newPlayer` starts the hero at world `(0, 0)` with `facingX = 1`,
//!   `facingY = 0`, `goal = null` and `speed = BASE_SPEED`.
//! - `config.ts` defines `BASE_SPEED = 150` world units/second and
//!   `TICK = 1 / 30`. At 30 Hz one full-speed tick is exactly
//!   `150 / 30 = 5` world units (`5 * 65_536 = 327_680` Q16.16 raw units).
//! - `Game.stepWorld` moves the hero in open field with
//!   `player.x += move.x * speed * dt; player.y += move.y * speed * dt`
//!   when `world.walls` is null. There is no acceleration, inertia, coyote
//!   time or velocity smoothing. Every moving tick updates facing to the
//!   normalized displacement actually applied (the real movement vector, never
//!   a sprite cardinal); a zero move leaves position and facing unchanged.
//! - `Game.steer` gives a held keyboard direction priority and clears the
//!   click target. Otherwise a click target walks straight toward the target;
//!   when the residual distance is strictly less than `ARRIVE_DISTANCE = 6`
//!   world units the target is cleared and the hero does not move that tick
//!   (no snap to the clicked point). The target is a world point, never a
//!   screen-pixel or layer-texture coordinate.
//! - `input.ts` `moveVector()` normalizes keyboard/touch input to a full
//!   unit vector, but returns the pad's left-stick vector with its magnitude
//!   preserved (comment: "a stick pushed half way walks her at half pace").
//!   `padControl.ts` sets `input.pad = gamepad.ts::stickVector(x, y, deadZone)`
//!   only in a run; `stickVector` returns zero when the radial reach is at or
//!   below the configured dead zone (default `0.2`) and otherwise returns the
//!   unit stick direction times `speed = min(1, (reach - deadZone) / (OUTER -
//!   deadZone))`, where `OUTER = 0.95`. The physical pad's axes are mapped
//!   direct (`axes[0]` x, `axes[1]` y, no inversion); this module does not
//!   reproduce OS dead-zone remapping or controller/animation-specific
//!   remaps. [`MoveIntent::analog_from_raw_vector`] consumes **already
//!   conditioned** input: a Q16.16 world vector whose length is the source
//!   speed in `0..=1` full deflection (half axial fixture `32_768` raw means
//!   conditioned speed `0.5`, not raw physical stick components before the
//!   dead-zone/0.95 scale). Hosts must apply that conditioning first and
//!   clamp to full deflection; raw physical stick values must not be passed
//!   through as if they were world directions. In `Game.stepWorld`, position
//!   moves by `move.x * speed * dt` (so half deflection moves 2.5 world units
//!   per tick with base `speed = 150`) while facing normalizes
//!   `move.x / length`; a zero move vector leaves position and facing
//!   unchanged. Analog input is therefore a distinct magnitude-preserving
//!   movement intent, never a keyboard direction normalized to full speed.
//! - `playerAfflictions.ts` defines the source speed-affecting statuses on
//!   the hero: `chill` (`CHILL_VELOCITY = 50`), `decrepify`
//!   (`DECREPIFY_VELOCITY = 50`), `webbed` (`WEB_VELOCITY = 50`),
//!   `holyFreeze`/`holyFreezeLeft` (monster aura slow points) and `frozen`
//!   (full stop). `chillSlow(world)` combines them (floor `MIN_VELOCITY = 25`
//!   percent) and `Game.stepWorld` computes `speed = player.speed *
//!   chillSlow(world)`. None of those amplitudes or combinations is modelled
//!   here: [`advance_tick`] authors the base `150` units/s profile only, and
//!   any present status must be rejected through the typed
//!   [`MovementModifier`] / [`check_supported_modifiers`] /
//!   [`base_step_with_modifiers`] boundary instead of silently falling back
//!   to base speed or inventing a slow multiplier.
//!
//! # D2Rust numeric rule
//!
//! This module is a typed Q16.16 integer state machine over the deterministic
//! geometry primitives in `d2s_model::geometry`. It is deliberately **not** a
//! JavaScript `f64` emulation and uses no floating point, wall clock, RNG,
//! renderer state, animation frame, sprite cardinal or viewport scale. All
//! coordinate, normalization, rounding and overflow rules belong to
//! [`d2s_model::geometry`] (documented and tested there for native and WASM);
//! this module only composes them into the evidenced movement rules:
//!
//! - Full-speed movement is `150 / 30 = 5` world units per tick via
//!   `WorldCoord::from_ratio(150, 30)` (exactly `327_680` raw).
//! - Keyboard directions are normalized `UnitVector`s and full-speed steps
//!   use geometry's bounded movement step (`bounded_scaled`): diagonals move
//!   `(231_704, 231_704)` raw per tick instead of `(327_680, 327_680)` and
//!   never exceed the whole-vector `327_680^2` step bound, preserving speed
//!   without an 8-way cardinal facing. `UnitVector::scaled` remains the
//!   separate rounded velocity helper and is not used for movement steps.
//! - Analog deflection is a normalized `UnitVector` direction plus an
//!   explicit Q16.16 [`AnalogMagnitude`] in `0..=1` full deflection. The
//!   effective per-tick step is exactly `5 * magnitude_raw` Q16 raw units
//!   (`150/30 = 5` world units at full deflection), so half deflection
//!   `32_768` moves exactly `163_840` raw (`2.5` world units), quarter moves
//!   `81_920` raw, and full deflection matches the keyboard full step. The
//!   bounded geometry step guarantees `used.length_squared() <= step^2` and
//!   facing is normalized from the actual displacement actually applied; a
//!   zero magnitude is [`MoveIntent::Stop`] semantics (no movement, facing
//!   retained).
//! - Facing nuance: because facing is normalized from the integer bounded
//!   displacement actually applied, it can differ by about +/-1 raw unit
//!   from the stored analog direction at some extreme rounding cases (the
//!   geometry integer policy). The authoritative facing is therefore the
//!   normalized actual movement vector, not a bit-exact legacy `f64` unit
//!   face mapping; tests pin the actual applied positions/facings for the
//!   verified analog fixtures (for example half diagonal `(46341, 46341)`, raw
//!   diagonal half `(46341, 46341)` from normalized `(23170, 23170)`).
//! - Click-to-walk uses `WorldPoint::advance_towards_point`, which clamps a
//!   closer approach to the exact remaining distance instead of overshooting
//!   (at the fixed 5-unit step and strict 6-unit stop distance the clamp is
//!   normally unreachable, but it remains enforced by the primitive).
//!
//! # State, intents and failure atomicity
//!
//! [`HeroMovement`] holds only world position, normalized facing and a
//! [`MotionStage`] carrying the mutually exclusive active keyboard direction,
//! analog deflection or fixed click target. Its JSON form is strict, validates
//! every field, carries an explicit schema version and contains only raw
//! integer coordinates/magnitudes.
//!
//! [`advance_tick`] is a pure function: it takes the current state, a
//! [`MoveIntent`] and a [`MotionEligibility`] guard and returns a
//! [`MovementStep`] containing the complete next state, movement flag and
//! applied displacement. Every validation or arithmetic failure returns a
//! typed [`MovementError`] before producing a next state, so callers can never
//! observe a partially applied position, facing or stage.
//!
//! `MotionEligibility` is the explicit guard for the controller's play-state
//! gate: `Paused`, `LevelUp` and `Dead` are rejected with
//! [`MovementError::MotionBlocked`] and no state change. This module does not
//! replace `Game`'s `PlayState`/death gate; the controller maps its state into
//! `MotionEligibility` and must only invoke movement in its eligible phase.
//!
//! # Explicitly unsupported boundaries and speed modifiers
//!
//! Source ordinary Act I open-field hero movement has no wall/prop collision
//! branch (`world.walls` is null) and no hero-vs-monster separation. This
//! increment does not invent either, nor pathfinding or world-boundary
//! clamping: a move whose checked arithmetic would leave the bounded world
//! fails with [`MovementError::Overflow`] instead of clamping, and the
//! deferred rules are named by [`UnsupportedMovement`].
//!
//! [`advance_tick`] accepts only the **base** speed profile (no active speed
//! modifiers). It does not store status effects in [`HeroMovement`], and it
//! must not be called by a controller that has any active source modifier
//! (chill, frozen, webbed, decrepify, holy freeze): such a controller invokes
//! [`check_supported_modifiers`] or [`base_step_with_modifiers`] first with
//! its active [`MovementModifier`] list (including an empty slice for "none
//! active"), which returns [`MovementError::Unsupported`] with
//! [`UnsupportedMovement::MovementModifier`] before any position, facing,
//! stage, moved flag or displacement is computed or mutated. There is no
//! silent fallback to `150` units/s and no invented slow fraction: the
//! source `chillSlow(world)` amplitudes are explicitly unmodelled.
//! [`SpeedModifierScope`] is an explicit no-`Default` classification helper
//! so a controller cannot confuse "no modifiers active" with an accidentally
//! defaulted boolean.
//!
//! # Controller integration note
//!
//! This module is registered as `pub mod movement;` by the integration parent
//! in `d2s-sim/src/lib.rs`. The separate `Game` step between ticks (mapping
//! `PlayState`/death to `MotionEligibility`, calling [`advance_tick`] or
//! [`base_step_with_modifiers`] in the hero phase, storing the returned state
//! and publishing its position/facing through projection instead of
//! `HeroProjection::Unavailable`) remains integration-owned and is intentionally
//! not done here. No animation clock, target selection, collision, separation,
//! projectile or full-game logic is implemented by this module.

use std::fmt;

use d2s_model::geometry::{
    GeometryError, Q16_16_SCALE, UnitVector, WorldCoord, WorldPoint, WorldVector,
};
use serde::de::{self, Deserializer, MapAccess, Visitor};
use serde::ser::{SerializeMap, SerializeStruct};
use serde::{Deserialize, Serialize, Serializer};

use crate::ids::TICKS_PER_SECOND;

/// Sorceress normal base movement speed in world units per second
/// (`BASE_SPEED = 150` in the pinned `config.ts`).
pub const HERO_SPEED_UNITS_PER_SECOND: i32 = 150;

/// Exact world units moved by one full-speed tick at 30 Hz
/// (`150 units/s / 30 ticks/s = 5`).
pub const HERO_SPEED_PER_TICK_UNITS: i32 = 5;

/// Exact Q16.16 raw movement per full-speed tick (`5 * 65_536 = 327_680`).
pub const HERO_SPEED_PER_TICK_RAW: i32 = HERO_SPEED_PER_TICK_UNITS * Q16_16_SCALE;

/// Raw analog magnitude at full deflection (`1.0`, same Q16 scale as one
/// world unit). The pinned host `stickVector` clamps speed to at most this;
/// values above full deflection are rejected rather than becoming a boost.
pub const ANALOG_MAGNITUDE_FULL_RAW: i32 = Q16_16_SCALE;

/// Strict click-to-walk stop distance in world units (`ARRIVE_DISTANCE = 6`).
///
/// A residual distance strictly less than this clears the target without
/// moving or snapping; a distance of exactly 6 still accepts one step.
pub const CLICK_STOP_DISTANCE_UNITS: i32 = 6;

/// Schema version of the serialized [`HeroMovement`] state.
///
/// Version 1 covers the `Direction`, `WalkTo` and `Analog` stages; the analog
/// variant was added while this module was still unreleased and unwired from
/// `Game` saves, so no existing persisted user format changed and no version
/// bump is needed. A future schema change after integration must be introduced
/// as an explicit versioned migration in the parent save format; this module
/// rejects any other version instead of guessing an upgrade.
pub const HERO_MOVEMENT_SCHEMA_VERSION: u32 = 1;

/// Typed eligibility guard for the controller's play-state/death gate.
///
/// Only [`MotionEligibility::Allowed`] permits [`advance_tick`] motion. The module never decides paused/level-up/dead transitions itself;
/// it only refuses to move when the controller reports a blocked state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MotionEligibility {
    /// Normal gameplay tick with a living hero.
    Allowed,
    /// Host paused the run.
    Paused,
    /// A level-up card pick is pending.
    LevelUp,
    /// The hero is dead.
    Dead,
}

impl MotionEligibility {
    /// Whether movement is permitted in this state.
    pub const fn allows_motion(self) -> bool {
        matches!(self, Self::Allowed)
    }

    /// Stable diagnostic name used in errors and saves/logs.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Allowed => "allowed",
            Self::Paused => "paused",
            Self::LevelUp => "level_up",
            Self::Dead => "dead",
        }
    }
}

impl fmt::Display for MotionEligibility {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Analog deflection magnitude in Q16.16 units of full speed (`0` at rest,
/// `ANALOG_MAGNITUDE_FULL_RAW` full deflection).
///
/// Serializes as a bare signed raw integer and validates `0..=65_536` on
/// construction and deserialization. Negative values, floats and values above
/// full deflection fail typed instead of becoming a speed boost or silently
/// clamping. A zero magnitude is accepted as an input meaning "at rest" and
/// produces [`MoveIntent::Stop`]-equivalent motion (see [`MoveIntent::Analog`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
#[repr(transparent)]
pub struct AnalogMagnitude(i32);

impl AnalogMagnitude {
    /// At rest (`0` raw, zero speed).
    pub const ZERO: Self = Self(0);
    /// Full deflection (`65_536` raw, full keyboard-equivalent speed).
    pub const FULL: Self = Self(ANALOG_MAGNITUDE_FULL_RAW);

    /// Construct from a raw Q16.16 magnitude in `0..=65_536`.
    pub const fn from_raw(raw: i32) -> Result<Self, MovementError> {
        if raw >= 0 && raw <= ANALOG_MAGNITUDE_FULL_RAW {
            Ok(Self(raw))
        } else {
            Err(MovementError::AnalogMagnitudeOutOfRange { raw: raw as i64 })
        }
    }

    /// Raw Q16.16 magnitude (`0` at rest, `65_536` full deflection).
    pub const fn raw(self) -> i32 {
        self.0
    }

    /// Whether this magnitude is at rest.
    pub const fn is_zero(self) -> bool {
        self.0 == 0
    }

    /// Exact raw per-tick displacement budget: `5 * magnitude_raw`.
    ///
    /// Because a full-speed tick is exactly `5` world units (`150/30`), the
    /// Q16 scale cancels: raw step = `(5 * raw_magnitude)`, e.g. `32768 ->
    /// 163840` (2.5 units) and `16384 -> 81920` (1.25 units). The result is
    /// always within the bounded [`WorldCoord`] range.
    pub fn effective_step(self) -> Result<WorldCoord, MovementError> {
        let step = self
            .0
            .checked_mul(HERO_SPEED_PER_TICK_UNITS)
            .ok_or(MovementError::Overflow)?;
        WorldCoord::from_raw(step).map_err(MovementError::from_geometry)
    }
}

impl Serialize for AnalogMagnitude {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_i32(self.0)
    }
}

impl<'de> Deserialize<'de> for AnalogMagnitude {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = i32::deserialize(deserializer)?;
        Self::from_raw(raw).map_err(de::Error::custom)
    }
}

/// Lightweight snapshot of how the current movement stage is driven.
///
/// `Direction`, `Analog` and `WalkTo` are mutually exclusive by construction.
/// `WalkTo` always carries a target at least the strict 6-unit stop distance
/// away from the current position; states closer than that are invalid and
/// rejected on restore. A persisted `Analog` stage must have non-zero
/// magnitude (zero analog input clears to `Idle` on that tick).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MotionStage {
    /// No active keyboard/analog direction or click target; the hero stands still.
    Idle,
    /// Active keyboard direction, already normalized by geometry (full speed).
    Direction(UnitVector),
    /// Active analog deflection with preserved magnitude (`0..=1` full speed).
    Analog {
        /// Normalized movement/facing direction.
        direction: UnitVector,
        /// Preserved analog deflection magnitude (non-zero in persisted state).
        magnitude: AnalogMagnitude,
    },
    /// Active fixed click-to-walk world target.
    WalkTo(WorldPoint),
}

/// Source-named hero speed modifier/status from `playerAfflictions.ts`.
///
/// The pinned source holds hero afflictions
/// `{ chill, frozen, decrepify, holyFreeze, holyFreezeLeft, webbed }` and
/// applies them in `chillSlow(world)` (`Game.stepWorld` computes
/// `speed = player.speed * chillSlow(world)`):
///
/// - [`MovementModifier::Chilled`]: `world.afflictions.chill > 0`
///   (`CHILL_VELOCITY = 50`, D2 cold slow points).
/// - [`MovementModifier::Frozen`]: `world.afflictions.frozen > 0` (source
///   `chillSlow` returns `0`, a full stop; note the pinned source comment
///   says nothing sets `frozen` since HOR-8238, but the branch exists).
/// - [`MovementModifier::Webbed`]: `world.afflictions.webbed > 0`
///   (`WEB_VELOCITY = 50`, spider web slow points).
/// - [`MovementModifier::Decrepify`]: `world.afflictions.decrepify > 0`
///   (`DECREPIFY_VELOCITY = 50`, curse slow points).
/// - [`MovementModifier::HolyFreeze`]: `world.afflictions.holyFreezeLeft > 0`
///   (monster Holy Freeze aura applies `holyFreeze` slow points).
///
/// None of these amplitudes or additive `chillSlow` combinations is modelled
/// by this base movement module: any presence is rejected explicitly by
/// [`check_supported_modifiers`] / [`base_step_with_modifiers`] and is never
/// coerced to base `150` units/s or to a guessed fraction. The wire form is a
/// strict bounded string (`"chilled"`, `"frozen"`, `"webbed"`,
/// `"decrepify"`, `"holy_freeze"`), never an unbounded free string.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MovementModifier {
    /// Source `chill` affliction active (cold slow; `CHILL_VELOCITY = 50`).
    Chilled,
    /// Source `frozen` affliction active (`chillSlow` returns `0`).
    Frozen,
    /// Source `webbed` affliction active (`WEB_VELOCITY = 50`).
    Webbed,
    /// Source `decrepify` curse active (`DECREPIFY_VELOCITY = 50`).
    Decrepify,
    /// Source `holyFreezeLeft > 0` monster Holy Freeze aura active.
    HolyFreeze,
}

impl MovementModifier {
    /// Every source speed modifier known to this boundary, in source order.
    pub const ALL: [Self; 5] = [
        Self::Chilled,
        Self::Frozen,
        Self::Webbed,
        Self::Decrepify,
        Self::HolyFreeze,
    ];

    /// Stable snake-case wire/diagnostic name for this modifier.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Chilled => "chilled",
            Self::Frozen => "frozen",
            Self::Webbed => "webbed",
            Self::Decrepify => "decrepify",
            Self::HolyFreeze => "holy_freeze",
        }
    }

    /// Source hero-affliction field(s) this modifier maps from.
    pub const fn source_field(self) -> &'static str {
        match self {
            Self::Chilled => "chill",
            Self::Frozen => "frozen",
            Self::Webbed => "webbed",
            Self::Decrepify => "decrepify",
            Self::HolyFreeze => "holyFreeze/holyFreezeLeft",
        }
    }

    /// Parse a strict wire name back into the bounded enum (`None` for any
    /// unknown, unbounded or differently-cased name).
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "chilled" => Some(Self::Chilled),
            "frozen" => Some(Self::Frozen),
            "webbed" => Some(Self::Webbed),
            "decrepify" => Some(Self::Decrepify),
            "holy_freeze" => Some(Self::HolyFreeze),
            _ => None,
        }
    }
}

impl fmt::Display for MovementModifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl Serialize for MovementModifier {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(self.name())
    }
}

impl<'de> Deserialize<'de> for MovementModifier {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct MovementModifierVisitor;

        impl<'de> Visitor<'de> for MovementModifierVisitor {
            type Value = MovementModifier;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(
                    "one of the bounded source movement modifiers \"chilled\", \"frozen\", \"webbed\", \"decrepify\", \"holy_freeze\"",
                )
            }

            fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                MovementModifier::from_name(value).ok_or_else(|| {
                    de::Error::custom(format!(
                        "unknown source movement modifier {value:?}; expected one of chilled, frozen, webbed, decrepify, holy_freeze"
                    ))
                })
            }
        }

        deserializer.deserialize_str(MovementModifierVisitor)
    }
}

/// Explicit classification of the active hero speed-modifier scope.
///
/// Deliberately has **no `Default`** implementation: a defaulted `false`/zero
/// boolean must never silently mean "no chill active". Build it from the
/// controller's actual active modifier list through
/// [`SpeedModifierScope::from_modifiers`] or [`SpeedModifierScope::check`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SpeedModifierScope {
    /// Verified base profile (`150` units/s, no active speed modifiers).
    BaseNoModifiers,
    /// At least one source speed modifier is active; modifiers are not
    /// modelled so movement must fail typed (the first active modifier in
    /// caller order is reported, plus the total active count).
    Unsupported {
        /// First active modifier in caller order.
        first: MovementModifier,
        /// Total number of active modifiers supplied (>= 1).
        count: usize,
    },
}

impl SpeedModifierScope {
    /// Classify the controller's active modifiers without mutating anything.
    pub fn from_modifiers(modifiers: &[MovementModifier]) -> Self {
        match modifiers.split_first() {
            None => Self::BaseNoModifiers,
            Some((first, rest)) => Self::Unsupported {
                first: *first,
                count: 1 + rest.len(),
            },
        }
    }

    /// Return `Ok(())` only for [`SpeedModifierScope::BaseNoModifiers`]; any
    /// present modifier fails typed with [`UnsupportedMovement::MovementModifier`].
    pub const fn check(self) -> Result<(), MovementError> {
        match self {
            Self::BaseNoModifiers => Ok(()),
            Self::Unsupported { first, .. } => Err(MovementError::Unsupported(
                UnsupportedMovement::MovementModifier(first),
            )),
        }
    }
}

/// Check the base-profile precondition: no active source movement modifier.
///
/// Returns `Ok(())` only for an empty slice. Any present modifier returns
/// [`MovementError::Unsupported`] with
/// [`UnsupportedMovement::MovementModifier`] for the first supplied modifier,
/// before any movement state, stage, moved flag or displacement is computed.
/// Modifier amplitudes (`chillSlow` / `CHILL_VELOCITY` etc.) are explicitly
/// not modelled; there is no base-speed fallback or invented multiplier.
pub fn check_supported_modifiers(modifiers: &[MovementModifier]) -> Result<(), MovementError> {
    SpeedModifierScope::from_modifiers(modifiers).check()
}

/// Explicit movement evidence boundary that is not modelled in this increment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UnsupportedMovement {
    /// Camp/Tristram wall, prop or scenery collision (`world.walls` null in
    /// the evidenced open field).
    WallOrPropCollision,
    /// Hero-vs-monster separation (the verified open-field hero path adds no
    /// separation step).
    HeroMonsterSeparation,
    /// Pathfinding around obstacles; click targets are straight-line only.
    Pathfinding,
    /// Clamping a move to the bounded world limit; checked overflow fails
    /// typed instead.
    WorldBoundaryClamping,
    /// A source hero speed modifier/status (`chillSlow`: chill, frozen, web,
    /// decrepify, holy freeze) is active. Its amplitude is not modelled; the
    /// move is rejected before any state change and never falls back to base
    /// `150` units/s or an invented slow multiplier.
    MovementModifier(MovementModifier),
}

impl fmt::Display for UnsupportedMovement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WallOrPropCollision => f.write_str(
                "wall or prop collision (the evidenced open field has no walls; collision is deferred)",
            ),
            Self::HeroMonsterSeparation => f.write_str(
                "hero-monster separation (the evidenced open-field hero movement has none; deferred)",
            ),
            Self::Pathfinding => {
                f.write_str("pathfinding around obstacles (fixed straight-line click target only)")
            }
            Self::WorldBoundaryClamping => f.write_str(
                "world-boundary clamping of an out-of-range move (checked overflow fails typed)",
            ),
            Self::MovementModifier(modifier) => write!(
                f,
                "source speed modifier {} (source field {}) is active; modifier amplitudes and chillSlow combinations are explicitly not modelled (base 150 units/s speed only, no invented slow or base-speed fallback)",
                modifier.name(),
                modifier.source_field()
            ),
        }
    }
}

/// Invalid restored [`HeroMovement`] invariants.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InvalidMovementState {
    /// A persisted `WalkTo` stage had a target strictly closer than the
    /// 6-unit stop distance. `advance_tick` always clears such a target, so
    /// this state cannot be produced by the movement state machine.
    ClickTargetWithinStopDistance,
    /// A persisted `Analog` stage had zero magnitude. Zero analog input clears
    /// the stage to `Idle` on that tick, so this state cannot be produced by
    /// the movement state machine.
    ZeroAnalogMagnitude,
}

impl fmt::Display for InvalidMovementState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ClickTargetWithinStopDistance => write!(
                f,
                "click target is strictly within the {CLICK_STOP_DISTANCE_UNITS}-world-unit stop distance"
            ),
            Self::ZeroAnalogMagnitude => write!(
                f,
                "persisted Analog stage has zero magnitude (zero analog clears to Idle)"
            ),
        }
    }
}

impl std::error::Error for InvalidMovementState {}

/// Typed movement failure. Every failure is explicit and leaves caller state
/// untouched; no path panics, clamps, wraps or silently approximates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MovementError {
    /// The controller reported a non-`Allowed` eligibility state; no state
    /// mutation occurred.
    MotionBlocked(MotionEligibility),
    /// A zero vector cannot define a movement direction/facing.
    ZeroDirection,
    /// A keyboard direction vector was partial (length strictly below one
    /// full-deflection world unit). It was rejected instead of silently
    /// normalized to full speed; use [`MoveIntent::analog_from_raw_vector`] /
    /// [`MoveIntent::Analog`] to preserve a partial magnitude.
    PartialDirection,
    /// A raw direction was not an approximately unit-length Q16.16 vector.
    InvalidDirection,
    /// An analog magnitude was negative or above full deflection (`1.0`).
    AnalogMagnitudeOutOfRange {
        /// Raw Q16.16 magnitude supplied by the caller.
        raw: i64,
    },
    /// Checked movement arithmetic left the bounded Q16.16 world range.
    Overflow,
    /// A raw command value was outside the bounded Q16.16 world range.
    OutOfRange,
    /// A restored or constructed state violated a [`HeroMovement`] invariant.
    InvalidState(InvalidMovementState),
    /// Serialized state used a schema version this module does not implement.
    UnsupportedSchema {
        /// Version found in the state.
        found: u32,
        /// Version implemented by this module.
        expected: u32,
    },
    /// A named open-field rule outside this increment was requested.
    Unsupported(UnsupportedMovement),
    /// Another geometry failure propagated unchanged from `d2s-model`.
    Geometry(GeometryError),
}

impl MovementError {
    /// Map a geometry primitive failure to its movement-facing error class.
    fn from_geometry(error: GeometryError) -> Self {
        match error {
            GeometryError::ZeroVector => Self::ZeroDirection,
            GeometryError::NotUnitLength => Self::InvalidDirection,
            GeometryError::Overflow => Self::Overflow,
            GeometryError::OutOfRange => Self::OutOfRange,
            other => Self::Geometry(other),
        }
    }
}

impl fmt::Display for MovementError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MotionBlocked(eligibility) => {
                write!(f, "hero movement is blocked in state {eligibility}")
            }
            Self::ZeroDirection => {
                f.write_str("zero direction cannot define hero movement or facing")
            }
            Self::PartialDirection => f.write_str(
                "partial direction vector is not a full-speed keyboard direction; use MoveIntent::analog_from_raw_vector or MoveIntent::Analog to preserve magnitude",
            ),
            Self::InvalidDirection => f.write_str(
                "direction is not an approximately unit-length Q16.16 vector (keyboard directions are full-length units; partial analog vectors use MoveIntent::Analog)",
            ),
            Self::AnalogMagnitudeOutOfRange { raw } => write!(
                f,
                "analog magnitude raw {raw} is outside [0, {ANALOG_MAGNITUDE_FULL_RAW}] (full deflection is {ANALOG_MAGNITUDE_FULL_RAW}; clamp raw stick deflection to full, values above full are not a speed boost)"
            ),
            Self::Overflow => f.write_str(
                "hero movement checked arithmetic exceeded the bounded world coordinate range",
            ),
            Self::OutOfRange => f.write_str(
                "hero movement value is outside the bounded Q16.16 world coordinate range",
            ),
            Self::InvalidState(error) => write!(f, "invalid hero movement state: {error}"),
            Self::UnsupportedSchema { found, expected } => write!(
                f,
                "unsupported hero movement schema version {found} (expected {expected})"
            ),
            Self::Unsupported(rule) => {
                write!(f, "hero open-field movement does not support {rule}")
            }
            Self::Geometry(error) => write!(f, "geometry failure in hero movement: {error}"),
        }
    }
}

impl std::error::Error for MovementError {}

/// Authoritative Sorceress open-field movement state.
///
/// Initial state is position `(0, 0)`, facing east `(1, 0)` and
/// [`MotionStage::Idle`], matching `newPlayer` in the pinned source.
///
/// Serializes as strict raw-integer JSON:
/// `{"schema_version": 1, "position": {"x": raw, "y": raw},
/// "facing": {"x": raw, "y": raw}, "stage": ...}`. Fields are private so the
/// state can only be built through the initial value, [`HeroMovement::from_parts`]
/// (which validates invariants) or strict validated deserialization.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct HeroMovement {
    position: WorldPoint,
    facing: UnitVector,
    stage: MotionStage,
}

impl HeroMovement {
    /// Initial Sorceress normal open-field state: `(0, 0)`, facing east, idle.
    pub const INITIAL: Self = Self {
        position: WorldPoint::ZERO,
        facing: UnitVector::EAST,
        stage: MotionStage::Idle,
    };

    /// Construct the initial state (`(0, 0)`, facing east, idle).
    pub const fn new() -> Self {
        Self::INITIAL
    }

    /// Construct a validated state (for example from an encounter scenario
    /// coordinate or a validated save restore).
    ///
    /// Fails typed if a `WalkTo` target is strictly within the 6-unit stop
    /// distance, matching the state invariant enforced by deserialization.
    pub fn from_parts(
        position: WorldPoint,
        facing: UnitVector,
        stage: MotionStage,
    ) -> Result<Self, MovementError> {
        Self::validate_parts(position, stage)?;
        Ok(Self {
            position,
            facing,
            stage,
        })
    }

    /// Current authoritative world position.
    pub const fn position(&self) -> WorldPoint {
        self.position
    }

    /// Current normalized facing unit vector.
    pub const fn facing(&self) -> UnitVector {
        self.facing
    }

    /// Current motion stage (idle, keyboard direction, analog or click target).
    pub const fn stage(&self) -> MotionStage {
        self.stage
    }

    /// Active click-to-walk target, if the stage is `WalkTo`.
    pub const fn click_target(&self) -> Option<WorldPoint> {
        match self.stage {
            MotionStage::WalkTo(target) => Some(target),
            MotionStage::Idle | MotionStage::Direction(_) | MotionStage::Analog { .. } => None,
        }
    }

    /// Active keyboard direction, if the stage is `Direction`.
    pub const fn keyboard_direction(&self) -> Option<UnitVector> {
        match self.stage {
            MotionStage::Direction(direction) => Some(direction),
            MotionStage::Idle | MotionStage::Analog { .. } | MotionStage::WalkTo(_) => None,
        }
    }

    /// Active analog `(direction, magnitude)`, if the stage is `Analog`.
    pub const fn analog(&self) -> Option<(UnitVector, AnalogMagnitude)> {
        match self.stage {
            MotionStage::Analog {
                direction,
                magnitude,
            } => Some((direction, magnitude)),
            MotionStage::Idle | MotionStage::Direction(_) | MotionStage::WalkTo(_) => None,
        }
    }

    /// Validate the state invariants (used by restore, construction and
    /// deserialization).
    pub fn validate(&self) -> Result<(), MovementError> {
        Self::validate_parts(self.position, self.stage)
    }

    fn validate_parts(position: WorldPoint, stage: MotionStage) -> Result<(), MovementError> {
        match stage {
            MotionStage::WalkTo(target) => {
                let stop = click_stop_distance()?;
                if position
                    .distance_less_than(target, stop)
                    .map_err(MovementError::from_geometry)?
                {
                    return Err(MovementError::InvalidState(
                        InvalidMovementState::ClickTargetWithinStopDistance,
                    ));
                }
            }
            MotionStage::Analog { magnitude, .. } if magnitude.is_zero() => {
                return Err(MovementError::InvalidState(
                    InvalidMovementState::ZeroAnalogMagnitude,
                ));
            }
            MotionStage::Idle | MotionStage::Direction(_) | MotionStage::Analog { .. } => {}
        }
        Ok(())
    }

    /// Pure per-tick transition; equivalent to the free [`advance_tick`].
    pub fn advance_tick(
        &self,
        intent: MoveIntent,
        eligibility: MotionEligibility,
    ) -> Result<MovementStep, MovementError> {
        advance_tick(self, intent, eligibility)
    }
}

impl Default for HeroMovement {
    fn default() -> Self {
        Self::new()
    }
}

/// One tick's typed movement request from the controller.
///
/// Hosts capture repeated keyboard directions, analog stick vectors and
/// click/hold world points; this module consumes no OS, touch or controller
/// hardware input. Keyboard and analog are deliberately distinct: a keyboard
/// [`MoveIntent::Direction`] always moves at full speed, while
/// [`MoveIntent::Analog`] preserves its bounded deflection magnitude (source
/// `input.ts` gives keys/touch a unit vector and the pad its stick magnitude).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MoveIntent {
    /// Keep the current stage (including a held/fixed click target, active
    /// keyboard direction or active analog deflection). With no stage, the
    /// hero stands still.
    KeepCurrent,
    /// Set a new normalized keyboard direction and clear any click target or
    /// analog deflection. Hosts supply repeated key directions while keys are
    /// held; releasing keys is [`MoveIntent::Stop`]. Always full speed.
    Direction(UnitVector),
    /// Set an analog direction with preserved deflection magnitude, clearing
    /// any click target or keyboard direction. A zero magnitude is accepted as
    /// "at rest" and has [`MoveIntent::Stop`] semantics (no movement, stage
    /// clears to `Idle`, facing retained); it is never converted to east or
    /// full speed. Hosts whose resting pad should leave an active click target
    /// walking (source `moveVector` returns zero without clearing the target)
    /// send [`MoveIntent::KeepCurrent`] instead of zero analog.
    Analog {
        /// Normalized deflection direction.
        direction: UnitVector,
        /// Q16.16 deflection magnitude in `0..=1` full speed.
        magnitude: AnalogMagnitude,
    },
    /// Set a fixed world click target and clear any keyboard/analog intention.
    WalkTo(WorldPoint),
    /// Clear click target, keyboard direction and analog deflection, retaining
    /// position and facing.
    Stop,
}

impl MoveIntent {
    /// Build a keyboard [`MoveIntent::Direction`] by normalizing a bounded
    /// Q16.16 **full-deflection** world vector with geometry (diagonals
    /// normalize to unit length without changing speed).
    ///
    /// Partial vectors (length strictly below one world unit, for example a
    /// half stick `32_768` raw) fail with [`MovementError::PartialDirection`]
    /// and are never silently normalized to full speed; use
    /// [`MoveIntent::analog_from_raw_vector`] or [`MoveIntent::Analog`] for
    /// partial deflection. Zero fails with [`MovementError::ZeroDirection`];
    /// bounded out-of-range vectors fail with `OutOfRange`; no floating-point
    /// input is accepted.
    pub fn direction_from_vector(vector: WorldVector) -> Result<Self, MovementError> {
        if vector == WorldVector::ZERO {
            return Err(MovementError::ZeroDirection);
        }
        let full_squared = u128::from(Q16_16_SCALE as u32) * u128::from(Q16_16_SCALE as u32);
        if vector.length_squared() < full_squared {
            return Err(MovementError::PartialDirection);
        }
        UnitVector::normalize(vector)
            .map(Self::Direction)
            .map_err(MovementError::from_geometry)
    }

    /// Build a keyboard direction from raw Q16.16 components that must
    /// already be an approximately unit-length vector.
    ///
    /// Zero fails with `ZeroDirection`; non-unit raw directions (including
    /// partial vectors such as `(32_768, 0)`) fail with `InvalidDirection`;
    /// raw components outside the bounded model range fail with `OutOfRange`.
    pub fn direction_from_raw_unit(x: i32, y: i32) -> Result<Self, MovementError> {
        // Enforce the bounded Q16.16 coordinate range before geometry's
        // squared-norm check so extreme raw values fail typed.
        WorldCoord::from_raw(x).map_err(MovementError::from_geometry)?;
        WorldCoord::from_raw(y).map_err(MovementError::from_geometry)?;
        UnitVector::from_raw(x, y)
            .map(Self::Direction)
            .map_err(MovementError::from_geometry)
    }

    /// Build a keyboard direction from raw Q16.16 vector components,
    /// normalizing the bounded **full-deflection** vector with geometry.
    ///
    /// Partial vectors (for example a half stick `(32_768, 0)`) fail with
    /// [`MovementError::PartialDirection`] instead of being silently
    /// converted to full speed; use [`MoveIntent::analog_from_raw_vector`].
    pub fn direction_from_raw_vector(dx: i32, dy: i32) -> Result<Self, MovementError> {
        let vector = WorldVector::from_raw(dx, dy).map_err(MovementError::from_geometry)?;
        Self::direction_from_vector(vector)
    }

    /// Build an analog [`MoveIntent::Analog`] from an **already conditioned**
    /// bounded raw Q16.16 deflection vector, preserving its magnitude (source
    /// `input.ts` pad vector: a stick pushed half way walks at half pace).
    ///
    /// # Conditioned-input precondition
    ///
    /// The pinned host pipeline is `padControl.ts` -> `input.pad =
    /// gamepad.ts::stickVector(pad.x, pad.y, deadZone)` ->
    /// `input.ts::moveVector()` -> `Game.stepWorld`. `stickVector` returns
    /// zero at or inside the radial dead zone (default `0.2`) and otherwise
    /// returns the stick unit direction times
    /// `min(1, (reach - deadZone) / (0.95 - deadZone))`. Physical pad axes are
    /// read direct (`axes[0]` x, `axes[1]` y, no axis inversion; no
    /// animation-specific remap is implied here). This constructor takes the
    /// **conditioned** speed vector in Q16.16 world units (`1.0` full
    /// deflection = `65_536` raw), not raw physical stick axis readings:
    /// hosts must apply the dead-zone and `0.95` outer-scale conditioning
    /// first, then convert to Q16 and clamp to full deflection. The simulator
    /// does not recreate OS dead-zone math; the half axial fixture
    /// `(32_768, 0)` already denotes conditioned speed `0.5` (and a half
    /// diagonal fixture likewise keeps its conditioned magnitude instead of
    /// becoming full speed).
    ///
    /// * `(32_768, 0)` -> direction east, magnitude `32_768` (`0.5`), which
    ///   moves exactly `163_840` raw (`2.5` world units) per tick.
    /// * `(16_384, 0)` -> direction east, magnitude `16_384` (`0.25`).
    /// * Zero vector returns [`MoveIntent::Stop`] (source zero move vector has
    ///   no direction; it never resets facing to east).
    /// * Magnitude is the exact floor integer length of the raw vector so it
    ///   can never overstate deflection. A vector longer than one world unit
    ///   (above full deflection) fails typed with
    ///   [`MovementError::AnalogMagnitudeOutOfRange`]; hosts apply the source
    ///   `stickVector` clamp before sending and this module never boosts speed
    ///   above full deflection. Non-zero input direction is normalized by
    ///   geometry, independent of its magnitude.
    pub fn analog_from_raw_vector(dx: i32, dy: i32) -> Result<Self, MovementError> {
        let vector = WorldVector::from_raw(dx, dy).map_err(MovementError::from_geometry)?;
        if vector == WorldVector::ZERO {
            return Ok(Self::Stop);
        }
        let raw_length = floor_sqrt_u128(vector.length_squared());
        if raw_length > u128::from(ANALOG_MAGNITUDE_FULL_RAW as u32) {
            return Err(MovementError::AnalogMagnitudeOutOfRange {
                raw: i64::try_from(raw_length).unwrap_or(i64::MAX),
            });
        }
        let magnitude = AnalogMagnitude::from_raw(raw_length as i32)?;
        let direction = UnitVector::normalize(vector).map_err(MovementError::from_geometry)?;
        Ok(Self::Analog {
            direction,
            magnitude,
        })
    }
}

/// Result of one eligible movement tick.
///
/// `state` is the complete next authoritative [`HeroMovement`]. `used` is the
/// exact rounded integer displacement applied and `moved` is true iff a
/// non-zero displacement was applied; a tick with no movement preserves the
/// previous facing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct MovementStep {
    /// Complete state after this tick.
    pub state: HeroMovement,
    /// Whether the hero actually moved this tick.
    pub moved: bool,
    /// Exact rounded displacement applied (`WorldVector::ZERO` when idle).
    pub used: WorldVector,
}

/// Advance the hero movement state by one eligible 30 Hz play tick using the
/// **base** speed profile only (`150` units/s; no active speed modifier).
///
/// This function is pure: it never mutates `state` or any global state. On
/// any failure the typed [`MovementError`] is returned and no next state is
/// produced, so callers observe atomic rollback by construction.
///
/// A controller that has any source hero speed modifier input (see
/// [`MovementModifier`]: chill, frozen, webbed, decrepify, holy freeze) must
/// not call this function directly; it must call
/// [`base_step_with_modifiers`] or [`check_supported_modifiers`] first so a
/// present modifier fails explicitly instead of silently moving at base
/// speed or an invented slow fraction.
///
/// Rules implemented from the pinned source:
/// 1. `MotionEligibility` must be `Allowed`; otherwise `MotionBlocked`.
/// 2. `Stop` clears target/direction and retains position and facing.
/// 3. `Direction` clears the click target and analog, moves one full-speed
///    step (`5` world units) along the already-normalized unit vector, and
///    sets facing to the normalized displacement actually applied.
/// 4. `Analog { direction, magnitude }` clears the click target and keyboard
///    direction. A zero magnitude has `Stop` semantics (no movement, stage
///    becomes `Idle`, facing retained). Otherwise it moves with the exact
///    bounded step `5 * magnitude_raw` Q16 raw units (half `32_768` ->
///    `163_840` raw = 2.5 units; quarter `16_384` -> `81_920` raw = 1.25
///    units) along the normalized direction, sets facing to the normalized
///    displacement actually applied, and keeps the `Analog` stage.
/// 5. `WalkTo` clears keyboard/analog direction and walks straight toward the fixed
///    world target. Residual distance strictly `< 6` world units clears the
///    target with no movement (and preserves facing). Otherwise the step is
///    clamped by geometry to the true remaining distance (never passing a
///    target coordinate or exceeding the 5-unit step bound) and facing is
///    updated to the normalized displacement actually applied; a resulting
///    residual `< 6` clears the target at the end of the moving tick so a
///    persisted `WalkTo` stage always has a target at least 6 units away.
/// 6. `KeepCurrent` continues the current stage without changing it
///    (fixed click target, keyboard direction or analog deflection); `Idle`
///    stays still.
pub fn advance_tick(
    state: &HeroMovement,
    intent: MoveIntent,
    eligibility: MotionEligibility,
) -> Result<MovementStep, MovementError> {
    if !eligibility.allows_motion() {
        return Err(MovementError::MotionBlocked(eligibility));
    }
    let step = full_speed_step()?;
    match intent {
        MoveIntent::Stop => Ok(idle_step(state.position, state.facing, MotionStage::Idle)),
        MoveIntent::KeepCurrent => match state.stage {
            MotionStage::Idle => Ok(MovementStep {
                state: *state,
                moved: false,
                used: WorldVector::ZERO,
            }),
            MotionStage::Direction(direction) => advance_in_direction(
                state.position,
                state.facing,
                direction,
                MotionStage::Direction(direction),
                step,
            ),
            MotionStage::Analog {
                direction,
                magnitude,
            } => advance_analog(state.position, state.facing, direction, magnitude),
            MotionStage::WalkTo(target) => {
                advance_to_target(state.position, state.facing, target, step)
            }
        },
        MoveIntent::Direction(direction) => advance_in_direction(
            state.position,
            state.facing,
            direction,
            MotionStage::Direction(direction),
            step,
        ),
        MoveIntent::Analog {
            direction,
            magnitude,
        } => advance_analog(state.position, state.facing, direction, magnitude),
        MoveIntent::WalkTo(target) => advance_to_target(state.position, state.facing, target, step),
    }
}

/// Check the base-profile modifier precondition and advance one eligible tick.
///
/// [`check_supported_modifiers`] runs **first**, before any eligibility check,
/// step arithmetic, stage decision, movement boolean or world-position/facing
/// computation: an empty slice returns `Ok(())` and delegates to
/// [`advance_tick`] exactly; any present modifier returns the typed
/// [`MovementError::Unsupported`] / [`UnsupportedMovement::MovementModifier`]
/// error with the input state untouched. This is the typed boundary a future
/// controller must call when it carries world status input, so source
/// `chillSlow` statuses cannot be silently ignored or approximated.
pub fn base_step_with_modifiers(
    state: &HeroMovement,
    intent: MoveIntent,
    eligibility: MotionEligibility,
    modifiers: &[MovementModifier],
) -> Result<MovementStep, MovementError> {
    check_supported_modifiers(modifiers)?;
    advance_tick(state, intent, eligibility)
}

/// Apply analog deflection: preserve magnitude (`5 * magnitude_raw` raw step)
/// and treat zero magnitude as `Stop` semantics (no movement, idle, facing
/// kept) instead of converting it to east or full speed.
fn advance_analog(
    position: WorldPoint,
    facing: UnitVector,
    direction: UnitVector,
    magnitude: AnalogMagnitude,
) -> Result<MovementStep, MovementError> {
    if magnitude.is_zero() {
        return Ok(idle_step(position, facing, MotionStage::Idle));
    }
    let step = magnitude.effective_step()?;
    advance_in_direction(
        position,
        facing,
        direction,
        MotionStage::Analog {
            direction,
            magnitude,
        },
        step,
    )
}

fn idle_step(position: WorldPoint, facing: UnitVector, stage: MotionStage) -> MovementStep {
    MovementStep {
        state: HeroMovement {
            position,
            facing,
            stage,
        },
        moved: false,
        used: WorldVector::ZERO,
    }
}

fn advance_in_direction(
    position: WorldPoint,
    facing: UnitVector,
    direction: UnitVector,
    stage: MotionStage,
    step: WorldCoord,
) -> Result<MovementStep, MovementError> {
    let advance = position
        .advance_towards(direction, step)
        .map_err(MovementError::from_geometry)?;
    let moved = advance.used != WorldVector::ZERO;
    let next_facing = if moved {
        actual_facing(advance.used)?
    } else {
        facing
    };
    Ok(MovementStep {
        state: HeroMovement {
            position: advance.position,
            facing: next_facing,
            stage,
        },
        moved,
        used: advance.used,
    })
}

fn advance_to_target(
    position: WorldPoint,
    facing: UnitVector,
    target: WorldPoint,
    step: WorldCoord,
) -> Result<MovementStep, MovementError> {
    let stop = click_stop_distance()?;
    if position
        .distance_less_than(target, stop)
        .map_err(MovementError::from_geometry)?
    {
        // Strictly closer than 6 world units: clear the target without moving
        // or snapping, preserving previous facing (source `Game.steer`).
        return Ok(idle_step(position, facing, MotionStage::Idle));
    }
    let advance = position
        .advance_towards_point(target, step)
        .map_err(MovementError::from_geometry)?;
    let moved = advance.used != WorldVector::ZERO;
    let arrived = advance
        .position
        .distance_less_than(target, stop)
        .map_err(MovementError::from_geometry)?;
    let stage = if arrived {
        MotionStage::Idle
    } else {
        MotionStage::WalkTo(target)
    };
    let next_facing = if moved {
        actual_facing(advance.used)?
    } else {
        facing
    };
    Ok(MovementStep {
        state: HeroMovement {
            position: advance.position,
            facing: next_facing,
            stage,
        },
        moved,
        used: advance.used,
    })
}

/// Normalize the exact displacement actually applied this tick into the
/// authoritative facing, so facing always matches real movement even when
/// geometry clamps (never passing the target/step bound).
fn actual_facing(used: WorldVector) -> Result<UnitVector, MovementError> {
    UnitVector::normalize(used).map_err(MovementError::from_geometry)
}

fn full_speed_step() -> Result<WorldCoord, MovementError> {
    WorldCoord::from_ratio(
        i64::from(HERO_SPEED_UNITS_PER_SECOND),
        i64::from(TICKS_PER_SECOND),
    )
    .map_err(MovementError::from_geometry)
}

fn click_stop_distance() -> Result<WorldCoord, MovementError> {
    WorldCoord::from_units(CLICK_STOP_DISTANCE_UNITS).map_err(MovementError::from_geometry)
}

/// Exact floor integer square root of a `u128` (deterministic integer-only
/// fixed-point magnitude derivation; never overstates analog deflection).
fn floor_sqrt_u128(value: u128) -> u128 {
    if value < 2 {
        return value;
    }
    let bits = 128 - value.leading_zeros();
    let mut x = 1u128 << bits.div_ceil(2);
    loop {
        let next = (x + value / x) / 2;
        if next >= x {
            return x;
        }
        x = next;
    }
}

// --- Strict serialization -------------------------------------------------

/// Strict wire payload for [`MotionStage::Analog`] / [`MoveIntent::Analog`]:
/// exactly the `direction` and `magnitude` fields, no unknown/duplicate fields
/// and no sequence/tuple form.
#[derive(Serialize)]
struct AnalogPayload {
    direction: UnitVector,
    magnitude: AnalogMagnitude,
}

impl<'de> Deserialize<'de> for AnalogPayload {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct AnalogPayloadVisitor;

        impl<'de> Visitor<'de> for AnalogPayloadVisitor {
            type Value = AnalogPayload;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a JSON object with exactly the fields direction and magnitude")
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut direction: Option<UnitVector> = None;
                let mut magnitude: Option<AnalogMagnitude> = None;
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "direction" => {
                            if direction.is_some() {
                                return Err(de::Error::duplicate_field("direction"));
                            }
                            direction = Some(map.next_value()?);
                        }
                        "magnitude" => {
                            if magnitude.is_some() {
                                return Err(de::Error::duplicate_field("magnitude"));
                            }
                            magnitude = Some(map.next_value()?);
                        }
                        other => {
                            return Err(de::Error::unknown_field(
                                other,
                                &["direction", "magnitude"],
                            ));
                        }
                    }
                }
                Ok(AnalogPayload {
                    direction: direction.ok_or_else(|| de::Error::missing_field("direction"))?,
                    magnitude: magnitude.ok_or_else(|| de::Error::missing_field("magnitude"))?,
                })
            }
        }

        deserializer.deserialize_map(AnalogPayloadVisitor)
    }
}

impl Serialize for HeroMovement {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let mut state = serializer.serialize_struct("HeroMovement", 4)?;
        state.serialize_field("schema_version", &HERO_MOVEMENT_SCHEMA_VERSION)?;
        state.serialize_field("position", &self.position)?;
        state.serialize_field("facing", &self.facing)?;
        state.serialize_field("stage", &self.stage)?;
        state.end()
    }
}

impl<'de> Deserialize<'de> for HeroMovement {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct HeroMovementVisitor;

        impl<'de> Visitor<'de> for HeroMovementVisitor {
            type Value = HeroMovement;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(
                    "a JSON object with exactly the fields schema_version, position, facing and stage",
                )
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut schema_version: Option<u32> = None;
                let mut position: Option<WorldPoint> = None;
                let mut facing: Option<UnitVector> = None;
                let mut stage: Option<MotionStage> = None;
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "schema_version" => {
                            if schema_version.is_some() {
                                return Err(de::Error::duplicate_field("schema_version"));
                            }
                            let found = map.next_value::<u32>()?;
                            if found != HERO_MOVEMENT_SCHEMA_VERSION {
                                return Err(de::Error::custom(MovementError::UnsupportedSchema {
                                    found,
                                    expected: HERO_MOVEMENT_SCHEMA_VERSION,
                                }));
                            }
                            schema_version = Some(found);
                        }
                        "position" => {
                            if position.is_some() {
                                return Err(de::Error::duplicate_field("position"));
                            }
                            position = Some(map.next_value::<WorldPoint>()?);
                        }
                        "facing" => {
                            if facing.is_some() {
                                return Err(de::Error::duplicate_field("facing"));
                            }
                            facing = Some(map.next_value::<UnitVector>()?);
                        }
                        "stage" => {
                            if stage.is_some() {
                                return Err(de::Error::duplicate_field("stage"));
                            }
                            stage = Some(map.next_value::<MotionStage>()?);
                        }
                        other => {
                            return Err(de::Error::unknown_field(
                                other,
                                &["schema_version", "position", "facing", "stage"],
                            ));
                        }
                    }
                }
                let _schema_version =
                    schema_version.ok_or_else(|| de::Error::missing_field("schema_version"))?;
                let position = position.ok_or_else(|| de::Error::missing_field("position"))?;
                let facing = facing.ok_or_else(|| de::Error::missing_field("facing"))?;
                let stage = stage.ok_or_else(|| de::Error::missing_field("stage"))?;
                let movement = HeroMovement {
                    position,
                    facing,
                    stage,
                };
                movement.validate().map_err(de::Error::custom)?;
                Ok(movement)
            }
        }

        deserializer.deserialize_map(HeroMovementVisitor)
    }
}

impl Serialize for MotionStage {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match self {
            Self::Idle => serializer.serialize_str("Idle"),
            Self::Direction(direction) => {
                let mut map = serializer.serialize_map(Some(1))?;
                map.serialize_entry("Direction", direction)?;
                map.end()
            }
            Self::Analog {
                direction,
                magnitude,
            } => {
                let mut map = serializer.serialize_map(Some(1))?;
                map.serialize_entry(
                    "Analog",
                    &AnalogPayload {
                        direction: *direction,
                        magnitude: *magnitude,
                    },
                )?;
                map.end()
            }
            Self::WalkTo(target) => {
                let mut map = serializer.serialize_map(Some(1))?;
                map.serialize_entry("WalkTo", target)?;
                map.end()
            }
        }
    }
}

impl<'de> Deserialize<'de> for MotionStage {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct MotionStageVisitor;

        impl<'de> Visitor<'de> for MotionStageVisitor {
            type Value = MotionStage;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(
                    "either \"Idle\" or a single-entry object {\"Direction\": unit}, {\"Analog\": {direction, magnitude}} or {\"WalkTo\": point}",
                )
            }

            fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                if value == "Idle" {
                    Ok(MotionStage::Idle)
                } else {
                    Err(de::Error::unknown_variant(
                        value,
                        &["Idle", "Direction", "Analog", "WalkTo"],
                    ))
                }
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let key = map
                    .next_key::<String>()?
                    .ok_or_else(|| de::Error::invalid_length(0, &self))?;
                let stage = match key.as_str() {
                    "Direction" => MotionStage::Direction(map.next_value::<UnitVector>()?),
                    "Analog" => {
                        let payload = map.next_value::<AnalogPayload>()?;
                        if payload.magnitude.is_zero() {
                            return Err(de::Error::custom(MovementError::InvalidState(
                                InvalidMovementState::ZeroAnalogMagnitude,
                            )));
                        }
                        MotionStage::Analog {
                            direction: payload.direction,
                            magnitude: payload.magnitude,
                        }
                    }
                    "WalkTo" => MotionStage::WalkTo(map.next_value::<WorldPoint>()?),
                    "Idle" => {
                        return Err(de::Error::custom(
                            "Idle motion stage must be serialized as the string \"Idle\"",
                        ));
                    }
                    other => {
                        return Err(de::Error::unknown_variant(
                            other,
                            &["Idle", "Direction", "Analog", "WalkTo"],
                        ));
                    }
                };
                if map.next_key::<String>()?.is_some() {
                    return Err(de::Error::custom(
                        "motion stage object must contain exactly one variant entry",
                    ));
                }
                Ok(stage)
            }
        }

        deserializer.deserialize_any(MotionStageVisitor)
    }
}

impl Serialize for MoveIntent {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match self {
            Self::KeepCurrent => serializer.serialize_str("KeepCurrent"),
            Self::Stop => serializer.serialize_str("Stop"),
            Self::Direction(direction) => {
                let mut map = serializer.serialize_map(Some(1))?;
                map.serialize_entry("Direction", direction)?;
                map.end()
            }
            Self::Analog {
                direction,
                magnitude,
            } => {
                let mut map = serializer.serialize_map(Some(1))?;
                map.serialize_entry(
                    "Analog",
                    &AnalogPayload {
                        direction: *direction,
                        magnitude: *magnitude,
                    },
                )?;
                map.end()
            }
            Self::WalkTo(target) => {
                let mut map = serializer.serialize_map(Some(1))?;
                map.serialize_entry("WalkTo", target)?;
                map.end()
            }
        }
    }
}

impl<'de> Deserialize<'de> for MoveIntent {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct MoveIntentVisitor;

        impl<'de> Visitor<'de> for MoveIntentVisitor {
            type Value = MoveIntent;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(
                    "either \"KeepCurrent\"/\"Stop\" or a single-entry object {\"Direction\": unit}, {\"Analog\": {direction, magnitude}} or {\"WalkTo\": point}",
                )
            }

            fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                match value {
                    "KeepCurrent" => Ok(MoveIntent::KeepCurrent),
                    "Stop" => Ok(MoveIntent::Stop),
                    other => Err(de::Error::unknown_variant(
                        other,
                        &["KeepCurrent", "Direction", "Analog", "WalkTo", "Stop"],
                    )),
                }
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let key = map
                    .next_key::<String>()?
                    .ok_or_else(|| de::Error::invalid_length(0, &self))?;
                let intent = match key.as_str() {
                    "Direction" => MoveIntent::Direction(map.next_value::<UnitVector>()?),
                    "Analog" => {
                        let payload = map.next_value::<AnalogPayload>()?;
                        MoveIntent::Analog {
                            direction: payload.direction,
                            magnitude: payload.magnitude,
                        }
                    }
                    "WalkTo" => MoveIntent::WalkTo(map.next_value::<WorldPoint>()?),
                    "KeepCurrent" | "Stop" => {
                        return Err(de::Error::custom(
                            "unit move intent variants must be serialized as strings",
                        ));
                    }
                    other => {
                        return Err(de::Error::unknown_variant(
                            other,
                            &["KeepCurrent", "Direction", "Analog", "WalkTo", "Stop"],
                        ));
                    }
                };
                if map.next_key::<String>()?.is_some() {
                    return Err(de::Error::custom(
                        "move intent object must contain exactly one variant entry",
                    ));
                }
                Ok(intent)
            }
        }

        deserializer.deserialize_any(MoveIntentVisitor)
    }
}
