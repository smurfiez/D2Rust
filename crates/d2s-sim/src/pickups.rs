//! Bounded, deterministic XP gem and pickup progression for the Normal Sorceress encounter.
//!
//! # Source evidence (read-only, never executed)
//!
//! Pinned D2 Survivors build `20261224.1`, commit `b9cdbd537` (`replay-kit`
//! modules under `/src/game/`):
//!
//! - `player.ts`: `newPlayer` starts at `level: 1`, `x: 0`, `y: 0`,
//!   `radius: 12` (line 25) and `pickupRadius: 70` (line 31).
//! - `pickups.ts`:
//!   - `PICKUP_SPEED = 380` (line 109);
//!   - `MERGE_REACH = 160` (line 696);
//!   - `spawnGem(world, x, y, value, worth = value)` (lines 704-727)
//!     rejects `value <= 0`, folds when `world.gemCount >= MAX_GEMS`,
//!     appends the gem to `world.pickups` and increments `gemCount`;
//!   - `foldGem` / `nearestGem` / `take` / `lyingGem` / `mergeQueue`
//!     (lines 698-806): a gem is "lying" when it is not dead and not
//!     magnetized. `mergeQueue` is ephemeral module state keyed by
//!     `(world, world.time)`, built once per frame from the lying gems
//!     sorted farthest-from-hero first (stable, insertion order on ties).
//!     Its `next` cursor walks candidates; a candidate with a lying neighbor
//!     within inclusive `MERGE_REACH` takes that nearest neighbor's value and
//!     worth (inclusive `<=`, later list entry on ties) and the cursor stays
//!     at the same candidate, while a dead/magnetized/neighborless candidate
//!     advances the cursor. New gems become nearest targets immediately but
//!     are not queue candidates until the next-frame rebuild. Once the queue
//!     is exhausted, fallback scans all current lying gems for the farthest
//!     from the hero (`d2 > most`, earliest insertion on ties) and lets its
//!     nearest other lying gem at any distance absorb it (`<=`, later on
//!     ties), or removes it so the newly spawned gem absorbs its value/worth
//!     when no other lying gem exists;
//!   - `addPickup` field defaults `magnet: false`, `dead: false` (lines
//!     653-691); gem drops have no `flippy` landing animation because
//!     `floorLook("xp", ...)` returns a static gem look (lines 328-330,
//!     806-809), so an XP gem is collectable in the same tick's pickup phase;
//!   - `updatePickups(world, dt)` (lines 912-1006):
//!     `lastSpot`/`MAX_SWEEP = 400`/`fromSegment` (lines 900-910, 914-919)
//!     are used only by the chest sweep branch (line 990); the XP gem branch
//!     uses only the hero's current position, so there is no path sweep or
//!     interpolation for gems in this slice;
//!     for each live pickup in insertion order (skipping `dead`),
//!     `if (!p.magnet && d < player.pickupRadius) p.magnet = true`
//!     (line 994, strict `< 70`), then `if (!p.magnet) continue`, then
//!     `if (d < player.radius + 4) { xp += collect(world, p); continue; }`
//!     (line 996, strict `< 12 + 4 = 16`), otherwise
//!     `step = pullStep(d, dt)` and the gem moves `dx / d * step`,
//!     `dy / d * step` toward the hero (lines 1000-1003);
//!   - `pullStep(d, dt) = Math.min(d, Math.max(PICKUP_SPEED, d * 2.5) * dt)`
//!     (line 1025) with `dt = 1/30` from `config.ts` `TICK = 1 / 30`
//!     (line 102);
//!   - `collect` (lines 1202-1231) removes the gem (`dead = true`),
//!     decrements `gemCount` and returns `p.value` for `kind === "xp"`;
//!     no gold, item, potion, chest or RNG path is involved;
//!   - `config.ts`: `MAX_GEMS = 250` (line 48), `MAX_LEVEL = 99` (line 58).
//! - `combat.ts`: `kill` sets `e.dead = true` (line 1439) and calls
//!   `spawnGem(world, e.x, e.y, killExperience(world, e) * pay.experience,
//!   e.xp * pay.experience)` (line 1511). In the bounded fresh Normal
//!   level-1 scope (no Terror `pay.experience = NO_PAY.experience = 1`, no
//!   level-difference penalty because both actor level and hero level are 1)
//!   `killExperience` returns `e.xp`, so `value` and `worth` are the
//!   monster's integer XP. `experience.ts` lines 249-260 show the general
//!   penalty table, which is outside this fresh-level scope.
//! - `experience.ts`: `xpForLevel(level)` (line 37), `experienceGained`
//!   (line 45), `gainExperience` (lines 55-77), `expRatio` (lines 194-196).
//!   `gainExperience` tracks `xp` as progress *towards the next level* and
//!   resets `xp = 0` on each level-up; therefore `xpForLevel(level)` is a
//!   per-level delta, not an absolute cumulative threshold. For exact
//!   integer source data, `xpForLevel(1) = round(5 + 4 * pow(0, 1.35)) = 5`
//!   and `xpForLevel(2) = round((5 + 4 * pow(1, 1.35)) * 1 * 1) = 9`, so a
//!   fresh hero reaches level 2 at cumulative `total_xp = 5`, and level 3 at
//!   cumulative `total_xp = 5 + 9 = 14`. `xpForLevel(3)` needs `pow(2, 1.35)`
//!   through the pinned `SimMath` fdlibm `exp/log` path; it is deliberately
//!   not approximated or generated with host `f64` here. `expRatio(level) = 1`
//!   for all levels below 70 (line 195). `gainExperience` calls the level
//!   callback once per level gained, and `Game.gainXp` increments
//!   `pendingLevelUps` in that callback (`Game.ts` lines 8248-8267).
//! - `Game.ts`: the tick loop runs `stepWorld` only while `this.state ===
//!   "playing"` (line 5987); the pickup phase runs after skills/projectiles/
//!   timers and calls `this.gainXp(updatePickups(world, dt))` (line 6971).
//!   Pending level-ups are offered after the tick's systems (line 7080) and
//!   that state change is controller/card work outside this module.
//!
//! Fresh no-gear Normal scope: `experienceGained(raw, shrine, player)`
//! multiplies by `shrine + addExperience / 100`; with no Experience Shrine
//! (`scenery.xpMultiplier = shrines.xpMultiplier = 1`) and no gear
//! `addExperience`, the multiplier is exactly `1`. No life/mana replenish is
//! performed by this module (source level-up card/class effects are outside
//! this slice), and collection itself consumes no RNG stream or draw count.
//!
//! # Numeric decisions (bounded fixed point, no `f64`)
//!
//! - Positions are `d2s_model::geometry::WorldPoint` Q16.16 integers. Magnet
//!   and collection ranges compare exact `u128` squared raw distances against
//!   exact squared integer thresholds; the source's `<` is strict for both
//!   (at exactly 70 units the gem is not magnetized; at exactly 16 units it
//!   is magnetized but not collected, then moves and can collect the next
//!   tick).
//! - The source pull distance `Math.min(d, Math.max(380, d * 2.5) * dt)` with
//!   `dt = 1/30` is implemented as an integer rational:
//!   `max(round(380 * 65_536 / 30), round(d_floor * 5 / 60))` raw units, where
//!   `d_floor = floor(sqrt(dx^2 + dy^2))` is the exact integer floor raw
//!   distance and `round` is nearest with ties away from zero (non-negative
//!   half up here). `BASE_PULL_STEP_RAW = 830_123` matches
//!   `round(24_903_680 / 30)`. Direction/movement uses
//!   `WorldPoint::advance_towards_point`, which normalizes the bounded
//!   displacement and caps the step at the exact remaining distance (the
//!   source `Math.min(d, ...)` cap); no floating point, path interpolation
//!   or presentation facing enters state.
//! - XP thresholds use the verified exact source integers 5 and 9 per-level
//!   deltas. `total_xp` is cumulative lifetime collected XP (checked `u64`,
//!   bounded by `MAX_SAFE_INTEGER`): level 1 holds `0..=4`, level 2 holds
//!   `5..=13`, and level 3 holds exactly `14`. Any further positive gain
//!   beyond that verified curve fails explicitly with
//!   [`PickupError::UnsupportedSubsequentCurve`] instead of evaluating the
//!   f64 `xpForLevel` formula. A gain that crosses level 1 and 2 in one tick
//!   emits both [`Levelled`] entries and increments `pending_level_ups`
//!   twice, matching the source per-level callback.
//!
//! # Gem floor, IDs and folding policy
//!
//! [`ExperienceGemStore`] owns a `BTreeMap<GemId, ExperienceGem>`; gem IDs
//! are strictly increasing checked `u64` values in `1..=MAX_SAFE_INTEGER`,
//! allocated from an explicit `next_id` counter (never random, never reused,
//! restored with checkpoints). Spawned gems append at the stable end of the
//! sorted map, which is insertion order because IDs increase.
//!
//! `MAX_GEMS = 250` triggers the exact source `spawnGem`/`foldGem` sequence.
//! The source `mergeQueue` is ephemeral module state keyed by
//! `(world, world.time)`, so D2Rust exposes it through a typed per-tick
//! [`PickupFrame`] guard returned by [`ExperienceGemStore::begin_frame`].
//! There is no direct spawn entry point on the store: constructing one frame
//! per `Playing` tick (and dropping it at tick end, on pause/level-up/dead
//! and across save/load) makes the queue lifetime explicit and impossible to
//! carry accidentally across ticks or states. The queue is **not** part of
//! the serialized store; a loaded store starts a fresh frame exactly like
//! the source's new `world` object forcing a queue rebuild.
//!
//! Within one frame, the first capped spawn builds the merge queue once from
//! the gems lying (non-magnetized) at that moment, ordered farthest from the
//! frame's hero position first with insertion/ID order breaking ties. The
//! queue keeps a cursor:
//!
//! - While the cursor is before the queue end, the candidate at the cursor is
//!   the source. If it is still lying (present and not magnetized), the
//!   nearest currently lying gem within inclusive `MERGE_REACH = 160` takes
//!   its XP and worth (the candidate keeps its ID and position); the cursor
//!   is **not** advanced, matching the source `return null` after `take`.
//!   If the candidate has no neighbor or is no longer lying, the cursor
//!   advances to the next candidate.
//! - Newly spawned gems are in the floor immediately, so they can be nearest
//!   merge *targets* for queue candidates, but they are never appended to the
//!   frame's captured queue and therefore cannot be queue *sources* until the
//!   next frame rebuilds it.
//! - Once the cursor reaches the queue end, the source fallback scans every
//!   currently lying gem (including gems spawned earlier in the same frame)
//!   for the farthest from the frame hero position (`>` tie: earliest ID),
//!   then merges it into its nearest other lying gem at any distance (inclusive
//!   `<=` tie: later ID). If no other lying gem exists, that farthest gem is
//!   removed and its value/worth are absorbed by the newly spawned gem.
//!
//! If the floor contains no lying gem at all (for example all gems are
//! magnetized), the fold does nothing and the new lying gem raises the count
//! above `MAX_GEMS`; this soft cap is preserved rather than inventing a hard
//! rejection. `validate` accepts over-cap floors with at most one unmagnetized
//! lying gem (the source-reachable soft-cap shape, including all-magnet
//! states) and rejects arbitrary multi-lying over-cap snapshots. Value and
//! worth merges use checked additions bounded by `MAX_SAFE_INTEGER`; overflow
//! fails atomically with the store, progress and frame cursor unchanged.
//! Source `spawnGem` silently returns for `value <= 0`; this typed API rejects
//! non-positive value/worth with [`PickupError::InvalidAmount`] as the explicit
//! validated-flow deviation. Source `MAX_LEVEL = 99` and craft-won guards are
//! outside this bounded slice.
//!
//! # Explicitly unsupported boundaries
//!
//! Full director/spawn selection, loot rolls (gold, items, potions, chests),
//! item `flippy` land animations, Telekinesis/scroll/act-end pulls, chest
//! sweep (`lastSpot`/`MAX_SWEEP`/`fromSegment`), `MAX_LEVEL = 99` and craft
//! won guards beyond the bounded level-3 slice, level-up card offers and
//! Game state transitions, HUD/projection, shrine/gear `experienceGained`
//! multipliers, Nightmare/Hell/Terror pay tables, non-fresh level-difference
//! penalties, animation/gem-tier art, and legacy JS replay/world hashes are
//! not modeled. `monster` remains a separate public contract; this module
//! consumes only its public `KillNotice` and `PickupCommand::SpawnGem` values
//! and never assumes any unregistered `MonsterTick` wire shape.
//!
//! # Checkpoint schema V1
//!
//! [`PICKUPS_SCHEMA_VERSION`] is `1` for the strict JSON forms of
//! [`ExperienceGemStore`] and [`ExperienceProgress`]. Both are JSON objects
//! with `schema_version: 1`, raw integer fields (no floats), no `null`,
//! duplicate fields or unknown fields; deserialization validates ranges,
//! ID ordering/counter invariants, positive bounded amounts, and supported
//! level/total/pending combinations so an over-level or unknown-curve balance
//! cannot be loaded as valid state. These are new D2Rust schema versions, not
//! legacy replay hashes.

use std::collections::BTreeMap;
use std::fmt;

use d2s_model::geometry::{GeometryError, Q16_16_SCALE, WorldCoord, WorldPoint};
use serde::de::Error as DeError;
use serde::ser::SerializeStruct;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::ids::{MAX_SAFE_INTEGER, TICKS_PER_SECOND};
use crate::monster::{KillNotice, PickupCommand};
use crate::movement::MotionEligibility;

/// Version of the strict gem-store and experience-progress checkpoint forms.
pub const PICKUPS_SCHEMA_VERSION: u32 = 1;

/// Sorceress body radius in world units (`player.ts:25` `radius: 12`).
pub const HERO_BODY_RADIUS_UNITS: i32 = 12;
/// Sorceress pickup radius in world units (`player.ts:31` `pickupRadius: 70`).
pub const HERO_PICKUP_RADIUS_UNITS: i32 = 70;
/// Collection reach past the hero body (`pickups.ts:996` `player.radius + 4`).
pub const GEM_COLLECT_RADIUS_EXTRA_UNITS: i32 = 4;
/// Exact collection radius `12 + 4 = 16` world units.
pub const GEM_COLLECT_RADIUS_UNITS: i32 = HERO_BODY_RADIUS_UNITS + GEM_COLLECT_RADIUS_EXTRA_UNITS;
/// Base magnet pull speed in world units per second (`pickups.ts:109`).
pub const PICKUP_SPEED_UNITS: i32 = 380;
/// Floor gem cap that triggers folding (`config.ts:48` `MAX_GEMS = 250`).
pub const MAX_GEMS: usize = 250;
/// Inclusive neighbor merge reach (`pickups.ts:696` `MERGE_REACH = 160`).
pub const MERGE_REACH_UNITS: i32 = 160;
/// Source fast-move chest sweep limit (`pickups.ts:902` `MAX_SWEEP = 400`).
/// Exported as evidence only: the XP gem branch does not use the sweep.
pub const MAX_SWEEP_UNITS: i32 = 400;
/// Fresh Normal Sorceress starting level (`player.ts:22` `level: 1`).
pub const HERO_STARTING_LEVEL: u32 = 1;
/// Highest level this bounded slice can construct exactly from source data.
pub const MAX_SUPPORTED_LEVEL: u32 = 3;
/// Exact `xpForLevel(1)` per-level threshold (`experience.ts:37`): 5.
pub const XP_FOR_LEVEL_1: u64 = 5;
/// Exact `xpForLevel(2)` per-level threshold (`experience.ts:37`): 9.
pub const XP_FOR_LEVEL_2: u64 = 9;
/// Cumulative `total_xp` at level 2 (`5` collected from fresh level 1).
pub const LEVEL_2_CUMULATIVE_XP: u64 = XP_FOR_LEVEL_1;
/// Cumulative `total_xp` at level 3 (`5 + 9 = 14` collected).
pub const LEVEL_3_CUMULATIVE_XP: u64 = XP_FOR_LEVEL_1 + XP_FOR_LEVEL_2;
/// Rounded nearest integer raw pull step `380 / 30 * 65_536` (830,123 raw).
pub const BASE_PULL_STEP_RAW: i64 = 830_123;

const MAGNET_RANGE_SQUARED_RAW: u128 = {
    let raw = (HERO_PICKUP_RADIUS_UNITS as i128) * (Q16_16_SCALE as i128);
    (raw * raw) as u128
};
const COLLECT_RANGE_SQUARED_RAW: u128 = {
    let raw = (GEM_COLLECT_RADIUS_UNITS as i128) * (Q16_16_SCALE as i128);
    (raw * raw) as u128
};
const MERGE_REACH_SQUARED_RAW: u128 = {
    let raw = (MERGE_REACH_UNITS as i128) * (Q16_16_SCALE as i128);
    (raw * raw) as u128
};

/// Stable XP gem identity, strictly increasing and never reused.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct GemId(u64);

impl GemId {
    /// Raw identifier value (always in `1..=MAX_SAFE_INTEGER` for stored gems).
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// Typed failures for pickle/gem spawning, updates and strict checkpoints.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickupError {
    /// The monotonically allocated gem identifier would exceed
    /// `MAX_SAFE_INTEGER`; no identifier was consumed.
    MaxSafeIdOverflow,
    /// A spawn/XP amount was zero (negative and fractional values are also
    /// rejected at every integer JSON boundary). No state changed.
    InvalidAmount { field: &'static str },
    /// An amount or merged/collected sum exceeded the documented
    /// `MAX_SAFE_INTEGER` bound. No state changed.
    AmountOutOfBounds,
    /// A checkpoint contained the same gem identifier twice.
    DuplicateGemId,
    /// Checkpoint gem entries were not strictly increasing by identifier.
    InvalidGemOrder,
    /// A gem identifier was zero, outside the counter, or mismatched its key.
    InvalidGemId,
    /// The stored `next_id` counter was zero or above `MAX_SAFE_INTEGER`.
    InvalidNextGemId,
    /// Checkpoint schema version was not [`PICKUPS_SCHEMA_VERSION`].
    InvalidSchemaVersion(u32),
    /// Experience level zero or otherwise not a positive base level.
    InvalidExperienceLevel,
    /// Experience total was outside the verified level/total ranges.
    InvalidExperienceTotal,
    /// Pending level-ups exceeded the levels gained for that progress.
    InvalidPendingLevelUps,
    /// An over-cap gem floor snapshot had more than one unmagnetized lying gem.
    LyingGemSoftCapExceeded,
    /// Caller tried to consume a level-up when none is pending.
    NoPendingLevelUp,
    /// A checked `total_xp` addition crossed `MAX_SAFE_INTEGER`.
    XpOverflow,
    /// The next source threshold requires the unverified f64 `xpForLevel`
    /// formula beyond the exact level-1/level-2 integers. Atomic rollback.
    UnsupportedSubsequentCurve,
    /// Bounded geometry arithmetic failed; atomic rollback.
    Geometry(GeometryError),
    /// Checked integer arithmetic overflow; atomic rollback.
    Overflow,
}

impl fmt::Display for PickupError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MaxSafeIdOverflow => {
                f.write_str("gem identifier counter would exceed MAX_SAFE_INTEGER")
            }
            Self::InvalidAmount { field } => {
                write!(f, "{field} must be a positive integer amount")
            }
            Self::AmountOutOfBounds => f.write_str("gem/XP amount exceeds the safe integer bound"),
            Self::DuplicateGemId => f.write_str("duplicate gem identifier in checkpoint"),
            Self::InvalidGemOrder => f.write_str("gem identifiers are not strictly increasing"),
            Self::InvalidGemId => f.write_str("gem identifier is invalid or outside the counter"),
            Self::InvalidNextGemId => f.write_str("next gem identifier counter is out of range"),
            Self::InvalidSchemaVersion(version) => {
                write!(f, "unsupported pickups schema version {version}")
            }
            Self::InvalidExperienceLevel => f.write_str("experience level is invalid"),
            Self::InvalidExperienceTotal => {
                f.write_str("experience total does not match the supported level thresholds")
            }
            Self::InvalidPendingLevelUps => {
                f.write_str("pending level-ups exceed the levels gained")
            }
            Self::LyingGemSoftCapExceeded => {
                f.write_str("over-cap gem floor has more than one unmagnetized lying gem")
            }
            Self::NoPendingLevelUp => f.write_str("no pending level-up to consume"),
            Self::XpOverflow => f.write_str("experience total would exceed MAX_SAFE_INTEGER"),
            Self::UnsupportedSubsequentCurve => {
                f.write_str("experience gain beyond the verified level-3 threshold is unsupported")
            }
            Self::Geometry(error) => write!(f, "pickup geometry error: {error}"),
            Self::Overflow => f.write_str("checked arithmetic overflow in pickup state"),
        }
    }
}

impl std::error::Error for PickupError {}

/// One XP gem lying on or moving across the floor.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ExperienceGem {
    id: GemId,
    position: WorldPoint,
    value_xp: u64,
    worth_xp: u64,
    magnet: bool,
}

impl ExperienceGem {
    /// Stable gem identifier.
    pub const fn id(self) -> GemId {
        self.id
    }

    /// Authoritative Q16.16 world position.
    pub const fn position(self) -> WorldPoint {
        self.position
    }

    /// Experience awarded when collected (`p.value` in source).
    pub const fn value_xp(self) -> u64 {
        self.value_xp
    }

    /// Gem's source `worth` / `worthOf` (look tier only; XP stays `value_xp`).
    pub const fn worth_xp(self) -> u64 {
        self.worth_xp
    }

    /// Whether the gem has entered the source persistent magnet state.
    pub const fn is_magnet(self) -> bool {
        self.magnet
    }
}

#[derive(Serialize)]
struct ExperienceGemOut {
    id: u64,
    position: WorldPoint,
    value_xp: u64,
    worth_xp: u64,
    magnet: bool,
}

impl Serialize for ExperienceGem {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        ExperienceGemOut {
            id: self.id.0,
            position: self.position,
            value_xp: self.value_xp,
            worth_xp: self.worth_xp,
            magnet: self.magnet,
        }
        .serialize(serializer)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawExperienceGem {
    id: u64,
    position: WorldPoint,
    value_xp: u64,
    worth_xp: u64,
    magnet: bool,
}

impl RawExperienceGem {
    fn into_gem(self) -> Result<ExperienceGem, PickupError> {
        if self.id == 0 || self.id > MAX_SAFE_INTEGER {
            return Err(PickupError::InvalidGemId);
        }
        validate_amount("stored value_xp", self.value_xp)?;
        validate_amount("stored worth_xp", self.worth_xp)?;
        Ok(ExperienceGem {
            id: GemId(self.id),
            position: self.position,
            value_xp: self.value_xp,
            worth_xp: self.worth_xp,
            magnet: self.magnet,
        })
    }
}

/// Owns the authoritative XP gem floor in stable ID/insertion order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExperienceGemStore {
    /// Next identifier to issue; `1..=MAX_SAFE_INTEGER`. Values are checked
    /// so the issued ID and the incremented counter stay safely encodable.
    next_id: u64,
    gems: BTreeMap<GemId, ExperienceGem>,
}

impl Default for ExperienceGemStore {
    fn default() -> Self {
        Self::new()
    }
}

impl ExperienceGemStore {
    /// Empty floor with the first identifier `1`.
    pub const fn new() -> Self {
        Self {
            next_id: 1,
            gems: BTreeMap::new(),
        }
    }

    /// Number of active XP gems on the floor (`world.gemCount` in the bounded
    /// slice, because collected/folded gems are removed immediately).
    pub fn gem_count(&self) -> usize {
        self.gems.len()
    }

    /// Next identifier that will be issued, for checkpoints/tests.
    pub const fn next_id(&self) -> u64 {
        self.next_id
    }

    /// Read-only iterator in stable ascending-ID (spawn/insertion) order.
    pub fn iter(&self) -> impl ExactSizeIterator<Item = &ExperienceGem> + '_ {
        self.gems.values()
    }

    /// Read-only vector of every gem in stable order.
    pub fn gems(&self) -> Vec<&ExperienceGem> {
        self.gems.values().collect()
    }

    /// Read-only lookup by stable identifier.
    pub fn get(&self, id: GemId) -> Option<&ExperienceGem> {
        self.gems.get(&id)
    }

    /// Validate all stored IDs, ordering, amounts, soft-cap reachability and
    /// counter invariants.
    pub fn validate(&self) -> Result<(), PickupError> {
        if self.next_id == 0 || self.next_id > MAX_SAFE_INTEGER {
            return Err(PickupError::InvalidNextGemId);
        }
        let mut previous: Option<u64> = None;
        for (key, gem) in &self.gems {
            if *key != gem.id {
                return Err(PickupError::InvalidGemId);
            }
            if gem.id.0 == 0 || gem.id.0 > MAX_SAFE_INTEGER || gem.id.0 >= self.next_id {
                return Err(PickupError::InvalidGemId);
            }
            if let Some(prev) = previous {
                if gem.id.0 == prev {
                    return Err(PickupError::DuplicateGemId);
                }
                if gem.id.0 < prev {
                    return Err(PickupError::InvalidGemOrder);
                }
            }
            previous = Some(gem.id.0);
            validate_amount("stored value_xp", gem.value_xp)?;
            validate_amount("stored worth_xp", gem.worth_xp)?;
        }
        if self.gems.len() > MAX_GEMS {
            let lying = self.gems.values().filter(|gem| !gem.magnet).count();
            if lying > 1 {
                return Err(PickupError::LyingGemSoftCapExceeded);
            }
        }
        Ok(())
    }

    /// Begin one authoritative pickup frame (one `Playing` tick) at
    /// `hero_position`.
    ///
    /// The returned [`PickupFrame`] owns the source `mergeQueue` lifetime:
    /// capped-spawn folding uses one lazily built candidate list and cursor
    /// for this frame only. Dropping the frame clears it; callers start a new
    /// frame for the next tick and do not create frames for paused/level-up/
    /// dead ticks or across load. Spawning and pickup steps while the frame
    /// is alive go through its methods.
    pub fn begin_frame(&mut self, hero_position: WorldPoint) -> PickupFrame<'_> {
        PickupFrame {
            store: self,
            hero_position,
            merge_queue: None,
        }
    }

    fn nearest_lying_from(&self, to: GemId, reach_squared: Option<u128>) -> Option<GemId> {
        let to_position = self.gems.get(&to)?.position;
        let mut best: Option<GemId> = None;
        let mut best_d2 = reach_squared.unwrap_or(u128::MAX);
        for gem in self.gems.values() {
            if gem.id == to || gem.magnet {
                continue;
            }
            let d2 = gem.position.squared_distance(to_position);
            // Source nearestGem: `if (d2 <= bestD2)` walking world.pickups in
            // insertion order, so an equal-distance tie takes the later gem.
            if d2 <= best_d2 {
                best = Some(gem.id);
                best_d2 = d2;
            }
        }
        best
    }

    fn fold_take(&mut self, into: GemId, from: GemId) -> Result<(), PickupError> {
        if into == from {
            return Err(PickupError::InvalidGemId);
        }
        let from_gem = *self.gems.get(&from).ok_or(PickupError::InvalidGemId)?;
        let into_gem = *self.gems.get(&into).ok_or(PickupError::InvalidGemId)?;
        let value_xp = checked_add_amount(into_gem.value_xp, from_gem.value_xp)?;
        let worth_xp = checked_add_amount(into_gem.worth_xp, from_gem.worth_xp)?;
        self.gems.remove(&from).ok_or(PickupError::InvalidGemId)?;
        let slot = self.gems.get_mut(&into).ok_or(PickupError::InvalidGemId)?;
        slot.value_xp = value_xp;
        slot.worth_xp = worth_xp;
        Ok(())
    }
}

/// Ephemeral source `mergeQueue`: candidate gem IDs captured at the first
/// capped spawn of a frame, sorted farthest-first from the frame hero, plus
/// the source `next` cursor. Never serialized and never part of the store.
#[derive(Clone, Debug, PartialEq, Eq)]
struct MergeQueue {
    candidates: Vec<GemId>,
    cursor: usize,
}

/// Typed guard owning one `Playing` tick's ephemeral merge queue.
///
/// Borrows the gem store mutably so spawns and pickup steps in the same frame
/// cannot bypass the shared cursor or retain it after the frame ends. The
/// source `world.time` boundary is the frame boundary: create one
/// `PickupFrame` at the start of a Playing tick, route all kill
/// `PickupCommand::SpawnGem` / `KillNotice` spawns and the pickup step
/// through it, then drop it at tick end. Paused, level-up and dead ticks do
/// not create a frame; a restored store always begins a fresh frame just like
/// source's new `world` object forcing `mergeQueue` rebuild.
pub struct PickupFrame<'a> {
    store: &'a mut ExperienceGemStore,
    hero_position: WorldPoint,
    merge_queue: Option<MergeQueue>,
}

impl PickupFrame<'_> {
    /// Hero world position captured at frame start (used for source fold
    /// ordering and fallback farthest-from-hero selection, and for the
    /// pickup step).
    pub const fn hero_position(&self) -> WorldPoint {
        self.hero_position
    }

    /// Read-only view of the authoritative store.
    pub const fn store(&self) -> &ExperienceGemStore {
        self.store
    }

    /// Spawn an XP gem at `position` within this frame, using the frame's
    /// hero position for source `MAX_GEMS` fold ordering.
    ///
    /// Atomically validates positive bounded `value_xp`/`worth_xp`, allocates
    /// the next checked stable ID, applies source `foldGem` (with the frame's
    /// retained queue/cursor) at the cap, and appends at the stable end.
    /// Spawning never grants experience; only a later [`Self::step`]
    /// collection does. Any failure leaves the store and frame cursor
    /// unchanged.
    pub fn spawn_gem(
        &mut self,
        position: WorldPoint,
        value_xp: u64,
        worth_xp: u64,
    ) -> Result<GemId, PickupError> {
        validate_amount("value_xp", value_xp)?;
        validate_amount("worth_xp", worth_xp)?;
        self.store.validate()?;

        let mut staged_store = self.store.clone();
        let mut staged_queue = self.merge_queue.clone();
        let mut spawned_value = value_xp;
        let mut spawned_worth = worth_xp;
        if staged_store.gems.len() >= MAX_GEMS
            && let Some(folded) =
                fold_gem_in_frame(&mut staged_store, &mut staged_queue, self.hero_position)?
        {
            spawned_value = checked_add_amount(spawned_value, folded.value_xp)?;
            spawned_worth = checked_add_amount(spawned_worth, folded.worth_xp)?;
        }

        let raw_id = staged_store.next_id;
        let next_id = raw_id
            .checked_add(1)
            .filter(|value| *value <= MAX_SAFE_INTEGER)
            .ok_or(PickupError::MaxSafeIdOverflow)?;
        validate_amount("spawned value_xp", spawned_value)?;
        validate_amount("spawned worth_xp", spawned_worth)?;
        let id = GemId(raw_id);
        if staged_store.gems.contains_key(&id) {
            return Err(PickupError::DuplicateGemId);
        }
        staged_store.gems.insert(
            id,
            ExperienceGem {
                id,
                position,
                value_xp: spawned_value,
                worth_xp: spawned_worth,
                magnet: false,
            },
        );
        staged_store.next_id = next_id;
        staged_store.validate()?;
        *self.store = staged_store;
        self.merge_queue = staged_queue;
        Ok(id)
    }

    /// Apply the public monster-phase [`PickupCommand::SpawnGem`] output
    /// within this frame, preserving its `position`, `value_xp` and
    /// `worth_xp` unchanged.
    pub fn spawn_from_pickup_command(
        &mut self,
        command: PickupCommand,
    ) -> Result<GemId, PickupError> {
        match command {
            PickupCommand::SpawnGem {
                position,
                value_xp,
                worth_xp,
            } => self.spawn_gem(position, u64::from(value_xp), u64::from(worth_xp)),
        }
    }

    /// Apply an ordinary kill's public [`KillNotice`] as the source
    /// `spawnGem(world, e.x, e.y, xp, xp)` row within this frame: `spot`
    /// position and `experience_points` as both value and worth. No XP is
    /// awarded directly.
    pub fn spawn_from_kill_notice(&mut self, notice: &KillNotice) -> Result<GemId, PickupError> {
        let xp = u64::from(notice.experience_points);
        self.spawn_gem(notice.spot, xp, xp)
    }

    /// Advance the pickup/XP phase for this frame using its hero position.
    /// See [`step_pickups`] for exact eligibility, magnet, collection and
    /// level-progress rules; blocked play states leave the store, progress
    /// and this frame's fold queue untouched.
    pub fn step(
        &mut self,
        progress: &mut ExperienceProgress,
        eligibility: MotionEligibility,
    ) -> Result<PickupStepResult, PickupError> {
        step_pickups(self.store, progress, self.hero_position, eligibility)
    }
}

fn build_merge_queue(store: &ExperienceGemStore, hero_position: WorldPoint) -> MergeQueue {
    let mut candidates: Vec<GemId> = store
        .gems
        .values()
        .filter(|gem| !gem.magnet)
        .map(|gem| gem.id)
        .collect();
    // Source `gems.sort((a, b) => d2(b) - d2(a))` over world.pickups order:
    // descending hero distance, stable so insertion/ascending-ID order breaks
    // ties.
    candidates.sort_by(|left, right| {
        let left_d2 = store
            .gems
            .get(left)
            .map_or(0, |gem| gem.position.squared_distance(hero_position));
        let right_d2 = store
            .gems
            .get(right)
            .map_or(0, |gem| gem.position.squared_distance(hero_position));
        right_d2.cmp(&left_d2).then_with(|| left.cmp(right))
    });
    MergeQueue {
        candidates,
        cursor: 0,
    }
}

/// Exact source `foldGem` over a frame's retained [`MergeQueue`]. Returns the
/// lone farthest gem when it must be absorbed by the newly spawned gem (it
/// has already been removed from `store`), or `None` when a merge happened or
/// no lying gem existed.
fn fold_gem_in_frame(
    store: &mut ExperienceGemStore,
    queue_slot: &mut Option<MergeQueue>,
    hero_position: WorldPoint,
) -> Result<Option<ExperienceGem>, PickupError> {
    if queue_slot.is_none() {
        *queue_slot = Some(build_merge_queue(store, hero_position));
    }
    let Some(queue) = queue_slot.as_mut() else {
        return Err(PickupError::InvalidGemId);
    };

    while queue.cursor < queue.candidates.len() {
        let far_id = queue.candidates[queue.cursor];
        let is_lying = store.gems.get(&far_id).is_some_and(|gem| !gem.magnet);
        if is_lying
            && let Some(near_id) = store.nearest_lying_from(far_id, Some(MERGE_REACH_SQUARED_RAW))
        {
            // Source take(world, far, near): the far candidate absorbs
            // the nearer gem and the cursor is NOT advanced.
            store.fold_take(far_id, near_id)?;
            return Ok(None);
        }
        queue.cursor += 1;
    }

    // Queue exhausted: source fallback scans every currently lying gem
    // (including any spawned earlier in this frame) for the farthest from the
    // hero, keeping the earliest insertion/ID on ties (`d2 > most`).
    let mut farthest: Option<(GemId, u128)> = None;
    for gem in store.gems.values() {
        if gem.magnet {
            continue;
        }
        let d2 = gem.position.squared_distance(hero_position);
        let replace = match farthest {
            None => true,
            Some((_, best)) => d2 > best,
        };
        if replace {
            farthest = Some((gem.id, d2));
        }
    }
    let Some((farthest_id, _)) = farthest else {
        return Ok(None);
    };
    if let Some(into_id) = store.nearest_lying_from(farthest_id, None) {
        // Source take(world, into, farthest): the nearest gem absorbs the
        // farthest gem, which leaves the floor.
        store.fold_take(into_id, farthest_id)?;
        return Ok(None);
    }
    let removed = store
        .gems
        .remove(&farthest_id)
        .ok_or(PickupError::InvalidGemId)?;
    Ok(Some(removed))
}

impl Serialize for ExperienceGemStore {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let mut state = serializer.serialize_struct("ExperienceGemStore", 3)?;
        state.serialize_field("schema_version", &PICKUPS_SCHEMA_VERSION)?;
        state.serialize_field("next_id", &self.next_id)?;
        state.serialize_field("gems", &self.gems.values().collect::<Vec<_>>())?;
        state.end()
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawExperienceGemStore {
    schema_version: u32,
    next_id: u64,
    gems: Vec<RawExperienceGem>,
}

impl<'de> Deserialize<'de> for ExperienceGemStore {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = RawExperienceGemStore::deserialize(deserializer)?;
        if raw.schema_version != PICKUPS_SCHEMA_VERSION {
            return Err(D::Error::custom(PickupError::InvalidSchemaVersion(
                raw.schema_version,
            )));
        }
        if raw.next_id == 0 || raw.next_id > MAX_SAFE_INTEGER {
            return Err(D::Error::custom(PickupError::InvalidNextGemId));
        }
        let mut gems = BTreeMap::new();
        let mut previous = 0_u64;
        for raw_gem in raw.gems {
            let gem = raw_gem.into_gem().map_err(D::Error::custom)?;
            if gem.id.0 >= raw.next_id {
                return Err(D::Error::custom(PickupError::InvalidGemId));
            }
            if gem.id.0 == previous {
                return Err(D::Error::custom(PickupError::DuplicateGemId));
            }
            if gem.id.0 < previous {
                return Err(D::Error::custom(PickupError::InvalidGemOrder));
            }
            previous = gem.id.0;
            gems.insert(gem.id, gem);
        }
        let store = Self {
            next_id: raw.next_id,
            gems,
        };
        store.validate().map_err(D::Error::custom)?;
        Ok(store)
    }
}

/// Per-level change returned by [`ExperienceProgress::gain_xp`] and
/// [`step_pickups`] for a caller's later Game card-offer flow.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Levelled {
    /// New level reached by this source `levelUp` callback.
    pub level: u32,
    /// `pending_level_ups` after this level was added.
    pub pending: u32,
}

/// Separate Normal Sorceress base experience state (fresh level 1, no gear).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ExperienceProgress {
    level: u32,
    total_xp: u64,
    pending_level_ups: u32,
}

impl Default for ExperienceProgress {
    fn default() -> Self {
        Self::new()
    }
}

impl ExperienceProgress {
    /// Fresh Normal Sorceress base state: level 1, 0 total XP, 0 pending
    /// level-ups (`player.ts:22`; no gear/meta bonuses).
    pub const fn new() -> Self {
        Self {
            level: HERO_STARTING_LEVEL,
            total_xp: 0,
            pending_level_ups: 0,
        }
    }

    /// Construct validated save/progress state. Rejects unknown-curve
    /// increments beyond level 3 with [`PickupError::UnsupportedSubsequentCurve`].
    pub fn from_parts(
        level: u32,
        total_xp: u64,
        pending_level_ups: u32,
    ) -> Result<Self, PickupError> {
        if level == 0 {
            return Err(PickupError::InvalidExperienceLevel);
        }
        if level > MAX_SUPPORTED_LEVEL {
            return Err(PickupError::UnsupportedSubsequentCurve);
        }
        if total_xp > MAX_SAFE_INTEGER {
            return Err(PickupError::AmountOutOfBounds);
        }
        let total_valid = match level {
            1 => total_xp < LEVEL_2_CUMULATIVE_XP,
            2 => (LEVEL_2_CUMULATIVE_XP..LEVEL_3_CUMULATIVE_XP).contains(&total_xp),
            3 => total_xp == LEVEL_3_CUMULATIVE_XP,
            _ => false,
        };
        if !total_valid {
            return Err(PickupError::InvalidExperienceTotal);
        }
        if pending_level_ups > level - 1 {
            return Err(PickupError::InvalidPendingLevelUps);
        }
        Ok(Self {
            level,
            total_xp,
            pending_level_ups,
        })
    }

    /// Current hero level (`1..=3` supported).
    pub const fn level(self) -> u32 {
        self.level
    }

    /// Cumulative lifetime XP collected from pickups (`0..=14` supported).
    pub const fn total_xp(self) -> u64 {
        self.total_xp
    }

    /// Level-ups gained but not yet consumed by a caller's card flow.
    pub const fn pending_level_ups(self) -> u32 {
        self.pending_level_ups
    }

    /// XP accumulated towards the next level's threshold within the current
    /// level (for level 3 this is `0`, since the subsequent curve is
    /// deliberately unsupported).
    pub const fn xp_into_level(self) -> u64 {
        match self.level {
            1 => self.total_xp,
            2 => self.total_xp - LEVEL_2_CUMULATIVE_XP,
            3 => 0,
            _ => 0,
        }
    }

    /// Validate stored progress, rejecting over-level or unknown-curve
    /// balances and pending counts inconsistent with gained levels.
    pub fn validate(self) -> Result<(), PickupError> {
        Self::from_parts(self.level, self.total_xp, self.pending_level_ups).map(|_| ())
    }

    /// Atomic source `gainXp`/`gainExperience` for the bounded exact curve:
    /// adds collected `raw_xp` (no shrine/gear multiplier in this fresh
    /// scope), increments level and `pending_level_ups` once per level
    /// gained, and returns one [`Levelled`] per level gained in order.
    ///
    /// Zero is a no-op. A positive gain that would need the unverified
    /// `xpForLevel(3)` f64 formula fails with
    /// [`PickupError::UnsupportedSubsequentCurve`] and leaves `self`
    /// completely unchanged. No mana/life/RNG action is performed.
    pub fn gain_xp(&mut self, raw_xp: u64) -> Result<Vec<Levelled>, PickupError> {
        self.validate()?;
        let mut staged = *self;
        let levelled = staged.apply_gain(raw_xp)?;
        *self = staged;
        Ok(levelled)
    }

    fn apply_gain(&mut self, raw_xp: u64) -> Result<Vec<Levelled>, PickupError> {
        if raw_xp > MAX_SAFE_INTEGER {
            return Err(PickupError::AmountOutOfBounds);
        }
        if raw_xp == 0 {
            return Ok(Vec::new());
        }
        // Checked lifetime-total bound; the loop below only reaches the
        // verified exact thresholds 5 and 14.
        let _checked_total = self
            .total_xp
            .checked_add(raw_xp)
            .filter(|value| *value <= MAX_SAFE_INTEGER)
            .ok_or(PickupError::XpOverflow)?;

        let mut level = self.level;
        let mut total_xp = self.total_xp;
        let mut pending = self.pending_level_ups;
        let mut remaining = raw_xp;
        let mut levelled = Vec::new();

        while remaining > 0 {
            match level {
                1 => {
                    let need = LEVEL_2_CUMULATIVE_XP - total_xp;
                    if remaining < need {
                        total_xp += remaining;
                        remaining = 0;
                    } else {
                        remaining -= need;
                        total_xp = LEVEL_2_CUMULATIVE_XP;
                        level = 2;
                        pending = pending.checked_add(1).ok_or(PickupError::Overflow)?;
                        levelled.push(Levelled { level, pending });
                    }
                }
                2 => {
                    let need = LEVEL_3_CUMULATIVE_XP - total_xp;
                    if remaining < need {
                        total_xp += remaining;
                        remaining = 0;
                    } else {
                        remaining -= need;
                        total_xp = LEVEL_3_CUMULATIVE_XP;
                        level = 3;
                        pending = pending.checked_add(1).ok_or(PickupError::Overflow)?;
                        levelled.push(Levelled { level, pending });
                    }
                }
                3 => {
                    // Any positive gain past the verified level-3 total
                    // needs xpForLevel(3), which the source computes through
                    // fdlibm pow/exp/log rather than exact integer data.
                    return Err(PickupError::UnsupportedSubsequentCurve);
                }
                _ => return Err(PickupError::InvalidExperienceLevel),
            }
        }

        // Defensive: the resulting state must be one of the verified shapes.
        let staged = Self {
            level,
            total_xp,
            pending_level_ups: pending,
        };
        staged.validate()?;
        *self = staged;
        Ok(levelled)
    }

    /// Consume one pending level-up when a caller's Game phase offers its
    /// card (source `offerLevelUp` decrement is controller work outside this
    /// module). Atomic; returns the remaining pending count.
    pub fn consume_pending_level_up(&mut self) -> Result<u32, PickupError> {
        self.validate()?;
        if self.pending_level_ups == 0 {
            return Err(PickupError::NoPendingLevelUp);
        }
        self.pending_level_ups -= 1;
        Ok(self.pending_level_ups)
    }
}

impl Serialize for ExperienceProgress {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let mut state = serializer.serialize_struct("ExperienceProgress", 4)?;
        state.serialize_field("schema_version", &PICKUPS_SCHEMA_VERSION)?;
        state.serialize_field("level", &self.level)?;
        state.serialize_field("total_xp", &self.total_xp)?;
        state.serialize_field("pending_level_ups", &self.pending_level_ups)?;
        state.end()
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawExperienceProgress {
    schema_version: u32,
    level: u32,
    total_xp: u64,
    pending_level_ups: u32,
}

impl<'de> Deserialize<'de> for ExperienceProgress {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = RawExperienceProgress::deserialize(deserializer)?;
        if raw.schema_version != PICKUPS_SCHEMA_VERSION {
            return Err(D::Error::custom(PickupError::InvalidSchemaVersion(
                raw.schema_version,
            )));
        }
        Self::from_parts(raw.level, raw.total_xp, raw.pending_level_ups).map_err(D::Error::custom)
    }
}

/// Owns the finished removals, collected XP and next progress of one pickup
/// step, plus optional level-up metadata for a caller's later card offer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickupStepResult {
    /// True when the tick was advanced in `Playing` (even with no gems).
    pub advanced: bool,
    /// Set when play state blocked the pickup phase; state was untouched.
    pub blocked: Option<MotionEligibility>,
    /// Collected gem IDs in stable insertion/collection order.
    pub collected_gems: Vec<GemId>,
    /// Total XP collected this tick (`sum` of collected `value_xp`).
    pub collected_xp: u64,
    /// Complete authoritative progress after the step.
    pub progress: ExperienceProgress,
    /// One entry per level gained this tick, in source callback order.
    pub levelled: Vec<Levelled>,
}

impl PickupStepResult {
    /// Last level gained this tick, if any, for a singular caller handoff.
    pub fn last_levelled(&self) -> Option<Levelled> {
        self.levelled.last().copied()
    }
}

/// Advance one authoritative pickup/XP phase in `Playing`.
///
/// Follows pinned `updatePickups` for XP gems in stable insertion (ascending
/// gem ID) order: strict `< 70` magnet activation (persistent once set),
/// strict `< 16` collection before movement, otherwise one bounded integer
/// pull step toward `hero_position` using `pullStep` at `dt = 1/30`.
/// Collected gems are removed immediately and their `value_xp` is summed with
/// checked arithmetic, then applied once through the source-equivalent
/// `gainXp` (`ExperienceProgress::apply_gain`). Hero position comes directly
/// from the caller's authoritative model position (never mouse/interpolation).
///
/// Failure atomicity: the store and progress are cloned/staged and committed
/// only after every gem and the XP gain succeed. Any ID/amount/geometry/curve
/// error returns typed with the full store (positions, magnet flags,
/// removals) and progress unchanged. A non-`Allowed` state returns an
/// `advanced = false` blocked result without validating or mutating state,
/// matching the controller loop that never calls `stepWorld` outside Playing.
///
/// Spawning in the same tick should go through [`ExperienceGemStore::begin_frame`]
/// and [`PickupFrame::step`] so the ephemeral fold queue shares the tick
/// lifetime; this free function advances only pickup/XP state and does not
/// inspect or mutate any frame queue.
pub fn step_pickups(
    store: &mut ExperienceGemStore,
    progress: &mut ExperienceProgress,
    hero_position: WorldPoint,
    eligibility: MotionEligibility,
) -> Result<PickupStepResult, PickupError> {
    if !eligibility.allows_motion() {
        return Ok(PickupStepResult {
            advanced: false,
            blocked: Some(eligibility),
            collected_gems: Vec::new(),
            collected_xp: 0,
            progress: *progress,
            levelled: Vec::new(),
        });
    }

    store.validate()?;
    progress.validate()?;

    let mut staged_store = store.clone();
    let mut staged_progress = *progress;
    let ids: Vec<GemId> = staged_store.gems.keys().copied().collect();
    let mut collected_gems = Vec::new();
    let mut collected_xp = 0_u64;

    for id in ids {
        let gem = match staged_store.gems.get(&id) {
            Some(gem) => *gem,
            None => continue,
        };
        let d2 = gem.position.squared_distance(hero_position);

        let mut magnet = gem.magnet;
        if !magnet && d2 < MAGNET_RANGE_SQUARED_RAW {
            magnet = true;
            if let Some(slot) = staged_store.gems.get_mut(&id) {
                slot.magnet = true;
            }
        }
        if !magnet {
            continue;
        }
        if d2 < COLLECT_RANGE_SQUARED_RAW {
            staged_store
                .gems
                .remove(&id)
                .ok_or(PickupError::InvalidGemId)?;
            collected_gems.push(id);
            collected_xp = checked_add_amount(collected_xp, gem.value_xp)?;
            continue;
        }

        let distance_floor_raw = floor_sqrt_u128(d2);
        let step_raw = pull_step_raw(distance_floor_raw)?;
        let step_coord =
            WorldCoord::from_raw(i32::try_from(step_raw).map_err(|_| PickupError::Overflow)?)
                .map_err(PickupError::Geometry)?;
        let advance = gem
            .position
            .advance_towards_point(hero_position, step_coord)
            .map_err(PickupError::Geometry)?;
        let slot = staged_store
            .gems
            .get_mut(&id)
            .ok_or(PickupError::InvalidGemId)?;
        slot.position = advance.position;
        slot.magnet = true;
    }

    let levelled = staged_progress.apply_gain(collected_xp)?;
    staged_store.validate()?;

    *store = staged_store;
    *progress = staged_progress;
    Ok(PickupStepResult {
        advanced: true,
        blocked: None,
        collected_gems,
        collected_xp,
        progress: staged_progress,
        levelled,
    })
}

fn validate_amount(field: &'static str, amount: u64) -> Result<(), PickupError> {
    if amount == 0 {
        return Err(PickupError::InvalidAmount { field });
    }
    if amount > MAX_SAFE_INTEGER {
        return Err(PickupError::AmountOutOfBounds);
    }
    Ok(())
}

fn checked_add_amount(left: u64, right: u64) -> Result<u64, PickupError> {
    left.checked_add(right)
        .filter(|value| *value <= MAX_SAFE_INTEGER)
        .ok_or(PickupError::AmountOutOfBounds)
}

/// Nearest-integer rational rounding, ties away from zero (non-negative:
/// ties round up). No host floating point.
fn round_div_u128(numerator: u128, denominator: u128) -> Result<u128, PickupError> {
    if denominator == 0 {
        return Err(PickupError::Overflow);
    }
    let quotient = numerator / denominator;
    let remainder = numerator % denominator;
    let round_up = remainder
        .checked_mul(2)
        .is_some_and(|doubled| doubled >= denominator);
    if round_up {
        quotient.checked_add(1).ok_or(PickupError::Overflow)
    } else {
        Ok(quotient)
    }
}

/// Bounded integer pull step from source
/// `min(d, max(PICKUP_SPEED, d * 2.5) / 30)`. `distance_floor_raw` is the
/// exact floor raw distance. The `min(d, ...)` cap is enforced by
/// `WorldPoint::advance_towards_point`, which arrives exactly when the step
/// reaches or exceeds the remaining distance.
fn pull_step_raw(distance_floor_raw: u128) -> Result<i64, PickupError> {
    let scaled_numerator = distance_floor_raw
        .checked_mul(5)
        .ok_or(PickupError::Overflow)?;
    let scaled_denominator = u128::from(TICKS_PER_SECOND)
        .checked_mul(2)
        .ok_or(PickupError::Overflow)?;
    let fast_step = round_div_u128(scaled_numerator, scaled_denominator)?;
    let step = fast_step.max(BASE_PULL_STEP_RAW as u128);
    i64::try_from(step).map_err(|_| PickupError::Overflow)
}

/// Exact floor integer square root (bitwise/Newton deterministic integer
/// implementation; never uses host floating point or inherits rounding).
fn floor_sqrt_u128(value: u128) -> u128 {
    if value < 2 {
        return value;
    }
    let bits = 128 - value.leading_zeros();
    let mut x = 1_u128 << bits.div_ceil(2);
    loop {
        let next = (x + value / x) / 2;
        if next >= x {
            return x;
        }
        x = next;
    }
}
