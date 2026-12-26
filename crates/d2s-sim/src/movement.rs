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
//! - Click-to-walk uses `WorldPoint::advance_towards_point`, which clamps a
//!   closer approach to the exact remaining distance instead of overshooting
//!   (at the fixed 5-unit step and strict 6-unit stop distance the clamp is
//!   normally unreachable, but it remains enforced by the primitive).
//!
//! # State, intents and failure atomicity
//!
//! [`HeroMovement`] holds only world position, normalized facing and a
//! [`MotionStage`] carrying the mutually exclusive active keyboard direction or
//! fixed click target. Its JSON form is strict, validates every field, carries
//! an explicit schema version and contains only raw integer coordinates.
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
//! # Explicitly unsupported boundaries
//!
//! Source ordinary Act I open-field hero movement has no wall/prop collision
//! branch (`world.walls` is null) and no hero-vs-monster separation. This
//! increment does not invent either, nor pathfinding or world-boundary
//! clamping: a move whose checked arithmetic would leave the bounded world
//! fails with [`MovementError::Overflow`] instead of clamping, and the
//! deferred rules are named by [`UnsupportedMovement`].
//!
//! # Controller integration note
//!
//! This file is an incremental module only. Registration in `d2s-sim/src/lib.rs`
//! and the separate `Game` step between ticks (mapping `PlayState`/death to
//! `MotionEligibility`, calling [`advance_tick`] in the hero phase, storing the
//! returned state and publishing its position/facing through projection instead
//! of `HeroProjection::Unavailable`) are integration-owned and intentionally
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

/// Strict click-to-walk stop distance in world units (`ARRIVE_DISTANCE = 6`).
///
/// A residual distance strictly less than this clears the target without
/// moving or snapping; a distance of exactly 6 still accepts one step.
pub const CLICK_STOP_DISTANCE_UNITS: i32 = 6;

/// Schema version of the serialized [`HeroMovement`] state.
///
/// A future schema change must be introduced as an explicit versioned
/// migration in the parent save format; this module rejects any other version
/// instead of guessing an upgrade.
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

/// Lightweight snapshot of how the current movement stage is driven.
///
/// `Direction` and `WalkTo` are mutually exclusive by construction. `WalkTo`
/// always carries a target at least the strict 6-unit stop distance away from
/// the current position; states closer than that are invalid and rejected on
/// restore.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MotionStage {
    /// No active keyboard direction or click target; the hero stands still.
    Idle,
    /// Active keyboard direction, already normalized by geometry.
    Direction(UnitVector),
    /// Active fixed click-to-walk world target.
    WalkTo(WorldPoint),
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
}

impl fmt::Display for InvalidMovementState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ClickTargetWithinStopDistance => write!(
                f,
                "click target is strictly within the {CLICK_STOP_DISTANCE_UNITS}-world-unit stop distance"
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
    /// A raw direction was not an approximately unit-length Q16.16 vector.
    InvalidDirection,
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
            Self::InvalidDirection => {
                f.write_str("direction is not an approximately unit-length Q16.16 vector")
            }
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

    /// Current motion stage (idle, keyboard direction or fixed click target).
    pub const fn stage(&self) -> MotionStage {
        self.stage
    }

    /// Active click-to-walk target, if the stage is `WalkTo`.
    pub const fn click_target(&self) -> Option<WorldPoint> {
        match self.stage {
            MotionStage::WalkTo(target) => Some(target),
            MotionStage::Idle | MotionStage::Direction(_) => None,
        }
    }

    /// Active keyboard direction, if the stage is `Direction`.
    pub const fn keyboard_direction(&self) -> Option<UnitVector> {
        match self.stage {
            MotionStage::Direction(direction) => Some(direction),
            MotionStage::Idle | MotionStage::WalkTo(_) => None,
        }
    }

    /// Validate the state invariants (used by restore, construction and
    /// deserialization).
    pub fn validate(&self) -> Result<(), MovementError> {
        Self::validate_parts(self.position, self.stage)
    }

    fn validate_parts(position: WorldPoint, stage: MotionStage) -> Result<(), MovementError> {
        if let MotionStage::WalkTo(target) = stage {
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
/// Hosts capture repeated keyboard directions and click/hold world points;
/// this module consumes no OS, touch or controller hardware input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MoveIntent {
    /// Keep the current stage (including a held/fixed click target or active
    /// keyboard direction). With no stage, the hero stands still.
    KeepCurrent,
    /// Set a new normalized keyboard direction and clear any click target.
    /// Hosts supply repeated key directions while keys are held; releasing
    /// keys is [`MoveIntent::Stop`].
    Direction(UnitVector),
    /// Set a fixed world click target and clear any keyboard intention.
    WalkTo(WorldPoint),
    /// Clear both click target and keyboard direction, retaining position and
    /// facing.
    Stop,
}

impl MoveIntent {
    /// Build a keyboard [`MoveIntent::Direction`] by normalizing a bounded
    /// Q16.16 world vector with geometry (diagonals normalize to unit length).
    ///
    /// Zero fails with [`MovementError::ZeroDirection`]; bounded out-of-range
    /// vectors fail with `OutOfRange`; no floating-point input is accepted.
    pub fn direction_from_vector(vector: WorldVector) -> Result<Self, MovementError> {
        UnitVector::normalize(vector)
            .map(Self::Direction)
            .map_err(MovementError::from_geometry)
    }

    /// Build a keyboard direction from raw Q16.16 components that must
    /// already be an approximately unit-length vector.
    ///
    /// Zero fails with `ZeroDirection`; non-unit raw directions fail with
    /// `InvalidDirection`; raw components outside the bounded model range
    /// fail with `OutOfRange`.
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
    /// normalizing the bounded vector with geometry.
    pub fn direction_from_raw_vector(dx: i32, dy: i32) -> Result<Self, MovementError> {
        let vector = WorldVector::from_raw(dx, dy).map_err(MovementError::from_geometry)?;
        Self::direction_from_vector(vector)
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

/// Advance the hero movement state by one eligible 30 Hz play tick.
///
/// This function is pure: it never mutates `state` or any global state. On
/// any failure the typed [`MovementError`] is returned and no next state is
/// produced, so callers observe atomic rollback by construction.
///
/// Rules implemented from the pinned source:
/// 1. `MotionEligibility` must be `Allowed`; otherwise `MotionBlocked`.
/// 2. `Stop` clears target/direction and retains position and facing.
/// 3. `Direction` clears the click target, moves one full-speed step
///    (`5` world units) along the already-normalized unit vector, and sets
///    facing to that unit vector.
/// 4. `WalkTo` clears keyboard direction and walks straight toward the fixed
///    world target. Residual distance strictly `< 6` world units clears the
///    target with no movement (and preserves facing). Otherwise the step is
///    clamped by geometry to the true remaining distance (never passing a
///    target coordinate or exceeding the 5-unit step bound) and facing is
///    updated to the normalized displacement actually applied; a resulting
///    residual `< 6` clears the target at the end of the moving tick so a
///    persisted `WalkTo` stage always has a target at least 6 units away.
/// 5. `KeepCurrent` continues the current stage without changing it
///    (fixed click target or keyboard direction); `Idle` stays still.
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
        MoveIntent::WalkTo(target) => advance_to_target(state.position, state.facing, target, step),
    }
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

// --- Strict serialization -------------------------------------------------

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
                    "either \"Idle\" or a single-entry object {\"Direction\": unit} or {\"WalkTo\": point}",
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
                        &["Idle", "Direction", "WalkTo"],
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
                    "WalkTo" => MotionStage::WalkTo(map.next_value::<WorldPoint>()?),
                    "Idle" => {
                        return Err(de::Error::custom(
                            "Idle motion stage must be serialized as the string \"Idle\"",
                        ));
                    }
                    other => {
                        return Err(de::Error::unknown_variant(
                            other,
                            &["Idle", "Direction", "WalkTo"],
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
                    "either \"KeepCurrent\"/\"Stop\" or a single-entry object {\"Direction\": unit} or {\"WalkTo\": point}",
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
                        &["KeepCurrent", "Direction", "WalkTo", "Stop"],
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
                    "WalkTo" => MoveIntent::WalkTo(map.next_value::<WorldPoint>()?),
                    "KeepCurrent" | "Stop" => {
                        return Err(de::Error::custom(
                            "unit move intent variants must be serialized as strings",
                        ));
                    }
                    other => {
                        return Err(de::Error::unknown_variant(
                            other,
                            &["KeepCurrent", "Direction", "WalkTo", "Stop"],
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
