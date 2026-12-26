//! Strict typed parsers for the bounded Classic gear metadata subset.
//!
//! This module parses only the metadata needed for bounded Classic gear layer
//! composition: the global `gear.json` document (palette, named color codes,
//! color maps, item base looks, unique/affix color names and class list) and a
//! per-class gear manifest (`gear/<class>.json`: token, loadouts, animations
//! with layer metadata and COF order, and the sheet stem/alias map).
//!
//! Evidence (read-only local snapshot and `itemArt-B-9yAROa.js`):
//!
//! * `gear.json` has a base64 768-byte RGB palette (256 entries), 21 named
//!   color codes, 8 color maps of 5376 bytes (`21 * 256` indexed by
//!   `colorIndex * 256 + paletteIndex`), item base looks
//!   (`layers`/`transform`/`weaponClass`/`twoHandedClass`), unique/affix
//!   color names and 7 classes.
//! * A class manifest has `token`, ordered `loadouts`, `anims` and `sheets`.
//!   `anims` keys are `<weaponClass>-<mode>`; each animation has `directions`,
//!   `frames`, `fps`, optional `events`, `layers` (`component`,
//!   `weaponClass`, optional `shadow`, optional `blend`) and an `order` hex
//!   string of exactly `directions * frames * layer_count` nibbles. Each
//!   nibble selects a layer index in that animation. The reference constructs
//!   `shadow: !!i.shadow`, so an omitted `shadow` field is the source default
//!   `false`/`0` (15 real Barbarian layers omit it); an explicit field must be
//!   integer `0` or `1`. `blend` is preserved as `Option<i32>`; the reference
//!   maps any present value through `hSe` (for example `0` -> alpha 0.75), so
//!   composition explicitly rejects any presence until typed blend support
//!   exists.
//! * `sheets` maps a four-part key
//!   `<component>-<variant>-<mode>-<weaponClass>` to a `.bin` file stem
//!   (without extension). Aliases are real: 33 Sorceress keys map to another
//!   stem, so resolution uses the map value, never the key.
//! * Layer source pixels are not media bytes here; no manifest string can
//!   escape `sprites/gear/<class>/` because sheet values are validated stems.
//!
//! Structural parsing covers all seven retained class manifests, including
//! real Barbarian missing-shadow defaults, Amazon `blend: 0` metadata and
//! Necromancer `S3` off-hand fetish layers/sheets. Resolution support is
//! profile-limited (see [`crate::gear_compose::GearClassProfile`]): only the
//! Sorceress evidenced profile is curated here, and Necromancer `S3` layers
//! remain explicitly unsupported rather than being rendered as absent hands.
//! Scope boundary: arbitrary item affix/set color resolution, Items metadata
//! aliases, any layer `blend` value and a full shadow rendering pass are not
//! guessed or emulated here; see [`crate::gear_compose`] for the explicit
//! typed boundaries. Unknown/malformed fields, wrong palette/color-map
//! lengths, duplicate JSON keys and non-hex or out-of-range order tokens are
//! rejected instead of silently ignored.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::de::{self, Deserialize, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};

use crate::direction::DirectionLut;
use crate::error::GearMetadataError;

/// Byte length of the classic gear RGB palette (`256 * 3`).
pub const GEAR_PALETTE_BYTES: usize = 768;
/// Number of named gear color codes (`colors`).
pub const GEAR_COLOR_COUNT: usize = 21;
/// Number of named color maps in `gear.json`.
pub const GEAR_COLOR_MAP_COUNT: usize = 8;
/// Byte length of one gear color map (`21 * 256`).
pub const GEAR_COLOR_MAP_BYTES: usize = GEAR_COLOR_COUNT * 256;
/// Literal common armor variant code used when a chosen armor variant is absent.
pub const DEFAULT_ARMOR_VARIANT: &str = "LIT";
/// Maximum characters accepted for one uppercase gear code (component variant,
/// mode, weapon class, layer code).
pub const MAX_GEAR_CODE_LEN: usize = 16;
/// Maximum animation frame count accepted by the bounded metadata parser.
pub const MAX_GEAR_ANIMATION_FRAMES: u32 = 4096;
/// Maximum number of layers in one animation (one hex nibble selects a layer).
pub const MAX_GEAR_ANIMATION_LAYERS: usize = 16;
/// Maximum sheet stem length in bytes.
pub const MAX_GEAR_SHEET_STEM_LEN: usize = 64;
/// Maximum accepted metadata JSON document size in bytes.
pub const MAX_GEAR_METADATA_BYTES: usize = 4 * 1024 * 1024;

/// One gear layer component code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum GearComponent {
    Ra,
    Lg,
    Tr,
    La,
    S1,
    S2,
    S3,
    Hd,
    Rh,
    Lh,
    Sh,
}

impl GearComponent {
    /// Parse an exact uppercase two-character component code.
    pub fn parse(code: &str) -> Option<Self> {
        match code {
            "RA" => Some(Self::Ra),
            "LG" => Some(Self::Lg),
            "TR" => Some(Self::Tr),
            "LA" => Some(Self::La),
            "S1" => Some(Self::S1),
            "S2" => Some(Self::S2),
            "S3" => Some(Self::S3),
            "HD" => Some(Self::Hd),
            "RH" => Some(Self::Rh),
            "LH" => Some(Self::Lh),
            "SH" => Some(Self::Sh),
            _ => None,
        }
    }

    /// Canonical uppercase code.
    pub const fn code(self) -> &'static str {
        match self {
            Self::Ra => "RA",
            Self::Lg => "LG",
            Self::Tr => "TR",
            Self::La => "LA",
            Self::S1 => "S1",
            Self::S2 => "S2",
            Self::S3 => "S3",
            Self::Hd => "HD",
            Self::Rh => "RH",
            Self::Lh => "LH",
            Self::Sh => "SH",
        }
    }

    /// Armor/body components that use the evidenced literal `LIT` fallback
    /// when the selected variant has no sheet for this animation/mode.
    pub const fn has_lit_armor_fallback(self) -> bool {
        matches!(
            self,
            Self::Hd | Self::Tr | Self::Lg | Self::Ra | Self::La | Self::S1 | Self::S2
        )
    }

    /// Hand/off-hand components (`RH`, `LH`, `SH`) resolved from loadouts or
    /// equipped weapon/shield layer maps; they do not use the armor `LIT`
    /// fallback (only evidenced `bareHands` does, and never for `SH`).
    pub const fn is_hand_slot(self) -> bool {
        matches!(self, Self::Rh | Self::Lh | Self::Sh)
    }

    /// Body armor layers valid on torso items.
    pub const fn is_body_layer(self) -> bool {
        matches!(
            self,
            Self::Tr | Self::Lg | Self::Ra | Self::La | Self::S1 | Self::S2
        )
    }
}

impl fmt::Display for GearComponent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

/// Typed four-part sheet lookup key
/// `<component>-<variant>-<mode>-<weaponClass>`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GearSheetKey {
    component: GearComponent,
    variant: String,
    mode: String,
    weapon_class: String,
}

impl GearSheetKey {
    /// Validate and construct a sheet lookup key. Codes are exact uppercase
    /// ASCII alphanumeric; lowercase aliases are rejected rather than folded.
    pub fn new(
        component: GearComponent,
        variant: &str,
        mode: &str,
        weapon_class: &str,
    ) -> Result<Self, GearMetadataError> {
        validate_upper_code(variant, "variant")?;
        validate_upper_code(mode, "mode")?;
        validate_upper_code(weapon_class, "weaponClass")?;
        Ok(Self {
            component,
            variant: variant.to_string(),
            mode: mode.to_string(),
            weapon_class: weapon_class.to_string(),
        })
    }

    /// Parse a canonical four-segment key string.
    pub fn parse(text: &str) -> Result<Self, GearMetadataError> {
        let parts: Vec<&str> = text.split('-').collect();
        if parts.len() != 4 {
            return Err(GearMetadataError::Schema {
                subject: "sheet key",
                reason: format!("sheet key {text:?} must have exactly four '-'-separated segments"),
            });
        }
        let component =
            GearComponent::parse(parts[0]).ok_or_else(|| GearMetadataError::Schema {
                subject: "sheet key",
                reason: format!("sheet key {text:?} has unknown component {:?}", parts[0]),
            })?;
        let key = Self::new(component, parts[1], parts[2], parts[3]).map_err(|error| {
            GearMetadataError::Schema {
                subject: "sheet key",
                reason: format!("sheet key {text:?} is invalid: {error}"),
            }
        })?;
        if key.as_string() != text {
            return Err(GearMetadataError::Schema {
                subject: "sheet key",
                reason: format!("sheet key {text:?} is not in canonical uppercase form"),
            });
        }
        Ok(key)
    }

    pub fn component(&self) -> GearComponent {
        self.component
    }

    pub fn variant(&self) -> &str {
        &self.variant
    }

    pub fn mode(&self) -> &str {
        &self.mode
    }

    pub fn weapon_class(&self) -> &str {
        &self.weapon_class
    }

    pub fn as_string(&self) -> String {
        format!(
            "{}-{}-{}-{}",
            self.component.code(),
            self.variant,
            self.mode,
            self.weapon_class
        )
    }
}

impl fmt::Display for GearSheetKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}-{}-{}-{}",
            self.component.code(),
            self.variant,
            self.mode,
            self.weapon_class
        )
    }
}

/// One item base definition from `gear.json.items`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GearItemDef {
    layers: BTreeMap<GearComponent, String>,
    transform: Option<String>,
    weapon_class: Option<String>,
    two_handed_class: Option<String>,
}

impl GearItemDef {
    /// Component -> variant replacements applied by this item.
    pub fn layers(&self) -> &BTreeMap<GearComponent, String> {
        &self.layers
    }

    /// Named color-map transform, when present.
    pub fn transform(&self) -> Option<&str> {
        self.transform.as_deref()
    }

    /// Weapon class from gear metadata (`STF`, `1HS`, `1HT`, `BOW`, ...).
    pub fn weapon_class(&self) -> Option<&str> {
        self.weapon_class.as_deref()
    }

    /// Two-handed weapon class (`2HS`, ...), when the item has one.
    pub fn two_handed_class(&self) -> Option<&str> {
        self.two_handed_class.as_deref()
    }
}

/// One validated color-map table (`21 * 256` bytes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GearColorMap {
    values: Vec<u8>,
}

impl GearColorMap {
    /// Raw remap table; length is [`GEAR_COLOR_MAP_BYTES`].
    pub fn as_bytes(&self) -> &[u8] {
        &self.values
    }

    /// Map a nonzero source palette index through `color_index`.
    pub fn remap(&self, color_index: usize, source_index: u8) -> Option<u8> {
        let offset = color_index
            .checked_mul(256)?
            .checked_add(usize::from(source_index))?;
        self.values.get(offset).copied()
    }
}

/// Parsed `gear.json` global metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GearMetadata {
    classes: Vec<String>,
    palette: [[u8; 3]; 256],
    colors: Vec<String>,
    color_maps: BTreeMap<String, GearColorMap>,
    items: BTreeMap<String, GearItemDef>,
    uniques: BTreeMap<String, String>,
    affixes: BTreeMap<String, String>,
}

impl GearMetadata {
    /// Parse and strictly validate `gear.json` bytes.
    pub fn from_json_bytes(bytes: &[u8]) -> Result<Self, GearMetadataError> {
        let value = parse_strict_json(bytes, "gear.json")?;
        Self::from_value(&value)
    }

    /// Parse and strictly validate a `gear.json` JSON value.
    pub fn from_value(value: &Value) -> Result<Self, GearMetadataError> {
        let subject = "gear.json";
        let root = expect_object(value, subject)?;
        expect_allowed(
            root,
            subject,
            &[
                "classes",
                "palette",
                "colors",
                "colorMaps",
                "items",
                "uniques",
                "affixes",
            ],
        )?;

        let classes_value = required(root, subject, "classes")?;
        let classes_array = expect_array(classes_value, "gear.json.classes")?;
        let mut classes = Vec::new();
        let mut seen_classes = BTreeSet::new();
        for (index, entry) in classes_array.iter().enumerate() {
            let name = expect_str(entry, "gear.json.classes", format!("classes[{index}]"))?;
            validate_lower_slug(name, "gear.json.classes", index)?;
            if !seen_classes.insert(name.to_string()) {
                return Err(GearMetadataError::InvalidField {
                    subject,
                    field: "classes".to_string(),
                    reason: format!("duplicate class name {name:?}"),
                });
            }
            classes.push(name.to_string());
        }
        if classes.is_empty() {
            return Err(GearMetadataError::InvalidField {
                subject,
                field: "classes".to_string(),
                reason: "classes must not be empty".to_string(),
            });
        }

        let palette_raw = expect_b64(
            required(root, subject, "palette")?,
            "gear.json.palette",
            GEAR_PALETTE_BYTES,
        )?;
        let mut palette = [[0u8; 3]; 256];
        for (index, chunk) in palette_raw.as_chunks::<3>().0.iter().enumerate() {
            palette[index] = [chunk[0], chunk[1], chunk[2]];
        }

        let colors_value = required(root, subject, "colors")?;
        let colors_array = expect_array(colors_value, "gear.json.colors")?;
        if colors_array.len() != GEAR_COLOR_COUNT {
            return Err(GearMetadataError::InvalidField {
                subject,
                field: "colors".to_string(),
                reason: format!(
                    "colors must contain exactly {GEAR_COLOR_COUNT} codes, got {}",
                    colors_array.len()
                ),
            });
        }
        let mut colors = Vec::with_capacity(GEAR_COLOR_COUNT);
        let mut seen_colors = BTreeSet::new();
        for (index, entry) in colors_array.iter().enumerate() {
            let code = expect_str(entry, "gear.json.colors", format!("colors[{index}]"))?;
            validate_color_code(code, "gear.json.colors", index)?;
            if !seen_colors.insert(code.to_string()) {
                return Err(GearMetadataError::InvalidField {
                    subject,
                    field: "colors".to_string(),
                    reason: format!("duplicate color code {code:?}"),
                });
            }
            colors.push(code.to_string());
        }

        let color_maps_value = required(root, subject, "colorMaps")?;
        let color_maps_obj = expect_object(color_maps_value, "gear.json.colorMaps")?;
        if color_maps_obj.len() != GEAR_COLOR_MAP_COUNT {
            return Err(GearMetadataError::InvalidField {
                subject,
                field: "colorMaps".to_string(),
                reason: format!(
                    "colorMaps must contain exactly {GEAR_COLOR_MAP_COUNT} maps, got {}",
                    color_maps_obj.len()
                ),
            });
        }
        let mut color_maps = BTreeMap::new();
        for (name, map_value) in color_maps_obj {
            validate_transform_name(name, "gear.json.colorMaps")?;
            let field = format!("gear.json.colorMaps.{name}");
            let raw = expect_b64(map_value, &field, GEAR_COLOR_MAP_BYTES)?;
            for color_index in 0..GEAR_COLOR_COUNT {
                for source_index in 1..=255usize {
                    let offset = color_index * 256 + source_index;
                    if raw[offset] == 0 {
                        return Err(GearMetadataError::InvalidField {
                            subject,
                            field: field.clone(),
                            reason: format!(
                                "nonzero source palette index {source_index} maps to transparent 0 for color {color_index}"
                            ),
                        });
                    }
                }
            }
            color_maps.insert(name.clone(), GearColorMap { values: raw });
        }

        let items_value = required(root, subject, "items")?;
        let items_obj = expect_object(items_value, "gear.json.items")?;
        let mut items = BTreeMap::new();
        for (name, item_value) in items_obj {
            validate_item_name(name, subject, "items")?;
            let item_subject = format!("gear.json.items.{name}");
            let item_obj = expect_object(item_value, "gear.json.items")?;
            expect_allowed_in(
                item_obj,
                subject,
                &format!("items.{name}"),
                &["layers", "transform", "weaponClass", "twoHandedClass"],
            )?;
            let layers_value =
                item_obj
                    .get("layers")
                    .ok_or_else(|| GearMetadataError::MissingField {
                        subject,
                        field: format!("items.{name}.layers"),
                    })?;
            let layers_obj = expect_object(layers_value, "gear.json.items.layers")?;
            if layers_obj.is_empty() {
                return Err(GearMetadataError::InvalidField {
                    subject,
                    field: format!("items.{name}.layers"),
                    reason: "item layers must not be empty".to_string(),
                });
            }
            let mut layers = BTreeMap::new();
            for (component_code, variant_value) in layers_obj {
                let component = GearComponent::parse(component_code).ok_or_else(|| {
                    GearMetadataError::InvalidField {
                        subject,
                        field: format!("{item_subject}.layers"),
                        reason: format!("unknown component {component_code:?}"),
                    }
                })?;
                let variant = expect_str(variant_value, "gear.json.items.layers", component_code)?;
                validate_upper_code(variant, &format!("{item_subject}.layers.{component_code}"))
                    .map_err(|error| GearMetadataError::InvalidField {
                        subject,
                        field: format!("{item_subject}.layers.{component_code}"),
                        reason: error.to_string(),
                    })?;
                layers.insert(component, variant.to_string());
            }
            let transform = match item_obj.get("transform") {
                Some(transform_value) => {
                    let transform =
                        expect_str(transform_value, "gear.json.items.transform", &item_subject)?;
                    if !color_maps.contains_key(transform) {
                        return Err(GearMetadataError::InvalidField {
                            subject,
                            field: format!("{item_subject}.transform"),
                            reason: format!("unknown color map {transform:?}"),
                        });
                    }
                    Some(transform.to_string())
                }
                None => None,
            };
            let weapon_class = match item_obj.get("weaponClass") {
                Some(value) => {
                    let code = expect_str(value, "gear.json.items.weaponClass", &item_subject)?;
                    validate_upper_code(code, &format!("{item_subject}.weaponClass")).map_err(
                        |error| GearMetadataError::InvalidField {
                            subject,
                            field: format!("{item_subject}.weaponClass"),
                            reason: error.to_string(),
                        },
                    )?;
                    Some(code.to_string())
                }
                None => None,
            };
            let two_handed_class = match item_obj.get("twoHandedClass") {
                Some(value) => {
                    let code = expect_str(value, "gear.json.items.twoHandedClass", &item_subject)?;
                    validate_upper_code(code, &format!("{item_subject}.twoHandedClass")).map_err(
                        |error| GearMetadataError::InvalidField {
                            subject,
                            field: format!("{item_subject}.twoHandedClass"),
                            reason: error.to_string(),
                        },
                    )?;
                    Some(code.to_string())
                }
                None => None,
            };
            if two_handed_class.is_some() && weapon_class.is_none() {
                return Err(GearMetadataError::InvalidField {
                    subject,
                    field: format!("{item_subject}.twoHandedClass"),
                    reason: "twoHandedClass requires weaponClass".to_string(),
                });
            }
            items.insert(
                name.clone(),
                GearItemDef {
                    layers,
                    transform,
                    weapon_class,
                    two_handed_class,
                },
            );
        }

        let uniques = parse_color_name_map(
            required(root, subject, "uniques")?,
            subject,
            "uniques",
            &seen_colors,
            true,
        )?;
        let affixes = parse_color_name_map(
            required(root, subject, "affixes")?,
            subject,
            "affixes",
            &seen_colors,
            false,
        )?;

        Ok(Self {
            classes,
            palette,
            colors,
            color_maps,
            items,
            uniques,
            affixes,
        })
    }

    pub fn classes(&self) -> &[String] {
        &self.classes
    }

    /// Decoded 256-entry RGB palette (`palette[0]` is the transparent slot).
    pub fn palette_rgb(&self) -> &[[u8; 3]; 256] {
        &self.palette
    }

    /// The 21 named color codes in manifest order.
    pub fn colors(&self) -> &[String] {
        &self.colors
    }

    /// Index of a named color code, if present.
    pub fn color_index(&self, code: &str) -> Option<usize> {
        self.colors.iter().position(|candidate| candidate == code)
    }

    /// Named color-map transform table.
    pub fn color_map(&self, transform: &str) -> Option<&GearColorMap> {
        self.color_maps.get(transform)
    }

    /// All named color maps (validated length and normalized names).
    pub fn color_maps(&self) -> &BTreeMap<String, GearColorMap> {
        &self.color_maps
    }

    /// Item base definition lookup (exact item base name).
    pub fn item(&self, name: &str) -> Option<&GearItemDef> {
        self.items.get(name)
    }

    /// All parsed item base definitions.
    pub fn items(&self) -> &BTreeMap<String, GearItemDef> {
        &self.items
    }

    /// Resolve a unique color name using the evidenced normalization
    /// (lowercase, optional leading `the` + whitespace stripped, then remove
    /// non-ASCII-alphanumeric characters).
    pub fn unique_color(&self, name: &str) -> Option<&str> {
        let normalized = normalize_unique_name(name);
        self.uniques.get(&normalized).map(String::as_str)
    }

    /// Raw unique color-name map (keys are validated lowercase alnum).
    pub fn uniques(&self) -> &BTreeMap<String, String> {
        &self.uniques
    }

    /// Raw affix color-name map. Affix resolution itself needs Items metadata
    /// beyond `gear.json` and is explicitly unsupported by composition.
    pub fn affixes(&self) -> &BTreeMap<String, String> {
        &self.affixes
    }
}

/// One loadout entry (`weaponClass` + hand layer variants).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GearLoadout {
    weapon_class: String,
    layers: BTreeMap<GearComponent, String>,
}

impl GearLoadout {
    pub fn weapon_class(&self) -> &str {
        &self.weapon_class
    }

    pub fn layers(&self) -> &BTreeMap<GearComponent, String> {
        &self.layers
    }
}

/// One animation layer descriptor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GearAnimationLayer {
    component: GearComponent,
    weapon_class: String,
    shadow: u8,
    blend: Option<i32>,
}

impl GearAnimationLayer {
    pub fn component(&self) -> GearComponent {
        self.component
    }

    pub fn weapon_class(&self) -> &str {
        &self.weapon_class
    }

    /// Preserved shadow metadata (`0` or `1`). The reference computes
    /// `shadow: !!i.shadow`, so an omitted manifest field parses as `0`
    /// (`false`); all Sorceress layers are explicitly `1`, while 15 real
    /// Barbarian layers are omitted and therefore `0`. This is not a shadow
    /// pass; see [`crate::gear_compose::GearCompositionPass`].
    pub fn shadow(&self) -> u8 {
        self.shadow
    }

    /// Preserved blend metadata. Any presence (including `Some(0)`, which the
    /// reference maps to alpha 0.75 via `hSe`) is explicitly rejected by
    /// composition until that typed alpha/blend mode is implemented; only
    /// `None` composes opaque normally.
    pub fn blend(&self) -> Option<i32> {
        self.blend
    }
}

/// One parsed class animation (`<weaponClass>-<mode>`).
#[derive(Debug, Clone, PartialEq)]
pub struct GearAnimation {
    directions: u32,
    frames: u32,
    fps: f64,
    events: BTreeMap<u32, u16>,
    layers: Vec<GearAnimationLayer>,
    order: Vec<u8>,
}

impl GearAnimation {
    pub fn directions(&self) -> u32 {
        self.directions
    }

    pub fn frames(&self) -> u32 {
        self.frames
    }

    pub fn fps(&self) -> f64 {
        self.fps
    }

    pub fn events(&self) -> &BTreeMap<u32, u16> {
        &self.events
    }

    pub fn layers(&self) -> &[GearAnimationLayer] {
        &self.layers
    }

    /// Parsed COF order nibbles (`directions * frames * layers.len()` bytes,
    /// each a validated layer index).
    pub fn order(&self) -> &[u8] {
        &self.order
    }

    /// COF order indices for one sprite direction and frame:
    /// `q = inverseLut[d]`, offset `(q * frames + frame) * layer_count`.
    pub fn draw_order(
        &self,
        direction: u32,
        frame: u32,
    ) -> Result<&[u8], crate::error::GearComposeError> {
        if direction >= self.directions {
            return Err(crate::error::GearComposeError::DirectionOutOfBounds {
                direction,
                directions: self.directions,
            });
        }
        if frame >= self.frames {
            return Err(crate::error::GearComposeError::FrameOutOfBounds {
                frame,
                frames: self.frames,
            });
        }
        let lut = DirectionLut::from_directions(self.directions).ok_or_else(|| {
            crate::error::GearComposeError::InvalidOrderTable {
                reason: format!("directions {} has no direction LUT", self.directions),
            }
        })?;
        let order_index = usize::from(lut.order_index(direction).ok_or(
            crate::error::GearComposeError::DirectionOutOfBounds {
                direction,
                directions: self.directions,
            },
        )?);
        let layer_count = self.layers.len();
        let offset = order_index
            .checked_mul(self.frames as usize)
            .and_then(|value| value.checked_add(frame as usize))
            .and_then(|value| value.checked_mul(layer_count))
            .ok_or_else(|| crate::error::GearComposeError::InvalidOrderTable {
                reason: "order offset overflows".to_string(),
            })?;
        self.order.get(offset..offset + layer_count).ok_or_else(|| {
            crate::error::GearComposeError::InvalidOrderTable {
                reason: "order chunk leaves parsed table".to_string(),
            }
        })
    }
}

/// Parsed per-class gear manifest.
#[derive(Debug, Clone, PartialEq)]
pub struct GearClassManifest {
    token: String,
    loadouts: Vec<GearLoadout>,
    anims: BTreeMap<String, GearAnimation>,
    sheets: BTreeMap<GearSheetKey, String>,
    bare_hands: bool,
}

impl GearClassManifest {
    /// Parse and strictly validate a `gear/<class>.json` document.
    pub fn from_json_bytes(bytes: &[u8]) -> Result<Self, GearMetadataError> {
        let value = parse_strict_json(bytes, "gear class manifest")?;
        Self::from_value(&value)
    }

    /// Parse from an already-decoded JSON value with the same strict schema.
    pub fn from_value(value: &Value) -> Result<Self, GearMetadataError> {
        let subject = "gear class manifest";
        let root = expect_object(value, subject)?;
        expect_allowed(
            root,
            subject,
            &["token", "loadouts", "anims", "sheets", "bareHands"],
        )?;
        let token = expect_str(
            required(root, subject, "token")?,
            "gear class manifest.token",
            "token",
        )?;
        validate_upper_code(token, "gear class manifest.token")?;

        let loadouts_value = required(root, subject, "loadouts")?;
        let loadouts_array = expect_array(loadouts_value, "gear class manifest.loadouts")?;
        if loadouts_array.is_empty() {
            return Err(GearMetadataError::InvalidField {
                subject,
                field: "loadouts".to_string(),
                reason: "loadouts must not be empty".to_string(),
            });
        }
        let mut loadouts = Vec::new();
        let mut seen_loadouts = BTreeSet::new();
        for (index, entry) in loadouts_array.iter().enumerate() {
            let field = format!("loadouts[{index}]");
            let loadout_obj = expect_object(entry, "gear class manifest.loadouts")?;
            expect_allowed_in(loadout_obj, subject, &field, &["weaponClass", "layers"])?;
            let weapon_class = expect_str(
                loadout_obj
                    .get("weaponClass")
                    .ok_or_else(|| GearMetadataError::MissingField {
                        subject,
                        field: format!("{field}.weaponClass"),
                    })?,
                "gear class manifest.loadouts",
                format!("{field}.weaponClass"),
            )?;
            validate_upper_code(weapon_class, &format!("{field}.weaponClass")).map_err(
                |error| GearMetadataError::InvalidField {
                    subject,
                    field: format!("{field}.weaponClass"),
                    reason: error.to_string(),
                },
            )?;
            if !seen_loadouts.insert(weapon_class.to_string()) {
                return Err(GearMetadataError::InvalidField {
                    subject,
                    field: format!("{field}.weaponClass"),
                    reason: format!("duplicate loadout weaponClass {weapon_class:?}"),
                });
            }
            let layers_value =
                loadout_obj
                    .get("layers")
                    .ok_or_else(|| GearMetadataError::MissingField {
                        subject,
                        field: format!("{field}.layers"),
                    })?;
            let layers_obj = expect_object(layers_value, "gear class manifest.loadouts.layers")?;
            let mut layers = BTreeMap::new();
            for (component_code, variant_value) in layers_obj {
                let component = GearComponent::parse(component_code).ok_or_else(|| {
                    GearMetadataError::InvalidField {
                        subject,
                        field: format!("{field}.layers"),
                        reason: format!("unknown component {component_code:?}"),
                    }
                })?;
                if !component.is_hand_slot() {
                    return Err(GearMetadataError::InvalidField {
                        subject,
                        field: format!("{field}.layers"),
                        reason: format!(
                            "loadout may only supply hand slots RH/LH/SH, got {component_code}"
                        ),
                    });
                }
                let variant = expect_str(
                    variant_value,
                    "gear class manifest.loadouts.layers",
                    component_code,
                )?;
                validate_upper_code(variant, &format!("{field}.layers.{component_code}")).map_err(
                    |error| GearMetadataError::InvalidField {
                        subject,
                        field: format!("{field}.layers.{component_code}"),
                        reason: error.to_string(),
                    },
                )?;
                layers.insert(component, variant.to_string());
            }
            loadouts.push(GearLoadout {
                weapon_class: weapon_class.to_string(),
                layers,
            });
        }

        let anims_value = required(root, subject, "anims")?;
        let anims_obj = expect_object(anims_value, "gear class manifest.anims")?;
        if anims_obj.is_empty() {
            return Err(GearMetadataError::InvalidField {
                subject,
                field: "anims".to_string(),
                reason: "anims must not be empty".to_string(),
            });
        }
        let mut anims = BTreeMap::new();
        for (anim_key, anim_value) in anims_obj {
            parse_animation_key(anim_key, subject)?;
            let animation = parse_animation(anim_value, anim_key, subject)?;
            anims.insert(anim_key.clone(), animation);
        }

        let sheets_value = required(root, subject, "sheets")?;
        let sheets_obj = expect_object(sheets_value, "gear class manifest.sheets")?;
        if sheets_obj.is_empty() {
            return Err(GearMetadataError::InvalidField {
                subject,
                field: "sheets".to_string(),
                reason: "sheets must not be empty".to_string(),
            });
        }
        let mut sheets = BTreeMap::new();
        for (key_text, stem_value) in sheets_obj {
            let key =
                GearSheetKey::parse(key_text).map_err(|error| GearMetadataError::InvalidField {
                    subject,
                    field: format!("sheets.{key_text}"),
                    reason: error.to_string(),
                })?;
            let stem = expect_str(stem_value, "gear class manifest.sheets", key_text)?;
            validate_sheet_stem(stem, subject, key_text)?;
            sheets.insert(key, stem.to_string());
        }

        let bare_hands = match root.get("bareHands") {
            Some(value) => expect_bool(value, "gear class manifest.bareHands", "bareHands")?,
            None => false,
        };

        Ok(Self {
            token: token.to_string(),
            loadouts,
            anims,
            sheets,
            bare_hands,
        })
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    pub fn loadouts(&self) -> &[GearLoadout] {
        &self.loadouts
    }

    pub fn anims(&self) -> &BTreeMap<String, GearAnimation> {
        &self.anims
    }

    pub fn sheets(&self) -> &BTreeMap<GearSheetKey, String> {
        &self.sheets
    }

    /// Whether the class manifest declares the evidenced `bareHands` fallback
    /// (`RH`/`LH` default to `LIT` when absent; Sorceress does not).
    pub fn bare_hands(&self) -> bool {
        self.bare_hands
    }

    /// Animation lookup by canonical `<weaponClass>-<mode>` key.
    pub fn animation(&self, weapon_class: &str, mode: &str) -> Option<&GearAnimation> {
        let key = format!("{weapon_class}-{mode}");
        self.anims.get(&key)
    }

    /// Sheet stem lookup by typed four-part key.
    pub fn sheet_stem(&self, key: &GearSheetKey) -> Option<&str> {
        self.sheets.get(key).map(String::as_str)
    }

    /// Convenience sheet lookup; validates the code parts and returns `None`
    /// for absent keys. Exact case matters.
    pub fn lookup_sheet_stem(
        &self,
        component: GearComponent,
        variant: &str,
        mode: &str,
        weapon_class: &str,
    ) -> Option<&str> {
        let key = GearSheetKey::new(component, variant, mode, weapon_class).ok()?;
        self.sheet_stem(&key)
    }
}

/// Normalize a unique item name using the evidenced game helper: lowercase
/// ASCII, strip a leading `the` followed by whitespace, then keep only
/// ASCII `a-z`/`0-9`.
pub fn normalize_unique_name(name: &str) -> String {
    let lowered: String = name
        .chars()
        .map(|ch| {
            if ch.is_ascii_uppercase() {
                ch.to_ascii_lowercase()
            } else {
                ch
            }
        })
        .collect();
    let body = match lowered.strip_prefix("the") {
        Some(rest) if rest.chars().next().is_some_and(char::is_whitespace) => {
            rest.trim_start_matches(char::is_whitespace)
        }
        _ => lowered.as_str(),
    };
    body.chars()
        .filter(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit())
        .collect()
}

fn parse_strict_json(bytes: &[u8], subject: &'static str) -> Result<Value, GearMetadataError> {
    if bytes.len() > MAX_GEAR_METADATA_BYTES {
        return Err(GearMetadataError::Schema {
            subject,
            reason: format!(
                "metadata JSON is {} bytes, exceeds limit {MAX_GEAR_METADATA_BYTES}",
                bytes.len()
            ),
        });
    }
    struct Strict(Value);
    impl<'de> Deserialize<'de> for Strict {
        fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
        where
            D: serde::Deserializer<'de>,
        {
            struct StrictVisitor;
            impl<'de> Visitor<'de> for StrictVisitor {
                type Value = Strict;

                fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                    formatter.write_str("a JSON value")
                }

                fn visit_bool<E>(self, value: bool) -> Result<Self::Value, E> {
                    Ok(Strict(Value::Bool(value)))
                }

                fn visit_i64<E>(self, value: i64) -> Result<Self::Value, E> {
                    Ok(Strict(Value::Number(value.into())))
                }

                fn visit_u64<E>(self, value: u64) -> Result<Self::Value, E> {
                    Ok(Strict(Value::Number(value.into())))
                }

                fn visit_f64<E>(self, value: f64) -> Result<Self::Value, E>
                where
                    E: de::Error,
                {
                    serde_json::Number::from_f64(value)
                        .map(|number| Strict(Value::Number(number)))
                        .ok_or_else(|| E::custom("non-finite JSON number"))
                }

                fn visit_str<E>(self, value: &str) -> Result<Self::Value, E> {
                    Ok(Strict(Value::String(value.to_string())))
                }

                fn visit_string<E>(self, value: String) -> Result<Self::Value, E> {
                    Ok(Strict(Value::String(value)))
                }

                fn visit_unit<E>(self) -> Result<Self::Value, E> {
                    Ok(Strict(Value::Null))
                }

                fn visit_none<E>(self) -> Result<Self::Value, E> {
                    Ok(Strict(Value::Null))
                }

                fn visit_some<D>(self, deserializer: D) -> Result<Self::Value, D::Error>
                where
                    D: serde::Deserializer<'de>,
                {
                    Strict::deserialize(deserializer)
                }

                fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
                where
                    A: SeqAccess<'de>,
                {
                    let mut out = Vec::new();
                    while let Some(Strict(value)) = seq.next_element()? {
                        out.push(value);
                    }
                    Ok(Strict(Value::Array(out)))
                }

                fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
                where
                    A: MapAccess<'de>,
                {
                    let mut out = Map::new();
                    while let Some(key) = map.next_key::<String>()? {
                        if out.contains_key(&key) {
                            return Err(de::Error::custom(format!("duplicate JSON key \"{key}\"")));
                        }
                        let Strict(value) = map.next_value()?;
                        out.insert(key, value);
                    }
                    Ok(Strict(Value::Object(out)))
                }
            }
            deserializer.deserialize_any(StrictVisitor)
        }
    }
    match serde_json::from_slice::<Strict>(bytes) {
        Ok(Strict(value)) => Ok(value),
        Err(error) => {
            let message = error.to_string();
            if let Some(rest) = message.split("duplicate JSON key ").nth(1) {
                let key = rest
                    .split(" at line ")
                    .next()
                    .unwrap_or(rest)
                    .trim()
                    .trim_matches('"')
                    .to_string();
                return Err(GearMetadataError::DuplicateJsonKey { subject, key });
            }
            Err(GearMetadataError::Json { reason: message })
        }
    }
}

fn expect_object<'a>(
    value: &'a Value,
    subject: &'static str,
) -> Result<&'a Map<String, Value>, GearMetadataError> {
    value.as_object().ok_or_else(|| GearMetadataError::Schema {
        subject,
        reason: "expected a JSON object".to_string(),
    })
}

fn expect_allowed(
    object: &Map<String, Value>,
    subject: &'static str,
    allowed: &[&str],
) -> Result<(), GearMetadataError> {
    for key in object.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(GearMetadataError::Schema {
                subject,
                reason: format!("unknown field {key:?}"),
            });
        }
    }
    Ok(())
}

fn expect_allowed_in(
    object: &Map<String, Value>,
    subject: &'static str,
    field: &str,
    allowed: &[&str],
) -> Result<(), GearMetadataError> {
    for key in object.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(GearMetadataError::InvalidField {
                subject,
                field: field.to_string(),
                reason: format!("unknown field {key:?}"),
            });
        }
    }
    Ok(())
}

fn required<'a>(
    object: &'a Map<String, Value>,
    subject: &'static str,
    field: &str,
) -> Result<&'a Value, GearMetadataError> {
    object
        .get(field)
        .ok_or_else(|| GearMetadataError::MissingField {
            subject,
            field: field.to_string(),
        })
}

fn expect_str<'a>(
    value: &'a Value,
    subject: &'static str,
    field: impl Into<String>,
) -> Result<&'a str, GearMetadataError> {
    value
        .as_str()
        .ok_or_else(|| GearMetadataError::InvalidField {
            subject,
            field: field.into(),
            reason: "expected a string".to_string(),
        })
}

fn expect_bool(
    value: &Value,
    subject: &'static str,
    field: impl Into<String>,
) -> Result<bool, GearMetadataError> {
    value
        .as_bool()
        .ok_or_else(|| GearMetadataError::InvalidField {
            subject,
            field: field.into(),
            reason: "expected a boolean".to_string(),
        })
}

fn expect_array<'a>(
    value: &'a Value,
    subject: &'static str,
) -> Result<&'a Vec<Value>, GearMetadataError> {
    value.as_array().ok_or_else(|| GearMetadataError::Schema {
        subject,
        reason: "expected a JSON array".to_string(),
    })
}

fn expect_u64(
    value: &Value,
    subject: &'static str,
    field: impl Into<String>,
) -> Result<u64, GearMetadataError> {
    let field = field.into();
    value
        .as_u64()
        .ok_or_else(|| GearMetadataError::InvalidField {
            subject,
            field,
            reason: "expected a non-negative integer".to_string(),
        })
}

fn parse_color_name_map(
    value: &Value,
    subject: &'static str,
    field: &str,
    colors: &BTreeSet<String>,
    normalized_unique: bool,
) -> Result<BTreeMap<String, String>, GearMetadataError> {
    let obj = expect_object(value, subject)?;
    let mut out = BTreeMap::new();
    for (name, color_value) in obj {
        if name.is_empty() || name.len() > 128 || name.chars().any(char::is_control) {
            return Err(GearMetadataError::InvalidField {
                subject,
                field: format!("{field}.{name}"),
                reason: "name must be a non-empty printable string of at most 128 bytes"
                    .to_string(),
            });
        }
        if normalized_unique {
            let normalized = normalize_unique_name(name);
            if normalized.is_empty() || normalized != *name {
                return Err(GearMetadataError::InvalidField {
                    subject,
                    field: format!("{field}.{name}"),
                    reason: "unique key must already be normalized lowercase ASCII alnum"
                        .to_string(),
                });
            }
        }
        let color = expect_str(color_value, "gear.json", format!("{field}.{name}"))?;
        if !colors.contains(color) {
            return Err(GearMetadataError::InvalidField {
                subject,
                field: format!("{field}.{name}"),
                reason: format!("color code {color:?} is not in gear.json.colors"),
            });
        }
        out.insert(name.clone(), color.to_string());
    }
    Ok(out)
}

fn validate_upper_code(code: &str, field: &str) -> Result<(), GearMetadataError> {
    if code.is_empty()
        || code.len() > MAX_GEAR_CODE_LEN
        || !code
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
    {
        return Err(GearMetadataError::InvalidField {
            subject: "gear metadata",
            field: field.to_string(),
            reason: format!(
                "code {code:?} must be 1..={MAX_GEAR_CODE_LEN} uppercase ASCII letters/digits"
            ),
        });
    }
    Ok(())
}

fn validate_lower_slug(
    name: &str,
    subject: &'static str,
    index: usize,
) -> Result<(), GearMetadataError> {
    if name.is_empty()
        || name.len() > 32
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
    {
        return Err(GearMetadataError::InvalidField {
            subject,
            field: format!("classes[{index}]"),
            reason: format!("class name {name:?} must be lowercase ASCII letters/digits/'-'"),
        });
    }
    Ok(())
}

fn validate_color_code(
    code: &str,
    subject: &'static str,
    index: usize,
) -> Result<(), GearMetadataError> {
    if code.is_empty()
        || code.len() > 16
        || !code
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
    {
        return Err(GearMetadataError::InvalidField {
            subject,
            field: format!("colors[{index}]"),
            reason: format!("color code {code:?} must be lowercase ASCII letters/digits"),
        });
    }
    Ok(())
}

fn validate_transform_name(name: &str, subject: &'static str) -> Result<(), GearMetadataError> {
    if name.is_empty()
        || name.len() > 24
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
    {
        return Err(GearMetadataError::InvalidField {
            subject,
            field: "colorMaps".to_string(),
            reason: format!(
                "color map name {name:?} must be 1..=24 lowercase ASCII letters/digits"
            ),
        });
    }
    Ok(())
}

fn validate_item_name(
    name: &str,
    subject: &'static str,
    field: &str,
) -> Result<(), GearMetadataError> {
    if name.is_empty() || name.len() > 128 || name.chars().any(char::is_control) {
        return Err(GearMetadataError::InvalidField {
            subject,
            field: field.to_string(),
            reason: format!("item name {name:?} must be printable and 1..=128 bytes"),
        });
    }
    Ok(())
}

fn validate_sheet_stem(
    stem: &str,
    subject: &'static str,
    key: &str,
) -> Result<(), GearMetadataError> {
    if stem.is_empty()
        || stem.len() > MAX_GEAR_SHEET_STEM_LEN
        || !stem
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
    {
        return Err(GearMetadataError::InvalidField {
            subject,
            field: format!("sheets.{key}"),
            reason: format!(
                "sheet stem {stem:?} must be 1..={MAX_GEAR_SHEET_STEM_LEN} ASCII alphanumeric/'-'/'_' (no extension or path)"
            ),
        });
    }
    Ok(())
}

fn parse_animation_key(key: &str, subject: &'static str) -> Result<(), GearMetadataError> {
    let parts: Vec<&str> = key.split('-').collect();
    if parts.len() != 2 {
        return Err(GearMetadataError::InvalidField {
            subject,
            field: format!("anims.{key}"),
            reason: "animation key must be <weaponClass>-<mode>".to_string(),
        });
    }
    validate_upper_code(parts[0], &format!("anims.{key}")[..]).map_err(|error| {
        GearMetadataError::InvalidField {
            subject,
            field: format!("anims.{key}"),
            reason: error.to_string(),
        }
    })?;
    validate_upper_code(parts[1], &format!("anims.{key}")).map_err(|error| {
        GearMetadataError::InvalidField {
            subject,
            field: format!("anims.{key}"),
            reason: error.to_string(),
        }
    })?;
    Ok(())
}

fn parse_animation(
    value: &Value,
    anim_key: &str,
    subject: &'static str,
) -> Result<GearAnimation, GearMetadataError> {
    let field_prefix = format!("anims.{anim_key}");
    let obj = expect_object(value, subject)?;
    expect_allowed_in(
        obj,
        subject,
        &field_prefix,
        &["directions", "frames", "fps", "layers", "order", "events"],
    )?;

    let directions_raw = expect_u64(
        required(obj, subject, "directions")?,
        subject,
        format!("{field_prefix}.directions"),
    )?;
    let directions =
        u32::try_from(directions_raw).map_err(|_| GearMetadataError::InvalidField {
            subject,
            field: format!("{field_prefix}.directions"),
            reason: "directions overflows u32".to_string(),
        })?;
    if DirectionLut::from_directions(directions).is_none() {
        return Err(GearMetadataError::InvalidField {
            subject,
            field: format!("{field_prefix}.directions"),
            reason: format!("directions must be 8 or 16, got {directions}"),
        });
    }

    let frames_raw = expect_u64(
        required(obj, subject, "frames")?,
        subject,
        format!("{field_prefix}.frames"),
    )?;
    let frames = u32::try_from(frames_raw).map_err(|_| GearMetadataError::InvalidField {
        subject,
        field: format!("{field_prefix}.frames"),
        reason: "frames overflows u32".to_string(),
    })?;
    if frames == 0 || frames > MAX_GEAR_ANIMATION_FRAMES {
        return Err(GearMetadataError::InvalidField {
            subject,
            field: format!("{field_prefix}.frames"),
            reason: format!("frames must be 1..={MAX_GEAR_ANIMATION_FRAMES}, got {frames}"),
        });
    }

    let fps_value = required(obj, subject, "fps")?;
    let fps = fps_value
        .as_f64()
        .ok_or_else(|| GearMetadataError::InvalidField {
            subject,
            field: format!("{field_prefix}.fps"),
            reason: "fps must be a number".to_string(),
        })?;
    if !fps.is_finite() || fps <= 0.0 || fps > 1000.0 {
        return Err(GearMetadataError::InvalidField {
            subject,
            field: format!("{field_prefix}.fps"),
            reason: format!("fps must be finite and in (0, 1000], got {fps}"),
        });
    }

    let layers_value = required(obj, subject, "layers")?;
    let layers_array = expect_array(layers_value, "gear class manifest.anims.layers")?;
    if layers_array.is_empty() || layers_array.len() > MAX_GEAR_ANIMATION_LAYERS {
        return Err(GearMetadataError::InvalidField {
            subject,
            field: format!("{field_prefix}.layers"),
            reason: format!(
                "layers must contain 1..={MAX_GEAR_ANIMATION_LAYERS} entries, got {}",
                layers_array.len()
            ),
        });
    }
    let mut layers = Vec::with_capacity(layers_array.len());
    let mut seen_components = BTreeSet::new();
    for (index, layer_value) in layers_array.iter().enumerate() {
        let layer_field = format!("{field_prefix}.layers[{index}]");
        let layer_obj = expect_object(layer_value, subject)?;
        expect_allowed_in(
            layer_obj,
            subject,
            &layer_field,
            &["component", "weaponClass", "shadow", "blend"],
        )?;
        let component_code = expect_str(
            layer_obj
                .get("component")
                .ok_or_else(|| GearMetadataError::MissingField {
                    subject,
                    field: format!("{layer_field}.component"),
                })?,
            subject,
            format!("{layer_field}.component"),
        )?;
        let component = GearComponent::parse(component_code).ok_or_else(|| {
            GearMetadataError::InvalidField {
                subject,
                field: format!("{layer_field}.component"),
                reason: format!("unknown component {component_code:?}"),
            }
        })?;
        if !seen_components.insert(component) {
            return Err(GearMetadataError::InvalidField {
                subject,
                field: format!("{layer_field}.component"),
                reason: format!("duplicate layer component {component_code:?}"),
            });
        }
        let layer_weapon_class = expect_str(
            layer_obj
                .get("weaponClass")
                .ok_or_else(|| GearMetadataError::MissingField {
                    subject,
                    field: format!("{layer_field}.weaponClass"),
                })?,
            subject,
            format!("{layer_field}.weaponClass"),
        )?;
        validate_upper_code(layer_weapon_class, &format!("{layer_field}.weaponClass")).map_err(
            |error| GearMetadataError::InvalidField {
                subject,
                field: format!("{layer_field}.weaponClass"),
                reason: error.to_string(),
            },
        )?;
        // Reference layer construction uses `shadow: !!i.shadow`: an omitted
        // field defaults to false/0 rather than being a parse failure.
        let shadow_raw = match layer_obj.get("shadow") {
            Some(shadow_value) => {
                let raw = expect_u64(shadow_value, subject, format!("{layer_field}.shadow"))?;
                if raw > 1 {
                    return Err(GearMetadataError::InvalidField {
                        subject,
                        field: format!("{layer_field}.shadow"),
                        reason: format!("shadow flag must be 0 or 1, got {raw}"),
                    });
                }
                raw
            }
            None => 0,
        };
        let blend = match layer_obj.get("blend") {
            Some(blend_value) => {
                let raw = blend_value
                    .as_i64()
                    .ok_or_else(|| GearMetadataError::InvalidField {
                        subject,
                        field: format!("{layer_field}.blend"),
                        reason: "blend must be an integer".to_string(),
                    })?;
                if !(0..=255).contains(&raw) {
                    return Err(GearMetadataError::InvalidField {
                        subject,
                        field: format!("{layer_field}.blend"),
                        reason: format!("blend must be in 0..=255, got {raw}"),
                    });
                }
                Some(raw as i32)
            }
            None => None,
        };
        layers.push(GearAnimationLayer {
            component,
            weapon_class: layer_weapon_class.to_string(),
            shadow: shadow_raw as u8,
            blend,
        });
    }

    let events = match obj.get("events") {
        Some(events_value) => {
            let events_obj = expect_object(events_value, "gear class manifest.anims.events")?;
            let mut events = BTreeMap::new();
            for (frame_text, code_value) in events_obj {
                if frame_text.is_empty()
                    || frame_text.len() > 10
                    || !frame_text.bytes().all(|byte| byte.is_ascii_digit())
                {
                    return Err(GearMetadataError::InvalidField {
                        subject,
                        field: format!("{field_prefix}.events"),
                        reason: format!(
                            "event frame key {frame_text:?} is not a decimal frame index"
                        ),
                    });
                }
                let frame: u32 =
                    frame_text
                        .parse()
                        .map_err(|_| GearMetadataError::InvalidField {
                            subject,
                            field: format!("{field_prefix}.events.{frame_text}"),
                            reason: "event frame index overflows u32".to_string(),
                        })?;
                if frame >= frames {
                    return Err(GearMetadataError::InvalidField {
                        subject,
                        field: format!("{field_prefix}.events.{frame_text}"),
                        reason: format!("event frame {frame} is outside frames {frames}"),
                    });
                }
                let code_raw = expect_u64(
                    code_value,
                    subject,
                    format!("{field_prefix}.events.{frame_text}"),
                )?;
                let code =
                    u16::try_from(code_raw).map_err(|_| GearMetadataError::InvalidField {
                        subject,
                        field: format!("{field_prefix}.events.{frame_text}"),
                        reason: "event code overflows u16".to_string(),
                    })?;
                if code == 0 {
                    return Err(GearMetadataError::InvalidField {
                        subject,
                        field: format!("{field_prefix}.events.{frame_text}"),
                        reason: "event code must be nonzero".to_string(),
                    });
                }
                events.insert(frame, code);
            }
            events
        }
        None => BTreeMap::new(),
    };

    let order_text = expect_str(
        required(obj, subject, "order")?,
        subject,
        format!("{field_prefix}.order"),
    )?;
    let layer_count = layers.len();
    let expected_len = (directions as usize)
        .checked_mul(frames as usize)
        .and_then(|value| value.checked_mul(layer_count))
        .ok_or_else(|| GearMetadataError::OrderLengthOverflow {
            animation: anim_key.to_string(),
        })?;
    if order_text.len() != expected_len {
        return Err(GearMetadataError::OrderLengthMismatch {
            animation: anim_key.to_string(),
            expected: expected_len,
            actual: order_text.len(),
        });
    }
    let mut order = Vec::with_capacity(expected_len);
    for (offset, ch) in order_text.chars().enumerate() {
        let nibble = match ch {
            '0'..='9' => ch as u8 - b'0',
            'a'..='f' => ch as u8 - b'a' + 10,
            'A'..='F' => ch as u8 - b'A' + 10,
            _ => {
                return Err(GearMetadataError::InvalidOrderToken {
                    animation: anim_key.to_string(),
                    offset,
                    token: ch,
                });
            }
        };
        if usize::from(nibble) >= layer_count {
            return Err(GearMetadataError::OrderIndexOutOfBounds {
                animation: anim_key.to_string(),
                offset,
                index: nibble,
                layers: layer_count,
            });
        }
        order.push(nibble);
    }

    Ok(GearAnimation {
        directions,
        frames,
        fps,
        events,
        layers,
        order,
    })
}

fn expect_b64(value: &Value, field: &str, expected: usize) -> Result<Vec<u8>, GearMetadataError> {
    let text = value
        .as_str()
        .ok_or_else(|| GearMetadataError::InvalidField {
            subject: "gear.json",
            field: field.to_string(),
            reason: "expected a base64 string".to_string(),
        })?;
    decode_strict_base64(text, field, expected)
}

fn decode_strict_base64(
    text: &str,
    field: &str,
    expected: usize,
) -> Result<Vec<u8>, GearMetadataError> {
    let bytes = text.as_bytes();
    if bytes.is_empty() || !bytes.len().is_multiple_of(4) {
        return Err(GearMetadataError::InvalidBase64 {
            field: field.to_string(),
            reason: format!("length {} is not a positive multiple of 4", bytes.len()),
        });
    }
    let chunk_count = bytes.len() / 4;
    let mut out = Vec::with_capacity(chunk_count * 3);
    for (chunk_index, chunk) in bytes.as_chunks::<4>().0.iter().enumerate() {
        let last = chunk_index + 1 == chunk_count;
        let c0 = b64_value(chunk[0]).ok_or_else(|| GearMetadataError::InvalidBase64 {
            field: field.to_string(),
            reason: format!("invalid base64 character at byte {}", chunk_index * 4),
        })?;
        let c1 = b64_value(chunk[1]).ok_or_else(|| GearMetadataError::InvalidBase64 {
            field: field.to_string(),
            reason: format!("invalid base64 character at byte {}", chunk_index * 4 + 1),
        })?;
        let c2_pad = chunk[2] == b'=';
        let c3_pad = chunk[3] == b'=';
        if (c2_pad || c3_pad) && !last {
            return Err(GearMetadataError::InvalidBase64 {
                field: field.to_string(),
                reason: "padding is only permitted in the final quantum".to_string(),
            });
        }
        if c2_pad && !c3_pad {
            return Err(GearMetadataError::InvalidBase64 {
                field: field.to_string(),
                reason: "malformed '=' padding".to_string(),
            });
        }
        out.push((c0 << 2) | (c1 >> 4));
        if c2_pad {
            if c1 & 0x0f != 0 {
                return Err(GearMetadataError::InvalidBase64 {
                    field: field.to_string(),
                    reason: "non-canonical trailing bits before '==' padding".to_string(),
                });
            }
            continue;
        }
        let c2 = b64_value(chunk[2]).ok_or_else(|| GearMetadataError::InvalidBase64 {
            field: field.to_string(),
            reason: format!("invalid base64 character at byte {}", chunk_index * 4 + 2),
        })?;
        out.push((c1 << 4) | (c2 >> 2));
        if c3_pad {
            if c2 & 0x03 != 0 {
                return Err(GearMetadataError::InvalidBase64 {
                    field: field.to_string(),
                    reason: "non-canonical trailing bits before '=' padding".to_string(),
                });
            }
            continue;
        }
        let c3 = b64_value(chunk[3]).ok_or_else(|| GearMetadataError::InvalidBase64 {
            field: field.to_string(),
            reason: format!("invalid base64 character at byte {}", chunk_index * 4 + 3),
        })?;
        out.push((c2 << 6) | c3);
    }
    if out.len() != expected {
        return Err(GearMetadataError::WrongByteLength {
            field: field.to_string(),
            expected,
            actual: out.len(),
        });
    }
    Ok(out)
}

fn b64_value(byte: u8) -> Option<u8> {
    match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}
