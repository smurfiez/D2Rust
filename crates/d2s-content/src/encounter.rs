//! Typed, build-pinned Normal Act I opening encounter slice.
//!
//! This module implements a renderer-independent, numeric/statistical content
//! slice for the pinned D2 Survivors build, derived from the local read-only
//! reference snapshot and replay-kit formulas. It is a new typed Rust
//! implementation; no legacy JavaScript is executed, imported or embedded.
//!
//! ## Scope (explicitly Normal Act I, level 1, Sorceress only)
//!
//! The contract contains one class-generic record,
//! `run.normal_opening_encounter`, extracted by
//! `kit.normal_opening_encounter`:
//!
//! - two ordinary monsters addressed by logical content keys (`fallen1`,
//!   `zombie1`);
//! - the Sorceress opening hero profile (facing, movement speed, radii,
//!   mana-display baseline, level 1/2 experience thresholds, run stride,
//!   cast time and verified 16-direction frame metadata);
//! - an explicit typed list of mechanisms that remain unsupported
//!   (director, spawn artifact, Nightmare/Hell rows, boss rows, hit/miss
//!   formula and unimplemented spells).
//!
//! Nightmare and Hell rows in the raw monster catalog are never read into
//! content. Boss/super-unique/director data and spells are rejected or left
//! as explicit typed unsupported mechanisms; no hit/miss formula values are
//! guessed here.
//!
//! ## Source evidence (read-only reference)
//!
//! Snapshot root: local ignored `.local/imports/classic-sorceress-a1-0-2m/`
//! (pinned build `20261224.1`, commit `b9cdbd537`). The checked-in fixture
//! stores only portable relative URIs, SHA-256 digests and byte counts; no
//! catalog bytes, media bytes, absolute paths or machine paths are stored.
//!
//! - `snapshot/monster-catalog.json` (1,373,770 bytes, SHA-256
//!   `08115ef44c636c395b7b98c602afd1c23734cb6114ce6e1aa0516d3e51ae81ea`,
//!   provenance part `Monsters`): `.monsters.fallen1` and
//!   `.monsters.zombie1`.
//! - `snapshot/timings.json` (240,876 bytes, SHA-256
//!   `c70e05609781bab14c7dd6b4355c65b63a4478d41e9b7c54e3fa90a48bac51ba`,
//!   provenance part `Units`): `.looks.fallen1` and `.looks.zombie1`.
//! - `snapshot/classes.json` (176,858 bytes, SHA-256
//!   `0a588a7bdcf69889334b808a8719b7c906acf3831fb51d9c46dd9592a406a617`,
//!   provenance part `Heroes`): `.sorceress` mode frame metadata.
//! - `replay-kit/kit.json` (71 bytes, SHA-256
//!   `310e4febd399bd93f40be89e16d868d3042114190356a5c2653178010852e3a6`,
//!   provenance `build_pin.kit_sha256`): build `20261224.1`, commit
//!   `b9cdbd537`, 473 modules. The existing shared `ReferencePin.kit_sha256`
//!   (`2cb7169d...`) is preserved unchanged; this source has its own declared
//!   digest and its build/commit must equal the pinned reference.
//!
//! Formula evidence (read-only replay-kit module sources, never executed):
//! `/src/game/bestiary.ts` (`LIFE_PER_HP = 4`, `DAMAGE_PER_D2 = 3`,
//! `RADIUS_PER_SIZE = 5.5`, `EXP_PER_XP = 18`, `SPEED_BASE = 20`,
//! `SPEED_PER_VELOCITY = 14`, `FIELD_LONE = {fallen1, scarab1}`,
//! `MELEE_ODDS.Fallen = 3` (one-based `monstats` aip parameter index 3,
//! read at zero-based `aip[2]`; 50% for the pinned Fallen, while the Zombie
//! has no `MELEE_ODDS` entry and uses 100%), `approachVelocity` walk/run
//! rule, and `still ? 0` for `stationary`-flagged actors);
//! `/src/game/player.ts` (`radius: 12`,
//! `pickupRadius: 70`, `facingX: 1`, `facingY: 0`, `speed: BASE_SPEED`);
//! `/src/game/config.ts` (`BASE_SPEED = 150`);
//! `/src/game/heroView.ts` (`RUN_STRIDE.sorceress = 12.7`);
//! `/src/game/classes/sorceress.ts` (idle `NU`, run `RN`, cast `SC`, death
//! `DT`, `castTime = 0.4`); `/src/game/experience.ts` (`xpForLevel(1) = 5`,
//! `xpForLevel(2) = 9` from `round((5 + 4*(level-1)^1.35) * ...)`).
//!
//! ## Derived constants
//!
//! - life = `max(1, 4 * average(hp_min, hp_max))`; for the pinned actors
//!   `4 * average([1,4]) = 10` (fallen1) and `4 * average([7,12]) = 38`
//!   (zombie1).
//! - damage units = `max(0, 3 * average(min, max))`, stored as an exact
//!   rational decimal string: fallen1 A1/A2 `9/2` (`4.5`), zombie1 A1 `6`,
//!   A2 `15/2` (`7.5`).
//! - radius = `max(8, size * 5.5)` = `max(8, size * 11/2)` with no
//!   rounding step: stored as an exact rational (`size = 1 -> 8`,
//!   `size = 2 -> 11`, `size = 3 -> 33/2 = 16.5`). Any later fixed-point
//!   coordinate conversion must preserve halves (Q16 represents 16.5
//!   exactly); no invented integer-rounding game decision is applied here.
//! - XP = `max(1, round_nearest(exp / 18))`: `18/18 -> 1`, `33/18 -> 2`.
//! - speed = `still ? 0 : 20 + 14 * velocity`: for the accepted ordinary
//!   melee actors `still` is true exactly when `flags` contains
//!   `stationary`, normalizing both walk and chase speed to `0`. Unflagged
//!   fallen1 walk/chase `5 -> 90`; zombie1 walk `1 -> 34`, chase `3 -> 62`.
//! - melee weight percent = `min(100, aip[melee_aip_index - 1])` where
//!   `melee_aip_index` is a one-based `monstats` aip parameter index
//!   (`MELEE_ODDS.Fallen = 3`, looked up at zero-based `aip[2]` -> 50), or
//!   `100` when the AI has no `MELEE_ODDS` entry (`Zombie`).
//! - group = `[1,1]` for the `fallen1` lone override, else the raw group when
//!   its max is non-zero; party defaults to `[0,0]`.
//!
//! All numeric values are checked integers or exact rational strings; no
//! `f64` is stored in typed content. Exact rationals are reduced fractions
//! formatted as exact finite decimal strings.
//!
//! ## Input / manifest pipeline
//!
//! Crate registration is integration-owned: this module imports
//! `d2s_content::...` directly, so the parent crate root must expose
//! `extern crate self as d2s_content;` and `pub mod encounter;` when
//! registering it in `crates/d2s-content/src/lib.rs`. The module itself has
//! no other shared-file dependency.
//!
//! The fixture `fixtures/content/normal-act1-opening.input.json` uses the
//! declarative schema `d2rust.encounter-input/1`. The parser rejects
//! duplicate JSON object keys (input and every source JSON), enforces exact
//! fields, portable relative `.json` URIs, pinned reference values, bounded
//! collection sizes, full SHA-256/byte matching and source role/part
//! binding. Output uses the same canonical JSON + SHA-256 conventions as
//! `d2rust.content/1`: per-record hash over
//! `{id, type, source_refs, data}`, portable content hash over
//! `{reference, sources, records}` with source URIs excluded.

use std::cell::Cell;
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fmt;

use serde_json::{Map, Value};

use d2s_content::canonical::{
    canonical_json, compare_utf16, format_finite_json_number, parse_strict_json, sha256_hex,
};
use d2s_content::error::ContentError;
use d2s_content::importer::InputBytes;
use d2s_content::pin::ReferencePin;
use d2s_content::policy::{MAX_SOURCE_BYTES, PortableRelativeUri, decode_text_source};
use d2s_content::types::{ClassId, MAX_SAFE_INTEGER, RecordId, Sha256Hex, SourceId};

/// Input spec schema id for this typed encounter slice.
pub const ENCOUNTER_INPUT_SCHEMA: &str = "d2rust.encounter-input/1";
/// Canonical encounter-slice manifest schema id.
pub const ENCOUNTER_MANIFEST_SCHEMA: &str = "d2rust.encounter-manifest/1";
/// Record type name (`run.normal_opening_encounter`).
pub const ENCOUNTER_RECORD_TYPE: &str = "run.normal_opening_encounter";
/// Canonical record id.
pub const ENCOUNTER_RECORD_ID: &str = "run.normal_opening_encounter";
/// Extractor name (`kit.normal_opening_encounter`).
pub const ENCOUNTER_EXTRACTOR: &str = "kit.normal_opening_encounter";
/// The only supported scope.
pub const ENCOUNTER_SCOPE: &str = "normal_act1_level1";
/// The only supported hero class.
pub const ENCOUNTER_CLASS_ID: &str = "sorceress";

/// Pinned logical monster content keys (never invented numeric sprite ids).
pub const MONSTER_FALLEN1: &str = "fallen1";
/// Pinned logical monster content key for the Zombie.
pub const MONSTER_ZOMBIE1: &str = "zombie1";

/// Source id for the monster catalog snapshot JSON.
pub const SOURCE_MONSTER_CATALOG: &str = "snapshot.monster-catalog";
/// Source id for the timings snapshot JSON.
pub const SOURCE_TIMINGS: &str = "snapshot.timings";
/// Source id for the hero frame metadata snapshot JSON.
pub const SOURCE_HEROES: &str = "snapshot.heroes";
/// Source id for the replay-kit descriptor JSON.
pub const SOURCE_KIT_DESCRIPTOR: &str = "kit.descriptor";

/// Portable relative URI for the monster catalog snapshot.
pub const URI_MONSTER_CATALOG: &str = "snapshot/monster-catalog.json";
/// Portable relative URI for the timings snapshot.
pub const URI_TIMINGS: &str = "snapshot/timings.json";
/// Portable relative URI for the hero classes/animations snapshot.
pub const URI_HEROES: &str = "snapshot/classes.json";
/// Portable relative URI for the replay-kit descriptor.
pub const URI_KIT_DESCRIPTOR: &str = "replay-kit/kit.json";

/// Provenance part that owns the monster catalog manifest.
pub const PROVENANCE_PART_MONSTER_CATALOG: &str = "Monsters";
/// Provenance part that owns the timings manifest (Units part).
pub const PROVENANCE_PART_TIMINGS: &str = "Units";
/// Provenance part that owns the hero frame metadata (Heroes part).
pub const PROVENANCE_PART_HEROES: &str = "Heroes";
/// Provenance metadata field that carries the kit descriptor SHA-256.
pub const PROVENANCE_PART_KIT_DESCRIPTOR: &str = "build_pin";

/// Sorceress base movement speed (px/s).
pub const HERO_BASE_SPEED: u32 = 150;
/// Sorceress body collision radius.
pub const HERO_BODY_RADIUS: u32 = 12;
/// Sorceress pickup radius.
pub const HERO_PICKUP_RADIUS: u32 = 70;
/// Sorceress initial facing unit vector (+x).
pub const HERO_INITIAL_FACING: [i32; 2] = [1, 0];
/// Logical look directions for every Sorceress mode.
pub const HERO_FACING_DIRECTIONS: u16 = 16;
/// Sorceress mana display baseline at level 1 (never spent by casts).
pub const HERO_MANA_DISPLAY_BASELINE: u32 = 35;
/// Whether ordinary casts spend the displayed mana baseline.
pub const HERO_MANA_CAST_SPEND: bool = false;
/// Experience needed to advance from level 1 to level 2.
pub const HERO_XP_TO_LEVEL_2: u64 = 5;
/// Experience needed to advance from level 2 to level 3.
pub const HERO_XP_TO_LEVEL_3: u64 = 9;
/// Sorceress run stride ratio (px/frame, px side-on).
pub const HERO_RUN_STRIDE_NUMERATOR: i64 = 127;
/// Denominator of the Sorceress run stride ratio (`12.7 = 127/10`).
pub const HERO_RUN_STRIDE_DENOMINATOR: u64 = 10;
/// Sorceress cast time in seconds (`0.4 = 2/5`).
pub const HERO_CAST_TIME_NUMERATOR: i64 = 2;
/// Denominator of the Sorceress cast time (`0.4 = 2/5`).
pub const HERO_CAST_TIME_DENOMINATOR: u64 = 5;

/// Life per raw D2 hit-point point (`4 * average(hp)`).
pub const LIFE_PER_HP: u32 = 4;
/// Survivor-scaled damage per raw D2 damage unit (`3 * average(damage)`).
pub const DAMAGE_PER_D2: u32 = 3;
/// Minimum derived monster radius (`max(8, size * 5.5)`).
pub const MIN_MONSTER_RADIUS: u32 = 8;
/// Numerator of `RADIUS_PER_SIZE = 5.5` (`size * 11/2`, exact, no rounding).
pub const RADIUS_PER_SIZE_NUMERATOR: u32 = 11;
/// Denominator of `RADIUS_PER_SIZE = 5.5` (`size * 11/2`, exact, no rounding).
pub const RADIUS_PER_SIZE_DENOMINATOR: u32 = 2;
/// Raw experience per derived XP point.
pub const EXP_PER_XP: u32 = 18;
/// Speed base (`20 + 14 * velocity`).
pub const SPEED_BASE: u32 = 20;
/// Speed per raw monstats velocity point.
pub const SPEED_PER_VELOCITY: u32 = 14;

// Bounded-read / collection limits (fail closed above them).
const MAX_INPUT_SOURCES: usize = 4;
const MAX_INPUT_RECORDS: usize = 1;
const MAX_DESCRIPTION_CHARS: usize = 512;
const MAX_PROVENANCE_PART_CHARS: usize = 64;
const MAX_KIT_MODULES: u32 = 1024;
const MAX_CATALOG_MONSTERS: usize = 1024;
const MAX_CATALOG_ACTS: usize = 16;
const MAX_CATALOG_SUPER_UNIQUES: usize = 256;
const MAX_CATALOG_SOUNDS: usize = 256;
const MAX_LOOKS: usize = 1024;
const MAX_MODES_PER_LOOK: usize = 16;
const MAX_EVENTS_PER_MODE: usize = 16;
const MAX_FRAMES_PER_DIRECTION: u32 = 1024;
const MAX_EVENT_COUNT: u32 = 16;
const MAX_RAW_STAT: u32 = 1_000_000;
const MAX_SPEED_VELOCITY: u32 = 1_000;
const MAX_HERO_CLASSES: usize = 256;
const MAX_HERO_MODES: usize = 64;
const MAX_HERO_FRAMES: u32 = 256;
const MAX_HERO_FRAME_DIM: u32 = 4096;
const MAX_AIP_ENTRIES: usize = 8;
const MAX_GROUP_VALUE: u32 = 1024;
const MAX_SIZE: u32 = 32;

/// `MELEE_ODDS.Fallen = 3`: one-based `monstats` aip parameter index
/// (aip3), looked up at zero-based `aip[2]` (50% for the pinned Fallen).
const FALLEN_MELEE_AIP_INDEX: u32 = 3;
/// `MELEE_ODDS` has no `Zombie` entry: default 100% swing odds.
const ZOMBIE_MELEE_AIP_INDEX: Option<u32> = None;

/// Canonical encounter source kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EncounterSourceKind {
    /// Semantic snapshot JSON numeric record source.
    ReferenceJson,
    /// Small replay-kit build descriptor JSON.
    KitDescriptor,
}

impl EncounterSourceKind {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "reference-json" => Some(Self::ReferenceJson),
            "kit-descriptor" => Some(Self::KitDescriptor),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::ReferenceJson => "reference-json",
            Self::KitDescriptor => "kit-descriptor",
        }
    }
}

/// Exact rational value stored as reduced `numerator/denominator` and an
/// exact finite decimal string (never an `f64`). All derived values in this
/// slice are exact terminating decimals.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ExactRational {
    numerator: i64,
    denominator: u64,
    decimal: String,
}

impl ExactRational {
    /// Build from an exact ratio. Fails if the denominator does not produce a
    /// finite decimal expansion, or if values overflow.
    pub fn from_ratio(numerator: i64, denominator: u64) -> Result<Self, ContentError> {
        if denominator == 0 {
            return Err(ContentError::FieldInvalid {
                path: "rational".to_owned(),
                detail: "denominator must be non-zero".to_owned(),
            });
        }
        let common = gcd_u64(numerator.unsigned_abs(), denominator);
        // GCD is >= 1 and divides |numerator|, so the reduced numerator is
        // bounded by |numerator| <= 2^63 and fits i64 even at i64::MIN.
        // Divide in i128 because a common factor of 2^63 does not fit i64.
        let reduced_num = (i128::from(numerator) / i128::from(common)) as i64;
        let reduced_den = denominator / common;
        let decimal = decimal_from_ratio(reduced_num, reduced_den)?;
        Ok(Self {
            numerator: reduced_num,
            denominator: reduced_den,
            decimal,
        })
    }

    /// Parse an exact finite decimal string (optional `-`, digits, optional
    /// fractional digits; no exponent or surrounding whitespace).
    pub fn parse_decimal_str(text: &str, path: &str) -> Result<Self, ContentError> {
        let bytes = text.as_bytes();
        if bytes.is_empty() || bytes.len() > 32 {
            return Err(ContentError::FieldInvalid {
                path: path.to_owned(),
                detail: "exact rational string must be 1..=32 characters".to_owned(),
            });
        }
        let mut index = 0usize;
        let negative = if bytes[0] == b'-' {
            index = 1;
            true
        } else {
            false
        };
        if index >= bytes.len() {
            return Err(ContentError::FieldInvalid {
                path: path.to_owned(),
                detail: "exact rational string has no digits".to_owned(),
            });
        }
        let mut integer_digits = 0usize;
        let mut fraction_digits = 0usize;
        let mut seen_dot = false;
        // Bounded 32-byte input: the unsigned magnitude has at most 32
        // digits (< 10^32 < u128::MAX), with sign tracked separately so
        // unsigned negation never touches i128::MIN or relies on i64::abs.
        let mut magnitude: u128 = 0;
        for &byte in &bytes[index..] {
            if byte == b'.' && !seen_dot {
                seen_dot = true;
                continue;
            }
            if !byte.is_ascii_digit() {
                return Err(ContentError::FieldInvalid {
                    path: path.to_owned(),
                    detail: format!(
                        "exact rational string {text:?} must be a plain finite decimal"
                    ),
                });
            }
            magnitude = magnitude
                .checked_mul(10)
                .and_then(|value| value.checked_add(u128::from(byte - b'0')))
                .ok_or_else(|| ContentError::FieldInvalid {
                    path: path.to_owned(),
                    detail: "exact rational string overflows".to_owned(),
                })?;
            if seen_dot {
                fraction_digits += 1;
            } else {
                integer_digits += 1;
            }
        }
        if integer_digits == 0 || (seen_dot && fraction_digits == 0) {
            return Err(ContentError::FieldInvalid {
                path: path.to_owned(),
                detail: format!(
                    "exact rational string {text:?} must have digits before and after '.'"
                ),
            });
        }
        let mut denominator: u128 = 1;
        for _ in 0..fraction_digits {
            denominator =
                denominator
                    .checked_mul(10)
                    .ok_or_else(|| ContentError::FieldInvalid {
                        path: path.to_owned(),
                        detail: "exact rational denominator overflows".to_owned(),
                    })?;
        }
        // Reduce the unreduced decimal fraction before narrowing to i64/u64:
        // a valid canonical string can have an unreduced numerator beyond
        // i64 even though its reduced numerator fits (e.g.
        // i64::MAX / 2 = "4611686018427387903.5" -> 2*that / 10).
        let common = gcd_u128(magnitude, denominator);
        let reduced_magnitude = magnitude / common;
        let reduced_denominator = denominator / common;
        // Bound the reduced magnitude as signed i64 without using
        // `i64::MIN.abs()`; magnitude already fits u128/i128 from the
        // 32-byte bound and checked accumulation above.
        let signed_magnitude =
            i128::try_from(reduced_magnitude).map_err(|_| ContentError::FieldInvalid {
                path: path.to_owned(),
                detail: "exact rational numerator out of range".to_owned(),
            })?;
        let signed_numerator = if negative {
            signed_magnitude
                .checked_neg()
                .ok_or_else(|| ContentError::FieldInvalid {
                    path: path.to_owned(),
                    detail: "exact rational numerator out of range".to_owned(),
                })?
        } else {
            signed_magnitude
        };
        let numerator =
            i64::try_from(signed_numerator).map_err(|_| ContentError::FieldInvalid {
                path: path.to_owned(),
                detail: "exact rational numerator out of range".to_owned(),
            })?;
        let denominator =
            u64::try_from(reduced_denominator).map_err(|_| ContentError::FieldInvalid {
                path: path.to_owned(),
                detail: "exact rational denominator out of range".to_owned(),
            })?;
        let rational =
            Self::from_ratio(numerator, denominator).map_err(|_| ContentError::FieldInvalid {
                path: path.to_owned(),
                detail: format!("exact rational string {text:?} is not a finite decimal"),
            })?;
        // Preserve canonical exact decimal text; reject non-canonical forms
        // such as leading zeros/trailing fractional zeros in JSON strings.
        if rational.decimal != text {
            return Err(ContentError::FieldInvalid {
                path: path.to_owned(),
                detail: format!(
                    "exact rational string {text:?} is not canonical (expected {:?})",
                    rational.decimal
                ),
            });
        }
        Ok(rational)
    }

    /// Parse a JSON number as an exact decimal rational. The number's exact
    /// finite decimal text is produced without a lossy float string guess.
    pub fn parse_json_number(value: &Value, path: &str) -> Result<Self, ContentError> {
        let Some(number) = value.as_number() else {
            return Err(ContentError::FieldInvalid {
                path: path.to_owned(),
                detail: "must be a JSON number".to_owned(),
            });
        };
        if let Some(integer) = number.as_u64() {
            let numerator = i64::try_from(integer).map_err(|_| ContentError::FieldInvalid {
                path: path.to_owned(),
                detail: "integer rational out of range".to_owned(),
            })?;
            return Self::from_ratio(numerator, 1);
        }
        if let Some(integer) = number.as_i64() {
            return Self::from_ratio(integer, 1);
        }
        let Some(float) = number.as_f64() else {
            return Err(ContentError::FieldInvalid {
                path: path.to_owned(),
                detail: "unsupported JSON number representation".to_owned(),
            });
        };
        if !float.is_finite() {
            return Err(ContentError::FieldInvalid {
                path: path.to_owned(),
                detail: "non-finite number is not allowed".to_owned(),
            });
        }
        let text = format_finite_json_number(float)?;
        Self::parse_decimal_str(&text, path)
    }

    /// Parse a JSON string containing a canonical exact finite decimal.
    pub fn parse_json_string(value: &Value, path: &str) -> Result<Self, ContentError> {
        let text = value.as_str().ok_or_else(|| ContentError::FieldInvalid {
            path: path.to_owned(),
            detail: "must be an exact decimal string".to_owned(),
        })?;
        Self::parse_decimal_str(text, path)
    }

    pub fn numerator(&self) -> i64 {
        self.numerator
    }

    pub fn denominator(&self) -> u64 {
        self.denominator
    }

    /// Exact canonical finite decimal string (e.g. `7.8125`, `25`, `4.5`).
    pub fn as_str(&self) -> &str {
        &self.decimal
    }

    /// Reduced fraction text for documentation/tests (e.g. `9/2`, `125/16`).
    pub fn fraction_string(&self) -> String {
        if self.denominator == 1 {
            self.numerator.to_string()
        } else {
            format!("{}/{}", self.numerator, self.denominator)
        }
    }

    pub fn is_positive(&self) -> bool {
        self.numerator > 0
    }

    pub fn is_zero(&self) -> bool {
        self.numerator == 0
    }

    fn to_json_value(&self) -> Value {
        Value::String(self.decimal.clone())
    }
}

impl PartialOrd for ExactRational {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for ExactRational {
    fn cmp(&self, other: &Self) -> Ordering {
        // Exact magnitude comparison by cross-multiplication; denominators
        // are always positive.
        let left = i128::from(self.numerator) * i128::from(other.denominator);
        let right = i128::from(other.numerator) * i128::from(self.denominator);
        left.cmp(&right)
    }
}

impl fmt::Display for ExactRational {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.decimal)
    }
}

fn gcd_u64(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        let remainder = a % b;
        a = b;
        b = remainder;
    }
    if a == 0 { 1 } else { a }
}

fn gcd_u128(mut a: u128, mut b: u128) -> u128 {
    while b != 0 {
        let remainder = a % b;
        a = b;
        b = remainder;
    }
    if a == 0 { 1 } else { a }
}

fn decimal_from_ratio(numerator: i64, denominator: u64) -> Result<String, ContentError> {
    let mut twos = 0u32;
    let mut fives = 0u32;
    let mut rest = denominator;
    while rest.is_multiple_of(2) {
        rest /= 2;
        twos += 1;
    }
    while rest.is_multiple_of(5) {
        rest /= 5;
        fives += 1;
    }
    if rest != 1 {
        return Err(ContentError::FieldInvalid {
            path: "rational".to_owned(),
            detail: "value has no finite decimal expansion".to_owned(),
        });
    }
    let scale = twos.max(fives);
    let mut scaled = u128::from(numerator.unsigned_abs());
    // 10^scale / (2^twos * 5^fives) = 2^(scale-twos) * 5^(scale-fives).
    for _ in 0..(scale.saturating_sub(twos)) {
        scaled = scaled
            .checked_mul(2)
            .ok_or_else(|| ContentError::FieldInvalid {
                path: "rational".to_owned(),
                detail: "exact decimal scale overflows".to_owned(),
            })?;
    }
    for _ in 0..(scale.saturating_sub(fives)) {
        scaled = scaled
            .checked_mul(5)
            .ok_or_else(|| ContentError::FieldInvalid {
                path: "rational".to_owned(),
                detail: "exact decimal scale overflows".to_owned(),
            })?;
    }
    let mut scale_pow = 1u128;
    for _ in 0..scale {
        scale_pow = scale_pow
            .checked_mul(10)
            .ok_or_else(|| ContentError::FieldInvalid {
                path: "rational".to_owned(),
                detail: "exact decimal scale overflows".to_owned(),
            })?;
    }
    let integer = scaled / scale_pow;
    let mut fraction = scaled % scale_pow;
    let mut fraction_text = String::new();
    if scale > 0 {
        let mut digits = Vec::with_capacity(scale as usize);
        for _ in 0..scale {
            digits.push((fraction % 10) as u8);
            fraction /= 10;
        }
        digits.reverse();
        while digits.last() == Some(&0) {
            digits.pop();
        }
        for digit in digits {
            fraction_text.push(char::from(b'0' + digit));
        }
    }
    let mut text = String::new();
    if numerator < 0 && (integer != 0 || !fraction_text.is_empty()) {
        text.push('-');
    }
    text.push_str(&integer.to_string());
    if !fraction_text.is_empty() {
        text.push('.');
        text.push_str(&fraction_text);
    }
    Ok(text)
}

fn unsupported(code: &'static str, detail: impl Into<String>) -> ContentError {
    ContentError::Unsupported {
        code,
        detail: detail.into(),
    }
}

fn expect_object<'a>(value: &'a Value, path: &str) -> Result<&'a Map<String, Value>, ContentError> {
    value.as_object().ok_or_else(|| ContentError::FieldInvalid {
        path: path.to_owned(),
        detail: "must be an object".to_owned(),
    })
}

fn expect_array<'a>(value: &'a Value, path: &str) -> Result<&'a Vec<Value>, ContentError> {
    value.as_array().ok_or_else(|| ContentError::FieldInvalid {
        path: path.to_owned(),
        detail: "must be an array".to_owned(),
    })
}

fn expect_string<'a>(value: &'a Value, path: &str) -> Result<&'a str, ContentError> {
    value.as_str().ok_or_else(|| ContentError::FieldInvalid {
        path: path.to_owned(),
        detail: "must be a string".to_owned(),
    })
}

fn expect_bool(value: &Value, path: &str) -> Result<bool, ContentError> {
    value.as_bool().ok_or_else(|| ContentError::FieldInvalid {
        path: path.to_owned(),
        detail: "must be a boolean".to_owned(),
    })
}

fn expect_uint(value: &Value, path: &str) -> Result<u64, ContentError> {
    if let Some(number) = value.as_u64() {
        if number > MAX_SAFE_INTEGER {
            return Err(ContentError::FieldInvalid {
                path: path.to_owned(),
                detail: format!(
                    "value {number} exceeds the exact safe-integer range (<= {MAX_SAFE_INTEGER})"
                ),
            });
        }
        return Ok(number);
    }
    if let Some(number) = value.as_i64() {
        if number < 0 {
            return Err(ContentError::FieldInvalid {
                path: path.to_owned(),
                detail: "must be a non-negative integer".to_owned(),
            });
        }
        return Ok(number as u64);
    }
    if let Some(number) = value.as_f64() {
        if !number.is_finite() || number.fract() != 0.0 || number < 0.0 {
            return Err(ContentError::FieldInvalid {
                path: path.to_owned(),
                detail: "must be a non-negative integer".to_owned(),
            });
        }
        if number > MAX_SAFE_INTEGER as f64 {
            return Err(ContentError::FieldInvalid {
                path: path.to_owned(),
                detail: "exceeds the exact safe-integer range".to_owned(),
            });
        }
        return Ok(number as u64);
    }
    Err(ContentError::FieldInvalid {
        path: path.to_owned(),
        detail: "must be an exact non-negative integer".to_owned(),
    })
}

fn expect_i64(value: &Value, path: &str) -> Result<i64, ContentError> {
    if let Some(number) = value.as_i64() {
        return Ok(number);
    }
    if let Some(number) = value.as_u64() {
        return i64::try_from(number).map_err(|_| ContentError::FieldInvalid {
            path: path.to_owned(),
            detail: "integer out of i64 range".to_owned(),
        });
    }
    if let Some(number) = value.as_f64()
        && number.is_finite()
        && number.fract() == 0.0
        && number >= i64::MIN as f64
        && number <= i64::MAX as f64
    {
        return Ok(number as i64);
    }
    Err(ContentError::FieldInvalid {
        path: path.to_owned(),
        detail: "must be an integer".to_owned(),
    })
}

fn expect_u32(value: &Value, path: &str) -> Result<u32, ContentError> {
    let number = expect_uint(value, path)?;
    u32::try_from(number).map_err(|_| ContentError::FieldInvalid {
        path: path.to_owned(),
        detail: "value out of u32 range".to_owned(),
    })
}

fn expect_i32(value: &Value, path: &str) -> Result<i32, ContentError> {
    let number = expect_i64(value, path)?;
    i32::try_from(number).map_err(|_| ContentError::FieldInvalid {
        path: path.to_owned(),
        detail: "value out of i32 range".to_owned(),
    })
}

fn check_keys(
    object: &Map<String, Value>,
    allowed: &[&str],
    required: &[&str],
    path: &str,
) -> Result<(), ContentError> {
    for key in object.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(ContentError::UnknownField {
                path: path.to_owned(),
                field: key.clone(),
            });
        }
    }
    for key in required {
        if !object.contains_key(*key) {
            return Err(ContentError::MissingContent {
                detail: format!("{path}.{key} is required"),
            });
        }
    }
    Ok(())
}

fn require_field<'a>(
    object: &'a Map<String, Value>,
    key: &str,
    path: &str,
) -> Result<&'a Value, ContentError> {
    object.get(key).ok_or_else(|| ContentError::MissingContent {
        detail: format!("{path}.{key} is required"),
    })
}

fn parse_u32_pair(value: &Value, path: &str) -> Result<[u32; 2], ContentError> {
    let items = expect_array(value, path)?;
    if items.len() != 2 {
        return Err(ContentError::FieldInvalid {
            path: path.to_owned(),
            detail: "must be an array of exactly two integers".to_owned(),
        });
    }
    let first = expect_u32(&items[0], &format!("{path}[0]"))?;
    let second = expect_u32(&items[1], &format!("{path}[1]"))?;
    Ok([first, second])
}

fn pair_value(pair: [u32; 2]) -> Value {
    Value::Array(vec![Value::from(pair[0]), Value::from(pair[1])])
}

fn parse_min_max_pair(
    value: &Value,
    path: &str,
    min_low: u32,
    max_high: u32,
) -> Result<[u32; 2], ContentError> {
    let pair = parse_u32_pair(value, path)?;
    if pair[0] < min_low || pair[1] > max_high || pair[0] > pair[1] {
        return Err(ContentError::FieldInvalid {
            path: path.to_owned(),
            detail: format!("range {pair:?} must satisfy {min_low} <= min <= max <= {max_high}"),
        });
    }
    Ok(pair)
}

fn parse_u32_aip(value: &Value, path: &str) -> Result<[u32; 8], ContentError> {
    let items = expect_array(value, path)?;
    if items.len() != MAX_AIP_ENTRIES {
        return Err(ContentError::FieldInvalid {
            path: path.to_owned(),
            detail: format!("must be an array of exactly {MAX_AIP_ENTRIES} integers"),
        });
    }
    let mut out = [0u32; MAX_AIP_ENTRIES];
    for (index, item) in items.iter().enumerate() {
        let number = expect_u32(item, &format!("{path}[{index}]"))?;
        if number > 100 {
            return Err(ContentError::FieldInvalid {
                path: format!("{path}[{index}]"),
                detail: "aip percentage must be <= 100".to_owned(),
            });
        }
        out[index] = number;
    }
    Ok(out)
}

fn aip_value(aip: [u32; MAX_AIP_ENTRIES]) -> Value {
    Value::Array(aip.into_iter().map(Value::from).collect())
}

// ---------------------------------------------------------------------------
// Input spec
// ---------------------------------------------------------------------------

/// Declared source entry before bytes/hash verification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncounterSourceSpec {
    id: SourceId,
    kind: EncounterSourceKind,
    uri: PortableRelativeUri,
    sha256: Sha256Hex,
    bytes: u64,
    provenance_part: String,
}

impl EncounterSourceSpec {
    pub fn id(&self) -> &SourceId {
        &self.id
    }

    pub fn kind(&self) -> EncounterSourceKind {
        self.kind
    }

    pub fn uri(&self) -> &PortableRelativeUri {
        &self.uri
    }

    pub fn sha256(&self) -> &Sha256Hex {
        &self.sha256
    }

    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    pub fn provenance_part(&self) -> &str {
        &self.provenance_part
    }
}

/// Validated record spec for the single opening-encounter record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncounterRecordSpec {
    id: RecordId,
    record_type: String,
    extractor: String,
    source_refs: Vec<SourceId>,
    class_id: ClassId,
    monster_keys: Vec<String>,
    scope: String,
}

impl EncounterRecordSpec {
    pub fn id(&self) -> &RecordId {
        &self.id
    }

    pub fn record_type(&self) -> &str {
        &self.record_type
    }

    pub fn extractor(&self) -> &str {
        &self.extractor
    }

    pub fn source_refs(&self) -> &[SourceId] {
        &self.source_refs
    }

    pub fn class_id(&self) -> &ClassId {
        &self.class_id
    }

    pub fn monster_keys(&self) -> &[String] {
        &self.monster_keys
    }

    pub fn scope(&self) -> &str {
        &self.scope
    }
}

/// Parsed `d2rust.encounter-input/1` spec.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncounterInput {
    reference: ReferencePin,
    description: Option<String>,
    require_build_match: bool,
    sources: Vec<EncounterSourceSpec>,
    record: EncounterRecordSpec,
}

impl EncounterInput {
    pub fn reference(&self) -> &ReferencePin {
        &self.reference
    }

    pub fn description(&self) -> Option<&str> {
        self.description.as_deref()
    }

    pub fn require_build_match(&self) -> bool {
        self.require_build_match
    }

    pub fn sources(&self) -> &[EncounterSourceSpec] {
        &self.sources
    }

    pub fn source(&self, id: &SourceId) -> Result<&EncounterSourceSpec, ContentError> {
        self.sources
            .iter()
            .find(|source| source.id() == id)
            .ok_or_else(|| ContentError::MissingContent {
                detail: format!("input spec has no source {id:?}"),
            })
    }

    pub fn record(&self) -> &EncounterRecordSpec {
        &self.record
    }
}

fn expected_source_contract(id: &str) -> Option<(EncounterSourceKind, &'static str, &'static str)> {
    match id {
        SOURCE_MONSTER_CATALOG => Some((
            EncounterSourceKind::ReferenceJson,
            URI_MONSTER_CATALOG,
            PROVENANCE_PART_MONSTER_CATALOG,
        )),
        SOURCE_TIMINGS => Some((
            EncounterSourceKind::ReferenceJson,
            URI_TIMINGS,
            PROVENANCE_PART_TIMINGS,
        )),
        SOURCE_HEROES => Some((
            EncounterSourceKind::ReferenceJson,
            URI_HEROES,
            PROVENANCE_PART_HEROES,
        )),
        SOURCE_KIT_DESCRIPTOR => Some((
            EncounterSourceKind::KitDescriptor,
            URI_KIT_DESCRIPTOR,
            PROVENANCE_PART_KIT_DESCRIPTOR,
        )),
        _ => None,
    }
}

/// Parse and validate a `d2rust.encounter-input/1` JSON text.
///
/// Rejects duplicate object keys while parsing, checks the exact field set,
/// pinned reference, portable relative `.json` URIs, source role/part
/// binding, bounded collections and the single supported record/args.
pub fn parse_encounter_input(text: &str) -> Result<EncounterInput, ContentError> {
    let text = decode_text_source(text.as_bytes(), "encounter input spec")?;
    let value = parse_strict_json(&text)?;
    let object = expect_object(&value, "encounter input spec")?;
    check_keys(
        object,
        &[
            "schema",
            "mode",
            "description",
            "reference",
            "require_build_match",
            "sources",
            "records",
        ],
        &[
            "schema",
            "mode",
            "reference",
            "require_build_match",
            "sources",
            "records",
        ],
        "encounter input spec",
    )?;
    let schema = expect_string(
        require_field(object, "schema", "encounter input spec")?,
        "encounter input spec.schema",
    )?;
    if schema != ENCOUNTER_INPUT_SCHEMA {
        return Err(ContentError::SchemaUnsupported {
            expected: ENCOUNTER_INPUT_SCHEMA,
            found: schema.to_owned(),
        });
    }
    let mode = expect_string(
        require_field(object, "mode", "encounter input spec")?,
        "encounter input spec.mode",
    )?;
    if mode != "normalize" {
        return Err(ContentError::ModeInvalid {
            found: mode.to_owned(),
        });
    }
    let description = match object.get("description") {
        None => None,
        Some(value) => {
            let text = expect_string(value, "encounter input spec.description")?;
            if text.is_empty() || text.chars().count() > MAX_DESCRIPTION_CHARS {
                return Err(ContentError::FieldInvalid {
                    path: "encounter input spec.description".to_owned(),
                    detail: format!(
                        "description must be 1..={MAX_DESCRIPTION_CHARS} characters when present"
                    ),
                });
            }
            if text
                .chars()
                .any(|ch| !ch.is_ascii() || ch.is_ascii_control() || matches!(ch, '/' | '\\' | ':'))
            {
                return Err(ContentError::FieldInvalid {
                    path: "encounter input spec.description".to_owned(),
                    detail: "description must be printable ASCII without path separators"
                        .to_owned(),
                });
            }
            Some(text.to_owned())
        }
    };
    let reference = parse_reference_pin(
        require_field(object, "reference", "encounter input spec")?,
        "encounter input spec.reference",
    )?;
    let require_build_match = expect_bool(
        require_field(object, "require_build_match", "encounter input spec")?,
        "encounter input spec.require_build_match",
    )?;
    if !require_build_match {
        return Err(unsupported(
            "ENCOUNTER_BUILD_MATCH_REQUIRED",
            "normalize encounter content requires build-identical sources (require_build_match=true)",
        ));
    }

    let sources_array = expect_array(
        require_field(object, "sources", "encounter input spec")?,
        "encounter input spec.sources",
    )?;
    if sources_array.is_empty() || sources_array.len() > MAX_INPUT_SOURCES {
        return Err(ContentError::FieldInvalid {
            path: "encounter input spec.sources".to_owned(),
            detail: format!("must contain 1..={MAX_INPUT_SOURCES} declared sources"),
        });
    }
    let mut sources = Vec::with_capacity(sources_array.len());
    let mut seen_ids: BTreeMap<SourceId, ()> = BTreeMap::new();
    for (index, source_value) in sources_array.iter().enumerate() {
        let path = format!("encounter input spec.sources[{index}]");
        let spec = parse_encounter_source_spec(source_value, &path)?;
        if seen_ids.insert(spec.id.clone(), ()).is_some() {
            return Err(ContentError::Duplicate {
                kind: "source id",
                key: spec.id.to_string(),
            });
        }
        sources.push(spec);
    }
    for required_id in [
        SOURCE_MONSTER_CATALOG,
        SOURCE_TIMINGS,
        SOURCE_HEROES,
        SOURCE_KIT_DESCRIPTOR,
    ] {
        if !sources
            .iter()
            .any(|source| source.id.as_str() == required_id)
        {
            return Err(ContentError::MissingContent {
                detail: format!(
                    "encounter input spec.sources is missing required source {required_id:?}"
                ),
            });
        }
    }
    if sources.len() != MAX_INPUT_SOURCES {
        return Err(unsupported(
            "ENCOUNTER_SOURCE_SET_INVALID",
            "this slice requires exactly the four declared snapshot/kit sources",
        ));
    }

    let records_array = expect_array(
        require_field(object, "records", "encounter input spec")?,
        "encounter input spec.records",
    )?;
    if records_array.is_empty() || records_array.len() > MAX_INPUT_RECORDS {
        return Err(unsupported(
            "ENCOUNTER_RECORD_SET_INVALID",
            format!(
                "encounter input must declare exactly one record (found {})",
                records_array.len()
            ),
        ));
    }
    let record = parse_encounter_record_spec(
        &records_array[0],
        "encounter input spec.records[0]",
        &sources,
    )?;
    Ok(EncounterInput {
        reference,
        description,
        require_build_match,
        sources,
        record,
    })
}

fn parse_reference_pin(value: &Value, path: &str) -> Result<ReferencePin, ContentError> {
    let object = expect_object(value, path)?;
    check_keys(
        object,
        &["product", "build", "commit", "kit_id", "kit_sha256"],
        &["product", "build", "commit", "kit_id", "kit_sha256"],
        path,
    )?;
    let pinned = ReferencePin::pinned();
    pinned.validate_pinned()?;
    let mismatches = [
        (
            "product",
            expect_string(
                require_field(object, "product", path)?,
                &format!("{path}.product"),
            )?,
            pinned.product(),
        ),
        (
            "build",
            expect_string(
                require_field(object, "build", path)?,
                &format!("{path}.build"),
            )?,
            pinned.build(),
        ),
        (
            "commit",
            expect_string(
                require_field(object, "commit", path)?,
                &format!("{path}.commit"),
            )?,
            pinned.commit(),
        ),
        (
            "kit_id",
            expect_string(
                require_field(object, "kit_id", path)?,
                &format!("{path}.kit_id"),
            )?,
            pinned.kit_id(),
        ),
        (
            "kit_sha256",
            expect_string(
                require_field(object, "kit_sha256", path)?,
                &format!("{path}.kit_sha256"),
            )?,
            pinned.kit_sha256(),
        ),
    ];
    for (field, actual, expected) in mismatches {
        if actual != expected {
            return Err(ContentError::ProvenanceMismatch {
                detail: format!("{path}.{field} is {actual:?}, expected pinned {expected:?}"),
            });
        }
    }
    Ok(pinned)
}

fn parse_encounter_source_spec(
    value: &Value,
    path: &str,
) -> Result<EncounterSourceSpec, ContentError> {
    let object = expect_object(value, path)?;
    check_keys(
        object,
        &["id", "kind", "uri", "sha256", "bytes", "provenance_part"],
        &["id", "kind", "uri", "sha256", "bytes", "provenance_part"],
        path,
    )?;
    let id_raw = expect_string(require_field(object, "id", path)?, &format!("{path}.id"))?;
    let id = SourceId::parse(id_raw)?;
    let kind_raw = expect_string(
        require_field(object, "kind", path)?,
        &format!("{path}.kind"),
    )?;
    let kind = EncounterSourceKind::parse(kind_raw).ok_or_else(|| {
        ContentError::SourceKindUnsupported {
            kind: kind_raw.to_owned(),
        }
    })?;
    let uri_raw = expect_string(require_field(object, "uri", path)?, &format!("{path}.uri"))?;
    let uri = PortableRelativeUri::parse(uri_raw, &format!("{path}.uri"), &[".json"])?;
    let sha256 = Sha256Hex::parse_at(
        expect_string(
            require_field(object, "sha256", path)?,
            &format!("{path}.sha256"),
        )?,
        &format!("{path}.sha256"),
    )?;
    let bytes = expect_uint(
        require_field(object, "bytes", path)?,
        &format!("{path}.bytes"),
    )?;
    if bytes == 0 || bytes > MAX_SOURCE_BYTES as u64 {
        return Err(ContentError::FieldInvalid {
            path: format!("{path}.bytes"),
            detail: format!(
                "declared source bytes must be 1..={MAX_SOURCE_BYTES} (in-memory source limit)"
            ),
        });
    }
    let part = expect_string(
        require_field(object, "provenance_part", path)?,
        &format!("{path}.provenance_part"),
    )?;
    if part.is_empty()
        || part.len() > MAX_PROVENANCE_PART_CHARS
        || !part
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
    {
        return Err(ContentError::FieldInvalid {
            path: format!("{path}.provenance_part"),
            detail: "must be a short provenance part name (ASCII letters/digits/_/-)".to_owned(),
        });
    }
    let Some((expected_kind, expected_uri, expected_part)) = expected_source_contract(id.as_str())
    else {
        return Err(unsupported(
            "ENCOUNTER_UNEXPECTED_SOURCE",
            format!("{path}.id {id:?} is not a source of this opening slice"),
        ));
    };
    if kind != expected_kind || uri.as_str() != expected_uri || part != expected_part {
        return Err(unsupported(
            "ENCOUNTER_SOURCE_ROLE_INVALID",
            format!(
                "{path}: source {id:?} must be kind {} uri {expected_uri:?} provenance_part {expected_part:?}",
                expected_kind.as_str()
            ),
        ));
    }
    Ok(EncounterSourceSpec {
        id,
        kind,
        uri,
        sha256,
        bytes,
        provenance_part: part.to_owned(),
    })
}

fn parse_encounter_record_spec(
    value: &Value,
    path: &str,
    sources: &[EncounterSourceSpec],
) -> Result<EncounterRecordSpec, ContentError> {
    let object = expect_object(value, path)?;
    check_keys(
        object,
        &["id", "type", "extractor", "sources", "args"],
        &["id", "type", "extractor", "sources", "args"],
        path,
    )?;
    let id = RecordId::parse(expect_string(
        require_field(object, "id", path)?,
        &format!("{path}.id"),
    )?)?;
    if id.as_str() != ENCOUNTER_RECORD_ID {
        return Err(unsupported(
            "ENCOUNTER_RECORD_ID_UNSUPPORTED",
            format!("{path}.id must be {ENCOUNTER_RECORD_ID:?}"),
        ));
    }
    let record_type = expect_string(
        require_field(object, "type", path)?,
        &format!("{path}.type"),
    )?;
    if record_type != ENCOUNTER_RECORD_TYPE {
        return Err(ContentError::RecordTypeUnsupported {
            record_type: record_type.to_owned(),
        });
    }
    let extractor = expect_string(
        require_field(object, "extractor", path)?,
        &format!("{path}.extractor"),
    )?;
    if extractor != ENCOUNTER_EXTRACTOR {
        return Err(ContentError::ExtractorUnsupported {
            extractor: extractor.to_owned(),
        });
    }
    let refs_array = expect_array(
        require_field(object, "sources", path)?,
        &format!("{path}.sources"),
    )?;
    if refs_array.len() != MAX_INPUT_SOURCES {
        return Err(ContentError::RecordSourcesInvalid {
            record_id: id.to_string(),
            detail: "must reference exactly the four declared opening-slice sources".to_owned(),
        });
    }
    let mut refs = Vec::with_capacity(refs_array.len());
    let mut seen_refs = BTreeMap::new();
    for (index, ref_value) in refs_array.iter().enumerate() {
        let source_id = SourceId::parse(expect_string(
            ref_value,
            &format!("{path}.sources[{index}]"),
        )?)?;
        if seen_refs.insert(source_id.clone(), ()).is_some() {
            return Err(ContentError::RecordSourcesInvalid {
                record_id: id.to_string(),
                detail: format!("lists source {source_id} twice"),
            });
        }
        if !sources.iter().any(|source| source.id == source_id) {
            return Err(ContentError::RecordSourceMissing {
                record_id: id.to_string(),
                source_id: source_id.to_string(),
            });
        }
        refs.push(source_id);
    }
    refs.sort_by(|a, b| compare_utf16(a.as_str(), b.as_str()));
    let expected_refs = [
        SOURCE_KIT_DESCRIPTOR,
        SOURCE_HEROES,
        SOURCE_MONSTER_CATALOG,
        SOURCE_TIMINGS,
    ];
    let actual_refs: Vec<&str> = refs.iter().map(SourceId::as_str).collect();
    let expected_refs: Vec<&str> = expected_refs.to_vec();
    if actual_refs != expected_refs {
        return Err(ContentError::RecordSourcesInvalid {
            record_id: id.to_string(),
            detail: format!(
                "must reference exactly {expected_refs:?} as source_refs, got {actual_refs:?}"
            ),
        });
    }

    let args = expect_object(
        require_field(object, "args", path)?,
        &format!("{path}.args"),
    )?;
    check_keys(
        args,
        &["class_id", "monster_keys", "scope"],
        &["class_id", "monster_keys", "scope"],
        &format!("{path}.args"),
    )?;
    let class_raw = expect_string(
        require_field(args, "class_id", &format!("{path}.args"))?,
        &format!("{path}.args.class_id"),
    )?;
    let class_id = ClassId::parse(class_raw)?;
    if class_id.as_str() != ENCOUNTER_CLASS_ID {
        return Err(unsupported(
            "ENCOUNTER_CLASS_UNSUPPORTED",
            format!("{path}.args.class_id {class_id:?} is outside the Sorceress opening scope"),
        ));
    }
    let scope = expect_string(
        require_field(args, "scope", &format!("{path}.args"))?,
        &format!("{path}.args.scope"),
    )?;
    if scope != ENCOUNTER_SCOPE {
        return Err(unsupported(
            "ENCOUNTER_SCOPE_UNSUPPORTED",
            format!(
                "{path}.args.scope {scope:?} is outside the explicit Normal Act I level 1 scope"
            ),
        ));
    }
    let keys_array = expect_array(
        require_field(args, "monster_keys", &format!("{path}.args"))?,
        &format!("{path}.args.monster_keys"),
    )?;
    let mut monster_keys = Vec::with_capacity(keys_array.len());
    for (index, key_value) in keys_array.iter().enumerate() {
        let key = expect_string(key_value, &format!("{path}.args.monster_keys[{index}]"))?;
        if key != MONSTER_FALLEN1 && key != MONSTER_ZOMBIE1 {
            return Err(unsupported(
                "ENCOUNTER_UNSUPPORTED_ACTOR",
                format!(
                    "{path}.args.monster_keys[{index}] {key:?} is not one of the ordinary opening actors (fallen1, zombie1); boss/spell rows are out of scope"
                ),
            ));
        }
        monster_keys.push(key.to_owned());
    }
    if monster_keys.len() != 2
        || monster_keys.iter().map(String::as_str).collect::<Vec<_>>()
            != vec![MONSTER_FALLEN1, MONSTER_ZOMBIE1]
    {
        return Err(unsupported(
            "ENCOUNTER_ACTOR_SET_INVALID",
            format!(
                "{path}.args.monster_keys must be exactly [{MONSTER_FALLEN1:?}, {MONSTER_ZOMBIE1:?}]"
            ),
        ));
    }
    Ok(EncounterRecordSpec {
        id,
        record_type: record_type.to_owned(),
        extractor: extractor.to_owned(),
        source_refs: refs,
        class_id,
        monster_keys,
        scope: scope.to_owned(),
    })
}

// ---------------------------------------------------------------------------
// Provider and verified sources
// ---------------------------------------------------------------------------

/// Host-provided raw byte reader for declared encounter sources.
pub trait EncounterInputProvider {
    fn read_encounter_source(
        &self,
        source: &EncounterSourceSpec,
    ) -> Result<InputBytes, ContentError>;
}

/// In-memory provider for tests and WASM-style hosts.
#[derive(Default)]
pub struct MemoryEncounterProvider {
    entries: BTreeMap<(EncounterSourceKind, String), InputBytes>,
    reads: Cell<usize>,
}

impl MemoryEncounterProvider {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(
        &mut self,
        kind: EncounterSourceKind,
        uri: &str,
        bytes: impl Into<InputBytes>,
    ) -> &mut Self {
        self.entries.insert((kind, uri.to_owned()), bytes.into());
        self
    }

    pub fn insert_reference_json(&mut self, uri: &str, bytes: impl Into<InputBytes>) -> &mut Self {
        self.insert(EncounterSourceKind::ReferenceJson, uri, bytes)
    }

    pub fn insert_kit_descriptor(&mut self, uri: &str, bytes: impl Into<InputBytes>) -> &mut Self {
        self.insert(EncounterSourceKind::KitDescriptor, uri, bytes)
    }

    pub fn read_count(&self) -> usize {
        self.reads.get()
    }
}

impl EncounterInputProvider for MemoryEncounterProvider {
    fn read_encounter_source(
        &self,
        source: &EncounterSourceSpec,
    ) -> Result<InputBytes, ContentError> {
        let key = (source.kind(), source.uri().as_str().to_owned());
        match self.entries.get(&key) {
            Some(bytes) => {
                self.reads.set(self.reads.get() + 1);
                Ok(bytes.clone())
            }
            None => Err(unsupported(
                "SOURCE_NOT_FOUND",
                format!(
                    "source {} does not exist in the provided input map: {}",
                    source.id(),
                    source.uri()
                ),
            )),
        }
    }
}

/// Verified source metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncounterSource {
    id: SourceId,
    kind: EncounterSourceKind,
    uri: PortableRelativeUri,
    sha256: Sha256Hex,
    bytes: u64,
    provenance_part: String,
}

impl EncounterSource {
    fn from_verified_spec(
        spec: &EncounterSourceSpec,
        actual_bytes: &[u8],
    ) -> Result<Self, ContentError> {
        if actual_bytes.len() as u64 != spec.bytes {
            return Err(unsupported(
                "SOURCE_SIZE_MISMATCH",
                format!(
                    "source {} ({}): expected {} bytes, read {}",
                    spec.id,
                    spec.uri,
                    spec.bytes,
                    actual_bytes.len()
                ),
            ));
        }
        let actual_hash = sha256_hex(actual_bytes);
        if actual_hash != spec.sha256.as_str() {
            return Err(unsupported(
                "SOURCE_HASH_MISMATCH",
                format!(
                    "source {} ({}): expected sha256 {}, computed {}",
                    spec.id, spec.uri, spec.sha256, actual_hash
                ),
            ));
        }
        Ok(Self {
            id: spec.id.clone(),
            kind: spec.kind,
            uri: spec.uri.clone(),
            sha256: spec.sha256.clone(),
            bytes: spec.bytes,
            provenance_part: spec.provenance_part.clone(),
        })
    }

    pub fn id(&self) -> &SourceId {
        &self.id
    }

    pub fn kind(&self) -> EncounterSourceKind {
        self.kind
    }

    pub fn uri(&self) -> &PortableRelativeUri {
        &self.uri
    }

    pub fn sha256(&self) -> &Sha256Hex {
        &self.sha256
    }

    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    pub fn provenance_part(&self) -> &str {
        &self.provenance_part
    }

    pub fn verify_bytes(&self, actual_bytes: &[u8]) -> Result<(), ContentError> {
        if actual_bytes.len() as u64 != self.bytes {
            return Err(unsupported(
                "SOURCE_SIZE_MISMATCH",
                format!(
                    "source {}: expected {} bytes, read {}",
                    self.id,
                    self.bytes,
                    actual_bytes.len()
                ),
            ));
        }
        let actual_hash = sha256_hex(actual_bytes);
        if actual_hash != self.sha256.as_str() {
            return Err(unsupported(
                "SOURCE_HASH_MISMATCH",
                format!(
                    "source {}: expected sha256 {}, computed {}",
                    self.id, self.sha256, actual_hash
                ),
            ));
        }
        Ok(())
    }

    fn validate(&self, path: &str) -> Result<(), ContentError> {
        let Some((kind, uri, part)) = expected_source_contract(self.id.as_str()) else {
            return Err(unsupported(
                "ENCOUNTER_UNEXPECTED_SOURCE",
                format!(
                    "{path}.id {:?} is not a source of this opening slice",
                    self.id.as_str()
                ),
            ));
        };
        if self.kind != kind || self.uri.as_str() != uri || self.provenance_part != part {
            return Err(unsupported(
                "ENCOUNTER_SOURCE_ROLE_INVALID",
                format!(
                    "{path}: source {:?} metadata does not match its pinned role",
                    self.id.as_str()
                ),
            ));
        }
        PortableRelativeUri::parse(self.uri.as_str(), &format!("{path}.uri"), &[".json"])?;
        Sha256Hex::parse_at(self.sha256.as_str(), &format!("{path}.sha256"))?;
        if self.bytes == 0 || self.bytes > MAX_SOURCE_BYTES as u64 {
            return Err(ContentError::FieldInvalid {
                path: format!("{path}.bytes"),
                detail: format!("bytes must be 1..={MAX_SOURCE_BYTES}"),
            });
        }
        Ok(())
    }

    fn to_json_value(&self) -> Value {
        let mut object = Map::new();
        object.insert("id".to_owned(), Value::String(self.id.to_string()));
        object.insert(
            "kind".to_owned(),
            Value::String(self.kind.as_str().to_owned()),
        );
        object.insert(
            "uri".to_owned(),
            Value::String(self.uri.as_str().to_owned()),
        );
        object.insert("sha256".to_owned(), Value::String(self.sha256.to_string()));
        object.insert("bytes".to_owned(), Value::from(self.bytes));
        object.insert(
            "provenance_part".to_owned(),
            Value::String(self.provenance_part.clone()),
        );
        Value::Object(object)
    }

    fn hash_json_value(&self) -> Value {
        let mut object = Map::new();
        object.insert("id".to_owned(), Value::String(self.id.to_string()));
        object.insert(
            "kind".to_owned(),
            Value::String(self.kind.as_str().to_owned()),
        );
        object.insert("sha256".to_owned(), Value::String(self.sha256.to_string()));
        object.insert("bytes".to_owned(), Value::from(self.bytes));
        object.insert(
            "provenance_part".to_owned(),
            Value::String(self.provenance_part.clone()),
        );
        Value::Object(object)
    }

    fn from_json_value(value: &Value, path: &str) -> Result<Self, ContentError> {
        let object = expect_object(value, path)?;
        check_keys(
            object,
            &["id", "kind", "uri", "sha256", "bytes", "provenance_part"],
            &["id", "kind", "uri", "sha256", "bytes", "provenance_part"],
            path,
        )?;
        let id = SourceId::parse(expect_string(
            require_field(object, "id", path)?,
            &format!("{path}.id"),
        )?)?;
        let kind_raw = expect_string(
            require_field(object, "kind", path)?,
            &format!("{path}.kind"),
        )?;
        let kind = EncounterSourceKind::parse(kind_raw).ok_or_else(|| {
            ContentError::SourceKindUnsupported {
                kind: kind_raw.to_owned(),
            }
        })?;
        let uri = PortableRelativeUri::parse(
            expect_string(require_field(object, "uri", path)?, &format!("{path}.uri"))?,
            &format!("{path}.uri"),
            &[".json"],
        )?;
        let sha256 = Sha256Hex::parse_at(
            expect_string(
                require_field(object, "sha256", path)?,
                &format!("{path}.sha256"),
            )?,
            &format!("{path}.sha256"),
        )?;
        let bytes = expect_uint(
            require_field(object, "bytes", path)?,
            &format!("{path}.bytes"),
        )?;
        let provenance_part = expect_string(
            require_field(object, "provenance_part", path)?,
            &format!("{path}.provenance_part"),
        )?
        .to_owned();
        let source = Self {
            id,
            kind,
            uri,
            sha256,
            bytes,
            provenance_part,
        };
        source.validate(path)?;
        Ok(source)
    }
}

// ---------------------------------------------------------------------------
// Typed encounter record data
// ---------------------------------------------------------------------------

/// Animation mode names extracted from monster timing looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TimingMode {
    Nu,
    Wl,
    Rn,
    A1,
    A2,
    Gh,
    Dt,
}

impl TimingMode {
    pub const CORE: [TimingMode; 7] = [
        TimingMode::Nu,
        TimingMode::Wl,
        TimingMode::Rn,
        TimingMode::A1,
        TimingMode::A2,
        TimingMode::Gh,
        TimingMode::Dt,
    ];

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "NU" => Some(Self::Nu),
            "WL" => Some(Self::Wl),
            "RN" => Some(Self::Rn),
            "A1" => Some(Self::A1),
            "A2" => Some(Self::A2),
            "GH" => Some(Self::Gh),
            "DT" => Some(Self::Dt),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Nu => "NU",
            Self::Wl => "WL",
            Self::Rn => "RN",
            Self::A1 => "A1",
            Self::A2 => "A2",
            Self::Gh => "GH",
            Self::Dt => "DT",
        }
    }

    fn is_attack(&self) -> bool {
        matches!(self, Self::A1 | Self::A2)
    }
}

fn is_known_extra_timing_mode(mode: &str) -> bool {
    matches!(mode, "S1" | "S2" | "DD")
}

/// One timing event frame/count pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TimingEvent {
    pub frame: u32,
    pub count: u32,
}

/// One animation mode's timing metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModeTiming {
    pub frames_per_direction: u32,
    pub fps: ExactRational,
    pub events: Vec<TimingEvent>,
}

impl ModeTiming {
    fn validate(&self, mode: TimingMode, path: &str) -> Result<(), ContentError> {
        if self.frames_per_direction == 0 || self.frames_per_direction > MAX_FRAMES_PER_DIRECTION {
            return Err(ContentError::FieldInvalid {
                path: format!("{path}.frames_per_direction"),
                detail: format!("must be 1..={MAX_FRAMES_PER_DIRECTION}"),
            });
        }
        if !self.fps.is_positive() {
            return Err(ContentError::FieldInvalid {
                path: format!("{path}.fps"),
                detail: "fps must be positive".to_owned(),
            });
        }
        let mut previous = None;
        for (index, event) in self.events.iter().enumerate() {
            if event.frame >= self.frames_per_direction {
                return Err(ContentError::FieldInvalid {
                    path: format!("{path}.events[{index}].frame"),
                    detail: "event frame must be below frames_per_direction".to_owned(),
                });
            }
            if event.count == 0 || event.count > MAX_EVENT_COUNT {
                return Err(ContentError::FieldInvalid {
                    path: format!("{path}.events[{index}].count"),
                    detail: format!("event count must be 1..={MAX_EVENT_COUNT}"),
                });
            }
            if let Some(prev) = previous
                && prev >= event.frame
            {
                return Err(ContentError::FieldInvalid {
                    path: format!("{path}.events"),
                    detail: "events must be strictly sorted by frame without duplicates".to_owned(),
                });
            }
            previous = Some(event.frame);
        }
        if mode.is_attack() {
            if self.events.len() != 1 {
                return Err(unsupported(
                    "ENCOUNTER_TIMING_EVENT_INVALID",
                    format!(
                        "{path}: attack mode {} must declare exactly one event frame",
                        mode.as_str()
                    ),
                ));
            }
        } else if !self.events.is_empty() {
            return Err(unsupported(
                "ENCOUNTER_UNEXPECTED_TIMING_EVENTS",
                format!(
                    "{path}: non-attack mode {} must not declare events",
                    mode.as_str()
                ),
            ));
        }
        Ok(())
    }

    fn to_json_value(&self) -> Value {
        let mut object = Map::new();
        object.insert(
            "frames_per_direction".to_owned(),
            Value::from(self.frames_per_direction),
        );
        object.insert("fps".to_owned(), self.fps.to_json_value());
        object.insert(
            "events".to_owned(),
            Value::Array(
                self.events
                    .iter()
                    .map(|event| {
                        let mut item = Map::new();
                        item.insert("frame".to_owned(), Value::from(event.frame));
                        item.insert("count".to_owned(), Value::from(event.count));
                        Value::Object(item)
                    })
                    .collect(),
            ),
        );
        Value::Object(object)
    }

    fn from_json_value(value: &Value, path: &str) -> Result<Self, ContentError> {
        let object = expect_object(value, path)?;
        check_keys(
            object,
            &["frames_per_direction", "fps", "events"],
            &["frames_per_direction", "fps", "events"],
            path,
        )?;
        let frames_per_direction = expect_u32(
            require_field(object, "frames_per_direction", path)?,
            &format!("{path}.frames_per_direction"),
        )?;
        let fps = ExactRational::parse_json_string(
            require_field(object, "fps", path)?,
            &format!("{path}.fps"),
        )?;
        let events_array = expect_array(
            require_field(object, "events", path)?,
            &format!("{path}.events"),
        )?;
        if events_array.len() > MAX_EVENTS_PER_MODE {
            return Err(ContentError::FieldInvalid {
                path: format!("{path}.events"),
                detail: format!("must contain at most {MAX_EVENTS_PER_MODE} events"),
            });
        }
        let mut events = Vec::with_capacity(events_array.len());
        for (index, event_value) in events_array.iter().enumerate() {
            let event_path = format!("{path}.events[{index}]");
            let event_object = expect_object(event_value, &event_path)?;
            check_keys(
                event_object,
                &["frame", "count"],
                &["frame", "count"],
                &event_path,
            )?;
            events.push(TimingEvent {
                frame: expect_u32(
                    require_field(event_object, "frame", &event_path)?,
                    &format!("{event_path}.frame"),
                )?,
                count: expect_u32(
                    require_field(event_object, "count", &event_path)?,
                    &format!("{event_path}.count"),
                )?,
            });
        }
        Ok(Self {
            frames_per_direction,
            fps,
            events,
        })
    }
}

/// Timings for the core monster animation modes. `rn` is explicitly `None`
/// with `unavailable_modes = ["RN"]` when the snapshot has no RN timing row
/// (fallen1); no speed/animation value is guessed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonsterTimings {
    pub nu: Option<ModeTiming>,
    pub wl: Option<ModeTiming>,
    pub rn: Option<ModeTiming>,
    pub a1: Option<ModeTiming>,
    pub a2: Option<ModeTiming>,
    pub gh: Option<ModeTiming>,
    pub dt: Option<ModeTiming>,
    pub unavailable_modes: Vec<String>,
}

impl MonsterTimings {
    fn validate(&self, path: &str) -> Result<(), ContentError> {
        for (mode, timing) in [
            (TimingMode::Nu, &self.nu),
            (TimingMode::Wl, &self.wl),
            (TimingMode::A1, &self.a1),
            (TimingMode::A2, &self.a2),
            (TimingMode::Gh, &self.gh),
            (TimingMode::Dt, &self.dt),
        ] {
            let Some(timing) = timing else {
                return Err(ContentError::MissingContent {
                    detail: format!("{path}.{} is required", mode.as_str().to_lowercase()),
                });
            };
            timing.validate(mode, &format!("{path}.{}", mode.as_str().to_lowercase()))?;
        }
        if let Some(timing) = &self.rn {
            timing.validate(TimingMode::Rn, &format!("{path}.rn"))?;
        }
        let expected_unavailable = if self.rn.is_none() {
            vec!["RN".to_owned()]
        } else {
            Vec::new()
        };
        if self.unavailable_modes != expected_unavailable {
            return Err(ContentError::FieldInvalid {
                path: format!("{path}.unavailable_modes"),
                detail: format!(
                    "must be {expected_unavailable:?} exactly matching missing core modes"
                ),
            });
        }
        Ok(())
    }

    fn to_json_value(&self) -> Value {
        let mut object = Map::new();
        object.insert(
            "nu".to_owned(),
            self.nu
                .as_ref()
                .map_or(Value::Null, ModeTiming::to_json_value),
        );
        object.insert(
            "wl".to_owned(),
            self.wl
                .as_ref()
                .map_or(Value::Null, ModeTiming::to_json_value),
        );
        object.insert(
            "rn".to_owned(),
            self.rn
                .as_ref()
                .map_or(Value::Null, ModeTiming::to_json_value),
        );
        object.insert(
            "a1".to_owned(),
            self.a1
                .as_ref()
                .map_or(Value::Null, ModeTiming::to_json_value),
        );
        object.insert(
            "a2".to_owned(),
            self.a2
                .as_ref()
                .map_or(Value::Null, ModeTiming::to_json_value),
        );
        object.insert(
            "gh".to_owned(),
            self.gh
                .as_ref()
                .map_or(Value::Null, ModeTiming::to_json_value),
        );
        object.insert(
            "dt".to_owned(),
            self.dt
                .as_ref()
                .map_or(Value::Null, ModeTiming::to_json_value),
        );
        object.insert(
            "unavailable_modes".to_owned(),
            Value::Array(
                self.unavailable_modes
                    .iter()
                    .map(|mode| Value::String(mode.clone()))
                    .collect(),
            ),
        );
        Value::Object(object)
    }

    fn from_json_value(value: &Value, path: &str) -> Result<Self, ContentError> {
        let object = expect_object(value, path)?;
        check_keys(
            object,
            &[
                "nu",
                "wl",
                "rn",
                "a1",
                "a2",
                "gh",
                "dt",
                "unavailable_modes",
            ],
            &[
                "nu",
                "wl",
                "rn",
                "a1",
                "a2",
                "gh",
                "dt",
                "unavailable_modes",
            ],
            path,
        )?;
        let parse_optional = |key: &str| -> Result<Option<ModeTiming>, ContentError> {
            let field = require_field(object, key, path)?;
            if field.is_null() {
                return Ok(None);
            }
            ModeTiming::from_json_value(field, &format!("{path}.{key}")).map(Some)
        };
        let unavailable_array = expect_array(
            require_field(object, "unavailable_modes", path)?,
            &format!("{path}.unavailable_modes"),
        )?;
        if unavailable_array.len() > TimingMode::CORE.len() {
            return Err(ContentError::FieldInvalid {
                path: format!("{path}.unavailable_modes"),
                detail: "too many unavailable modes".to_owned(),
            });
        }
        let mut unavailable_modes = Vec::with_capacity(unavailable_array.len());
        for (index, item) in unavailable_array.iter().enumerate() {
            let raw = expect_string(item, &format!("{path}.unavailable_modes[{index}]"))?;
            if TimingMode::parse(raw).is_none() {
                return Err(ContentError::FieldInvalid {
                    path: format!("{path}.unavailable_modes[{index}]"),
                    detail: format!("{raw:?} is not a core monster timing mode"),
                });
            }
            unavailable_modes.push(raw.to_owned());
        }
        let timings = Self {
            nu: parse_optional("nu")?,
            wl: parse_optional("wl")?,
            rn: parse_optional("rn")?,
            a1: parse_optional("a1")?,
            a2: parse_optional("a2")?,
            gh: parse_optional("gh")?,
            dt: parse_optional("dt")?,
            unavailable_modes,
        };
        timings.validate(path)?;
        Ok(timings)
    }
}

/// Raw damage range pair (Normal difficulty).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DamageRaw {
    pub a1: [u32; 2],
    pub a2: [u32; 2],
}

/// Derived exact damage in survivor-scaled units.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DamageUnits {
    pub a1: ExactRational,
    pub a2: ExactRational,
}

/// One ordinary opening monster row with raw and derived numbers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonsterOpeningRow {
    pub logical_key: String,
    pub ai_name: String,
    pub level_normal: u32,
    pub hp_raw: [u32; 2],
    pub life: u32,
    /// Exact `max(8, size * 5.5)` radius, preserved as a rational (no round).
    pub radius: ExactRational,
    pub size: u32,
    /// `flags` contains `stationary`; pinned `still ? 0` speed rule applies.
    pub stationary: bool,
    pub exp_raw: u32,
    pub xp: u32,
    pub cold_effect_percent: i32,
    pub poison_resist_percent: u32,
    pub aip: [u32; MAX_AIP_ENTRIES],
    /// One-based `monstats` aip parameter index (`MELEE_ODDS` value), or
    /// `None` when the AI has no `MELEE_ODDS` entry (default 100%).
    pub melee_aip_index: Option<u32>,
    pub melee_chance_percent: u32,
    pub speed_raw: [u32; 2],
    pub walk_speed: u32,
    pub chase_speed: u32,
    pub damage_raw: DamageRaw,
    pub damage_units: DamageUnits,
    pub raw_group: [u32; 2],
    pub group: [u32; 2],
    pub party: [u32; 2],
    pub group_lone_override: bool,
    pub timings: MonsterTimings,
}

impl MonsterOpeningRow {
    fn validate(&self, path: &str) -> Result<(), ContentError> {
        let (expected_ai, expected_index) = match self.logical_key.as_str() {
            MONSTER_FALLEN1 => ("Fallen", Some(FALLEN_MELEE_AIP_INDEX)),
            MONSTER_ZOMBIE1 => ("Zombie", ZOMBIE_MELEE_AIP_INDEX),
            other => {
                return Err(unsupported(
                    "ENCOUNTER_UNSUPPORTED_ACTOR",
                    format!("{path}: unexpected monster key {other:?}"),
                ));
            }
        };
        if self.ai_name != expected_ai {
            return Err(ContentError::FieldInvalid {
                path: format!("{path}.ai_name"),
                detail: format!("must be {expected_ai:?} for {}", self.logical_key),
            });
        }
        if self.level_normal != 1 {
            return Err(ContentError::FieldInvalid {
                path: format!("{path}.level_normal"),
                detail: "Normal Act I opening actors must be level 1".to_owned(),
            });
        }
        if self.hp_raw[0] == 0 || self.hp_raw[1] > MAX_RAW_STAT || self.hp_raw[0] > self.hp_raw[1] {
            return Err(ContentError::FieldInvalid {
                path: format!("{path}.hp_raw"),
                detail: "must satisfy 1 <= min <= max <= raw stat limit".to_owned(),
            });
        }
        let expected_life = derive_life(self.hp_raw)?;
        if self.life != expected_life {
            return Err(ContentError::FieldInvalid {
                path: format!("{path}.life"),
                detail: format!("expected derived life {expected_life}, got {}", self.life),
            });
        }
        if self.size == 0 || self.size > MAX_SIZE {
            return Err(ContentError::FieldInvalid {
                path: format!("{path}.size"),
                detail: format!("size must be 1..={MAX_SIZE}"),
            });
        }
        let expected_radius = derive_radius(self.size)?;
        if self.radius != expected_radius {
            return Err(ContentError::FieldInvalid {
                path: format!("{path}.radius"),
                detail: format!(
                    "expected derived radius {expected_radius}, got {}",
                    self.radius
                ),
            });
        }
        if self.exp_raw == 0 {
            return Err(ContentError::FieldInvalid {
                path: format!("{path}.exp_raw"),
                detail: "exp_raw must be positive".to_owned(),
            });
        }
        let expected_xp = derive_xp(self.exp_raw)?;
        if self.xp != expected_xp {
            return Err(ContentError::FieldInvalid {
                path: format!("{path}.xp"),
                detail: format!("expected derived xp {expected_xp}, got {}", self.xp),
            });
        }
        if !(-100..=0).contains(&self.cold_effect_percent) {
            return Err(ContentError::FieldInvalid {
                path: format!("{path}.cold_effect_percent"),
                detail: "cold effect percent must be -100..=0".to_owned(),
            });
        }
        if self.poison_resist_percent > 100 {
            return Err(ContentError::FieldInvalid {
                path: format!("{path}.poison_resist_percent"),
                detail: "resistance percent must be 0..=100".to_owned(),
            });
        }
        if self.aip.iter().any(|value| *value > 100) {
            return Err(ContentError::FieldInvalid {
                path: format!("{path}.aip"),
                detail: "aip entries must be 0..=100".to_owned(),
            });
        }
        if self.melee_aip_index != expected_index {
            return Err(ContentError::FieldInvalid {
                path: format!("{path}.melee_aip_index"),
                detail: format!("expected {expected_index:?}"),
            });
        }
        let expected_melee = match expected_index {
            // `melee_aip_index` is the one-based monstats aip parameter
            // number, so the JSON `aip` array element is `index - 1`.
            Some(index) => self.aip[(index - 1) as usize].min(100),
            None => 100,
        };
        if self.melee_chance_percent != expected_melee {
            return Err(ContentError::FieldInvalid {
                path: format!("{path}.melee_chance_percent"),
                detail: format!("expected derived melee chance {expected_melee}"),
            });
        }
        if self.speed_raw[0] > MAX_SPEED_VELOCITY || self.speed_raw[1] > MAX_SPEED_VELOCITY {
            return Err(ContentError::FieldInvalid {
                path: format!("{path}.speed_raw"),
                detail: "speed velocities exceed bound".to_owned(),
            });
        }
        let expected_walk = derive_walk_speed(self.stationary, self.speed_raw[0])?;
        if self.walk_speed != expected_walk {
            return Err(ContentError::FieldInvalid {
                path: format!("{path}.walk_speed"),
                detail: format!("expected derived walk speed {expected_walk}"),
            });
        }
        let expected_chase =
            derive_chase_speed(self.stationary, self.speed_raw[0], self.speed_raw[1])?;
        if self.chase_speed != expected_chase {
            return Err(ContentError::FieldInvalid {
                path: format!("{path}.chase_speed"),
                detail: format!("expected derived chase speed {expected_chase}"),
            });
        }
        if self.damage_raw.a1[0] == 0
            || self.damage_raw.a1[1] > MAX_RAW_STAT
            || self.damage_raw.a1[0] > self.damage_raw.a1[1]
            || self.damage_raw.a2[0] == 0
            || self.damage_raw.a2[1] > MAX_RAW_STAT
            || self.damage_raw.a2[0] > self.damage_raw.a2[1]
        {
            return Err(ContentError::FieldInvalid {
                path: format!("{path}.damage_raw"),
                detail: "damage ranges must satisfy 1 <= min <= max <= raw stat limit".to_owned(),
            });
        }
        let expected_damage_a1 = derive_damage_units(self.damage_raw.a1)?;
        let expected_damage_a2 = derive_damage_units(self.damage_raw.a2)?;
        if self.damage_units.a1 != expected_damage_a1 || self.damage_units.a2 != expected_damage_a2
        {
            return Err(ContentError::FieldInvalid {
                path: format!("{path}.damage_units"),
                detail: "damage units must equal exact 3*average(raw range)".to_owned(),
            });
        }
        for (label, pair) in [
            ("raw_group", self.raw_group),
            ("group", self.group),
            ("party", self.party),
        ] {
            if pair[0] > MAX_GROUP_VALUE || pair[1] > MAX_GROUP_VALUE || pair[0] > pair[1] {
                return Err(ContentError::FieldInvalid {
                    path: format!("{path}.{label}"),
                    detail: format!("must satisfy 0 <= min <= max <= {MAX_GROUP_VALUE}"),
                });
            }
        }
        let lone = self.logical_key == MONSTER_FALLEN1;
        if self.group_lone_override != lone {
            return Err(ContentError::FieldInvalid {
                path: format!("{path}.group_lone_override"),
                detail: "group lone override must be true only for fallen1".to_owned(),
            });
        }
        let expected_group = if lone {
            [1, 1]
        } else if self.raw_group[1] != 0 {
            self.raw_group
        } else {
            [1, 1]
        };
        if self.group != expected_group {
            return Err(ContentError::FieldInvalid {
                path: format!("{path}.group"),
                detail: format!("expected derived group {expected_group:?}"),
            });
        }
        self.timings.validate(&format!("{path}.timings"))?;
        Ok(())
    }

    fn to_json_value(&self) -> Value {
        let mut object = Map::new();
        object.insert(
            "logical_key".to_owned(),
            Value::String(self.logical_key.clone()),
        );
        object.insert("ai_name".to_owned(), Value::String(self.ai_name.clone()));
        object.insert("level_normal".to_owned(), Value::from(self.level_normal));
        object.insert("hp_raw".to_owned(), pair_value(self.hp_raw));
        object.insert("life".to_owned(), Value::from(self.life));
        object.insert("radius".to_owned(), self.radius.to_json_value());
        object.insert("size".to_owned(), Value::from(self.size));
        object.insert("stationary".to_owned(), Value::Bool(self.stationary));
        object.insert("exp_raw".to_owned(), Value::from(self.exp_raw));
        object.insert("xp".to_owned(), Value::from(self.xp));
        object.insert(
            "cold_effect_percent".to_owned(),
            Value::from(self.cold_effect_percent),
        );
        object.insert(
            "poison_resist_percent".to_owned(),
            Value::from(self.poison_resist_percent),
        );
        object.insert("aip".to_owned(), aip_value(self.aip));
        object.insert(
            "melee_aip_index".to_owned(),
            self.melee_aip_index.map_or(Value::Null, Value::from),
        );
        object.insert(
            "melee_chance_percent".to_owned(),
            Value::from(self.melee_chance_percent),
        );
        object.insert("speed_raw".to_owned(), pair_value(self.speed_raw));
        object.insert("walk_speed".to_owned(), Value::from(self.walk_speed));
        object.insert("chase_speed".to_owned(), Value::from(self.chase_speed));
        let mut damage_raw = Map::new();
        damage_raw.insert("a1".to_owned(), pair_value(self.damage_raw.a1));
        damage_raw.insert("a2".to_owned(), pair_value(self.damage_raw.a2));
        object.insert("damage_raw".to_owned(), Value::Object(damage_raw));
        let mut damage_units = Map::new();
        damage_units.insert("a1".to_owned(), self.damage_units.a1.to_json_value());
        damage_units.insert("a2".to_owned(), self.damage_units.a2.to_json_value());
        object.insert("damage_units".to_owned(), Value::Object(damage_units));
        object.insert("raw_group".to_owned(), pair_value(self.raw_group));
        object.insert("group".to_owned(), pair_value(self.group));
        object.insert("party".to_owned(), pair_value(self.party));
        object.insert(
            "group_lone_override".to_owned(),
            Value::Bool(self.group_lone_override),
        );
        object.insert("timings".to_owned(), self.timings.to_json_value());
        Value::Object(object)
    }

    fn from_json_value(value: &Value, path: &str) -> Result<Self, ContentError> {
        let object = expect_object(value, path)?;
        check_keys(
            object,
            &[
                "logical_key",
                "ai_name",
                "level_normal",
                "hp_raw",
                "life",
                "radius",
                "size",
                "stationary",
                "exp_raw",
                "xp",
                "cold_effect_percent",
                "poison_resist_percent",
                "aip",
                "melee_aip_index",
                "melee_chance_percent",
                "speed_raw",
                "walk_speed",
                "chase_speed",
                "damage_raw",
                "damage_units",
                "raw_group",
                "group",
                "party",
                "group_lone_override",
                "timings",
            ],
            &[
                "logical_key",
                "ai_name",
                "level_normal",
                "hp_raw",
                "life",
                "radius",
                "size",
                "stationary",
                "exp_raw",
                "xp",
                "cold_effect_percent",
                "poison_resist_percent",
                "aip",
                "melee_aip_index",
                "melee_chance_percent",
                "speed_raw",
                "walk_speed",
                "chase_speed",
                "damage_raw",
                "damage_units",
                "raw_group",
                "group",
                "party",
                "group_lone_override",
                "timings",
            ],
            path,
        )?;
        let melee_index_value = require_field(object, "melee_aip_index", path)?;
        let melee_aip_index = if melee_index_value.is_null() {
            None
        } else {
            Some(expect_u32(
                melee_index_value,
                &format!("{path}.melee_aip_index"),
            )?)
        };
        let damage_raw_object = expect_object(
            require_field(object, "damage_raw", path)?,
            &format!("{path}.damage_raw"),
        )?;
        check_keys(
            damage_raw_object,
            &["a1", "a2"],
            &["a1", "a2"],
            &format!("{path}.damage_raw"),
        )?;
        let damage_units_object = expect_object(
            require_field(object, "damage_units", path)?,
            &format!("{path}.damage_units"),
        )?;
        check_keys(
            damage_units_object,
            &["a1", "a2"],
            &["a1", "a2"],
            &format!("{path}.damage_units"),
        )?;
        let row = Self {
            logical_key: expect_string(
                require_field(object, "logical_key", path)?,
                &format!("{path}.logical_key"),
            )?
            .to_owned(),
            ai_name: expect_string(
                require_field(object, "ai_name", path)?,
                &format!("{path}.ai_name"),
            )?
            .to_owned(),
            level_normal: expect_u32(
                require_field(object, "level_normal", path)?,
                &format!("{path}.level_normal"),
            )?,
            hp_raw: parse_u32_pair(
                require_field(object, "hp_raw", path)?,
                &format!("{path}.hp_raw"),
            )?,
            life: expect_u32(
                require_field(object, "life", path)?,
                &format!("{path}.life"),
            )?,
            radius: ExactRational::parse_json_string(
                require_field(object, "radius", path)?,
                &format!("{path}.radius"),
            )?,
            size: expect_u32(
                require_field(object, "size", path)?,
                &format!("{path}.size"),
            )?,
            stationary: expect_bool(
                require_field(object, "stationary", path)?,
                &format!("{path}.stationary"),
            )?,
            exp_raw: expect_u32(
                require_field(object, "exp_raw", path)?,
                &format!("{path}.exp_raw"),
            )?,
            xp: expect_u32(require_field(object, "xp", path)?, &format!("{path}.xp"))?,
            cold_effect_percent: expect_i32(
                require_field(object, "cold_effect_percent", path)?,
                &format!("{path}.cold_effect_percent"),
            )?,
            poison_resist_percent: expect_u32(
                require_field(object, "poison_resist_percent", path)?,
                &format!("{path}.poison_resist_percent"),
            )?,
            aip: parse_u32_aip(require_field(object, "aip", path)?, &format!("{path}.aip"))?,
            melee_aip_index,
            melee_chance_percent: expect_u32(
                require_field(object, "melee_chance_percent", path)?,
                &format!("{path}.melee_chance_percent"),
            )?,
            speed_raw: parse_u32_pair(
                require_field(object, "speed_raw", path)?,
                &format!("{path}.speed_raw"),
            )?,
            walk_speed: expect_u32(
                require_field(object, "walk_speed", path)?,
                &format!("{path}.walk_speed"),
            )?,
            chase_speed: expect_u32(
                require_field(object, "chase_speed", path)?,
                &format!("{path}.chase_speed"),
            )?,
            damage_raw: DamageRaw {
                a1: parse_u32_pair(
                    require_field(damage_raw_object, "a1", &format!("{path}.damage_raw"))?,
                    &format!("{path}.damage_raw.a1"),
                )?,
                a2: parse_u32_pair(
                    require_field(damage_raw_object, "a2", &format!("{path}.damage_raw"))?,
                    &format!("{path}.damage_raw.a2"),
                )?,
            },
            damage_units: DamageUnits {
                a1: ExactRational::parse_json_string(
                    require_field(damage_units_object, "a1", &format!("{path}.damage_units"))?,
                    &format!("{path}.damage_units.a1"),
                )?,
                a2: ExactRational::parse_json_string(
                    require_field(damage_units_object, "a2", &format!("{path}.damage_units"))?,
                    &format!("{path}.damage_units.a2"),
                )?,
            },
            raw_group: parse_u32_pair(
                require_field(object, "raw_group", path)?,
                &format!("{path}.raw_group"),
            )?,
            group: parse_u32_pair(
                require_field(object, "group", path)?,
                &format!("{path}.group"),
            )?,
            party: parse_u32_pair(
                require_field(object, "party", path)?,
                &format!("{path}.party"),
            )?,
            group_lone_override: expect_bool(
                require_field(object, "group_lone_override", path)?,
                &format!("{path}.group_lone_override"),
            )?,
            timings: MonsterTimings::from_json_value(
                require_field(object, "timings", path)?,
                &format!("{path}.timings"),
            )?,
        };
        row.validate(path)?;
        Ok(row)
    }
}

/// One hero animation mode's numeric frame metadata (no asset paths).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeroModeMetadata {
    pub mode: String,
    pub directions: u16,
    pub frames_per_direction: u32,
    pub frame_width: u32,
    pub frame_height: u32,
    pub origin_x: u32,
    pub origin_y: u32,
    pub fps: ExactRational,
}

impl HeroModeMetadata {
    fn validate(&self, path: &str) -> Result<(), ContentError> {
        if self.mode.is_empty()
            || self.mode.len() > 16
            || !self
                .mode
                .bytes()
                .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'-')
        {
            return Err(ContentError::FieldInvalid {
                path: format!("{path}.mode"),
                detail: "must be a short uppercase mode identifier".to_owned(),
            });
        }
        if self.directions != HERO_FACING_DIRECTIONS {
            return Err(unsupported(
                "ENCOUNTER_HERO_DIRECTIONS_UNSUPPORTED",
                format!(
                    "{path}: Sorceress mode {} has {} directions; expected 16",
                    self.mode, self.directions
                ),
            ));
        }
        if self.frames_per_direction == 0 || self.frames_per_direction > MAX_HERO_FRAMES {
            return Err(ContentError::FieldInvalid {
                path: format!("{path}.frames_per_direction"),
                detail: format!("must be 1..={MAX_HERO_FRAMES}"),
            });
        }
        for (label, value) in [
            ("frame_width", self.frame_width),
            ("frame_height", self.frame_height),
            ("origin_x", self.origin_x),
            ("origin_y", self.origin_y),
        ] {
            if value == 0 || value > MAX_HERO_FRAME_DIM {
                return Err(ContentError::FieldInvalid {
                    path: format!("{path}.{label}"),
                    detail: format!("must be 1..={MAX_HERO_FRAME_DIM}"),
                });
            }
        }
        if !self.fps.is_positive() {
            return Err(ContentError::FieldInvalid {
                path: format!("{path}.fps"),
                detail: "fps must be positive".to_owned(),
            });
        }
        Ok(())
    }

    fn to_json_value(&self) -> Value {
        let mut object = Map::new();
        object.insert("mode".to_owned(), Value::String(self.mode.clone()));
        object.insert("directions".to_owned(), Value::from(self.directions));
        object.insert(
            "frames_per_direction".to_owned(),
            Value::from(self.frames_per_direction),
        );
        object.insert("frame_width".to_owned(), Value::from(self.frame_width));
        object.insert("frame_height".to_owned(), Value::from(self.frame_height));
        object.insert("origin_x".to_owned(), Value::from(self.origin_x));
        object.insert("origin_y".to_owned(), Value::from(self.origin_y));
        object.insert("fps".to_owned(), self.fps.to_json_value());
        Value::Object(object)
    }

    fn from_json_value(value: &Value, path: &str) -> Result<Self, ContentError> {
        let object = expect_object(value, path)?;
        check_keys(
            object,
            &[
                "mode",
                "directions",
                "frames_per_direction",
                "frame_width",
                "frame_height",
                "origin_x",
                "origin_y",
                "fps",
            ],
            &[
                "mode",
                "directions",
                "frames_per_direction",
                "frame_width",
                "frame_height",
                "origin_x",
                "origin_y",
                "fps",
            ],
            path,
        )?;
        let directions_u32 = expect_u32(
            require_field(object, "directions", path)?,
            &format!("{path}.directions"),
        )?;
        let directions = u16::try_from(directions_u32).map_err(|_| ContentError::FieldInvalid {
            path: format!("{path}.directions"),
            detail: "directions out of u16 range".to_owned(),
        })?;
        let metadata = Self {
            mode: expect_string(
                require_field(object, "mode", path)?,
                &format!("{path}.mode"),
            )?
            .to_owned(),
            directions,
            frames_per_direction: expect_u32(
                require_field(object, "frames_per_direction", path)?,
                &format!("{path}.frames_per_direction"),
            )?,
            frame_width: expect_u32(
                require_field(object, "frame_width", path)?,
                &format!("{path}.frame_width"),
            )?,
            frame_height: expect_u32(
                require_field(object, "frame_height", path)?,
                &format!("{path}.frame_height"),
            )?,
            origin_x: expect_u32(
                require_field(object, "origin_x", path)?,
                &format!("{path}.origin_x"),
            )?,
            origin_y: expect_u32(
                require_field(object, "origin_y", path)?,
                &format!("{path}.origin_y"),
            )?,
            fps: ExactRational::parse_json_string(
                require_field(object, "fps", path)?,
                &format!("{path}.fps"),
            )?,
        };
        metadata.validate(path)?;
        Ok(metadata)
    }
}

/// Sorceress mode bindings verified in the kit class module.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeroModeBindings {
    pub idle: &'static str,
    pub run: &'static str,
    pub cast: &'static str,
    pub death: &'static str,
}

impl HeroModeBindings {
    pub const SORCERESS: Self = Self {
        idle: "NU",
        run: "RN",
        cast: "SC",
        death: "DT",
    };

    fn to_json_value(self) -> Value {
        let mut object = Map::new();
        object.insert("idle".to_owned(), Value::String(self.idle.to_owned()));
        object.insert("run".to_owned(), Value::String(self.run.to_owned()));
        object.insert("cast".to_owned(), Value::String(self.cast.to_owned()));
        object.insert("death".to_owned(), Value::String(self.death.to_owned()));
        Value::Object(object)
    }

    fn from_json_value(value: &Value, path: &str) -> Result<Self, ContentError> {
        let object = expect_object(value, path)?;
        check_keys(
            object,
            &["idle", "run", "cast", "death"],
            &["idle", "run", "cast", "death"],
            path,
        )?;
        let read = |key: &str| -> Result<String, ContentError> {
            Ok(
                expect_string(require_field(object, key, path)?, &format!("{path}.{key}"))?
                    .to_owned(),
            )
        };
        let idle = read("idle")?;
        let run = read("run")?;
        let cast = read("cast")?;
        let death = read("death")?;
        if idle != "NU" || run != "RN" || cast != "SC" || death != "DT" {
            return Err(unsupported(
                "ENCOUNTER_HERO_BINDING_UNSUPPORTED",
                format!("{path}: Sorceress mode bindings must be idle=NU run=RN cast=SC death=DT"),
            ));
        }
        Ok(Self::SORCERESS)
    }
}

/// One experience threshold row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct XpThreshold {
    pub level: u32,
    pub xp_to_next: u64,
}

/// Sorceress opening hero profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeroOpeningProfile {
    pub facing_directions: u16,
    pub initial_facing: [i32; 2],
    pub base_speed: u32,
    pub body_radius: u32,
    pub pickup_radius: u32,
    pub mana_display_baseline: u32,
    pub mana_cast_spend: bool,
    pub xp_thresholds: Vec<XpThreshold>,
    pub run_stride: ExactRational,
    pub cast_time_seconds: ExactRational,
    pub mode_bindings: HeroModeBindings,
    pub modes: Vec<HeroModeMetadata>,
    pub unavailable_animation_metadata: Vec<String>,
}

impl HeroOpeningProfile {
    fn validate(&self, path: &str) -> Result<(), ContentError> {
        if self.facing_directions != HERO_FACING_DIRECTIONS {
            return Err(ContentError::FieldInvalid {
                path: format!("{path}.facing_directions"),
                detail: format!("must be {HERO_FACING_DIRECTIONS}"),
            });
        }
        if self.initial_facing != HERO_INITIAL_FACING {
            return Err(ContentError::FieldInvalid {
                path: format!("{path}.initial_facing"),
                detail: format!("must be {HERO_INITIAL_FACING:?} (+x)"),
            });
        }
        if self.base_speed != HERO_BASE_SPEED {
            return Err(ContentError::FieldInvalid {
                path: format!("{path}.base_speed"),
                detail: format!("must be {HERO_BASE_SPEED}"),
            });
        }
        if self.body_radius != HERO_BODY_RADIUS {
            return Err(ContentError::FieldInvalid {
                path: format!("{path}.body_radius"),
                detail: format!("must be {HERO_BODY_RADIUS}"),
            });
        }
        if self.pickup_radius != HERO_PICKUP_RADIUS {
            return Err(ContentError::FieldInvalid {
                path: format!("{path}.pickup_radius"),
                detail: format!("must be {HERO_PICKUP_RADIUS}"),
            });
        }
        if self.mana_display_baseline != HERO_MANA_DISPLAY_BASELINE {
            return Err(ContentError::FieldInvalid {
                path: format!("{path}.mana_display_baseline"),
                detail: format!("must be {HERO_MANA_DISPLAY_BASELINE}"),
            });
        }
        if self.mana_cast_spend != HERO_MANA_CAST_SPEND {
            return Err(ContentError::FieldInvalid {
                path: format!("{path}.mana_cast_spend"),
                detail: "mana display baseline does not cast-spend in this scope".to_owned(),
            });
        }
        let expected_thresholds = [
            XpThreshold {
                level: 1,
                xp_to_next: HERO_XP_TO_LEVEL_2,
            },
            XpThreshold {
                level: 2,
                xp_to_next: HERO_XP_TO_LEVEL_3,
            },
        ];
        if self.xp_thresholds != expected_thresholds {
            return Err(ContentError::FieldInvalid {
                path: format!("{path}.xp_thresholds"),
                detail: "must be exactly level 1 -> 5 and level 2 -> 9".to_owned(),
            });
        }
        let expected_stride =
            ExactRational::from_ratio(HERO_RUN_STRIDE_NUMERATOR, HERO_RUN_STRIDE_DENOMINATOR)?;
        if self.run_stride != expected_stride {
            return Err(ContentError::FieldInvalid {
                path: format!("{path}.run_stride"),
                detail: format!("must be {}", expected_stride),
            });
        }
        let expected_cast =
            ExactRational::from_ratio(HERO_CAST_TIME_NUMERATOR, HERO_CAST_TIME_DENOMINATOR)?;
        if self.cast_time_seconds != expected_cast {
            return Err(ContentError::FieldInvalid {
                path: format!("{path}.cast_time_seconds"),
                detail: format!("must be {}", expected_cast),
            });
        }
        if self.mode_bindings != HeroModeBindings::SORCERESS {
            return Err(ContentError::FieldInvalid {
                path: format!("{path}.mode_bindings"),
                detail: "must be the verified Sorceress bindings".to_owned(),
            });
        }
        if self.modes.is_empty() || self.modes.len() > MAX_HERO_MODES {
            return Err(ContentError::FieldInvalid {
                path: format!("{path}.modes"),
                detail: format!("must contain 1..={MAX_HERO_MODES} hero modes"),
            });
        }
        let mut previous: Option<&str> = None;
        for (index, metadata) in self.modes.iter().enumerate() {
            metadata.validate(&format!("{path}.modes[{index}]"))?;
            if let Some(prev) = previous
                && compare_utf16(prev, metadata.mode.as_str()).is_ge()
            {
                return Err(ContentError::FieldInvalid {
                    path: format!("{path}.modes"),
                    detail: "modes must be strictly sorted by mode name without duplicates"
                        .to_owned(),
                });
            }
            previous = Some(metadata.mode.as_str());
        }
        for required in ["NU", "WL", "RN", "GH", "A1", "A2", "SC", "DT"] {
            if !self.modes.iter().any(|mode| mode.mode == required) {
                return Err(unsupported(
                    "ENCOUNTER_HERO_MODE_MISSING",
                    format!(
                        "{path}.modes: required Sorceress mode {required:?} has no verified frame metadata"
                    ),
                ));
            }
        }
        if !self.unavailable_animation_metadata.is_empty() {
            return Err(ContentError::FieldInvalid {
                path: format!("{path}.unavailable_animation_metadata"),
                detail: "no animation metadata is unavailable when all required modes are proven"
                    .to_owned(),
            });
        }
        Ok(())
    }

    fn to_json_value(&self) -> Value {
        let mut object = Map::new();
        object.insert(
            "facing_directions".to_owned(),
            Value::from(self.facing_directions),
        );
        object.insert(
            "initial_facing".to_owned(),
            Value::Array(vec![
                Value::from(self.initial_facing[0]),
                Value::from(self.initial_facing[1]),
            ]),
        );
        object.insert("base_speed".to_owned(), Value::from(self.base_speed));
        object.insert("body_radius".to_owned(), Value::from(self.body_radius));
        object.insert("pickup_radius".to_owned(), Value::from(self.pickup_radius));
        object.insert(
            "mana_display_baseline".to_owned(),
            Value::from(self.mana_display_baseline),
        );
        object.insert(
            "mana_cast_spend".to_owned(),
            Value::Bool(self.mana_cast_spend),
        );
        object.insert(
            "xp_thresholds".to_owned(),
            Value::Array(
                self.xp_thresholds
                    .iter()
                    .map(|threshold| {
                        let mut item = Map::new();
                        item.insert("level".to_owned(), Value::from(threshold.level));
                        item.insert("xp_to_next".to_owned(), Value::from(threshold.xp_to_next));
                        Value::Object(item)
                    })
                    .collect(),
            ),
        );
        object.insert("run_stride".to_owned(), self.run_stride.to_json_value());
        object.insert(
            "cast_time_seconds".to_owned(),
            self.cast_time_seconds.to_json_value(),
        );
        object.insert(
            "mode_bindings".to_owned(),
            self.mode_bindings.to_json_value(),
        );
        object.insert(
            "modes".to_owned(),
            Value::Array(
                self.modes
                    .iter()
                    .map(HeroModeMetadata::to_json_value)
                    .collect(),
            ),
        );
        object.insert(
            "unavailable_animation_metadata".to_owned(),
            Value::Array(
                self.unavailable_animation_metadata
                    .iter()
                    .map(|mode| Value::String(mode.clone()))
                    .collect(),
            ),
        );
        Value::Object(object)
    }

    fn from_json_value(value: &Value, path: &str) -> Result<Self, ContentError> {
        let object = expect_object(value, path)?;
        check_keys(
            object,
            &[
                "facing_directions",
                "initial_facing",
                "base_speed",
                "body_radius",
                "pickup_radius",
                "mana_display_baseline",
                "mana_cast_spend",
                "xp_thresholds",
                "run_stride",
                "cast_time_seconds",
                "mode_bindings",
                "modes",
                "unavailable_animation_metadata",
            ],
            &[
                "facing_directions",
                "initial_facing",
                "base_speed",
                "body_radius",
                "pickup_radius",
                "mana_display_baseline",
                "mana_cast_spend",
                "xp_thresholds",
                "run_stride",
                "cast_time_seconds",
                "mode_bindings",
                "modes",
                "unavailable_animation_metadata",
            ],
            path,
        )?;
        let facing_array = expect_array(
            require_field(object, "initial_facing", path)?,
            &format!("{path}.initial_facing"),
        )?;
        if facing_array.len() != 2 {
            return Err(ContentError::FieldInvalid {
                path: format!("{path}.initial_facing"),
                detail: "must contain exactly two integers".to_owned(),
            });
        }
        let facing = [
            expect_i32(&facing_array[0], &format!("{path}.initial_facing[0]"))?,
            expect_i32(&facing_array[1], &format!("{path}.initial_facing[1]"))?,
        ];
        let thresholds_array = expect_array(
            require_field(object, "xp_thresholds", path)?,
            &format!("{path}.xp_thresholds"),
        )?;
        if thresholds_array.len() > 8 {
            return Err(ContentError::FieldInvalid {
                path: format!("{path}.xp_thresholds"),
                detail: "too many thresholds".to_owned(),
            });
        }
        let mut xp_thresholds = Vec::with_capacity(thresholds_array.len());
        for (index, item) in thresholds_array.iter().enumerate() {
            let item_path = format!("{path}.xp_thresholds[{index}]");
            let item_object = expect_object(item, &item_path)?;
            check_keys(
                item_object,
                &["level", "xp_to_next"],
                &["level", "xp_to_next"],
                &item_path,
            )?;
            xp_thresholds.push(XpThreshold {
                level: expect_u32(
                    require_field(item_object, "level", &item_path)?,
                    &format!("{item_path}.level"),
                )?,
                xp_to_next: expect_uint(
                    require_field(item_object, "xp_to_next", &item_path)?,
                    &format!("{item_path}.xp_to_next"),
                )?,
            });
        }
        let modes_array = expect_array(
            require_field(object, "modes", path)?,
            &format!("{path}.modes"),
        )?;
        if modes_array.is_empty() || modes_array.len() > MAX_HERO_MODES {
            return Err(ContentError::FieldInvalid {
                path: format!("{path}.modes"),
                detail: format!("must contain 1..={MAX_HERO_MODES} hero modes"),
            });
        }
        let mut modes = Vec::with_capacity(modes_array.len());
        for (index, item) in modes_array.iter().enumerate() {
            modes.push(HeroModeMetadata::from_json_value(
                item,
                &format!("{path}.modes[{index}]"),
            )?);
        }
        let unavailable_array = expect_array(
            require_field(object, "unavailable_animation_metadata", path)?,
            &format!("{path}.unavailable_animation_metadata"),
        )?;
        let mut unavailable = Vec::with_capacity(unavailable_array.len());
        for (index, item) in unavailable_array.iter().enumerate() {
            unavailable.push(
                expect_string(
                    item,
                    &format!("{path}.unavailable_animation_metadata[{index}]"),
                )?
                .to_owned(),
            );
        }
        let directions_u32 = expect_u32(
            require_field(object, "facing_directions", path)?,
            &format!("{path}.facing_directions"),
        )?;
        let hero = Self {
            facing_directions: u16::try_from(directions_u32).map_err(|_| {
                ContentError::FieldInvalid {
                    path: format!("{path}.facing_directions"),
                    detail: "facing_directions out of u16 range".to_owned(),
                }
            })?,
            initial_facing: facing,
            base_speed: expect_u32(
                require_field(object, "base_speed", path)?,
                &format!("{path}.base_speed"),
            )?,
            body_radius: expect_u32(
                require_field(object, "body_radius", path)?,
                &format!("{path}.body_radius"),
            )?,
            pickup_radius: expect_u32(
                require_field(object, "pickup_radius", path)?,
                &format!("{path}.pickup_radius"),
            )?,
            mana_display_baseline: expect_u32(
                require_field(object, "mana_display_baseline", path)?,
                &format!("{path}.mana_display_baseline"),
            )?,
            mana_cast_spend: expect_bool(
                require_field(object, "mana_cast_spend", path)?,
                &format!("{path}.mana_cast_spend"),
            )?,
            xp_thresholds,
            run_stride: ExactRational::parse_json_string(
                require_field(object, "run_stride", path)?,
                &format!("{path}.run_stride"),
            )?,
            cast_time_seconds: ExactRational::parse_json_string(
                require_field(object, "cast_time_seconds", path)?,
                &format!("{path}.cast_time_seconds"),
            )?,
            mode_bindings: HeroModeBindings::from_json_value(
                require_field(object, "mode_bindings", path)?,
                &format!("{path}.mode_bindings"),
            )?,
            modes,
            unavailable_animation_metadata: unavailable,
        };
        hero.validate(path)?;
        Ok(hero)
    }
}

/// Explicitly typed unsupported mechanisms for this opening slice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum UnsupportedMechanism {
    Director,
    SpawnArtifact,
    NightmareDifficulty,
    HellDifficulty,
    BossRows,
    HitMissFormula,
    UnimplementedSpells,
}

impl UnsupportedMechanism {
    pub const ALL: [Self; 7] = [
        Self::Director,
        Self::SpawnArtifact,
        Self::NightmareDifficulty,
        Self::HellDifficulty,
        Self::BossRows,
        Self::HitMissFormula,
        Self::UnimplementedSpells,
    ];

    pub fn code(&self) -> &'static str {
        match self {
            Self::Director => "director",
            Self::SpawnArtifact => "spawn_artifact",
            Self::NightmareDifficulty => "nightmare_difficulty_rows",
            Self::HellDifficulty => "hell_difficulty_rows",
            Self::BossRows => "boss_rows",
            Self::HitMissFormula => "hit_miss_formula",
            Self::UnimplementedSpells => "unimplemented_spells",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|mechanism| mechanism.code() == value)
    }
}

/// Fully typed opening encounter record data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalOpeningEncounterData {
    pub scope: String,
    pub class_id: ClassId,
    pub kit_modules: u32,
    pub hero: HeroOpeningProfile,
    pub monsters: Vec<MonsterOpeningRow>,
    pub unsupported: Vec<UnsupportedMechanism>,
}

impl NormalOpeningEncounterData {
    pub fn validate(&self) -> Result<(), ContentError> {
        if self.scope != ENCOUNTER_SCOPE {
            return Err(unsupported(
                "ENCOUNTER_SCOPE_UNSUPPORTED",
                format!("encounter scope {:?} is unsupported", self.scope),
            ));
        }
        if self.class_id.as_str() != ENCOUNTER_CLASS_ID {
            return Err(unsupported(
                "ENCOUNTER_CLASS_UNSUPPORTED",
                format!(
                    "encounter class {:?} is unsupported",
                    self.class_id.as_str()
                ),
            ));
        }
        if self.kit_modules == 0 || self.kit_modules > MAX_KIT_MODULES {
            return Err(ContentError::FieldInvalid {
                path: "data.kit_modules".to_owned(),
                detail: format!("must be 1..={MAX_KIT_MODULES}"),
            });
        }
        self.hero.validate("data.hero")?;
        if self.monsters.len() != 2 {
            return Err(unsupported(
                "ENCOUNTER_ACTOR_SET_INVALID",
                "opening slice must contain exactly fallen1 and zombie1".to_owned(),
            ));
        }
        let mut previous: Option<&str> = None;
        for (index, monster) in self.monsters.iter().enumerate() {
            monster.validate(&format!("data.monsters[{index}]"))?;
            if let Some(prev) = previous
                && compare_utf16(prev, monster.logical_key.as_str()).is_ge()
            {
                return Err(ContentError::FieldInvalid {
                    path: "data.monsters".to_owned(),
                    detail: "monsters must be strictly sorted by logical_key without duplicates"
                        .to_owned(),
                });
            }
            previous = Some(monster.logical_key.as_str());
        }
        let keys: Vec<&str> = self
            .monsters
            .iter()
            .map(|row| row.logical_key.as_str())
            .collect();
        if keys != vec![MONSTER_FALLEN1, MONSTER_ZOMBIE1] {
            return Err(unsupported(
                "ENCOUNTER_ACTOR_SET_INVALID",
                format!(
                    "opening slice actors must be exactly [{MONSTER_FALLEN1:?}, {MONSTER_ZOMBIE1:?}]"
                ),
            ));
        }
        if self.unsupported != UnsupportedMechanism::ALL.to_vec() {
            return Err(ContentError::FieldInvalid {
                path: "data.unsupported".to_owned(),
                detail: "unsupported mechanism list must match the explicit typed contract"
                    .to_owned(),
            });
        }
        Ok(())
    }

    fn to_json_value(&self) -> Value {
        let mut object = Map::new();
        object.insert("scope".to_owned(), Value::String(self.scope.clone()));
        object.insert(
            "class_id".to_owned(),
            Value::String(self.class_id.as_str().to_owned()),
        );
        object.insert("kit_modules".to_owned(), Value::from(self.kit_modules));
        object.insert("hero".to_owned(), self.hero.to_json_value());
        object.insert(
            "monsters".to_owned(),
            Value::Array(
                self.monsters
                    .iter()
                    .map(MonsterOpeningRow::to_json_value)
                    .collect(),
            ),
        );
        object.insert(
            "unsupported".to_owned(),
            Value::Array(
                self.unsupported
                    .iter()
                    .map(|mechanism| Value::String(mechanism.code().to_owned()))
                    .collect(),
            ),
        );
        Value::Object(object)
    }

    fn from_json_value(value: &Value, path: &str) -> Result<Self, ContentError> {
        let object = expect_object(value, path)?;
        check_keys(
            object,
            &[
                "scope",
                "class_id",
                "kit_modules",
                "hero",
                "monsters",
                "unsupported",
            ],
            &[
                "scope",
                "class_id",
                "kit_modules",
                "hero",
                "monsters",
                "unsupported",
            ],
            path,
        )?;
        let scope = expect_string(
            require_field(object, "scope", path)?,
            &format!("{path}.scope"),
        )?
        .to_owned();
        let class_id = ClassId::parse(expect_string(
            require_field(object, "class_id", path)?,
            &format!("{path}.class_id"),
        )?)?;
        let kit_modules = expect_u32(
            require_field(object, "kit_modules", path)?,
            &format!("{path}.kit_modules"),
        )?;
        let hero = HeroOpeningProfile::from_json_value(
            require_field(object, "hero", path)?,
            &format!("{path}.hero"),
        )?;
        let monsters_array = expect_array(
            require_field(object, "monsters", path)?,
            &format!("{path}.monsters"),
        )?;
        if monsters_array.len() > 8 {
            return Err(ContentError::FieldInvalid {
                path: format!("{path}.monsters"),
                detail: "too many monsters in opening slice".to_owned(),
            });
        }
        let mut monsters = Vec::with_capacity(monsters_array.len());
        for (index, item) in monsters_array.iter().enumerate() {
            monsters.push(MonsterOpeningRow::from_json_value(
                item,
                &format!("{path}.monsters[{index}]"),
            )?);
        }
        let unsupported_array = expect_array(
            require_field(object, "unsupported", path)?,
            &format!("{path}.unsupported"),
        )?;
        let mut unsupported = Vec::with_capacity(unsupported_array.len());
        for (index, item) in unsupported_array.iter().enumerate() {
            let raw = expect_string(item, &format!("{path}.unsupported[{index}]"))?;
            let mechanism =
                UnsupportedMechanism::parse(raw).ok_or_else(|| ContentError::FieldInvalid {
                    path: format!("{path}.unsupported[{index}]"),
                    detail: format!("unknown unsupported mechanism code {raw:?}"),
                })?;
            unsupported.push(mechanism);
        }
        let data = Self {
            scope,
            class_id,
            kit_modules,
            hero,
            monsters,
            unsupported,
        };
        data.validate()?;
        Ok(data)
    }
}

// ---------------------------------------------------------------------------
// Derivation formulas (typed, exact)
// ---------------------------------------------------------------------------

/// `max(1, 4 * average([min, max]))` = `max(1, 2 * (min + max))`.
pub fn derive_life(hp_raw: [u32; 2]) -> Result<u32, ContentError> {
    if hp_raw[0] > hp_raw[1] || hp_raw[1] > MAX_RAW_STAT {
        return Err(ContentError::FieldInvalid {
            path: "hp".to_owned(),
            detail: "invalid raw hp range".to_owned(),
        });
    }
    let sum = u64::from(hp_raw[0]) + u64::from(hp_raw[1]);
    let life = (sum * u64::from(LIFE_PER_HP) / 2).max(1);
    u32::try_from(life).map_err(|_| ContentError::FieldInvalid {
        path: "hp".to_owned(),
        detail: "derived life out of range".to_owned(),
    })
}

/// Pinned `Math.max(8, m.size * 5.5)` = `max(8, size * 11/2)`, preserved
/// exactly as a rational with no rounding step. `size = 1 -> 8`,
/// `size = 2 -> 11`, `size = 3 -> 33/2` (`16.5`).
pub fn derive_radius(size: u32) -> Result<ExactRational, ContentError> {
    if size == 0 || size > MAX_SIZE {
        return Err(ContentError::FieldInvalid {
            path: "size".to_owned(),
            detail: "size out of range".to_owned(),
        });
    }
    let scaled = ExactRational::from_ratio(
        i64::from(size) * i64::from(RADIUS_PER_SIZE_NUMERATOR),
        u64::from(RADIUS_PER_SIZE_DENOMINATOR),
    )?;
    let minimum = ExactRational::from_ratio(i64::from(MIN_MONSTER_RADIUS), 1)?;
    if scaled < minimum {
        Ok(minimum)
    } else {
        Ok(scaled)
    }
}

/// `max(1, round_nearest_half_up(exp / 18))`.
pub fn derive_xp(exp_raw: u32) -> Result<u32, ContentError> {
    if exp_raw == 0 {
        return Err(ContentError::FieldInvalid {
            path: "exp".to_owned(),
            detail: "exp must be positive".to_owned(),
        });
    }
    let denom = u64::from(EXP_PER_XP);
    let rounded = (u64::from(exp_raw) + denom / 2) / denom;
    let xp = rounded.max(1);
    u32::try_from(xp).map_err(|_| ContentError::FieldInvalid {
        path: "exp".to_owned(),
        detail: "derived xp out of range".to_owned(),
    })
}

/// Exact damage units `max(0, 3 * average([min, max]))`.
pub fn derive_damage_units(range: [u32; 2]) -> Result<ExactRational, ContentError> {
    if range[0] == 0 || range[0] > range[1] || range[1] > MAX_RAW_STAT {
        return Err(ContentError::FieldInvalid {
            path: "damage".to_owned(),
            detail: "invalid raw damage range".to_owned(),
        });
    }
    let sum = i64::from(range[0]) + i64::from(range[1]);
    let numerator =
        sum.checked_mul(i64::from(DAMAGE_PER_D2))
            .ok_or_else(|| ContentError::FieldInvalid {
                path: "damage".to_owned(),
                detail: "derived damage overflow".to_owned(),
            })?;
    ExactRational::from_ratio(numerator, 2)
}

/// Pinned `still ? 0 : 20 + 14 * walk_velocity`. For the accepted ordinary
/// melee actors `still` holds exactly when `flags` contains `stationary`
/// (nest/egg/tentacle behaviours are outside this opening contract).
pub fn derive_walk_speed(stationary: bool, walk_velocity: u32) -> Result<u32, ContentError> {
    if stationary {
        return Ok(0);
    }
    let value = u64::from(SPEED_BASE) + u64::from(SPEED_PER_VELOCITY) * u64::from(walk_velocity);
    u32::try_from(value).map_err(|_| ContentError::FieldInvalid {
        path: "speed".to_owned(),
        detail: "derived walk speed out of range".to_owned(),
    })
}

/// Pinned `still ? 0 : 20 + 14 * chase_velocity`, where the chase velocity
/// is Raw Run when strictly greater than Raw walk, else Raw walk
/// (Fallen/Zombie approach). Stationary actors normalize both speeds to 0.
pub fn derive_chase_speed(
    stationary: bool,
    walk_velocity: u32,
    run_velocity: u32,
) -> Result<u32, ContentError> {
    if stationary {
        return Ok(0);
    }
    let chase_velocity = if run_velocity > walk_velocity {
        run_velocity
    } else {
        walk_velocity
    };
    derive_walk_speed(false, chase_velocity)
}

// ---------------------------------------------------------------------------
// Extraction from strict JSON source values
// ---------------------------------------------------------------------------

fn extract_kit_descriptor(value: &Value, reference: &ReferencePin) -> Result<u32, ContentError> {
    let object = expect_object(value, "kit descriptor")?;
    check_keys(
        object,
        &["build", "commit", "modules"],
        &["build", "commit", "modules"],
        "kit descriptor",
    )?;
    let build = expect_string(
        require_field(object, "build", "kit descriptor")?,
        "kit descriptor.build",
    )?;
    let commit = expect_string(
        require_field(object, "commit", "kit descriptor")?,
        "kit descriptor.commit",
    )?;
    if build != reference.build() || commit != reference.commit() {
        return Err(ContentError::ProvenanceMismatch {
            detail: format!(
                "kit descriptor build {build:?} / commit {commit:?} does not match pinned {} / {}",
                reference.build(),
                reference.commit()
            ),
        });
    }
    let modules = expect_u32(
        require_field(object, "modules", "kit descriptor")?,
        "kit descriptor.modules",
    )?;
    if modules == 0 || modules > MAX_KIT_MODULES {
        return Err(ContentError::FieldInvalid {
            path: "kit descriptor.modules".to_owned(),
            detail: format!("must be 1..={MAX_KIT_MODULES}"),
        });
    }
    Ok(modules)
}

const MONSTER_ROW_REQUIRED_KEYS: &[&str] = &[
    "name",
    "base",
    "type",
    "token",
    "weaponClass",
    "level",
    "ai",
    "aip",
    "drain",
    "coldEffect",
    "flags",
    "hp",
    "damage",
    "exp",
    "speed",
    "group",
    "size",
    "knock",
    "skills",
    "missiles",
    "minions",
    "sound",
    "uniqueSound",
    "bleed",
    "height",
    "sprite",
];
const MONSTER_ROW_ALLOWED_KEYS: &[&str] = &[
    "name",
    "base",
    "type",
    "token",
    "weaponClass",
    "level",
    "ai",
    "aip",
    "drain",
    "coldEffect",
    "flags",
    "hp",
    "damage",
    "exp",
    "speed",
    "group",
    "size",
    "knock",
    "skills",
    "missiles",
    "minions",
    "sound",
    "uniqueSound",
    "bleed",
    "height",
    "sprite",
    "party",
    "resist",
    "greenBlood",
    "nightmare",
    "hell",
];

fn validate_ignored_row_fields(
    object: &Map<String, Value>,
    path: &str,
) -> Result<(), ContentError> {
    for key in [
        "name",
        "type",
        "token",
        "weaponClass",
        "knock",
        "sound",
        "uniqueSound",
        "sprite",
    ] {
        let raw = expect_string(require_field(object, key, path)?, &format!("{path}.{key}"))?;
        if raw.is_empty() || raw.len() > 64 {
            return Err(ContentError::FieldInvalid {
                path: format!("{path}.{key}"),
                detail: "must be a non-empty short string".to_owned(),
            });
        }
    }
    expect_uint(
        require_field(object, "drain", path)?,
        &format!("{path}.drain"),
    )?;
    expect_uint(
        require_field(object, "bleed", path)?,
        &format!("{path}.bleed"),
    )?;
    expect_uint(
        require_field(object, "height", path)?,
        &format!("{path}.height"),
    )?;
    if let Some(value) = object.get("greenBlood") {
        expect_bool(value, &format!("{path}.greenBlood"))?;
    }
    for difficulty in ["nightmare", "hell"] {
        if let Some(value) = object.get(difficulty) {
            expect_object(value, &format!("{path}.{difficulty}"))?;
        }
    }
    Ok(())
}

fn extract_monster_row(
    catalog_monsters: &Map<String, Value>,
    logical_key: &str,
) -> Result<MonsterOpeningRow, ContentError> {
    let Some(value) = catalog_monsters.get(logical_key) else {
        return Err(unsupported(
            "ENCOUNTER_ACTOR_MISSING",
            format!("monster catalog has no row for {logical_key:?}"),
        ));
    };
    let path = format!("monster-catalog.monsters.{logical_key}");
    let object = expect_object(value, &path)?;
    check_keys(
        object,
        MONSTER_ROW_ALLOWED_KEYS,
        MONSTER_ROW_REQUIRED_KEYS,
        &path,
    )?;
    validate_ignored_row_fields(object, &path)?;
    let base = expect_string(
        require_field(object, "base", &path)?,
        &format!("{path}.base"),
    )?;
    if base != logical_key {
        return Err(ContentError::FieldInvalid {
            path: format!("{path}.base"),
            detail: format!("base must equal logical key {logical_key:?}"),
        });
    }
    let level_array = expect_array(
        require_field(object, "level", &path)?,
        &format!("{path}.level"),
    )?;
    if level_array.is_empty() || level_array.len() > 3 {
        return Err(ContentError::FieldInvalid {
            path: format!("{path}.level"),
            detail: "level must contain 1..=3 entries".to_owned(),
        });
    }
    let level_normal = expect_u32(&level_array[0], &format!("{path}.level[0]"))?;
    if level_normal != 1 {
        return Err(ContentError::FieldInvalid {
            path: format!("{path}.level[0]"),
            detail: "Normal level must be 1 for the opening actors".to_owned(),
        });
    }
    // Validate shape of the other declared difficulty levels without
    // extracting Nightmare/Hell values into content.
    for (index, item) in level_array.iter().enumerate().skip(1) {
        let _ = expect_u32(item, &format!("{path}.level[{index}]"))?;
    }
    let flags_array = expect_array(
        require_field(object, "flags", &path)?,
        &format!("{path}.flags"),
    )?;
    if flags_array.len() > 8 {
        return Err(ContentError::FieldInvalid {
            path: format!("{path}.flags"),
            detail: "too many monster flags".to_owned(),
        });
    }
    let mut stationary = false;
    for (index, item) in flags_array.iter().enumerate() {
        let flag = expect_string(item, &format!("{path}.flags[{index}]"))?;
        if flag == "boss" || flag == "primeEvil" {
            return Err(unsupported(
                "ENCOUNTER_BOSS_UNSUPPORTED",
                format!("{path}.flags contains boss flag {flag:?}"),
            ));
        }
        if !matches!(flag, "melee" | "demon" | "undead" | "stationary" | "flying") {
            return Err(unsupported(
                "ENCOUNTER_FLAG_UNSUPPORTED",
                format!("{path}.flags[{index}] has unexpected flag {flag:?}"),
            ));
        }
        if flag == "stationary" {
            stationary = true;
        }
    }
    let skills_array = expect_array(
        require_field(object, "skills", &path)?,
        &format!("{path}.skills"),
    )?;
    if !skills_array.is_empty() {
        return Err(unsupported(
            "ENCOUNTER_SPELLS_UNSUPPORTED",
            format!("{path}.skills declares unimplemented spells"),
        ));
    }
    let missiles_object = expect_object(
        require_field(object, "missiles", &path)?,
        &format!("{path}.missiles"),
    )?;
    if !missiles_object.is_empty() {
        return Err(unsupported(
            "ENCOUNTER_SPELLS_UNSUPPORTED",
            format!("{path}.missiles declares unimplemented monster missiles"),
        ));
    }
    let minions_array = expect_array(
        require_field(object, "minions", &path)?,
        &format!("{path}.minions"),
    )?;
    if minions_array.len() > 4 {
        return Err(unsupported(
            "ENCOUNTER_SPAWN_UNSUPPORTED",
            format!("{path}.minions exceeds the bounded spawn scope"),
        ));
    }
    for (index, item) in minions_array.iter().enumerate() {
        let minion = expect_string(item, &format!("{path}.minions[{index}]"))?;
        if minion != logical_key {
            return Err(unsupported(
                "ENCOUNTER_SPAWN_UNSUPPORTED",
                format!(
                    "{path}.minions[{index}] {minion:?} is outside the ordinary self-party opening scope"
                ),
            ));
        }
    }
    let ai_name = expect_string(require_field(object, "ai", &path)?, &format!("{path}.ai"))?;
    let expected_ai = match logical_key {
        MONSTER_FALLEN1 => "Fallen",
        MONSTER_ZOMBIE1 => "Zombie",
        other => {
            return Err(unsupported(
                "ENCOUNTER_UNSUPPORTED_ACTOR",
                format!("monster row {other:?} is outside the ordinary opening scope"),
            ));
        }
    };
    if ai_name != expected_ai {
        return Err(unsupported(
            "ENCOUNTER_AI_UNSUPPORTED",
            format!("{path}.ai {ai_name:?} is not the expected {expected_ai:?} AI"),
        ));
    }
    let aip = parse_u32_aip(require_field(object, "aip", &path)?, &format!("{path}.aip"))?;
    let melee_aip_index = match logical_key {
        MONSTER_FALLEN1 => Some(FALLEN_MELEE_AIP_INDEX),
        _ => ZOMBIE_MELEE_AIP_INDEX,
    };
    let melee_chance_percent = match melee_aip_index {
        // One-based monstats aip parameter index -> zero-based array slot.
        Some(index) => aip[(index - 1) as usize].min(100),
        None => 100,
    };
    let hp_raw = parse_min_max_pair(
        require_field(object, "hp", &path)?,
        &format!("{path}.hp"),
        1,
        MAX_RAW_STAT,
    )?;
    let life = derive_life(hp_raw)?;
    let cold_effect_percent = expect_i32(
        require_field(object, "coldEffect", &path)?,
        &format!("{path}.coldEffect"),
    )?;
    if !(-100..=0).contains(&cold_effect_percent) {
        return Err(ContentError::FieldInvalid {
            path: format!("{path}.coldEffect"),
            detail: "coldEffect must be -100..=0 in Normal scope".to_owned(),
        });
    }
    let exp_raw = expect_u32(require_field(object, "exp", &path)?, &format!("{path}.exp"))?;
    if exp_raw == 0 {
        return Err(ContentError::FieldInvalid {
            path: format!("{path}.exp"),
            detail: "exp must be positive".to_owned(),
        });
    }
    let xp = derive_xp(exp_raw)?;
    let speed_raw = parse_min_max_pair(
        require_field(object, "speed", &path)?,
        &format!("{path}.speed"),
        0,
        MAX_SPEED_VELOCITY,
    )?;
    let walk_speed = derive_walk_speed(stationary, speed_raw[0])?;
    let chase_speed = derive_chase_speed(stationary, speed_raw[0], speed_raw[1])?;
    let group_raw = parse_u32_pair(
        require_field(object, "group", &path)?,
        &format!("{path}.group"),
    )?;
    if group_raw[0] > group_raw[1] || group_raw[1] > MAX_GROUP_VALUE {
        return Err(ContentError::FieldInvalid {
            path: format!("{path}.group"),
            detail: "group must satisfy 0 <= min <= max".to_owned(),
        });
    }
    let party = match object.get("party") {
        None => [0u32, 0],
        Some(value) => {
            let pair = parse_u32_pair(value, &format!("{path}.party"))?;
            if pair[0] > pair[1] || pair[1] > MAX_GROUP_VALUE {
                return Err(ContentError::FieldInvalid {
                    path: format!("{path}.party"),
                    detail: "party must satisfy 0 <= min <= max".to_owned(),
                });
            }
            pair
        }
    };
    let lone = logical_key == MONSTER_FALLEN1;
    let group = if lone {
        [1, 1]
    } else if group_raw[1] != 0 {
        group_raw
    } else {
        [1, 1]
    };
    let size = expect_u32(
        require_field(object, "size", &path)?,
        &format!("{path}.size"),
    )?;
    let radius = derive_radius(size)?;
    let damage_object = expect_object(
        require_field(object, "damage", &path)?,
        &format!("{path}.damage"),
    )?;
    check_keys(
        damage_object,
        &["A1", "A2"],
        &["A1", "A2"],
        &format!("{path}.damage"),
    )?;
    let damage_raw = DamageRaw {
        a1: parse_min_max_pair(
            require_field(damage_object, "A1", &format!("{path}.damage"))?,
            &format!("{path}.damage.A1"),
            1,
            MAX_RAW_STAT,
        )?,
        a2: parse_min_max_pair(
            require_field(damage_object, "A2", &format!("{path}.damage"))?,
            &format!("{path}.damage.A2"),
            1,
            MAX_RAW_STAT,
        )?,
    };
    let damage_units = DamageUnits {
        a1: derive_damage_units(damage_raw.a1)?,
        a2: derive_damage_units(damage_raw.a2)?,
    };
    let poison_resist_percent = match object.get("resist") {
        None => 0,
        Some(value) => {
            let resist = expect_object(value, &format!("{path}.resist"))?;
            check_keys(resist, &["poison"], &[], &format!("{path}.resist"))?;
            match resist.get("poison") {
                None => 0,
                Some(value) => {
                    let percent = expect_u32(value, &format!("{path}.resist.poison"))?;
                    if percent > 100 {
                        return Err(ContentError::FieldInvalid {
                            path: format!("{path}.resist.poison"),
                            detail: "poison resistance must be 0..=100".to_owned(),
                        });
                    }
                    percent
                }
            }
        }
    };
    Ok(MonsterOpeningRow {
        logical_key: logical_key.to_owned(),
        ai_name: ai_name.to_owned(),
        level_normal,
        hp_raw,
        life,
        radius,
        size,
        stationary,
        exp_raw,
        xp,
        cold_effect_percent,
        poison_resist_percent,
        aip,
        melee_aip_index,
        melee_chance_percent,
        speed_raw,
        walk_speed,
        chase_speed,
        damage_raw,
        damage_units,
        raw_group: group_raw,
        group,
        party,
        group_lone_override: lone,
        timings: MonsterTimings {
            nu: None,
            wl: None,
            rn: None,
            a1: None,
            a2: None,
            gh: None,
            dt: None,
            unavailable_modes: Vec::new(),
        },
    })
}

fn parse_source_mode_timing(
    value: &Value,
    mode: TimingMode,
    path: &str,
) -> Result<ModeTiming, ContentError> {
    let object = expect_object(value, path)?;
    check_keys(
        object,
        &["framesPerDirection", "fps", "events"],
        &["framesPerDirection", "fps"],
        path,
    )?;
    let frames_per_direction = expect_u32(
        require_field(object, "framesPerDirection", path)?,
        &format!("{path}.framesPerDirection"),
    )?;
    if frames_per_direction == 0 || frames_per_direction > MAX_FRAMES_PER_DIRECTION {
        return Err(ContentError::FieldInvalid {
            path: format!("{path}.framesPerDirection"),
            detail: format!("must be 1..={MAX_FRAMES_PER_DIRECTION}"),
        });
    }
    let fps = ExactRational::parse_json_number(
        require_field(object, "fps", path)?,
        &format!("{path}.fps"),
    )?;
    if !fps.is_positive() || i128::from(fps.numerator()) > 1000 * i128::from(fps.denominator()) {
        return Err(ContentError::FieldInvalid {
            path: format!("{path}.fps"),
            detail: "fps must be positive and <= 1000".to_owned(),
        });
    }
    let mut events = Vec::new();
    if let Some(events_value) = object.get("events") {
        let events_object = expect_object(events_value, &format!("{path}.events"))?;
        if events_object.len() > MAX_EVENTS_PER_MODE {
            return Err(ContentError::FieldInvalid {
                path: format!("{path}.events"),
                detail: format!("must contain at most {MAX_EVENTS_PER_MODE} events"),
            });
        }
        let mut parsed: BTreeMap<u32, u32> = BTreeMap::new();
        for (key, count_value) in events_object {
            if key.is_empty()
                || key.len() > 8
                || !key.bytes().all(|byte| byte.is_ascii_digit())
                || (key.len() > 1 && key.starts_with('0'))
            {
                return Err(ContentError::FieldInvalid {
                    path: format!("{path}.events"),
                    detail: format!(
                        "event frame key {key:?} must be a canonical non-negative integer"
                    ),
                });
            }
            let frame = key.parse::<u32>().map_err(|_| ContentError::FieldInvalid {
                path: format!("{path}.events"),
                detail: format!("event frame key {key:?} out of range"),
            })?;
            if frame >= frames_per_direction {
                return Err(ContentError::FieldInvalid {
                    path: format!("{path}.events[{key}]"),
                    detail: "event frame must be below framesPerDirection".to_owned(),
                });
            }
            let count = expect_u32(count_value, &format!("{path}.events[{key}]"))?;
            if count == 0 || count > MAX_EVENT_COUNT {
                return Err(ContentError::FieldInvalid {
                    path: format!("{path}.events[{key}]"),
                    detail: format!("event count must be 1..={MAX_EVENT_COUNT}"),
                });
            }
            parsed.insert(frame, count);
        }
        events = parsed
            .into_iter()
            .map(|(frame, count)| TimingEvent { frame, count })
            .collect();
    }
    let timing = ModeTiming {
        frames_per_direction,
        fps,
        events,
    };
    timing.validate(mode, path)?;
    Ok(timing)
}

fn validate_extra_timing_mode(value: &Value, path: &str) -> Result<(), ContentError> {
    let object = expect_object(value, path)?;
    check_keys(
        object,
        &["framesPerDirection", "fps"],
        &["framesPerDirection", "fps"],
        path,
    )?;
    let frames = expect_u32(
        require_field(object, "framesPerDirection", path)?,
        &format!("{path}.framesPerDirection"),
    )?;
    if frames == 0 || frames > MAX_FRAMES_PER_DIRECTION {
        return Err(ContentError::FieldInvalid {
            path: format!("{path}.framesPerDirection"),
            detail: format!("must be 1..={MAX_FRAMES_PER_DIRECTION}"),
        });
    }
    let fps = ExactRational::parse_json_number(
        require_field(object, "fps", path)?,
        &format!("{path}.fps"),
    )?;
    if !fps.is_positive() || i128::from(fps.numerator()) > 1000 * i128::from(fps.denominator()) {
        return Err(ContentError::FieldInvalid {
            path: format!("{path}.fps"),
            detail: "fps must be positive and <= 1000".to_owned(),
        });
    }
    Ok(())
}

fn extract_monster_timings(
    timings_root: &Value,
    logical_key: &str,
) -> Result<MonsterTimings, ContentError> {
    let root = expect_object(timings_root, "timings")?;
    check_keys(
        root,
        &["version", "looks"],
        &["version", "looks"],
        "timings",
    )?;
    let version = expect_u32(
        require_field(root, "version", "timings")?,
        "timings.version",
    )?;
    if version != 1 {
        return Err(unsupported(
            "ENCOUNTER_TIMINGS_VERSION_UNSUPPORTED",
            format!("timings.version {version} is unsupported; expected 1"),
        ));
    }
    let looks = expect_object(require_field(root, "looks", "timings")?, "timings.looks")?;
    if looks.len() > MAX_LOOKS {
        return Err(unsupported(
            "ENCOUNTER_COLLECTION_LIMIT",
            format!(
                "timings.looks has {} entries; limit {MAX_LOOKS}",
                looks.len()
            ),
        ));
    }
    let Some(look_value) = looks.get(logical_key) else {
        return Err(unsupported(
            "ENCOUNTER_TIMING_ROW_MISSING",
            format!("timings.looks has no row for {logical_key:?}"),
        ));
    };
    let path = format!("timings.looks.{logical_key}");
    let look = expect_object(look_value, &path)?;
    if look.is_empty() || look.len() > MAX_MODES_PER_LOOK {
        return Err(ContentError::FieldInvalid {
            path: path.clone(),
            detail: format!("look must contain 1..={MAX_MODES_PER_LOOK} modes"),
        });
    }
    let mut by_mode: BTreeMap<TimingMode, ModeTiming> = BTreeMap::new();
    for (raw_mode, value) in look {
        let mode_path = format!("{path}.{raw_mode}");
        if let Some(mode) = TimingMode::parse(raw_mode) {
            let timing = parse_source_mode_timing(value, mode, &mode_path)?;
            by_mode.insert(mode, timing);
        } else if is_known_extra_timing_mode(raw_mode) {
            validate_extra_timing_mode(value, &mode_path)?;
        } else {
            return Err(unsupported(
                "ENCOUNTER_UNEXPECTED_TIMING_MODE",
                format!(
                    "{path}: unexpected timing mode key {raw_mode:?}; expected NU/WL/RN/A1/A2/GH/DT (or bounded S1/S2/DD)"
                ),
            ));
        }
    }
    for required in [
        TimingMode::Nu,
        TimingMode::Wl,
        TimingMode::A1,
        TimingMode::A2,
        TimingMode::Gh,
        TimingMode::Dt,
    ] {
        if !by_mode.contains_key(&required) {
            return Err(unsupported(
                "ENCOUNTER_TIMING_MODE_MISSING",
                format!(
                    "{path} is missing required timing mode {}",
                    required.as_str()
                ),
            ));
        }
    }
    let rn = by_mode.remove(&TimingMode::Rn);
    let unavailable_modes = if rn.is_none() {
        vec!["RN".to_owned()]
    } else {
        Vec::new()
    };
    let timings = MonsterTimings {
        nu: by_mode.remove(&TimingMode::Nu),
        wl: by_mode.remove(&TimingMode::Wl),
        rn,
        a1: by_mode.remove(&TimingMode::A1),
        a2: by_mode.remove(&TimingMode::A2),
        gh: by_mode.remove(&TimingMode::Gh),
        dt: by_mode.remove(&TimingMode::Dt),
        unavailable_modes,
    };
    timings.validate(&path)?;
    Ok(timings)
}

fn extract_hero_profile(classes_root: &Value) -> Result<HeroOpeningProfile, ContentError> {
    let root = expect_object(classes_root, "classes")?;
    if root.is_empty() || root.len() > MAX_HERO_CLASSES {
        return Err(unsupported(
            "ENCOUNTER_COLLECTION_LIMIT",
            format!(
                "classes snapshot has {} rows; limit {MAX_HERO_CLASSES}",
                root.len()
            ),
        ));
    }
    let Some(sorceress_value) = root.get(ENCOUNTER_CLASS_ID) else {
        return Err(unsupported(
            "ENCOUNTER_HERO_CLASS_MISSING",
            "classes snapshot has no sorceress mode metadata",
        ));
    };
    let sorceress_path = format!("classes.{ENCOUNTER_CLASS_ID}");
    let sorceress = expect_object(sorceress_value, &sorceress_path)?;
    if sorceress.is_empty() || sorceress.len() > MAX_HERO_MODES {
        return Err(ContentError::FieldInvalid {
            path: sorceress_path.clone(),
            detail: format!("must contain 1..={MAX_HERO_MODES} modes"),
        });
    }
    let mut modes = Vec::with_capacity(sorceress.len());
    for (raw_mode, value) in sorceress {
        let mode_path = format!("{sorceress_path}.{raw_mode}");
        let mode = expect_object(value, &mode_path)?;
        check_keys(
            mode,
            &[
                "file",
                "directions",
                "framesPerDirection",
                "frameWidth",
                "frameHeight",
                "originX",
                "originY",
                "fps",
            ],
            &[
                "file",
                "directions",
                "framesPerDirection",
                "frameWidth",
                "frameHeight",
                "originX",
                "originY",
                "fps",
            ],
            &mode_path,
        )?;
        let file = expect_string(
            require_field(mode, "file", &mode_path)?,
            &format!("{mode_path}.file"),
        )?;
        if file.is_empty() || file.len() > 256 || file.contains("..") || file.starts_with('/') {
            return Err(ContentError::FieldInvalid {
                path: format!("{mode_path}.file"),
                detail: "mode file metadata must be a bounded relative string (not stored)"
                    .to_owned(),
            });
        }
        let directions_u32 = expect_u32(
            require_field(mode, "directions", &mode_path)?,
            &format!("{mode_path}.directions"),
        )?;
        let directions = u16::try_from(directions_u32).map_err(|_| ContentError::FieldInvalid {
            path: format!("{mode_path}.directions"),
            detail: "directions out of u16 range".to_owned(),
        })?;
        if directions != HERO_FACING_DIRECTIONS {
            return Err(unsupported(
                "ENCOUNTER_HERO_DIRECTIONS_UNSUPPORTED",
                format!(
                    "{mode_path}: Sorceress mode {raw_mode:?} has {directions} directions; expected 16"
                ),
            ));
        }
        modes.push(HeroModeMetadata {
            mode: raw_mode.clone(),
            directions,
            frames_per_direction: expect_u32(
                require_field(mode, "framesPerDirection", &mode_path)?,
                &format!("{mode_path}.framesPerDirection"),
            )?,
            frame_width: expect_u32(
                require_field(mode, "frameWidth", &mode_path)?,
                &format!("{mode_path}.frameWidth"),
            )?,
            frame_height: expect_u32(
                require_field(mode, "frameHeight", &mode_path)?,
                &format!("{mode_path}.frameHeight"),
            )?,
            origin_x: expect_u32(
                require_field(mode, "originX", &mode_path)?,
                &format!("{mode_path}.originX"),
            )?,
            origin_y: expect_u32(
                require_field(mode, "originY", &mode_path)?,
                &format!("{mode_path}.originY"),
            )?,
            fps: ExactRational::parse_json_number(
                require_field(mode, "fps", &mode_path)?,
                &format!("{mode_path}.fps"),
            )?,
        });
    }
    modes.sort_by(|a, b| compare_utf16(a.mode.as_str(), b.mode.as_str()));
    let hero = HeroOpeningProfile {
        facing_directions: HERO_FACING_DIRECTIONS,
        initial_facing: HERO_INITIAL_FACING,
        base_speed: HERO_BASE_SPEED,
        body_radius: HERO_BODY_RADIUS,
        pickup_radius: HERO_PICKUP_RADIUS,
        mana_display_baseline: HERO_MANA_DISPLAY_BASELINE,
        mana_cast_spend: HERO_MANA_CAST_SPEND,
        xp_thresholds: vec![
            XpThreshold {
                level: 1,
                xp_to_next: HERO_XP_TO_LEVEL_2,
            },
            XpThreshold {
                level: 2,
                xp_to_next: HERO_XP_TO_LEVEL_3,
            },
        ],
        run_stride: ExactRational::from_ratio(
            HERO_RUN_STRIDE_NUMERATOR,
            HERO_RUN_STRIDE_DENOMINATOR,
        )?,
        cast_time_seconds: ExactRational::from_ratio(
            HERO_CAST_TIME_NUMERATOR,
            HERO_CAST_TIME_DENOMINATOR,
        )?,
        mode_bindings: HeroModeBindings::SORCERESS,
        modes,
        unavailable_animation_metadata: Vec::new(),
    };
    hero.validate("classes.sorceress")?;
    Ok(hero)
}

fn extract_monster_catalog_root(catalog_root: &Value) -> Result<&Map<String, Value>, ContentError> {
    let root = expect_object(catalog_root, "monster-catalog")?;
    for (key, max, kind) in [
        ("acts", MAX_CATALOG_ACTS, "array"),
        ("superUniques", MAX_CATALOG_SUPER_UNIQUES, "object"),
        ("monsters", MAX_CATALOG_MONSTERS, "object"),
        ("sounds", MAX_CATALOG_SOUNDS, "object"),
    ] {
        let value = require_field(root, key, "monster-catalog")?;
        match kind {
            "array" => {
                let items = expect_array(value, &format!("monster-catalog.{key}"))?;
                if items.len() > max {
                    return Err(unsupported(
                        "ENCOUNTER_COLLECTION_LIMIT",
                        format!(
                            "monster-catalog.{key} has {} entries; limit {max}",
                            items.len()
                        ),
                    ));
                }
            }
            _ => {
                let entries = expect_object(value, &format!("monster-catalog.{key}"))?;
                if entries.len() > max {
                    return Err(unsupported(
                        "ENCOUNTER_COLLECTION_LIMIT",
                        format!(
                            "monster-catalog.{key} has {} entries; limit {max}",
                            entries.len()
                        ),
                    ));
                }
            }
        }
    }
    let monsters = expect_object(
        require_field(root, "monsters", "monster-catalog")?,
        "monster-catalog.monsters",
    )?;
    Ok(monsters)
}

fn extract_normal_opening_data(
    catalog: &Value,
    timings: &Value,
    classes: &Value,
    kit_descriptor: &Value,
    reference: &ReferencePin,
) -> Result<NormalOpeningEncounterData, ContentError> {
    let kit_modules = extract_kit_descriptor(kit_descriptor, reference)?;
    let monsters_map = extract_monster_catalog_root(catalog)?;
    let mut monster_rows = Vec::with_capacity(2);
    for logical_key in [MONSTER_FALLEN1, MONSTER_ZOMBIE1] {
        let mut row = extract_monster_row(monsters_map, logical_key)?;
        row.timings = extract_monster_timings(timings, logical_key)?;
        monster_rows.push(row);
    }
    monster_rows.sort_by(|a, b| compare_utf16(&a.logical_key, &b.logical_key));
    let hero = extract_hero_profile(classes)?;
    let class_id = ClassId::parse(ENCOUNTER_CLASS_ID)?;
    let data = NormalOpeningEncounterData {
        scope: ENCOUNTER_SCOPE.to_owned(),
        class_id,
        kit_modules,
        hero,
        monsters: monster_rows,
        unsupported: UnsupportedMechanism::ALL.to_vec(),
    };
    data.validate()?;
    Ok(data)
}

// ---------------------------------------------------------------------------
// Canonical encounter-slice manifest
// ---------------------------------------------------------------------------

/// Per-record canonical hash:
/// `sha256(canonical_json({id, type, source_refs, data}))`.
pub fn compute_encounter_record_hash(
    id: &str,
    record_type: &str,
    source_refs: &[SourceId],
    data: &NormalOpeningEncounterData,
) -> Result<Sha256Hex, ContentError> {
    let mut sorted_refs: Vec<&SourceId> = source_refs.iter().collect();
    sorted_refs.sort_by(|a, b| compare_utf16(a.as_str(), b.as_str()));
    let mut object = Map::new();
    object.insert("id".to_owned(), Value::String(id.to_owned()));
    object.insert("type".to_owned(), Value::String(record_type.to_owned()));
    object.insert(
        "source_refs".to_owned(),
        Value::Array(
            sorted_refs
                .into_iter()
                .map(|source| Value::String(source.to_string()))
                .collect(),
        ),
    );
    object.insert("data".to_owned(), data.to_json_value());
    let canonical = canonical_json(&Value::Object(object))?;
    Sha256Hex::parse(&sha256_hex(canonical.as_bytes()))
}

/// Validated record of the opening-encounter slice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncounterRecord {
    id: RecordId,
    record_type: String,
    source_refs: Vec<SourceId>,
    data: NormalOpeningEncounterData,
    record_hash: Sha256Hex,
}

impl EncounterRecord {
    fn new(
        id: RecordId,
        record_type: String,
        mut source_refs: Vec<SourceId>,
        data: NormalOpeningEncounterData,
    ) -> Result<Self, ContentError> {
        data.validate()?;
        source_refs.sort_by(|a, b| compare_utf16(a.as_str(), b.as_str()));
        for pair in source_refs.windows(2) {
            if pair[0] == pair[1] {
                return Err(ContentError::RecordSourcesInvalid {
                    record_id: id.to_string(),
                    detail: format!("source {} is listed twice", pair[0]),
                });
            }
        }
        let record_hash =
            compute_encounter_record_hash(id.as_str(), record_type.as_str(), &source_refs, &data)?;
        Ok(Self {
            id,
            record_type,
            source_refs,
            data,
            record_hash,
        })
    }

    pub fn id(&self) -> &RecordId {
        &self.id
    }

    pub fn record_type(&self) -> &str {
        &self.record_type
    }

    pub fn source_refs(&self) -> &[SourceId] {
        &self.source_refs
    }

    pub fn data(&self) -> &NormalOpeningEncounterData {
        &self.data
    }

    pub fn record_hash(&self) -> &Sha256Hex {
        &self.record_hash
    }

    pub fn compute_hash(&self) -> Result<Sha256Hex, ContentError> {
        compute_encounter_record_hash(
            self.id.as_str(),
            self.record_type.as_str(),
            &self.source_refs,
            &self.data,
        )
    }

    fn validate(&self) -> Result<(), ContentError> {
        if self.id.as_str() != ENCOUNTER_RECORD_ID {
            return Err(unsupported(
                "ENCOUNTER_RECORD_ID_UNSUPPORTED",
                format!("record id {:?} is unsupported", self.id.as_str()),
            ));
        }
        if self.record_type != ENCOUNTER_RECORD_TYPE {
            return Err(ContentError::RecordTypeUnsupported {
                record_type: self.record_type.clone(),
            });
        }
        self.data.validate()?;
        if self.source_refs.is_empty() {
            return Err(ContentError::RecordSourcesInvalid {
                record_id: self.id.to_string(),
                detail: "record must reference at least one source".to_owned(),
            });
        }
        let mut previous: Option<&str> = None;
        for source_id in &self.source_refs {
            if let Some(prev) = previous
                && compare_utf16(prev, source_id.as_str()).is_ge()
            {
                return Err(ContentError::FieldInvalid {
                    path: format!("records.{}.source_refs", self.id),
                    detail: "source_refs must be strictly sorted without duplicates".to_owned(),
                });
            }
            previous = Some(source_id.as_str());
        }
        let expected_refs = [
            SOURCE_KIT_DESCRIPTOR,
            SOURCE_HEROES,
            SOURCE_MONSTER_CATALOG,
            SOURCE_TIMINGS,
        ];
        let actual: Vec<&str> = self.source_refs.iter().map(SourceId::as_str).collect();
        if actual != expected_refs.to_vec() {
            return Err(ContentError::RecordSourcesInvalid {
                record_id: self.id.to_string(),
                detail: format!("unexpected source_refs {actual:?}"),
            });
        }
        let expected_hash = self.compute_hash()?;
        if expected_hash != self.record_hash {
            return Err(ContentError::RecordHashMismatch {
                record_id: self.id.to_string(),
                expected: expected_hash.to_string(),
                actual: self.record_hash.to_string(),
            });
        }
        Ok(())
    }

    fn to_json_value(&self) -> Value {
        let mut object = Map::new();
        object.insert("id".to_owned(), Value::String(self.id.to_string()));
        object.insert("type".to_owned(), Value::String(self.record_type.clone()));
        object.insert(
            "source_refs".to_owned(),
            Value::Array(
                self.source_refs
                    .iter()
                    .map(|source| Value::String(source.to_string()))
                    .collect(),
            ),
        );
        object.insert("data".to_owned(), self.data.to_json_value());
        object.insert(
            "record_hash".to_owned(),
            Value::String(self.record_hash.to_string()),
        );
        Value::Object(object)
    }

    fn from_json_value(value: &Value, path: &str) -> Result<Self, ContentError> {
        let object = expect_object(value, path)?;
        check_keys(
            object,
            &["id", "type", "source_refs", "data", "record_hash"],
            &["id", "type", "source_refs", "data", "record_hash"],
            path,
        )?;
        let id = RecordId::parse(expect_string(
            require_field(object, "id", path)?,
            &format!("{path}.id"),
        )?)?;
        let record_type = expect_string(
            require_field(object, "type", path)?,
            &format!("{path}.type"),
        )?
        .to_owned();
        let refs_array = expect_array(
            require_field(object, "source_refs", path)?,
            &format!("{path}.source_refs"),
        )?;
        let mut source_refs = Vec::with_capacity(refs_array.len());
        for (index, item) in refs_array.iter().enumerate() {
            source_refs.push(SourceId::parse(expect_string(
                item,
                &format!("{path}.source_refs[{index}]"),
            )?)?);
        }
        let data = NormalOpeningEncounterData::from_json_value(
            require_field(object, "data", path)?,
            &format!("{path}.data"),
        )?;
        let record_hash = Sha256Hex::parse_at(
            expect_string(
                require_field(object, "record_hash", path)?,
                &format!("{path}.record_hash"),
            )?,
            &format!("{path}.record_hash"),
        )?;
        let record = Self {
            id,
            record_type,
            source_refs,
            data,
            record_hash,
        };
        record.validate()?;
        Ok(record)
    }
}

/// Canonical portable content hash:
/// `sha256(canonical_json({reference, sources, records}))` with sources
/// sorted by id (URI excluded) and records sorted by id.
pub fn compute_encounter_content_hash(
    reference: &ReferencePin,
    sources: &[EncounterSource],
    records: &[EncounterRecord],
) -> Result<Sha256Hex, ContentError> {
    let mut sorted_sources: Vec<&EncounterSource> = sources.iter().collect();
    sorted_sources.sort_by(|a, b| compare_utf16(a.id.as_str(), b.id.as_str()));
    let source_values: Vec<Value> = sorted_sources
        .iter()
        .map(|source| source.hash_json_value())
        .collect();
    let mut sorted_records: Vec<&EncounterRecord> = records.iter().collect();
    sorted_records.sort_by(|a, b| compare_utf16(a.id.as_str(), b.id.as_str()));
    let record_values: Vec<Value> = sorted_records
        .iter()
        .map(|record| record.to_json_value())
        .collect();
    let mut object = Map::new();
    object.insert("reference".to_owned(), reference.to_json_value());
    object.insert("sources".to_owned(), Value::Array(source_values));
    object.insert("records".to_owned(), Value::Array(record_values));
    let canonical = canonical_json(&Value::Object(object))?;
    Sha256Hex::parse(&sha256_hex(canonical.as_bytes()))
}

/// Validated encounter-slice manifest (same canonical hashing conventions as
/// the shared `d2rust.content/1` pipeline).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncounterSliceManifest {
    reference: ReferencePin,
    sources: Vec<EncounterSource>,
    records: Vec<EncounterRecord>,
    content_hash: Sha256Hex,
}

impl EncounterSliceManifest {
    pub fn assemble(
        reference: ReferencePin,
        sources: Vec<EncounterSource>,
        records: Vec<EncounterRecord>,
    ) -> Result<Self, ContentError> {
        reference.validate_pinned()?;
        if sources.is_empty() {
            return Err(ContentError::MissingContent {
                detail: "encounter manifest requires at least one source".to_owned(),
            });
        }
        if records.is_empty() {
            return Err(ContentError::MissingContent {
                detail: "encounter manifest requires at least one typed record".to_owned(),
            });
        }
        let mut sources = sources;
        sources.sort_by(|a, b| compare_utf16(a.id.as_str(), b.id.as_str()));
        let mut records = records;
        records.sort_by(|a, b| compare_utf16(a.id.as_str(), b.id.as_str()));
        let content_hash = compute_encounter_content_hash(&reference, &sources, &records)?;
        let manifest = Self {
            reference,
            sources,
            records,
            content_hash,
        };
        manifest.validate()?;
        Ok(manifest)
    }

    pub fn parse_json(text: &str) -> Result<Self, ContentError> {
        let text = decode_text_source(text.as_bytes(), "encounter manifest")?;
        let value = parse_strict_json(&text)?;
        Self::from_json_value(&value)
    }

    pub fn from_json_value(value: &Value) -> Result<Self, ContentError> {
        let object = expect_object(value, "encounter manifest")?;
        check_keys(
            object,
            &["schema", "reference", "sources", "records", "content_hash"],
            &["schema", "reference", "sources", "records", "content_hash"],
            "encounter manifest",
        )?;
        let schema = expect_string(
            require_field(object, "schema", "encounter manifest")?,
            "encounter manifest.schema",
        )?;
        if schema != ENCOUNTER_MANIFEST_SCHEMA {
            return Err(ContentError::SchemaUnsupported {
                expected: ENCOUNTER_MANIFEST_SCHEMA,
                found: schema.to_owned(),
            });
        }
        let reference = parse_reference_pin(
            require_field(object, "reference", "encounter manifest")?,
            "encounter manifest.reference",
        )?;
        let content_hash = Sha256Hex::parse_at(
            expect_string(
                require_field(object, "content_hash", "encounter manifest")?,
                "encounter manifest.content_hash",
            )?,
            "encounter manifest.content_hash",
        )?;
        let sources_array = expect_array(
            require_field(object, "sources", "encounter manifest")?,
            "encounter manifest.sources",
        )?;
        if sources_array.is_empty() || sources_array.len() > MAX_INPUT_SOURCES {
            return Err(ContentError::FieldInvalid {
                path: "encounter manifest.sources".to_owned(),
                detail: "must contain 1..=4 sources".to_owned(),
            });
        }
        let mut sources = Vec::with_capacity(sources_array.len());
        for (index, item) in sources_array.iter().enumerate() {
            sources.push(EncounterSource::from_json_value(
                item,
                &format!("encounter manifest.sources[{index}]"),
            )?);
        }
        let records_array = expect_array(
            require_field(object, "records", "encounter manifest")?,
            "encounter manifest.records",
        )?;
        if records_array.is_empty() || records_array.len() > MAX_INPUT_RECORDS {
            return Err(ContentError::FieldInvalid {
                path: "encounter manifest.records".to_owned(),
                detail: "must contain exactly one record".to_owned(),
            });
        }
        let mut records = Vec::with_capacity(records_array.len());
        for (index, item) in records_array.iter().enumerate() {
            records.push(EncounterRecord::from_json_value(
                item,
                &format!("encounter manifest.records[{index}]"),
            )?);
        }
        let manifest = Self {
            reference,
            sources,
            records,
            content_hash,
        };
        manifest.validate()?;
        Ok(manifest)
    }

    pub fn reference(&self) -> &ReferencePin {
        &self.reference
    }

    pub fn sources(&self) -> &[EncounterSource] {
        &self.sources
    }

    pub fn records(&self) -> &[EncounterRecord] {
        &self.records
    }

    pub fn content_hash(&self) -> &Sha256Hex {
        &self.content_hash
    }

    pub fn record(&self, id: &str) -> Result<&EncounterRecord, ContentError> {
        let id = RecordId::parse(id)?;
        self.records
            .iter()
            .find(|record| record.id == id)
            .ok_or_else(|| ContentError::MissingContent {
                detail: format!("encounter manifest has no record {id:?}"),
            })
    }

    pub fn recompute_content_hash(&self) -> Result<Sha256Hex, ContentError> {
        compute_encounter_content_hash(&self.reference, &self.sources, &self.records)
    }

    pub fn require_verified(&self) -> Result<(), ContentError> {
        self.validate()
    }

    pub fn validate(&self) -> Result<(), ContentError> {
        self.reference.validate_pinned()?;
        if self.sources.len() != MAX_INPUT_SOURCES {
            return Err(unsupported(
                "ENCOUNTER_SOURCE_SET_INVALID",
                format!("encounter manifest must contain exactly {MAX_INPUT_SOURCES} sources"),
            ));
        }
        let mut source_ids: Vec<&str> = Vec::with_capacity(self.sources.len());
        let mut previous: Option<&str> = None;
        for (index, source) in self.sources.iter().enumerate() {
            source.validate(&format!("sources[{index}]"))?;
            if let Some(prev) = previous
                && compare_utf16(prev, source.id.as_str()).is_ge()
            {
                return Err(ContentError::FieldInvalid {
                    path: "encounter manifest.sources".to_owned(),
                    detail: "sources must be strictly sorted by id without duplicates".to_owned(),
                });
            }
            previous = Some(source.id.as_str());
            source_ids.push(source.id.as_str());
        }
        let expected_sources = [
            SOURCE_KIT_DESCRIPTOR,
            SOURCE_HEROES,
            SOURCE_MONSTER_CATALOG,
            SOURCE_TIMINGS,
        ];
        if source_ids != expected_sources.to_vec() {
            return Err(unsupported(
                "ENCOUNTER_SOURCE_SET_INVALID",
                format!("unexpected manifest sources {source_ids:?}"),
            ));
        }
        if self.records.len() != 1 {
            return Err(unsupported(
                "ENCOUNTER_RECORD_SET_INVALID",
                "encounter manifest must contain exactly one record".to_owned(),
            ));
        }
        let record = &self.records[0];
        record.validate()?;
        for source_id in record.source_refs() {
            if !self.sources.iter().any(|source| source.id == *source_id) {
                return Err(ContentError::RecordSourceMissing {
                    record_id: record.id.to_string(),
                    source_id: source_id.to_string(),
                });
            }
        }
        if record.source_refs().len() != self.sources.len() {
            return Err(ContentError::RecordSourcesInvalid {
                record_id: record.id.to_string(),
                detail: "record must reference every declared source".to_owned(),
            });
        }
        let recomputed =
            compute_encounter_content_hash(&self.reference, &self.sources, &self.records)?;
        if recomputed != self.content_hash {
            return Err(ContentError::ContentHashMismatch {
                expected: recomputed.to_string(),
                actual: self.content_hash.to_string(),
            });
        }
        Ok(())
    }

    pub fn to_json_value(&self) -> Value {
        let mut object = Map::new();
        object.insert(
            "schema".to_owned(),
            Value::String(ENCOUNTER_MANIFEST_SCHEMA.to_owned()),
        );
        object.insert("reference".to_owned(), self.reference.to_json_value());
        object.insert(
            "sources".to_owned(),
            Value::Array(
                self.sources
                    .iter()
                    .map(EncounterSource::to_json_value)
                    .collect(),
            ),
        );
        object.insert(
            "records".to_owned(),
            Value::Array(
                self.records
                    .iter()
                    .map(EncounterRecord::to_json_value)
                    .collect(),
            ),
        );
        object.insert(
            "content_hash".to_owned(),
            Value::String(self.content_hash.to_string()),
        );
        Value::Object(object)
    }

    pub fn to_canonical_json(&self) -> Result<String, ContentError> {
        self.validate()?;
        canonical_json(&self.to_json_value())
    }

    pub fn to_canonical_json_line(&self) -> Result<String, ContentError> {
        let mut text = self.to_canonical_json()?;
        text.push('\n');
        Ok(text)
    }
}

/// Import a validated `d2rust.encounter-input/1` spec through a host-provided
/// byte provider, verify every declared source hash/bytes and build/role
/// binding, extract the typed opening slice and assemble its manifest.
pub fn import_normal_opening_encounter_text(
    input_text: &str,
    provider: &dyn EncounterInputProvider,
) -> Result<EncounterSliceManifest, ContentError> {
    let input = parse_encounter_input(input_text)?;
    input.reference().validate_pinned()?;
    let mut sources = Vec::with_capacity(input.sources().len());
    let mut values: BTreeMap<String, Value> = BTreeMap::new();
    for spec in input.sources() {
        let bytes = provider.read_encounter_source(spec)?;
        if bytes.len() > MAX_SOURCE_BYTES {
            return Err(unsupported(
                "SOURCE_TOO_LARGE",
                format!(
                    "source {} ({}) is {} bytes, above the {MAX_SOURCE_BYTES}-byte limit",
                    spec.id(),
                    spec.uri(),
                    bytes.len()
                ),
            ));
        }
        let source = EncounterSource::from_verified_spec(spec, bytes.as_slice())?;
        let label = format!("source {} ({})", source.id(), source.uri());
        let text = decode_text_source(bytes.as_slice(), &label)?;
        let value = match parse_strict_json(&text) {
            Ok(value) => value,
            Err(ContentError::Duplicate { kind, key }) => {
                return Err(ContentError::Duplicate { kind, key });
            }
            Err(ContentError::Json { detail }) => {
                return Err(unsupported(
                    "SOURCE_JSON_INVALID",
                    format!("{label}: source is not valid strict JSON: {detail}"),
                ));
            }
            Err(other) => return Err(other),
        };
        values.insert(source.id().to_string(), value);
        sources.push(source);
    }
    let catalog =
        values
            .get(SOURCE_MONSTER_CATALOG)
            .ok_or_else(|| ContentError::MissingContent {
                detail: "missing verified monster catalog source".to_owned(),
            })?;
    let timings = values
        .get(SOURCE_TIMINGS)
        .ok_or_else(|| ContentError::MissingContent {
            detail: "missing verified timings source".to_owned(),
        })?;
    let classes = values
        .get(SOURCE_HEROES)
        .ok_or_else(|| ContentError::MissingContent {
            detail: "missing verified hero frame metadata source".to_owned(),
        })?;
    let kit = values
        .get(SOURCE_KIT_DESCRIPTOR)
        .ok_or_else(|| ContentError::MissingContent {
            detail: "missing verified kit descriptor source".to_owned(),
        })?;
    let data = extract_normal_opening_data(catalog, timings, classes, kit, input.reference())?;
    let record = EncounterRecord::new(
        input.record().id().clone(),
        input.record().record_type().to_owned(),
        input.record().source_refs().to_vec(),
        data,
    )?;
    EncounterSliceManifest::assemble(input.reference().clone(), sources, vec![record])
}
