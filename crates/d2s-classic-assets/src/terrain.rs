//! Typed `tiles.json` terrain manifest, deterministic floor-tile selection and
//! atlas cell geometry.
//!
//! # Evidence
//!
//! The bounded classic snapshot ships `tiles.json` with `areas` keyed by area
//! slug. Each area has `file` (the tile atlas PNG under `tiles/`), `levelType`,
//! ordered `slots` (`share`, optional-source `file`/`main`/`sub` DT1 metadata),
//! ordered `tiles` (`x`, `y`, `slot`, `rarity`, optional `material`), optional
//! `paths` (`slotNumber -> slotNumber`) and optional `borders` (target area ->
//! `{x, y, corners, kind}` cut pieces).
//!
//! The original TypeScript sources were read from the pinned read-only
//! reference kit `d2-survivors-web/work/build/web/kit/modules.json.gz`
//! (embedded source maps): `/src/game/ground.ts` (`cumulativeWeights`,
//! `pathTiles`, `Ground.tileOn`, `Ground.layout`, `pick`) and
//! `/src/game/borderEdge.ts` (`hash(tx, ty)`, `borderDistance`, `edgeOffset`,
//! `tileCorners`, `wholeTileInNext`). The matching compiled behavior is also
//! visible in the deminified bundle `report-DaUouwmX.js`. The exact rules
//! implemented here are:
//!
//! * Tile cells are `160x80` pixels inside an atlas with stride `162x82`
//!   (`TILE_CELL_WIDTH`/`TILE_CELL_HEIGHT`/`TILE_STRIDE_X`/`TILE_STRIDE_Y`).
//! * `Ground.layout` lays lattice cell `(tx, ty)` at
//!   `sprite.position = (col*80 - 80, row*40 - 40)` with `col = tx - ty`,
//!   `row = tx + ty`, i.e. the tile center is
//!   `(80 * (tx - ty - 1), 40 * (tx + ty - 1))` in right/down pixels.
//! * Slot-weighted cumulative rarity (`cumulativeWeights`): each tile's weight
//!   is `slots[tile.slot].share * (rarity / slotRaritySum)` when its slot's
//!   rarity sum is positive, else `share / slotTileCount`. Weights are summed
//!   in manifest order, divided by the total in order, and the last positive
//!   weight's cumulative entry is pinned to `1.0`. Selection (`pick`) returns
//!   the first index whose cumulative entry is greater than the cell hash,
//!   scanning left to right.
//! * The cell hash is `hash(tx, ty)` from `borderEdge.ts` (also called by
//!   `ground.ts`): wrapping 32-bit `Math.imul` mixer with constants
//!   `0x27d4eb2d` (tx), `0x165667b1` (ty), `0x85ebca6b` (shift 15) and
//!   `0xc2b2ae35` (shift 13), returning `((h ^ (h >>> 16)) >>> 0) / 2^32`.
//! * `paths` override (`Ground.tileOn`): when a runtime path-network slot is
//!   supplied and maps to tiles, the path tile is chosen with
//!   `floor(hash(ty + 41, tx - 13) * pathTileCount)` instead of the weighted
//!   cumulative table. Deriving the runtime walkable path network is outside
//!   this manifest module; the probe passes `None`, which is exactly the
//!   reference `pathsOf(...) == null` / `netOf` branch.
//! * Border blending (`borderDistance`/`edgeOffset`/`tileCorners`/
//!   `wholeTileInNext`, plus the border-piece selection hash in
//!   `ground.ts`) is *not* implemented here: areas carrying `borders` are
//!   explicitly rejected by [`TerrainArea::ensure_floor_probe_supported`] with
//!   `UnsupportedFloor` rather than approximated. The two-input `hash` needed
//!   for that work is [`floor_cell_hash`].
//!
//! All parsing is strict: unknown fields, wrong JSON shapes, non-finite or
//! negative shares, out-of-range slot indices, non-integer coordinates,
//! bidirectional path maps with bad keys and unknown border kinds are typed
//! errors. No randomness is used; hashing and selection are deterministic CPU
//! arithmetic using checked conversions (no `Math.random`, no wall clock).

use std::collections::BTreeMap;
use std::fmt;

use serde_json::{Map, Value};

use crate::geometry::{PixelSize, URect};
use crate::path::{AssetPathError, AssetRelPath};

/// Version of this typed terrain manifest/selection interface.
pub const TERRAIN_API_VERSION: u32 = 1;
/// Width of one source tile cell in the terrain atlas.
pub const TILE_CELL_WIDTH: u32 = 160;
/// Height of one source tile cell in the terrain atlas.
pub const TILE_CELL_HEIGHT: u32 = 80;
/// Horizontal atlas stride between tile cell origins.
pub const TILE_STRIDE_X: u32 = 162;
/// Vertical atlas stride between tile cell origins.
pub const TILE_STRIDE_Y: u32 = 82;
/// Half-width step used by the logical tile center formula.
pub const TILE_CENTER_X_STEP: i64 = 80;
/// Half-height step used by the logical tile center formula.
pub const TILE_CENTER_Y_STEP: i64 = 40;
/// Upper bound on areas accepted from one manifest.
pub const MAX_TERRAIN_AREAS: usize = 256;
/// Upper bound on slots per area.
pub const MAX_TERRAIN_SLOTS: usize = 1024;
/// Upper bound on tiles per area.
pub const MAX_TERRAIN_TILES: usize = 4096;
/// Upper bound on border entries per area.
pub const MAX_TERRAIN_BORDER_ENTRIES: usize = 1024;
/// Upper bound on path map entries per area.
pub const MAX_TERRAIN_PATH_ENTRIES: usize = 1024;

/// Typed terrain manifest/selection failure. No malformed or unsupported
/// terrain silently falls back to a synthetic tile or color.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerrainError {
    Json(String),
    NotAnObject {
        subject: &'static str,
    },
    MissingField {
        subject: String,
        field: String,
    },
    UnknownField {
        subject: String,
        field: String,
    },
    InvalidField {
        subject: String,
        field: String,
        reason: String,
    },
    Path {
        subject: String,
        field: String,
        source: AssetPathError,
    },
    LimitExceeded {
        subject: String,
        limit: usize,
        actual: usize,
    },
    ArithmeticOverflow {
        subject: String,
    },
    ValueOutOfRange {
        subject: String,
        reason: String,
    },
    MissingArea {
        area: String,
    },
    UnsupportedFloor {
        area: String,
        reason: String,
    },
}

impl fmt::Display for TerrainError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Json(reason) => write!(f, "terrain JSON error: {reason}"),
            Self::NotAnObject { subject } => write!(f, "terrain {subject} must be a JSON object"),
            Self::MissingField { subject, field } => {
                write!(f, "terrain {subject} is missing required field {field}")
            }
            Self::UnknownField { subject, field } => {
                write!(f, "terrain {subject} has unknown field {field}")
            }
            Self::InvalidField {
                subject,
                field,
                reason,
            } => write!(f, "terrain {subject}.{field} is invalid: {reason}"),
            Self::Path {
                subject,
                field,
                source,
            } => write!(
                f,
                "terrain {subject}.{field} is not a portable path: {source}"
            ),
            Self::LimitExceeded {
                subject,
                limit,
                actual,
            } => write!(
                f,
                "terrain {subject} has {actual} entries, limit is {limit}"
            ),
            Self::ArithmeticOverflow { subject } => {
                write!(f, "terrain {subject} arithmetic overflowed")
            }
            Self::ValueOutOfRange { subject, reason } => {
                write!(f, "terrain {subject} out of range: {reason}")
            }
            Self::MissingArea { area } => write!(f, "terrain manifest has no area {area:?}"),
            Self::UnsupportedFloor { area, reason } => {
                write!(
                    f,
                    "terrain floor rendering for area {area:?} is unsupported: {reason}"
                )
            }
        }
    }
}

impl std::error::Error for TerrainError {}

/// Optional DT1 source reference carried by a slot (`file`, `main`, `sub`).
/// It is metadata for later border-edge handling; floor selection only uses
/// `share`, but the fields are still validated strictly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerrainSlotSource {
    pub file: AssetRelPath,
    pub main: u32,
    pub sub: u32,
}

/// One manifest slot (`share` plus DT1 source metadata).
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainSlot {
    pub share: f64,
    pub source: TerrainSlotSource,
}

/// One atlas tile entry. `material` is preserved when present but is not part
/// of the evidenced floor slot-weighted selection rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerrainTile {
    pub x: u32,
    pub y: u32,
    pub slot: u32,
    pub rarity: u32,
    pub material: Option<u32>,
}

/// Border cut-piece kind evidenced by `tiles.json` and the bundle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerrainBorderKind {
    Cut,
    D2,
    Halves,
}

impl TerrainBorderKind {
    fn parse(raw: &str, subject: &str, field: &str) -> Result<Self, TerrainError> {
        match raw {
            "cut" => Ok(Self::Cut),
            "d2" => Ok(Self::D2),
            "halves" => Ok(Self::Halves),
            other => Err(TerrainError::InvalidField {
                subject: subject.to_string(),
                field: field.to_string(),
                reason: format!("unknown border kind {other:?}"),
            }),
        }
    }
}

/// One border cut-piece entry (`corners` is a 1..=15 nibble mask).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerrainBorderTile {
    pub x: u32,
    pub y: u32,
    pub corners: u32,
    pub kind: TerrainBorderKind,
}

/// One area from `tiles.json`.
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainArea {
    pub file: AssetRelPath,
    pub level_type: String,
    pub slots: Vec<TerrainSlot>,
    pub tiles: Vec<TerrainTile>,
    /// `paths` mapping (slot key -> slot value), validated to be < slots.len().
    pub paths: Option<BTreeMap<u32, u32>>,
    /// Border cut pieces keyed by the target area (§ border-edge blending is
    /// explicitly unsupported for the floor probe when this is present).
    pub borders: Option<BTreeMap<String, Vec<TerrainBorderTile>>>,
}

/// Parsed `tiles.json`.
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainManifest {
    pub areas: BTreeMap<String, TerrainArea>,
}

impl TerrainManifest {
    /// Parse and strictly validate a `tiles.json` document.
    pub fn from_json_bytes(bytes: &[u8]) -> Result<Self, TerrainError> {
        let value: Value = serde_json::from_slice(bytes)
            .map_err(|error| TerrainError::Json(format!("tiles.json: {error}")))?;
        Self::from_value(&value)
    }

    /// Parse and strictly validate an already-decoded `tiles.json` value.
    pub fn from_value(value: &Value) -> Result<Self, TerrainError> {
        let root = value.as_object().ok_or(TerrainError::NotAnObject {
            subject: "tiles.json",
        })?;
        check_only_keys(root, "tiles.json", &["areas"])?;
        let areas_value = root
            .get("areas")
            .ok_or_else(|| TerrainError::MissingField {
                subject: "tiles.json".to_string(),
                field: "areas".to_string(),
            })?;
        let areas_obj = areas_value.as_object().ok_or(TerrainError::NotAnObject {
            subject: "tiles.json.areas",
        })?;
        if areas_obj.len() > MAX_TERRAIN_AREAS {
            return Err(TerrainError::LimitExceeded {
                subject: "tiles.json.areas".to_string(),
                limit: MAX_TERRAIN_AREAS,
                actual: areas_obj.len(),
            });
        }
        let mut areas = BTreeMap::new();
        for (area_id, area_value) in areas_obj {
            if area_id.is_empty() {
                return Err(TerrainError::InvalidField {
                    subject: "tiles.json.areas".to_string(),
                    field: "area id".to_string(),
                    reason: "area id must not be empty".to_string(),
                });
            }
            let area = parse_area(area_id, area_value)?;
            areas.insert(area_id.clone(), area);
        }
        Ok(Self { areas })
    }

    pub fn area(&self, area_id: &str) -> Option<&TerrainArea> {
        self.areas.get(area_id)
    }

    /// Look up one area or return a typed `MissingArea`.
    pub fn require_area(&self, area_id: &str) -> Result<&TerrainArea, TerrainError> {
        self.areas
            .get(area_id)
            .ok_or_else(|| TerrainError::MissingArea {
                area: area_id.to_string(),
            })
    }
}

fn parse_area(area_id: &str, value: &Value) -> Result<TerrainArea, TerrainError> {
    let subject = format!("tiles.json.areas.{area_id}");
    let obj = value.as_object().ok_or(TerrainError::NotAnObject {
        subject: "tiles.json.areas entry",
    })?;
    check_only_keys(
        obj,
        &subject,
        &["file", "levelType", "slots", "tiles", "paths", "borders"],
    )?;
    let file_raw = required_str(obj, &subject, "file")?;
    let file = AssetRelPath::parse(file_raw).map_err(|source| TerrainError::Path {
        subject: subject.clone(),
        field: "file".to_string(),
        source,
    })?;
    let level_type = required_str(obj, &subject, "levelType")?.to_string();
    let slots_raw = required_array(obj, &subject, "slots")?;
    if slots_raw.is_empty() {
        return Err(TerrainError::InvalidField {
            subject: subject.clone(),
            field: "slots".to_string(),
            reason: "must contain at least one slot".to_string(),
        });
    }
    if slots_raw.len() > MAX_TERRAIN_SLOTS {
        return Err(TerrainError::LimitExceeded {
            subject: format!("{subject}.slots"),
            limit: MAX_TERRAIN_SLOTS,
            actual: slots_raw.len(),
        });
    }
    let mut slots = Vec::with_capacity(slots_raw.len());
    for (index, slot_value) in slots_raw.iter().enumerate() {
        slots.push(parse_slot(&subject, index, slot_value)?);
    }
    let tiles_raw = required_array(obj, &subject, "tiles")?;
    if tiles_raw.is_empty() {
        return Err(TerrainError::InvalidField {
            subject: subject.clone(),
            field: "tiles".to_string(),
            reason: "must contain at least one tile".to_string(),
        });
    }
    if tiles_raw.len() > MAX_TERRAIN_TILES {
        return Err(TerrainError::LimitExceeded {
            subject: format!("{subject}.tiles"),
            limit: MAX_TERRAIN_TILES,
            actual: tiles_raw.len(),
        });
    }
    let mut tiles = Vec::with_capacity(tiles_raw.len());
    for (index, tile_value) in tiles_raw.iter().enumerate() {
        let tile = parse_tile(&subject, index, tile_value)?;
        if tile.slot as usize >= slots.len() {
            return Err(TerrainError::InvalidField {
                subject: format!("{subject}.tiles[{index}]"),
                field: "slot".to_string(),
                reason: format!(
                    "slot {} is out of bounds for {} slots",
                    tile.slot,
                    slots.len()
                ),
            });
        }
        tiles.push(tile);
    }
    let paths = match obj.get("paths") {
        Some(value) => Some(parse_paths(&subject, value, slots.len())?),
        None => None,
    };
    let borders = match obj.get("borders") {
        Some(value) => Some(parse_borders(&subject, value)?),
        None => None,
    };
    Ok(TerrainArea {
        file,
        level_type,
        slots,
        tiles,
        paths,
        borders,
    })
}

fn parse_slot(
    area_subject: &str,
    index: usize,
    value: &Value,
) -> Result<TerrainSlot, TerrainError> {
    let subject = format!("{area_subject}.slots[{index}]");
    let obj = value.as_object().ok_or(TerrainError::NotAnObject {
        subject: "tiles.json slot",
    })?;
    check_only_keys(obj, &subject, &["share", "file", "main", "sub"])?;
    let share_value = obj.get("share").ok_or_else(|| TerrainError::MissingField {
        subject: subject.clone(),
        field: "share".to_string(),
    })?;
    let share = share_value
        .as_f64()
        .ok_or_else(|| TerrainError::InvalidField {
            subject: subject.clone(),
            field: "share".to_string(),
            reason: "must be a JSON number".to_string(),
        })?;
    if !share.is_finite() || share < 0.0 {
        return Err(TerrainError::InvalidField {
            subject: subject.clone(),
            field: "share".to_string(),
            reason: "must be finite and non-negative".to_string(),
        });
    }
    let file_raw = required_str(obj, &subject, "file")?;
    let file = AssetRelPath::parse(file_raw).map_err(|source| TerrainError::Path {
        subject: subject.clone(),
        field: "file".to_string(),
        source,
    })?;
    let main = required_u32(obj, &subject, "main")?;
    let sub = required_u32(obj, &subject, "sub")?;
    Ok(TerrainSlot {
        share,
        source: TerrainSlotSource { file, main, sub },
    })
}

fn parse_tile(
    area_subject: &str,
    index: usize,
    value: &Value,
) -> Result<TerrainTile, TerrainError> {
    let subject = format!("{area_subject}.tiles[{index}]");
    let obj = value.as_object().ok_or(TerrainError::NotAnObject {
        subject: "tiles.json tile",
    })?;
    check_only_keys(obj, &subject, &["x", "y", "slot", "rarity", "material"])?;
    let x = required_u32(obj, &subject, "x")?;
    let y = required_u32(obj, &subject, "y")?;
    if x % TILE_STRIDE_X != 0 {
        return Err(TerrainError::InvalidField {
            subject: subject.clone(),
            field: "x".to_string(),
            reason: format!("x offset {x} is not aligned to atlas stride {TILE_STRIDE_X}"),
        });
    }
    if y % TILE_STRIDE_Y != 0 {
        return Err(TerrainError::InvalidField {
            subject: subject.clone(),
            field: "y".to_string(),
            reason: format!("y offset {y} is not aligned to atlas stride {TILE_STRIDE_Y}"),
        });
    }
    let slot = required_u32(obj, &subject, "slot")?;
    let rarity = required_u32(obj, &subject, "rarity")?;
    let material = match obj.get("material") {
        Some(value) => Some(
            value
                .as_u64()
                .and_then(|number| u32::try_from(number).ok())
                .ok_or_else(|| TerrainError::InvalidField {
                    subject: subject.clone(),
                    field: "material".to_string(),
                    reason: "must be a non-negative u32 integer".to_string(),
                })?,
        ),
        None => None,
    };
    Ok(TerrainTile {
        x,
        y,
        slot,
        rarity,
        material,
    })
}

fn parse_paths(
    area_subject: &str,
    value: &Value,
    slot_count: usize,
) -> Result<BTreeMap<u32, u32>, TerrainError> {
    let subject = format!("{area_subject}.paths");
    let obj = value.as_object().ok_or(TerrainError::NotAnObject {
        subject: "tiles.json paths",
    })?;
    if obj.len() > MAX_TERRAIN_PATH_ENTRIES {
        return Err(TerrainError::LimitExceeded {
            subject,
            limit: MAX_TERRAIN_PATH_ENTRIES,
            actual: obj.len(),
        });
    }
    let mut paths = BTreeMap::new();
    for (key_raw, value) in obj {
        let key = key_raw
            .parse::<u32>()
            .map_err(|_| TerrainError::InvalidField {
                subject: subject.clone(),
                field: key_raw.clone(),
                reason: "path key must be a non-negative u32 integer".to_string(),
            })?;
        if key.to_string() != *key_raw {
            return Err(TerrainError::InvalidField {
                subject: subject.clone(),
                field: key_raw.clone(),
                reason: "path key must be a canonical decimal u32".to_string(),
            });
        }
        let slot_value = value
            .as_u64()
            .and_then(|number| u32::try_from(number).ok())
            .ok_or_else(|| TerrainError::InvalidField {
                subject: subject.clone(),
                field: key_raw.clone(),
                reason: "path value must be a non-negative u32 integer".to_string(),
            })?;
        if slot_value as usize >= slot_count {
            return Err(TerrainError::InvalidField {
                subject: subject.clone(),
                field: key_raw.clone(),
                reason: format!("path value {slot_value} is out of bounds for {slot_count} slots"),
            });
        }
        paths.insert(key, slot_value);
    }
    Ok(paths)
}

fn parse_borders(
    area_subject: &str,
    value: &Value,
) -> Result<BTreeMap<String, Vec<TerrainBorderTile>>, TerrainError> {
    let subject = format!("{area_subject}.borders");
    let obj = value.as_object().ok_or(TerrainError::NotAnObject {
        subject: "tiles.json borders",
    })?;
    let mut borders = BTreeMap::new();
    let mut total = 0usize;
    for (target, entries_value) in obj {
        if target.is_empty() {
            return Err(TerrainError::InvalidField {
                subject: subject.clone(),
                field: "target".to_string(),
                reason: "border target area id must not be empty".to_string(),
            });
        }
        let entries = entries_value.as_array().ok_or(TerrainError::NotAnObject {
            subject: "tiles.json border list",
        })?;
        total =
            total
                .checked_add(entries.len())
                .ok_or_else(|| TerrainError::ArithmeticOverflow {
                    subject: subject.clone(),
                })?;
        if total > MAX_TERRAIN_BORDER_ENTRIES {
            return Err(TerrainError::LimitExceeded {
                subject: subject.clone(),
                limit: MAX_TERRAIN_BORDER_ENTRIES,
                actual: total,
            });
        }
        let mut parsed = Vec::with_capacity(entries.len());
        for (index, entry) in entries.iter().enumerate() {
            let entry_subject = format!("{subject}.{target}[{index}]");
            let entry_obj = entry.as_object().ok_or(TerrainError::NotAnObject {
                subject: "tiles.json border entry",
            })?;
            check_only_keys(entry_obj, &entry_subject, &["x", "y", "corners", "kind"])?;
            let x = required_u32(entry_obj, &entry_subject, "x")?;
            let y = required_u32(entry_obj, &entry_subject, "y")?;
            if x % TILE_STRIDE_X != 0 || y % TILE_STRIDE_Y != 0 {
                return Err(TerrainError::InvalidField {
                    subject: entry_subject,
                    field: "x/y".to_string(),
                    reason: format!(
                        "border rect origin ({x},{y}) is not aligned to stride {TILE_STRIDE_X}x{TILE_STRIDE_Y}"
                    ),
                });
            }
            let corners = required_u32(entry_obj, &entry_subject, "corners")?;
            if !(1..=15).contains(&corners) {
                return Err(TerrainError::InvalidField {
                    subject: entry_subject,
                    field: "corners".to_string(),
                    reason: format!("corner mask {corners} is outside 1..=15"),
                });
            }
            let kind_raw = required_str(entry_obj, &entry_subject, "kind")?;
            let kind = TerrainBorderKind::parse(kind_raw, &entry_subject, "kind")?;
            parsed.push(TerrainBorderTile {
                x,
                y,
                corners,
                kind,
            });
        }
        borders.insert(target.clone(), parsed);
    }
    Ok(borders)
}

impl TerrainArea {
    /// Verify this area can be rendered by the bounded slot-weighted floor
    /// probe. Areas with border cut pieces (which need the unimplemented
    /// border-edge/radius selector) are explicitly unsupported instead of
    /// approximated.
    pub fn ensure_floor_probe_supported(&self, area_id: &str) -> Result<(), TerrainError> {
        if self
            .borders
            .as_ref()
            .is_some_and(|borders| borders.values().any(|entries| !entries.is_empty()))
        {
            return Err(TerrainError::UnsupportedFloor {
                area: area_id.to_string(),
                reason: "border blending metadata requires the unimplemented border-edge selector"
                    .to_string(),
            });
        }
        let _ = self.cumulative_weights()?;
        Ok(())
    }

    /// Compute the exact slot-weighted cumulative distribution used by selection.
    ///
    /// Arithmetic order mirrors the evidenced reference (`fn48`): iterate tiles
    /// in manifest order, sum slot rarity in manifest order, accumulate weights
    /// in order, normalize by the total in order, and pin the last positive
    /// weight's cumulative entry to `1.0`.
    pub fn cumulative_weights(&self) -> Result<Vec<f64>, TerrainError> {
        if self.tiles.is_empty() {
            return Err(TerrainError::InvalidField {
                subject: "terrain area".to_string(),
                field: "tiles".to_string(),
                reason: "cannot compute cumulative weights for zero tiles".to_string(),
            });
        }
        let mut weights = Vec::with_capacity(self.tiles.len());
        for tile in &self.tiles {
            let mut same_slot_count = 0usize;
            let mut rarity_sum = 0.0f64;
            for candidate in &self.tiles {
                if candidate.slot == tile.slot {
                    same_slot_count += 1;
                    rarity_sum += f64::from(candidate.rarity);
                }
            }
            let share = self
                .slots
                .get(tile.slot as usize)
                .map(|slot| slot.share)
                .unwrap_or(0.0);
            let within_slot = if rarity_sum > 0.0 {
                f64::from(tile.rarity) / rarity_sum
            } else {
                1.0 / same_slot_count as f64
            };
            let weight = share * within_slot;
            if !weight.is_finite() || weight < 0.0 {
                return Err(TerrainError::ValueOutOfRange {
                    subject: "terrain tile weight".to_string(),
                    reason: format!("weight {weight} is not finite and non-negative"),
                });
            }
            weights.push(weight);
        }
        let mut total = 0.0f64;
        for weight in &weights {
            total += *weight;
        }
        if !total.is_finite() || total <= 0.0 {
            return Err(TerrainError::ValueOutOfRange {
                subject: "terrain slot share total".to_string(),
                reason: format!("total weight {total} must be finite and positive"),
            });
        }
        let mut running = 0.0f64;
        let mut cumulative = Vec::with_capacity(weights.len());
        for weight in &weights {
            running += *weight / total;
            if !running.is_finite() {
                return Err(TerrainError::ValueOutOfRange {
                    subject: "terrain cumulative weights".to_string(),
                    reason: "cumulative value is not finite".to_string(),
                });
            }
            cumulative.push(running);
        }
        if let Some(last_positive) = weights.iter().rposition(|weight| *weight > 0.0) {
            cumulative[last_positive] = 1.0;
        }
        Ok(cumulative)
    }

    /// Select the manifest tile index for integer cell `(tx, ty)`.
    ///
    /// `path_slot` carries the runtime walkable path-network slot for this
    /// cell when available; `None` is the reference `pathsOf == null` branch
    /// and uses the slot-weighted cumulative table.
    pub fn select_tile_index(
        &self,
        tx: i32,
        ty: i32,
        path_slot: Option<u32>,
    ) -> Result<usize, TerrainError> {
        if let Some(path_slot) = path_slot
            && let Some(inner_slot) = self.paths.as_ref().and_then(|paths| paths.get(&path_slot))
        {
            let path_tiles: Vec<usize> = self
                .tiles
                .iter()
                .enumerate()
                .filter(|(_, tile)| tile.slot == *inner_slot)
                .map(|(index, _)| index)
                .collect();
            if !path_tiles.is_empty() {
                let hash_x =
                    ty.checked_add(41)
                        .ok_or_else(|| TerrainError::ArithmeticOverflow {
                            subject: "path hash ty + 41".to_string(),
                        })?;
                let hash_y =
                    tx.checked_sub(13)
                        .ok_or_else(|| TerrainError::ArithmeticOverflow {
                            subject: "path hash tx - 13".to_string(),
                        })?;
                let hash = floor_cell_hash(hash_x, hash_y);
                let scaled = hash * path_tiles.len() as f64;
                let chosen = scaled.floor();
                if !chosen.is_finite() || chosen < 0.0 || chosen >= path_tiles.len() as f64 {
                    return Err(TerrainError::ValueOutOfRange {
                        subject: "path tile selection".to_string(),
                        reason: format!(
                            "hash-derived index {chosen} is outside 0..{}",
                            path_tiles.len()
                        ),
                    });
                }
                return Ok(path_tiles[chosen as usize]);
            }
        }
        let cumulative = self.cumulative_weights()?;
        let hash = floor_cell_hash(tx, ty);
        let mut index = 0usize;
        while index < cumulative.len() - 1 && hash >= cumulative[index] {
            index += 1;
        }
        Ok(index)
    }

    /// Select the manifest tile for integer cell `(tx, ty)`.
    pub fn select_floor_tile(
        &self,
        tx: i32,
        ty: i32,
        path_slot: Option<u32>,
    ) -> Result<(usize, TerrainTile), TerrainError> {
        let index = self.select_tile_index(tx, ty, path_slot)?;
        let tile = *self
            .tiles
            .get(index)
            .ok_or_else(|| TerrainError::ValueOutOfRange {
                subject: "terrain tile selection".to_string(),
                reason: format!("selected index {index} is out of bounds"),
            })?;
        Ok((index, tile))
    }

    /// Validate and return the source atlas rect for one manifest tile.
    ///
    /// Cells are `160x80` at stride-aligned `(x, y)` and must fit fully inside
    /// the decoded atlas page.
    pub fn tile_source_rect(
        &self,
        tile_index: usize,
        atlas_size: PixelSize,
    ) -> Result<URect, TerrainError> {
        let tile = self
            .tiles
            .get(tile_index)
            .ok_or_else(|| TerrainError::ValueOutOfRange {
                subject: "terrain tile index".to_string(),
                reason: format!(
                    "tile index {tile_index} is out of bounds for {} tiles",
                    self.tiles.len()
                ),
            })?;
        if atlas_size.width == 0 || atlas_size.height == 0 {
            return Err(TerrainError::ValueOutOfRange {
                subject: "terrain atlas size".to_string(),
                reason: "atlas width and height must be non-zero".to_string(),
            });
        }
        let right = tile.x.checked_add(TILE_CELL_WIDTH).ok_or_else(|| {
            TerrainError::ArithmeticOverflow {
                subject: "tile source right edge".to_string(),
            }
        })?;
        let bottom = tile.y.checked_add(TILE_CELL_HEIGHT).ok_or_else(|| {
            TerrainError::ArithmeticOverflow {
                subject: "tile source bottom edge".to_string(),
            }
        })?;
        if right > atlas_size.width || bottom > atlas_size.height {
            return Err(TerrainError::ValueOutOfRange {
                subject: format!("tile[{tile_index}] source rect"),
                reason: format!(
                    "rect ({},{}) {}x{} leaves {}x{} atlas",
                    tile.x,
                    tile.y,
                    TILE_CELL_WIDTH,
                    TILE_CELL_HEIGHT,
                    atlas_size.width,
                    atlas_size.height
                ),
            });
        }
        Ok(URect::new(
            tile.x,
            tile.y,
            TILE_CELL_WIDTH,
            TILE_CELL_HEIGHT,
        ))
    }
}

/// Center of integer logical tile cell `(tx, ty)` in right/down logical pixels:
/// `(80 * (tx - ty - 1), 40 * (tx + ty - 1))`.
pub fn tile_center(tx: i32, ty: i32) -> Result<(i32, i32), TerrainError> {
    let tx64 = i64::from(tx);
    let ty64 = i64::from(ty);
    let x = tx64
        .checked_sub(ty64)
        .and_then(|diff| diff.checked_sub(1))
        .and_then(|diff| diff.checked_mul(TILE_CENTER_X_STEP))
        .ok_or_else(|| TerrainError::ArithmeticOverflow {
            subject: "tile center x".to_string(),
        })?;
    let y = tx64
        .checked_add(ty64)
        .and_then(|sum| sum.checked_sub(1))
        .and_then(|sum| sum.checked_mul(TILE_CENTER_Y_STEP))
        .ok_or_else(|| TerrainError::ArithmeticOverflow {
            subject: "tile center y".to_string(),
        })?;
    let x = i32::try_from(x).map_err(|_| TerrainError::ValueOutOfRange {
        subject: "tile center x".to_string(),
        reason: format!("{x} does not fit i32"),
    })?;
    let y = i32::try_from(y).map_err(|_| TerrainError::ValueOutOfRange {
        subject: "tile center y".to_string(),
        reason: format!("{y} does not fit i32"),
    })?;
    Ok((x, y))
}

/// Two-input cell hash `hash(tx, ty)` from `borderEdge.ts` / `ground.ts`:
/// wrapping 32-bit `imul` mixer normalized to `[0, 1)` (hex constants
/// `0x27d4eb2d`, `0x165667b1`, `0x85ebca6b`, `0xc2b2ae35`).
pub fn floor_cell_hash(tx: i32, ty: i32) -> f64 {
    let mut hash = tx.wrapping_mul(668_265_261) ^ ty.wrapping_mul(374_761_393);
    hash = (hash ^ js_logical_shr(hash, 15)).wrapping_mul(2_246_822_507u32 as i32);
    hash = (hash ^ js_logical_shr(hash, 13)).wrapping_mul(3_266_489_909u32 as i32);
    let bits = (hash ^ js_logical_shr(hash, 16)) as u32;
    f64::from(bits) / 4_294_967_296.0
}

fn js_logical_shr(value: i32, shift: u32) -> i32 {
    ((value as u32) >> shift) as i32
}

fn check_only_keys(
    obj: &Map<String, Value>,
    subject: &str,
    allowed: &[&str],
) -> Result<(), TerrainError> {
    for key in obj.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(TerrainError::UnknownField {
                subject: subject.to_string(),
                field: key.clone(),
            });
        }
    }
    Ok(())
}

fn required_array<'a>(
    obj: &'a Map<String, Value>,
    subject: &str,
    field: &str,
) -> Result<&'a Vec<Value>, TerrainError> {
    obj.get(field)
        .ok_or_else(|| TerrainError::MissingField {
            subject: subject.to_string(),
            field: field.to_string(),
        })?
        .as_array()
        .ok_or_else(|| TerrainError::InvalidField {
            subject: subject.to_string(),
            field: field.to_string(),
            reason: "must be an array".to_string(),
        })
}

fn required_str<'a>(
    obj: &'a Map<String, Value>,
    subject: &str,
    field: &str,
) -> Result<&'a str, TerrainError> {
    obj.get(field)
        .ok_or_else(|| TerrainError::MissingField {
            subject: subject.to_string(),
            field: field.to_string(),
        })?
        .as_str()
        .ok_or_else(|| TerrainError::InvalidField {
            subject: subject.to_string(),
            field: field.to_string(),
            reason: "must be a string".to_string(),
        })
}

fn required_u32(obj: &Map<String, Value>, subject: &str, field: &str) -> Result<u32, TerrainError> {
    let value = obj
        .get(field)
        .ok_or_else(|| TerrainError::MissingField {
            subject: subject.to_string(),
            field: field.to_string(),
        })?
        .as_u64()
        .ok_or_else(|| TerrainError::InvalidField {
            subject: subject.to_string(),
            field: field.to_string(),
            reason: "must be a non-negative integer".to_string(),
        })?;
    u32::try_from(value).map_err(|_| TerrainError::InvalidField {
        subject: subject.to_string(),
        field: field.to_string(),
        reason: "exceeds u32".to_string(),
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn sample_manifest() -> Value {
        json!({
            "areas": {
                "moor": {
                    "file": "tiles/moor.png",
                    "levelType": "Act 1 - Wilderness",
                    "slots": [
                        {"share": 1, "file": "Act1/Town/Floor.dt1", "main": 0, "sub": 0},
                        {"share": 0, "file": "Act1/Town/Floor.dt1", "main": 0, "sub": 1},
                        {"share": 0, "file": "Act1/Town/Floor.dt1", "main": 0, "sub": 2}
                    ],
                    "tiles": [
                        {"x": 0, "y": 0, "slot": 0, "rarity": 1},
                        {"x": 162, "y": 0, "slot": 0, "rarity": 3, "material": 16},
                        {"x": 324, "y": 0, "slot": 0, "rarity": 0},
                        {"x": 0, "y": 82, "slot": 1, "rarity": 5},
                        {"x": 162, "y": 82, "slot": 2, "rarity": 1}
                    ],
                    "paths": {"1": 1}
                },
                "walled": {
                    "file": "tiles/walled.png",
                    "levelType": "Act 1 - Monestary",
                    "slots": [{"share": 1, "file": "Act1/Court/Floor.dt1", "main": 1, "sub": 0}],
                    "tiles": [{"x": 0, "y": 0, "slot": 0, "rarity": 1}],
                    "borders": {
                        "moor": [{"x": 0, "y": 0, "corners": 1, "kind": "cut"}]
                    }
                }
            }
        })
    }

    #[test]
    fn parses_strict_manifest_shape_and_preserves_optional_metadata() {
        let manifest = TerrainManifest::from_value(&sample_manifest()).unwrap();
        assert_eq!(manifest.areas.len(), 2);
        let moor = manifest.require_area("moor").unwrap();
        assert_eq!(moor.file.as_str(), "tiles/moor.png");
        assert_eq!(moor.level_type, "Act 1 - Wilderness");
        assert_eq!(moor.slots.len(), 3);
        assert_eq!(moor.slots[1].share, 0.0);
        assert_eq!(moor.slots[1].source.sub, 1);
        assert_eq!(moor.tiles[1].material, Some(16));
        assert_eq!(moor.tiles[0].material, None);
        assert_eq!(moor.paths.as_ref().unwrap().get(&1), Some(&1));
        assert!(moor.borders.is_none());
        // Strict borders parse and probe eligibility fails explicitly.
        let walled = manifest.require_area("walled").unwrap();
        let borders = walled.borders.as_ref().unwrap();
        assert_eq!(borders["moor"][0].kind, TerrainBorderKind::Cut);
        assert!(matches!(
            walled.ensure_floor_probe_supported("walled"),
            Err(TerrainError::UnsupportedFloor { .. })
        ));
        moor.ensure_floor_probe_supported("moor").unwrap();
        assert!(matches!(
            manifest.require_area("missing"),
            Err(TerrainError::MissingArea { .. })
        ));
    }

    #[test]
    fn rejects_unknown_or_malformed_manifest_shapes() {
        let cases = [
            json!("not an object"),
            json!({"areas": []}),
            json!({"areas": {}, "extra": 1}),
            json!({"areas": {"e": {"file": "tiles/x.png", "levelType": "x", "slots": [], "tiles": []}}}),
            json!({"areas": {"e": {"file": "tiles/x.png", "levelType": "x", "slots": [{"share": -1, "file": "a.dt1", "main": 0, "sub": 0}], "tiles": []}}}),
            json!({"areas": {"e": {"file": "tiles/x.png", "levelType": "x", "slots": [{"share": 1, "file": "a.dt1", "main": 0, "sub": 0}], "tiles": [{"x": 1, "y": 0, "slot": 0, "rarity": 1}]}}}),
            json!({"areas": {"e": {"file": "tiles/x.png", "levelType": "x", "slots": [{"share": 1, "file": "a.dt1", "main": 0, "sub": 0}], "tiles": [{"x": 0, "y": 0, "slot": 1, "rarity": 1}]}}}),
            json!({"areas": {"e": {"file": "tiles/x.png", "levelType": "x", "slots": [{"share": 1, "file": "a.dt1", "main": 0, "sub": 0}], "tiles": [{"x": 0, "y": 0, "slot": 0, "rarity": 1, "extra": 1}]}}}),
            json!({"areas": {"e": {"file": "tiles/x.png", "levelType": "x", "slots": [{"share": 1, "file": "a.dt1", "main": 0, "sub": 0}], "tiles": [{"x": 0, "y": 0, "slot": 0, "rarity": 1}], "paths": {"01": 1}}}}),
            json!({"areas": {"e": {"file": "tiles/x.png", "levelType": "x", "slots": [{"share": 1, "file": "a.dt1", "main": 0, "sub": 0}], "tiles": [{"x": 0, "y": 0, "slot": 0, "rarity": 1}], "paths": {"1": 2}}}}),
            json!({"areas": {"e": {"file": "tiles/x.png", "levelType": "x", "slots": [{"share": 1, "file": "a.dt1", "main": 0, "sub": 0}], "tiles": [{"x": 0, "y": 0, "slot": 0, "rarity": 1}], "borders": {"x": [{"x": 0, "y": 0, "corners": 0, "kind": "cut"}]}}}}),
            json!({"areas": {"e": {"file": "tiles/x.png", "levelType": "x", "slots": [{"share": 1, "file": "a.dt1", "main": 0, "sub": 0}], "tiles": [{"x": 0, "y": 0, "slot": 0, "rarity": 1}], "borders": {"x": [{"x": 0, "y": 0, "corners": 1, "kind": "round"}]}}}}),
        ];
        for case in cases {
            assert!(
                TerrainManifest::from_value(&case).is_err(),
                "expected rejection for {case}"
            );
        }
    }

    #[test]
    fn cumulative_weights_match_reference_arity_and_zero_share_behaviour() {
        let manifest = TerrainManifest::from_value(&sample_manifest()).unwrap();
        let moor = manifest.require_area("moor").unwrap();
        let cumulative = moor.cumulative_weights().unwrap();
        // Slot 0 has share 1 and rarity sum 1+3+0=4; slot 1/2 share 0 get 0.
        // weights: 1*1/4, 1*3/4, 1*0/4, 0, 0 -> cumulative 0.25, 1.0, 1.0, 1.0, 1.0
        assert_eq!(cumulative, vec![0.25, 1.0, 1.0, 1.0, 1.0]);
        // Zero rarity slot with positive share uses uniform fallback within slot.
        let uniform = TerrainManifest::from_value(&json!({
            "areas": {"u": {
                "file": "tiles/u.png", "levelType": "x",
                "slots": [{"share": 0.5, "file": "a.dt1", "main": 0, "sub": 0}],
                "tiles": [
                    {"x": 0, "y": 0, "slot": 0, "rarity": 0},
                    {"x": 162, "y": 0, "slot": 0, "rarity": 0}
                ]
            }}
        }))
        .unwrap();
        let u = uniform.require_area("u").unwrap();
        assert_eq!(u.cumulative_weights().unwrap(), vec![0.5, 1.0]);
        // All zero shares fail closed instead of dividing by zero.
        let zero = TerrainManifest::from_value(&json!({
            "areas": {"z": {
                "file": "tiles/z.png", "levelType": "x",
                "slots": [{"share": 0, "file": "a.dt1", "main": 0, "sub": 0}],
                "tiles": [{"x": 0, "y": 0, "slot": 0, "rarity": 1}]
            }}
        }))
        .unwrap();
        assert!(matches!(
            zero.require_area("z").unwrap().cumulative_weights(),
            Err(TerrainError::ValueOutOfRange { .. })
        ));
    }

    #[test]
    fn floor_hash_matches_reference_javascript_vectors() {
        // Golden values produced by the pinned deminified JS hashes with Node
        // (exact u32/2^32 arithmetic; also expressed as integer top-32 bits).
        let floor_vectors = [
            (0, 0, 0u32),
            (1, 0, 2_163_570_162),
            (0, 1, 207_396_645),
            (1, 1, 1_932_841_317),
            (-1, 0, 2_787_151_754),
            (0, -1, 1_155_939_901),
            (2, -1, 337_833_870),
            (-2, 3, 2_582_706_652),
        ];
        for (tx, ty, bits) in floor_vectors {
            let hash = floor_cell_hash(tx, ty);
            assert_eq!(hash, f64::from(bits) / 4_294_967_296.0, "({tx},{ty})");
        }
    }

    #[test]
    fn selection_and_tile_centers_are_checked_and_deterministic() {
        let manifest = TerrainManifest::from_value(&sample_manifest()).unwrap();
        let moor = manifest.require_area("moor").unwrap();
        // hash(0,0) = 0 -> first cumulative entry 0.25 -> index 0.
        assert_eq!(moor.select_tile_index(0, 0, None).unwrap(), 0);
        // hash(1,0) ~= 0.5037 >= 0.25 and < 1.0 -> index 1.
        assert_eq!(moor.select_tile_index(1, 0, None).unwrap(), 1);
        // Same cell with a runtime path slot 1 maps to slot 1 -> tile index 3.
        assert_eq!(moor.select_tile_index(1, 0, Some(1)).unwrap(), 3);
        // A path slot with no tiles/mapping falls back to the base floor.
        assert_eq!(moor.select_tile_index(1, 0, Some(2)).unwrap(), 1);
        // Tile center formula: (80*(tx-ty-1), 40*(tx+ty-1)).
        assert_eq!(tile_center(0, 0).unwrap(), (-80, -40));
        assert_eq!(tile_center(1, 0).unwrap(), (0, 0));
        assert_eq!(tile_center(0, 1).unwrap(), (-160, 0));
        assert_eq!(tile_center(1, 1).unwrap(), (-80, 40));
        assert_eq!(tile_center(-1, 0).unwrap(), (-160, -80));
        assert!(matches!(
            tile_center(i32::MAX, i32::MIN),
            Err(TerrainError::ArithmeticOverflow { .. } | TerrainError::ValueOutOfRange { .. })
        ));
        // Source rect bounds and stride alignment.
        let rect = moor.tile_source_rect(1, PixelSize::new(600, 200)).unwrap();
        assert_eq!(rect, URect::new(162, 0, 160, 80));
        assert!(matches!(
            moor.tile_source_rect(1, PixelSize::new(321, 200)),
            Err(TerrainError::ValueOutOfRange { .. })
        ));
        assert!(matches!(
            moor.tile_source_rect(9, PixelSize::new(600, 200)),
            Err(TerrainError::ValueOutOfRange { .. })
        ));
        // Determinism across repeated calls.
        let a: Vec<usize> = (-3..=3)
            .flat_map(|tx| (-3..=3).map(move |ty| (tx, ty)))
            .map(|(tx, ty)| moor.select_tile_index(tx, ty, None).unwrap())
            .collect();
        let b: Vec<usize> = (-3..=3)
            .flat_map(|tx| (-3..=3).map(move |ty| (tx, ty)))
            .map(|(tx, ty)| moor.select_tile_index(tx, ty, None).unwrap())
            .collect();
        assert_eq!(a, b);
    }

    #[test]
    fn real_terrain_opt_in() {
        let Ok(root) = std::env::var("D2S_CLASSIC_ASSETS_ROOT") else {
            eprintln!("skipped real_terrain_opt_in: D2S_CLASSIC_ASSETS_ROOT is not set");
            return;
        };
        let root = std::path::PathBuf::from(root);
        let provenance = match std::env::var("D2S_CLASSIC_ASSETS_PROVENANCE") {
            Ok(path) => std::path::PathBuf::from(path),
            Err(_) => {
                let sibling = root
                    .parent()
                    .map(|parent| parent.join("provenance.json"))
                    .unwrap_or_else(|| root.join("provenance.json"));
                if sibling.is_file() {
                    sibling
                } else {
                    root.join("provenance.json")
                }
            }
        };
        let pack = crate::LocalClassicPack::open(&root, &provenance).expect("open classic pack");
        let manifest_rel = AssetRelPath::parse("tiles.json").unwrap();
        let bytes = pack
            .read_verified_manifest(&manifest_rel, crate::SLICE_MAX_FILE_BYTES)
            .expect("verified tiles.json");
        let manifest = TerrainManifest::from_json_bytes(&bytes).expect("parse tiles.json");
        let blood = manifest.require_area("blood-moor").unwrap();
        assert_eq!(blood.slots.len(), 47);
        assert_eq!(blood.tiles.len(), 68);
        assert_eq!(blood.slots[0].share, 1.0);
        assert_eq!(blood.tiles.len(), 68);
        blood.ensure_floor_probe_supported("blood-moor").unwrap();
        let cumulative = blood.cumulative_weights().unwrap();
        assert_eq!(cumulative[0], 1.0 / 12.0);
        assert_eq!(cumulative[11], 1.0);
        assert_eq!(cumulative[12], 1.0);
        assert_eq!(cumulative.len(), 68);
        // Real golden cell selections from the pinned bundle hash.
        let expectations = [
            (0, 0, 0usize, 0u32),
            (1, 0, 6, 972),
            (0, 1, 0, 0),
            (1, 1, 5, 810),
            (-1, 0, 7, 1134),
            (0, -1, 3, 486),
            (2, -1, 0, 0),
            (-2, 3, 7, 1134),
        ];
        for (tx, ty, index, x) in expectations {
            let (found_index, tile) = blood.select_floor_tile(tx, ty, None).unwrap();
            assert_eq!(found_index, index, "({tx},{ty})");
            assert_eq!(tile.x, x, "({tx},{ty})");
            assert_eq!(tile.y, 0, "({tx},{ty})");
        }
        // Decode the actual Blood Moor atlas and verify dimensions/rects.
        let atlas_rel = blood.file.clone();
        let png = pack
            .read_retained_file(&atlas_rel, crate::SLICE_MAX_FILE_BYTES)
            .expect("retained blood-moor.png");
        let dims = crate::read_png_dimensions(&png, 64 * 1024 * 1024).unwrap();
        assert_eq!(dims, PixelSize::new(1296, 738));
        let rect = blood.tile_source_rect(7, dims).unwrap();
        assert_eq!(rect, URect::new(1134, 0, 160, 80));
        // All areas parse strictly; Blood Moor and Cold Plains share the same
        // atlas bytes in this snapshot (do not claim a distinct visual style).
        assert_eq!(manifest.areas.len(), 36);
        let cold_file = manifest.require_area("cold-plains").unwrap().file.clone();
        let cold_png = pack
            .read_retained_file(&cold_file, crate::SLICE_MAX_FILE_BYTES)
            .unwrap();
        assert_eq!(
            crate::to_hex(&crate::sha256_bytes(&png)),
            crate::to_hex(&crate::sha256_bytes(&cold_png)),
            "snapshot Blood Moor/Cold Plains atlas bytes are identical"
        );
    }
}
