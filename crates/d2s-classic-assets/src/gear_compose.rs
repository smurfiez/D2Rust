//! Bounded typed Classic gear loadout resolution and layer composition.
//!
//! Evidence (read-only `itemArt-B-9yAROa.js` helpers `aT`, `dT`, `zCe`,
//! `BCe`, `LCe`, `PCe`, plus the validated local classic snapshot):
//!
//! * A class definition supplies a default `weaponClass` (Sorceress: `STF`)
//!   and idle mode (`NU`). With no equipment, the matching class loadout
//!   (`STF` -> `RH: BST`) supplies the hand variant; armor components default
//!   to literal `LIT`. This crate exposes [`GearClassProfile::sorceress_evidenced`]
//!   for the evidenced Sorceress defaults; future first-class game content must
//!   match these values, and other classes/modes require an explicit typed
//!   profile rather than a guessed fallback.
//! * Head items override `HD`; body items override the body armor layers;
//!   primary/secondary weapon and shield items override hand layers. Armor
//!   components fall back to literal `LIT` when the selected variant has no
//!   sheet. Hand layers fail closed unless the class manifest's evidenced
//!   `bareHands` rule supplies missing `RH`/`LH` (`LIT`); `SH` never uses that
//!   fallback. Missing weapon/shield variants and unknown items/animations
//!   fail explicitly instead of silently drawing an unadorned hero.
//! * A weapon with `twoHandedClass` in `gear.json` suppresses an equipped
//!   shield (evidenced by the two-handed check and shield suppression). Generic
//!   Items-metadata `twoHand` flags are beyond `gear.json` and are not
//!   guessed; dual-wield is only accepted when a class dual loadout and hand
//!   sheets resolve, otherwise it fails closed.
//! * Sheet resolution uses the class manifest's map value (the `.bin` stem),
//!   not the lookup key, so aliases resolve to the real file. Values are
//!   validated stems; [`load_gear_bin_sheet`] reads through
//!   [`LocalClassicPack::read_retained_file`] (canonical containment, no
//!   symlink components, retained media group checks, bounded read).
//! * Frame lookup uses the direct sprite direction `d` for the bin table and
//!   clamps the animation frame to `bin.framesPerDirection - 1` when the bin
//!   has fewer frames. COF `order` uses the inverse direction LUT
//!   `q = INVERSE_LUT[d]` and chunk
//!   `(q * animation.frames + frame) * layer_count`.
//! * Palette index `0` is skipped before tinting. Other indices map through
//!   `colorMap[transform][colorIndex * 256 + p]` when tinted, otherwise stay
//!   `p`; final alpha is 255. Layer union bounds are computed in checked `i64`
//!   then converted to `i32`/`u32` before a tight RGBA8 allocation. Later
//!   layers in the COF chunk overwrite earlier opaque pixels.
//!
//! Explicit unsupported boundaries: affix/set color resolution (requires
//! Items metadata), nonzero layer blend modes, the full shadow rendering pass
//! (shadow metadata is preserved on [`ResolvedGearLayer`]), and complete
//! arbitrary equipment/affix mapping. These return typed
//! `UnsupportedGearBin`/`GearCompose` errors instead of guessing.

use std::collections::BTreeMap;

use crate::direction::DirectionLut;
use crate::error::{ClassicAssetError, GearBinError, GearComposeError};
use crate::gear::{GearBinFrame, GearBinLimits, GearBinSheet, decompress_gear_bin_zlib};
use crate::gear_metadata::{
    DEFAULT_ARMOR_VARIANT, GearClassManifest, GearComponent, GearItemDef, GearMetadata,
    GearSheetKey,
};
use crate::path::AssetRelPath;
use crate::png_decode::RgbaImage;
use crate::provenance::LocalClassicPack;

/// Evidenced class presentation defaults needed to resolve a gear loadout.
///
/// `token` must match the class gear manifest `token`; `default_weapon_class`
/// selects the loadout preference exactly like the game's stable sort (matching
/// loadout first, otherwise manifest order); `idle_mode` is the default mode
/// for [`resolve_idle_gear_animation`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GearClassProfile {
    class_id: String,
    token: String,
    default_weapon_class: String,
    idle_mode: String,
}

impl GearClassProfile {
    /// Construct a validated profile for tests or future typed content.
    pub fn new(
        class_id: &str,
        token: &str,
        default_weapon_class: &str,
        idle_mode: &str,
    ) -> Result<Self, GearComposeError> {
        if class_id.is_empty()
            || class_id.len() > 32
            || !class_id
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        {
            return Err(GearComposeError::InvalidEquipment {
                reason: format!("class id {class_id:?} must be lowercase ASCII letters/digits/'-'"),
            });
        }
        for (label, code) in [
            ("token", token),
            ("default weapon class", default_weapon_class),
            ("idle mode", idle_mode),
        ] {
            if code.is_empty()
                || code.len() > 16
                || !code
                    .bytes()
                    .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
            {
                return Err(GearComposeError::InvalidEquipment {
                    reason: format!("{label} {code:?} must be an uppercase ASCII code"),
                });
            }
        }
        Ok(Self {
            class_id: class_id.to_string(),
            token: token.to_string(),
            default_weapon_class: default_weapon_class.to_string(),
            idle_mode: idle_mode.to_string(),
        })
    }

    /// Evidenced Sorceress defaults from the read-only pinned classic bundle
    /// (`id: sorceress`, `token: SO`, `weaponClass: STF`, idle mode `NU`).
    pub fn sorceress_evidenced() -> Self {
        Self {
            class_id: "sorceress".to_string(),
            token: "SO".to_string(),
            default_weapon_class: "STF".to_string(),
            idle_mode: "NU".to_string(),
        }
    }

    pub fn class_id(&self) -> &str {
        &self.class_id
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    pub fn default_weapon_class(&self) -> &str {
        &self.default_weapon_class
    }

    pub fn idle_mode(&self) -> &str {
        &self.idle_mode
    }
}

/// Tint/color source requested for an equipped item.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum GearItemTint {
    /// Normal/no requested color source: no tint.
    #[default]
    None,
    /// Unique item name; normalized and resolved through `gear.json.uniques`
    /// and the item's transform color map.
    Unique { name: String },
    /// Affix name; explicitly unsupported (requires Items metadata beyond
    /// `gear.json`).
    Affix { name: String },
    /// Set item name; explicitly unsupported (requires Items metadata beyond
    /// `gear.json`).
    Set { name: String },
}

/// Typed equipment item input for later game-metadata resolution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EquippedGearItem {
    base: String,
    tint: GearItemTint,
}

impl EquippedGearItem {
    /// Equipment using the exact item base name from `gear.json.items`.
    pub fn new(base: impl Into<String>) -> Self {
        Self {
            base: base.into(),
            tint: GearItemTint::None,
        }
    }

    /// Equipment with a requested tint/color source.
    pub fn with_tint(base: impl Into<String>, tint: GearItemTint) -> Self {
        Self {
            base: base.into(),
            tint,
        }
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    pub fn tint(&self) -> &GearItemTint {
        &self.tint
    }
}

/// Off-hand equipment: a shield (`SH` layers) or a second weapon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GearOffHand {
    Shield(EquippedGearItem),
    Weapon(EquippedGearItem),
}

/// Bounded equipment configuration for one character.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GearEquipment {
    head: Option<EquippedGearItem>,
    body: Option<EquippedGearItem>,
    weapon: Option<EquippedGearItem>,
    off_hand: Option<GearOffHand>,
}

impl GearEquipment {
    /// Empty equipment (class default loadout).
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_head(mut self, item: EquippedGearItem) -> Self {
        self.head = Some(item);
        self
    }

    pub fn with_body(mut self, item: EquippedGearItem) -> Self {
        self.body = Some(item);
        self
    }

    pub fn with_weapon(mut self, item: EquippedGearItem) -> Self {
        self.weapon = Some(item);
        self
    }

    pub fn with_shield(mut self, item: EquippedGearItem) -> Self {
        self.off_hand = Some(GearOffHand::Shield(item));
        self
    }

    pub fn with_off_hand_weapon(mut self, item: EquippedGearItem) -> Self {
        self.off_hand = Some(GearOffHand::Weapon(item));
        self
    }

    pub fn head(&self) -> Option<&EquippedGearItem> {
        self.head.as_ref()
    }

    pub fn body(&self) -> Option<&EquippedGearItem> {
        self.body.as_ref()
    }

    pub fn weapon(&self) -> Option<&EquippedGearItem> {
        self.weapon.as_ref()
    }

    pub fn off_hand(&self) -> Option<&GearOffHand> {
        self.off_hand.as_ref()
    }
}

/// Resolved item tint: transform name plus color index into the 21 color rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GearTint {
    transform: String,
    color_index: usize,
}

impl GearTint {
    pub fn transform(&self) -> &str {
        &self.transform
    }

    pub fn color_index(&self) -> usize {
        self.color_index
    }
}

/// One resolved animation layer in COF layer-index order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedGearLayer {
    component: GearComponent,
    layer_index: usize,
    layer_weapon_class: String,
    shadow: u8,
    blend: Option<i32>,
    sheet_key: GearSheetKey,
    sheet_stem: String,
    tint: Option<GearTint>,
}

impl ResolvedGearLayer {
    pub fn component(&self) -> GearComponent {
        self.component
    }

    /// Index in the animation's `layers` array (selected by `order` nibbles).
    pub fn layer_index(&self) -> usize {
        self.layer_index
    }

    /// Layer descriptor `weaponClass` from the animation layer.
    pub fn layer_weapon_class(&self) -> &str {
        &self.layer_weapon_class
    }

    /// Preserved shadow flag (all Sorceress layers are `1`). A full shadow
    /// pass is not implemented; see [`GearCompositionPass`].
    pub fn shadow(&self) -> u8 {
        self.shadow
    }

    /// Preserved blend mode; `None`/`Some(0)` is supported.
    pub fn blend(&self) -> Option<i32> {
        self.blend
    }

    /// Resolved four-part sheet lookup key (what was looked up).
    pub fn sheet_key(&self) -> &GearSheetKey {
        &self.sheet_key
    }

    /// Resolved `.bin` file stem (the manifest map value, never the alias key).
    pub fn sheet_stem(&self) -> &str {
        &self.sheet_stem
    }

    pub fn tint(&self) -> Option<&GearTint> {
        self.tint.as_ref()
    }
}

/// Resolved animation for one character/equipment/mode, ready for sheet
/// loading and bounded frame composition.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedGearAnimation {
    weapon_class: String,
    mode: String,
    animation_key: String,
    directions: u32,
    frames: u32,
    fps: f64,
    layers: Vec<ResolvedGearLayer>,
    order: Vec<u8>,
}

impl ResolvedGearAnimation {
    pub fn weapon_class(&self) -> &str {
        &self.weapon_class
    }

    pub fn mode(&self) -> &str {
        &self.mode
    }

    pub fn animation_key(&self) -> &str {
        &self.animation_key
    }

    pub fn directions(&self) -> u32 {
        self.directions
    }

    pub fn frames(&self) -> u32 {
        self.frames
    }

    pub fn fps(&self) -> f64 {
        self.fps
    }

    pub fn layers(&self) -> &[ResolvedGearLayer] {
        &self.layers
    }

    pub fn order(&self) -> &[u8] {
        &self.order
    }

    /// COF order chunk for one sprite direction and frame:
    /// `q = inverseLut[d]`, offset `(q * frames + frame) * layer_count`,
    /// returning layer indices in draw order (first drawn -> last/overdraw).
    pub fn draw_order(&self, direction: u32, frame: u32) -> Result<&[u8], GearComposeError> {
        draw_order_chunk(
            self.directions,
            self.frames,
            self.layers.len(),
            &self.order,
            direction,
            frame,
        )
    }

    /// Resolved `.bin` stems in layer order (the order expected by
    /// [`compose_resolved_gear_frame`]).
    pub fn sheet_stems(&self) -> impl Iterator<Item = &str> {
        self.layers.iter().map(|layer| layer.sheet_stem.as_str())
    }
}

fn draw_order_chunk(
    directions: u32,
    frames: u32,
    layer_count: usize,
    order: &[u8],
    direction: u32,
    frame: u32,
) -> Result<&[u8], GearComposeError> {
    if direction >= directions {
        return Err(GearComposeError::DirectionOutOfBounds {
            direction,
            directions,
        });
    }
    if frame >= frames {
        return Err(GearComposeError::FrameOutOfBounds { frame, frames });
    }
    let lut = DirectionLut::from_directions(directions).ok_or_else(|| {
        GearComposeError::InvalidOrderTable {
            reason: format!("directions {directions} has no direction LUT"),
        }
    })?;
    let order_index = lut
        .order_index(direction)
        .ok_or(GearComposeError::DirectionOutOfBounds {
            direction,
            directions,
        })?;
    let offset = usize::from(order_index)
        .checked_mul(frames as usize)
        .and_then(|value| value.checked_add(frame as usize))
        .and_then(|value| value.checked_mul(layer_count))
        .ok_or_else(|| GearComposeError::InvalidOrderTable {
            reason: "order offset overflows".to_string(),
        })?;
    order
        .get(offset..offset + layer_count)
        .ok_or_else(|| GearComposeError::InvalidOrderTable {
            reason: "order chunk leaves table".to_string(),
        })
}

/// Explicit composition pass. Normal layers are composed; the full shadow
/// pass is not implemented and fails with `UnsupportedGearBin`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GearCompositionPass {
    Normal,
    Shadow,
}

/// Bounds applied while composing a tight RGBA8 gear frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GearComposeLimits {
    /// Maximum tight output canvas pixels (`width * height`).
    pub max_canvas_pixels: u64,
    /// Maximum tight RGBA8 output bytes.
    pub max_output_bytes: u64,
    /// Maximum pixels in one layer source rectangle.
    pub max_layer_pixels: u64,
}

impl Default for GearComposeLimits {
    fn default() -> Self {
        Self {
            max_canvas_pixels: 16 * 1024 * 1024,
            max_output_bytes: 64 * 1024 * 1024,
            max_layer_pixels: 4 * 1024 * 1024,
        }
    }
}

/// Tight output bounds in composed frame coordinates (`offset_x`/`offset_y`
/// space; x grows right, y grows down).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GearBounds {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// Result of bounded multi-layer composition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GearComposedFrame {
    image: RgbaImage,
    bounds: GearBounds,
    opaque_pixels: usize,
}

impl GearComposedFrame {
    pub fn image(&self) -> &RgbaImage {
        &self.image
    }

    pub fn into_image(self) -> RgbaImage {
        self.image
    }

    pub fn bounds(&self) -> GearBounds {
        self.bounds
    }

    /// Number of opaque (alpha 255) pixels in the tight output.
    pub fn opaque_pixels(&self) -> usize {
        self.opaque_pixels
    }
}

/// Resolve sprite direction and COF order index from a screen facing vector
/// using [`DirectionLut`]. For 16 directions this is `DirectionLut::Sixteen`;
/// the order index is the inverse LUT lookup `INVERSE_LUT16[sprite_direction]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GearFacing {
    pub sprite_direction: u8,
    pub order_index: u8,
}

impl GearFacing {
    /// Facing from a screen-space vector (`+x` right, `+y` down). Non-finite
    /// or zero vectors are rejected explicitly.
    pub fn from_vector(directions: u32, dx: f64, dy: f64) -> Result<Self, GearComposeError> {
        if !dx.is_finite() || !dy.is_finite() || (dx == 0.0 && dy == 0.0) {
            return Err(GearComposeError::InvalidFacing {
                reason: format!("facing vector ({dx}, {dy}) must be finite and nonzero"),
            });
        }
        let lut = DirectionLut::from_directions(directions).ok_or_else(|| {
            GearComposeError::InvalidFacing {
                reason: format!("directions {directions} has no direction LUT"),
            }
        })?;
        let sprite_direction = lut.facing_direction(dx, dy);
        let order_index = lut
            .order_index(u32::from(sprite_direction))
            .ok_or_else(|| GearComposeError::InvalidFacing {
                reason: "facing direction has no inverse LUT entry".to_string(),
            })?;
        Ok(Self {
            sprite_direction,
            order_index,
        })
    }

    /// Facing from an explicit sprite direction (bounds checked), deriving
    /// the COF order index through the inverse LUT.
    pub fn from_sprite_direction(
        directions: u32,
        sprite_direction: u32,
    ) -> Result<Self, GearComposeError> {
        if sprite_direction >= directions {
            return Err(GearComposeError::DirectionOutOfBounds {
                direction: sprite_direction,
                directions,
            });
        }
        let lut = DirectionLut::from_directions(directions).ok_or_else(|| {
            GearComposeError::InvalidFacing {
                reason: format!("directions {directions} has no direction LUT"),
            }
        })?;
        let order_index =
            lut.order_index(sprite_direction)
                .ok_or(GearComposeError::DirectionOutOfBounds {
                    direction: sprite_direction,
                    directions,
                })?;
        let sprite_direction =
            u8::try_from(sprite_direction).map_err(|_| GearComposeError::InvalidFacing {
                reason: "sprite direction overflows u8".to_string(),
            })?;
        Ok(Self {
            sprite_direction,
            order_index,
        })
    }
}

/// Resolve loadout variants, tints and layer sheet stems without loading any
/// media bytes.
pub fn resolve_gear_animation(
    metadata: &GearMetadata,
    manifest: &GearClassManifest,
    profile: &GearClassProfile,
    equipment: &GearEquipment,
    mode: &str,
) -> Result<ResolvedGearAnimation, ClassicAssetError> {
    match resolve_gear_animation_inner(metadata, manifest, profile, equipment, mode) {
        Ok(resolved) => Ok(resolved),
        Err(GearComposeError::UnsupportedColorSource { reason }) => {
            Err(ClassicAssetError::UnsupportedGearBin { reason })
        }
        Err(error) => Err(error.into()),
    }
}

/// Resolve the idle animation using the profile's evidenced idle mode.
pub fn resolve_idle_gear_animation(
    metadata: &GearMetadata,
    manifest: &GearClassManifest,
    profile: &GearClassProfile,
    equipment: &GearEquipment,
) -> Result<ResolvedGearAnimation, ClassicAssetError> {
    let mode = profile.idle_mode().to_string();
    resolve_gear_animation(metadata, manifest, profile, equipment, &mode)
}

fn resolve_gear_animation_inner(
    metadata: &GearMetadata,
    manifest: &GearClassManifest,
    profile: &GearClassProfile,
    equipment: &GearEquipment,
    mode: &str,
) -> Result<ResolvedGearAnimation, GearComposeError> {
    if profile.token() != manifest.token() {
        return Err(GearComposeError::ProfileMismatch {
            reason: format!(
                "profile token {} differs from class manifest token {}",
                profile.token(),
                manifest.token()
            ),
        });
    }
    if !metadata
        .classes()
        .iter()
        .any(|class| class == profile.class_id())
    {
        return Err(GearComposeError::InvalidEquipment {
            reason: format!(
                "class {:?} is not declared in gear.json.classes",
                profile.class_id()
            ),
        });
    }
    if mode.is_empty()
        || mode.len() > 16
        || !mode
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
    {
        return Err(GearComposeError::InvalidMode {
            mode: mode.to_string(),
        });
    }

    // Stable sort: loadouts matching the class default weaponClass first,
    // otherwise manifest order (JS `sort` with boolean difference).
    let mut sorted_loadouts: Vec<_> = manifest.loadouts().iter().collect();
    sorted_loadouts.sort_by_key(|loadout| loadout.weapon_class() != profile.default_weapon_class());

    let mut variants: BTreeMap<GearComponent, String> = BTreeMap::new();
    let mut tints: BTreeMap<GearComponent, GearTint> = BTreeMap::new();
    for component in [
        GearComponent::Hd,
        GearComponent::Tr,
        GearComponent::Lg,
        GearComponent::Ra,
        GearComponent::La,
        GearComponent::S1,
        GearComponent::S2,
    ] {
        variants.insert(component, DEFAULT_ARMOR_VARIANT.to_string());
    }

    if let Some(item) = equipment.head() {
        let (definition, tint) = resolve_equipped(metadata, item)?;
        validate_head_definition(&definition, item)?;
        for (component, variant) in definition.layers() {
            variants.insert(*component, variant.clone());
            if let Some(tint) = &tint {
                tints.insert(*component, tint.clone());
            }
        }
    }
    if let Some(item) = equipment.body() {
        let (definition, tint) = resolve_equipped(metadata, item)?;
        validate_body_definition(&definition, item)?;
        for (component, variant) in definition.layers() {
            variants.insert(*component, variant.clone());
            if let Some(tint) = &tint {
                tints.insert(*component, tint.clone());
            }
        }
    }

    // Dual-wield branch: both hands hold weapons. This mirrors the evidenced
    // dual loadout/sheet check and fails closed when no dual loadout resolves.
    if let (Some(main_item), Some(GearOffHand::Weapon(off_item))) =
        (equipment.weapon(), equipment.off_hand())
    {
        let (main_def, main_tint) = resolve_equipped(metadata, main_item)?;
        let (off_def, off_tint) = resolve_equipped(metadata, off_item)?;
        validate_weapon_definition(&main_def, main_item)?;
        validate_weapon_definition(&off_def, off_item)?;
        if main_def.two_handed_class().is_some() {
            return Err(GearComposeError::InvalidEquipment {
                reason: format!(
                    "two-handed weapon {:?} cannot be combined with an off-hand weapon",
                    main_item.base()
                ),
            });
        }
        let loadout = sorted_loadouts
            .iter()
            .find(|loadout| {
                loadout.layers().contains_key(&GearComponent::Rh)
                    && loadout.layers().contains_key(&GearComponent::Lh)
                    && sheet_exists_for_anim(
                        manifest,
                        loadout.weapon_class(),
                        mode,
                        GearComponent::Lh,
                        DEFAULT_ARMOR_VARIANT,
                    )
            })
            .copied()
            .ok_or_else(|| GearComposeError::InvalidEquipment {
                reason: "two equipped weapons require a dual-wield loadout with RH/LH sheet support; unsupported for this class/mode".to_string(),
            })?;
        let main_variant = main_def
            .layers()
            .get(&GearComponent::Rh)
            .cloned()
            .ok_or_else(|| GearComposeError::InvalidEquipment {
                reason: format!(
                    "main-hand weapon {:?} has no RH layer for dual wield",
                    main_item.base()
                ),
            })?;
        let off_variant = off_def
            .layers()
            .get(&GearComponent::Rh)
            .cloned()
            .ok_or_else(|| GearComposeError::InvalidEquipment {
                reason: format!(
                    "off-hand weapon {:?} has no RH layer for dual wield",
                    off_item.base()
                ),
            })?;
        let off_is_small = off_def.weapon_class() == Some("1HT");
        let main_is_small = main_def.weapon_class() == Some("1HT");
        let combined = if loadout.weapon_class() == "HT2" {
            "HT2".to_string()
        } else {
            format!(
                "1{}{}",
                if off_is_small { "J" } else { "S" },
                if main_is_small { "T" } else { "S" }
            )
        };
        let candidate = if sheet_exists_for_anim(
            manifest,
            &combined,
            mode,
            GearComponent::Lh,
            DEFAULT_ARMOR_VARIANT,
        ) {
            combined
        } else {
            loadout.weapon_class().to_string()
        };
        for (component, variant) in [
            (GearComponent::Rh, main_variant.clone()),
            (GearComponent::Lh, off_variant.clone()),
        ] {
            if !sheet_exists_for_anim(manifest, &candidate, mode, component, &variant) {
                let layer_weapon_class =
                    anim_layer_weapon_class(manifest, &candidate, mode, component)
                        .unwrap_or_else(|| candidate.clone());
                return Err(GearComposeError::MissingLayerVariant {
                    component,
                    layer_weapon_class,
                    mode: mode.to_string(),
                    variant,
                });
            }
        }
        for (component, variant) in loadout.layers() {
            variants.insert(*component, variant.clone());
        }
        variants.insert(GearComponent::Rh, main_variant);
        if let Some(tint) = &main_tint {
            tints.insert(GearComponent::Rh, tint.clone());
        }
        variants.insert(GearComponent::Lh, off_variant);
        if let Some(tint) = &off_tint {
            tints.insert(GearComponent::Lh, tint.clone());
        }
        return finish_resolved(manifest, &candidate, mode, &variants, &tints);
    }

    let main_info = match equipment.weapon() {
        Some(item) => {
            let (definition, tint) = resolve_equipped(metadata, item)?;
            validate_weapon_definition(&definition, item)?;
            Some((definition, tint))
        }
        None => None,
    };
    let shield_info = match equipment.off_hand() {
        Some(GearOffHand::Shield(item)) => {
            let (definition, tint) = resolve_equipped(metadata, item)?;
            validate_shield_definition(&definition, item)?;
            Some((definition, tint))
        }
        Some(GearOffHand::Weapon(_)) => {
            return Err(GearComposeError::InvalidEquipment {
                reason: "off-hand weapon requires a main-hand weapon".to_string(),
            });
        }
        None => None,
    };
    // A two-handed main weapon suppresses an equipped shield (evidenced T5
    // check plus shield-suppression branch). Without `twoHandedClass` in
    // gear.json, generic Items-metadata two-hand flags are not guessed.
    let weapon_is_two_handed = main_info
        .as_ref()
        .is_some_and(|(definition, _)| definition.two_handed_class().is_some());
    let active_shield = if weapon_is_two_handed {
        None
    } else {
        shield_info
    };

    let mut weapon_class: Option<String> = None;
    if let Some((definition, tint)) = &main_info {
        let weapon_code =
            definition
                .weapon_class()
                .ok_or_else(|| GearComposeError::InvalidEquipment {
                    reason: "equipped weapon item has no weaponClass in gear.json".to_string(),
                })?;
        let mut candidates: Vec<&str> = Vec::new();
        if active_shield.is_none()
            && let Some(two_handed) = definition.two_handed_class()
        {
            candidates.push(two_handed);
        }
        candidates.push(weapon_code);
        let chosen = candidates.into_iter().find(|candidate| {
            definition.layers().iter().all(|(component, variant)| {
                sheet_exists_for_anim(manifest, candidate, mode, *component, variant)
            })
        });
        let Some(chosen) = chosen else {
            let preferred = if active_shield.is_none() {
                definition.two_handed_class().unwrap_or(weapon_code)
            } else {
                weapon_code
            };
            let (component, variant) = definition
                .layers()
                .iter()
                .next()
                .map(|(component, variant)| (*component, variant.clone()))
                .unwrap_or((GearComponent::Rh, String::new()));
            let layer_weapon_class = anim_layer_weapon_class(manifest, preferred, mode, component)
                .unwrap_or_else(|| preferred.to_string());
            return Err(GearComposeError::MissingLayerVariant {
                component,
                layer_weapon_class,
                mode: mode.to_string(),
                variant,
            });
        };
        weapon_class = Some(chosen.to_string());
        for (component, variant) in definition.layers() {
            variants.insert(*component, variant.clone());
            if let Some(tint) = tint {
                tints.insert(*component, tint.clone());
            }
        }
    }

    if weapon_class.is_none() {
        let loadout = if active_shield.is_some() {
            sorted_loadouts
                .iter()
                .find(|loadout| {
                    anim_layer_exists(manifest, loadout.weapon_class(), mode, GearComponent::Sh)
                })
                .copied()
                .ok_or_else(|| GearComposeError::InvalidEquipment {
                    reason: "shield equipped but no class loadout has an SH animation layer"
                        .to_string(),
                })?
        } else {
            sorted_loadouts
                .first()
                .copied()
                .ok_or_else(|| GearComposeError::InvalidEquipment {
                    reason: "class manifest has no loadouts".to_string(),
                })?
        };
        weapon_class = Some(loadout.weapon_class().to_string());
        for (component, variant) in loadout.layers() {
            variants.insert(*component, variant.clone());
        }
    }

    let selected_weapon_class = weapon_class.ok_or_else(|| GearComposeError::InvalidEquipment {
        reason: "gear loadout resolution produced no weapon class".to_string(),
    })?;
    if let Some((shield_def, tint)) = &active_shield {
        for (component, variant) in shield_def.layers() {
            if !sheet_exists_for_anim(manifest, &selected_weapon_class, mode, *component, variant) {
                let layer_weapon_class =
                    anim_layer_weapon_class(manifest, &selected_weapon_class, mode, *component)
                        .unwrap_or_else(|| selected_weapon_class.clone());
                return Err(GearComposeError::MissingLayerVariant {
                    component: *component,
                    layer_weapon_class,
                    mode: mode.to_string(),
                    variant: variant.clone(),
                });
            }
        }
        for (component, variant) in shield_def.layers() {
            variants.insert(*component, variant.clone());
            if let Some(tint) = tint {
                tints.insert(*component, tint.clone());
            }
        }
    }

    if manifest.bare_hands() {
        if let std::collections::btree_map::Entry::Vacant(entry) = variants.entry(GearComponent::Rh)
        {
            entry.insert(DEFAULT_ARMOR_VARIANT.to_string());
            tints.remove(&GearComponent::Rh);
        }
        if let std::collections::btree_map::Entry::Vacant(entry) = variants.entry(GearComponent::Lh)
        {
            entry.insert(DEFAULT_ARMOR_VARIANT.to_string());
            tints.remove(&GearComponent::Lh);
        }
    }

    finish_resolved(manifest, &selected_weapon_class, mode, &variants, &tints)
}

fn finish_resolved(
    manifest: &GearClassManifest,
    weapon_class: &str,
    mode: &str,
    variants: &BTreeMap<GearComponent, String>,
    tints: &BTreeMap<GearComponent, GearTint>,
) -> Result<ResolvedGearAnimation, GearComposeError> {
    let animation_key = format!("{weapon_class}-{mode}");
    let animation =
        manifest
            .anims()
            .get(&animation_key)
            .ok_or_else(|| GearComposeError::UnknownAnimation {
                key: animation_key.clone(),
            })?;
    let mut layers = Vec::with_capacity(animation.layers().len());
    for (index, layer) in animation.layers().iter().enumerate() {
        let component = layer.component();
        let mut tint = tints.get(&component).cloned();
        let selected_variant = variants.get(&component).cloned();
        let mut resolved = selected_variant.as_deref().and_then(|variant| {
            lookup_layer_sheet(manifest, component, layer.weapon_class(), variant, mode)
        });
        if resolved.is_none()
            && component.has_lit_armor_fallback()
            && let Some(found) = lookup_layer_sheet(
                manifest,
                component,
                layer.weapon_class(),
                DEFAULT_ARMOR_VARIANT,
                mode,
            )
        {
            resolved = Some(found);
            tint = None;
        }
        let Some((sheet_key, sheet_stem)) = resolved else {
            return Err(GearComposeError::MissingLayerVariant {
                component,
                layer_weapon_class: layer.weapon_class().to_string(),
                mode: mode.to_string(),
                variant: selected_variant.unwrap_or_default(),
            });
        };
        layers.push(ResolvedGearLayer {
            component,
            layer_index: index,
            layer_weapon_class: layer.weapon_class().to_string(),
            shadow: layer.shadow(),
            blend: layer.blend(),
            sheet_key,
            sheet_stem,
            tint,
        });
    }
    Ok(ResolvedGearAnimation {
        weapon_class: weapon_class.to_string(),
        mode: mode.to_string(),
        animation_key,
        directions: animation.directions(),
        frames: animation.frames(),
        fps: animation.fps(),
        layers,
        order: animation.order().to_vec(),
    })
}

fn resolve_equipped(
    metadata: &GearMetadata,
    item: &EquippedGearItem,
) -> Result<(GearItemDef, Option<GearTint>), GearComposeError> {
    let definition = metadata
        .item(item.base())
        .ok_or_else(|| GearComposeError::UnknownItem {
            name: item.base().to_string(),
        })?
        .clone();
    let tint = resolve_item_tint(metadata, item, &definition)?;
    Ok((definition, tint))
}

fn resolve_item_tint(
    metadata: &GearMetadata,
    item: &EquippedGearItem,
    definition: &GearItemDef,
) -> Result<Option<GearTint>, GearComposeError> {
    match item.tint() {
        GearItemTint::None => Ok(None),
        GearItemTint::Unique { name } => {
            let transform =
                definition
                    .transform()
                    .ok_or_else(|| GearComposeError::MissingItemTransform {
                        item: item.base().to_string(),
                    })?;
            let color = metadata
                .unique_color(name)
                .ok_or_else(|| GearComposeError::UnknownUnique { name: name.clone() })?;
            let color_index =
                metadata
                    .color_index(color)
                    .ok_or_else(|| GearComposeError::UnknownTransform {
                        transform: format!("{color} (color code)"),
                    })?;
            if metadata.color_map(transform).is_none() {
                return Err(GearComposeError::UnknownTransform {
                    transform: transform.to_string(),
                });
            }
            Ok(Some(GearTint {
                transform: transform.to_string(),
                color_index,
            }))
        }
        GearItemTint::Affix { name } => Err(GearComposeError::UnsupportedColorSource {
            reason: format!(
                "affix color resolution for {name:?} requires Items metadata beyond gear.json; unsupported"
            ),
        }),
        GearItemTint::Set { name } => Err(GearComposeError::UnsupportedColorSource {
            reason: format!(
                "set item color resolution for {name:?} requires Items metadata beyond gear.json; unsupported"
            ),
        }),
    }
}

fn validate_head_definition(
    definition: &GearItemDef,
    item: &EquippedGearItem,
) -> Result<(), GearComposeError> {
    if definition.layers().len() != 1 || !definition.layers().contains_key(&GearComponent::Hd) {
        return Err(GearComposeError::InvalidEquipment {
            reason: format!(
                "head item {:?} must define exactly the HD layer",
                item.base()
            ),
        });
    }
    Ok(())
}

fn validate_body_definition(
    definition: &GearItemDef,
    item: &EquippedGearItem,
) -> Result<(), GearComposeError> {
    if definition.layers().is_empty()
        || definition
            .layers()
            .keys()
            .any(|component| !component.is_body_layer())
    {
        return Err(GearComposeError::InvalidEquipment {
            reason: format!(
                "body item {:?} must define only torso layers TR/LG/RA/LA/S1/S2",
                item.base()
            ),
        });
    }
    Ok(())
}

fn validate_weapon_definition(
    definition: &GearItemDef,
    item: &EquippedGearItem,
) -> Result<(), GearComposeError> {
    if definition.weapon_class().is_none() {
        return Err(GearComposeError::InvalidEquipment {
            reason: format!(
                "weapon item {:?} has no weaponClass in gear.json",
                item.base()
            ),
        });
    }
    if definition.layers().is_empty()
        || definition
            .layers()
            .keys()
            .any(|component| !matches!(component, GearComponent::Rh | GearComponent::Lh))
    {
        return Err(GearComposeError::InvalidEquipment {
            reason: format!(
                "weapon item {:?} must define only RH/LH weapon layers",
                item.base()
            ),
        });
    }
    Ok(())
}

fn validate_shield_definition(
    definition: &GearItemDef,
    item: &EquippedGearItem,
) -> Result<(), GearComposeError> {
    if definition.weapon_class().is_some() {
        return Err(GearComposeError::InvalidEquipment {
            reason: format!(
                "shield item {:?} unexpectedly declares weaponClass; use an off-hand weapon slot",
                item.base()
            ),
        });
    }
    if definition.layers().is_empty()
        || definition
            .layers()
            .keys()
            .any(|component| *component != GearComponent::Sh)
    {
        return Err(GearComposeError::InvalidEquipment {
            reason: format!(
                "shield item {:?} must define only the SH layer",
                item.base()
            ),
        });
    }
    Ok(())
}

fn anim_layer_exists(
    manifest: &GearClassManifest,
    weapon_class: &str,
    mode: &str,
    component: GearComponent,
) -> bool {
    manifest
        .animation(weapon_class, mode)
        .is_some_and(|animation| {
            animation
                .layers()
                .iter()
                .any(|layer| layer.component() == component)
        })
}

fn anim_layer_weapon_class(
    manifest: &GearClassManifest,
    weapon_class: &str,
    mode: &str,
    component: GearComponent,
) -> Option<String> {
    manifest
        .animation(weapon_class, mode)?
        .layers()
        .iter()
        .find(|layer| layer.component() == component)
        .map(|layer| layer.weapon_class().to_string())
}

fn lookup_layer_sheet(
    manifest: &GearClassManifest,
    component: GearComponent,
    layer_weapon_class: &str,
    variant: &str,
    mode: &str,
) -> Option<(GearSheetKey, String)> {
    let key = GearSheetKey::new(component, variant, mode, layer_weapon_class).ok()?;
    manifest
        .sheet_stem(&key)
        .map(|stem| (key, stem.to_string()))
}

fn sheet_exists_for_anim(
    manifest: &GearClassManifest,
    weapon_class: &str,
    mode: &str,
    component: GearComponent,
    variant: &str,
) -> bool {
    let Some(layer_weapon_class) = anim_layer_weapon_class(manifest, weapon_class, mode, component)
    else {
        return false;
    };
    lookup_layer_sheet(manifest, component, &layer_weapon_class, variant, mode).is_some()
}

/// Build the validated relative asset path for one gear `.bin` stem under
/// `sprites/gear/<class>/`. Stems cannot contain paths or extensions; the
/// class id is a validated lowercase slug.
pub fn gear_bin_asset_path(
    class_id: &str,
    sheet_stem: &str,
) -> Result<AssetRelPath, ClassicAssetError> {
    if class_id.is_empty()
        || class_id.len() > 32
        || !class_id
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
    {
        return Err(ClassicAssetError::UnsupportedGearBin {
            reason: format!("invalid gear class id {class_id:?}"),
        });
    }
    if sheet_stem.is_empty()
        || sheet_stem.len() > crate::gear_metadata::MAX_GEAR_SHEET_STEM_LEN
        || !sheet_stem
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
    {
        return Err(ClassicAssetError::UnsupportedGearBin {
            reason: format!("invalid gear sheet stem {sheet_stem:?}"),
        });
    }
    let path = AssetRelPath::parse(&format!("sprites/gear/{class_id}/{sheet_stem}.bin"))?;
    let base = AssetRelPath::parse("sprites/gear")?;
    if !path.starts_with(&base) {
        return Err(ClassicAssetError::PathEscapesRoot { path });
    }
    Ok(path)
}

/// One loaded gear sheet with bounded byte statistics for diagnostics/examples.
#[derive(Debug, Clone, PartialEq)]
pub struct LoadedGearSheet {
    path: AssetRelPath,
    sheet: GearBinSheet,
    compressed_bytes: usize,
    decompressed_bytes: usize,
}

impl LoadedGearSheet {
    pub fn path(&self) -> &AssetRelPath {
        &self.path
    }

    pub fn sheet(&self) -> &GearBinSheet {
        &self.sheet
    }

    pub fn compressed_bytes(&self) -> usize {
        self.compressed_bytes
    }

    pub fn decompressed_bytes(&self) -> usize {
        self.decompressed_bytes
    }
}

/// Read one gear `.bin` through the validated local pack, bounded-decompress
/// and parse it, reporting compressed/decompressed byte counts.
///
/// The read uses `LocalClassicPack::read_retained_file`, which enforces the
/// provenance media root (`sprites/gear`), symlink rejection, regular-file
/// and canonical containment, and a bounded read using
/// `limits.max_compressed_bytes`. Nothing is written to disk or network.
pub fn load_gear_bin_sheet_with_stats(
    pack: &LocalClassicPack,
    class_id: &str,
    sheet_stem: &str,
    limits: GearBinLimits,
) -> Result<LoadedGearSheet, ClassicAssetError> {
    let path = gear_bin_asset_path(class_id, sheet_stem)?;
    let compressed = pack.read_retained_file(&path, limits.max_compressed_bytes as u64)?;
    let decompressed = decompress_gear_bin_zlib(&compressed, &limits)?;
    let sheet = GearBinSheet::parse_decompressed(&decompressed, limits)?;
    Ok(LoadedGearSheet {
        path,
        sheet,
        compressed_bytes: compressed.len(),
        decompressed_bytes: decompressed.len(),
    })
}

/// Read one gear `.bin` through the validated local pack and parse it.
///
/// `LocalClassicPack::read_retained_file` enforces the provenance media root
/// (`sprites/gear`), symlink rejection, regular-file and canonical
/// containment, and a bounded read using `limits.max_compressed_bytes`.
/// Bytes are zlib-decompressed in-process with bounded caps and parsed by
/// [`parse_gear_bin_file`].
pub fn load_gear_bin_sheet(
    pack: &LocalClassicPack,
    class_id: &str,
    sheet_stem: &str,
    limits: GearBinLimits,
) -> Result<GearBinSheet, ClassicAssetError> {
    Ok(load_gear_bin_sheet_with_stats(pack, class_id, sheet_stem, limits)?.sheet)
}

/// Load every resolved layer's `.bin` sheet in layer order, with byte stats.
pub fn load_resolved_gear_sheets_with_stats(
    pack: &LocalClassicPack,
    class_id: &str,
    resolved: &ResolvedGearAnimation,
    limits: GearBinLimits,
) -> Result<Vec<LoadedGearSheet>, ClassicAssetError> {
    let mut sheets = Vec::with_capacity(resolved.layers().len());
    for layer in resolved.layers() {
        sheets.push(load_gear_bin_sheet_with_stats(
            pack,
            class_id,
            layer.sheet_stem(),
            limits,
        )?);
    }
    Ok(sheets)
}

/// Load every resolved layer's `.bin` sheet in layer order from one local pack.
pub fn load_resolved_gear_sheets(
    pack: &LocalClassicPack,
    class_id: &str,
    resolved: &ResolvedGearAnimation,
    limits: GearBinLimits,
) -> Result<Vec<GearBinSheet>, ClassicAssetError> {
    Ok(
        load_resolved_gear_sheets_with_stats(pack, class_id, resolved, limits)?
            .into_iter()
            .map(|loaded| loaded.sheet)
            .collect(),
    )
}

/// Compose one resolved animation frame into a tight RGBA8 image.
///
/// `sheets` must be in `resolved.layers()` order. All layer source rectangles,
/// page indices, payload bounds, integer conversions and union bounds are
/// validated before any output allocation. `pass` selects normal composition
/// or the explicitly unsupported shadow pass.
#[allow(clippy::too_many_arguments)]
pub fn compose_resolved_gear_frame(
    metadata: &GearMetadata,
    resolved: &ResolvedGearAnimation,
    sheets: &[GearBinSheet],
    direction: u32,
    frame: u32,
    pass: GearCompositionPass,
    limits: GearComposeLimits,
) -> Result<GearComposedFrame, ClassicAssetError> {
    if sheets.len() != resolved.layers().len() {
        return Err(GearComposeError::LayerSheetCountMismatch {
            layers: resolved.layers().len(),
            sheets: sheets.len(),
        }
        .into());
    }
    // Validate direction/frame/order bounds before touching sheets.
    let _ = resolved.draw_order(direction, frame)?;
    if pass == GearCompositionPass::Shadow {
        return Err(ClassicAssetError::UnsupportedGearBin {
            reason: GearComposeError::UnsupportedShadowPass.to_string(),
        });
    }
    for layer in resolved.layers() {
        if let Some(blend) = layer.blend()
            && blend != 0
        {
            return Err(GearComposeError::UnsupportedBlend {
                component: layer.component(),
                blend,
            }
            .into());
        }
    }

    let mut prepared: Vec<Option<GearBinFrame>> = Vec::with_capacity(sheets.len());
    let mut min_x: Option<i32> = None;
    let mut max_x: Option<i32> = None;
    let mut min_y: Option<i32> = None;
    let mut max_y: Option<i32> = None;
    for (index, layer) in resolved.layers().iter().enumerate() {
        let sheet = &sheets[index];
        if u32::from(sheet.directions) != resolved.directions() {
            return Err(GearComposeError::BinDirectionMismatch {
                component: layer.component(),
                animation_directions: resolved.directions(),
                bin_directions: sheet.directions,
            }
            .into());
        }
        if sheet.frames_per_direction == 0 {
            return Err(GearComposeError::InvalidFrame {
                reason: "bin framesPerDirection is zero".to_string(),
            }
            .into());
        }
        let bin_direction =
            u8::try_from(direction).map_err(|_| GearComposeError::DirectionOutOfBounds {
                direction,
                directions: resolved.directions(),
            })?;
        let clamped_frame = frame.min(u32::from(sheet.frames_per_direction - 1));
        let bin_frame =
            u16::try_from(clamped_frame).map_err(|_| GearComposeError::InvalidFrame {
                reason: "clamped bin frame index overflows u16".to_string(),
            })?;
        let frame_record = sheet.index_of(bin_direction, bin_frame)?;
        let Some(frame_record) = frame_record else {
            prepared.push(None);
            continue;
        };
        validate_layer_frame(sheet, &frame_record, limits.max_layer_pixels)?;
        let x0 = i64::from(frame_record.offset_x);
        let x1 = x0
            .checked_add(i64::from(frame_record.source.width) - 1)
            .ok_or_else(|| GearComposeError::InvalidFrame {
                reason: "layer x extent overflows".to_string(),
            })?;
        let y0 = i64::from(frame_record.offset_y);
        let y1 = y0
            .checked_add(i64::from(frame_record.source.height) - 1)
            .ok_or_else(|| GearComposeError::InvalidFrame {
                reason: "layer y extent overflows".to_string(),
            })?;
        let x0 = i32::try_from(x0).map_err(|_| GearComposeError::InvalidFrame {
            reason: "layer left coordinate overflows i32".to_string(),
        })?;
        let x1 = i32::try_from(x1).map_err(|_| GearComposeError::InvalidFrame {
            reason: "layer right coordinate overflows i32".to_string(),
        })?;
        let y0 = i32::try_from(y0).map_err(|_| GearComposeError::InvalidFrame {
            reason: "layer top coordinate overflows i32".to_string(),
        })?;
        let y1 = i32::try_from(y1).map_err(|_| GearComposeError::InvalidFrame {
            reason: "layer bottom coordinate overflows i32".to_string(),
        })?;
        min_x = Some(min_x.map_or(x0, |current| current.min(x0)));
        max_x = Some(max_x.map_or(x1, |current| current.max(x1)));
        min_y = Some(min_y.map_or(y0, |current| current.min(y0)));
        max_y = Some(max_y.map_or(y1, |current| current.max(y1)));
        prepared.push(Some(frame_record));
    }

    let (Some(min_x), Some(max_x), Some(min_y), Some(max_y)) = (min_x, max_x, min_y, max_y) else {
        return Err(GearComposeError::EmptyComposition.into());
    };
    let width_i64 = i64::from(max_x)
        .checked_sub(i64::from(min_x))
        .and_then(|value| value.checked_add(1))
        .ok_or_else(|| GearComposeError::InvalidFrame {
            reason: "union width overflows".to_string(),
        })?;
    let height_i64 = i64::from(max_y)
        .checked_sub(i64::from(min_y))
        .and_then(|value| value.checked_add(1))
        .ok_or_else(|| GearComposeError::InvalidFrame {
            reason: "union height overflows".to_string(),
        })?;
    let width_u32 = u32::try_from(width_i64).map_err(|_| GearComposeError::InvalidFrame {
        reason: "union width does not fit u32".to_string(),
    })?;
    let height_u32 = u32::try_from(height_i64).map_err(|_| GearComposeError::InvalidFrame {
        reason: "union height does not fit u32".to_string(),
    })?;
    let width_usize = usize::try_from(width_i64).map_err(|_| GearComposeError::InvalidFrame {
        reason: "union width does not fit usize".to_string(),
    })?;
    let height_usize = usize::try_from(height_i64).map_err(|_| GearComposeError::InvalidFrame {
        reason: "union height does not fit usize".to_string(),
    })?;
    let canvas_pixels = u64::from(width_u32)
        .checked_mul(u64::from(height_u32))
        .ok_or(ClassicAssetError::LimitExceeded {
            subject: "tight gear canvas pixels".to_string(),
            limit: limits.max_canvas_pixels,
            actual: u64::MAX,
        })?;
    if canvas_pixels > limits.max_canvas_pixels {
        return Err(ClassicAssetError::LimitExceeded {
            subject: "tight gear canvas pixels".to_string(),
            limit: limits.max_canvas_pixels,
            actual: canvas_pixels,
        });
    }
    let output_bytes = canvas_pixels
        .checked_mul(4)
        .ok_or(ClassicAssetError::LimitExceeded {
            subject: "tight gear RGBA output bytes".to_string(),
            limit: limits.max_output_bytes,
            actual: u64::MAX,
        })?;
    if output_bytes > limits.max_output_bytes {
        return Err(ClassicAssetError::LimitExceeded {
            subject: "tight gear RGBA output bytes".to_string(),
            limit: limits.max_output_bytes,
            actual: output_bytes,
        });
    }
    let output_bytes_usize =
        usize::try_from(output_bytes).map_err(|_| ClassicAssetError::LimitExceeded {
            subject: "tight gear RGBA output bytes".to_string(),
            limit: limits.max_output_bytes,
            actual: output_bytes,
        })?;
    let mut pixels = vec![0u8; output_bytes_usize];

    let chunk = resolved.draw_order(direction, frame)?;
    for &layer_index in chunk {
        let layer_index = usize::from(layer_index);
        let Some(frame_record) = prepared
            .get(layer_index)
            .and_then(|prepared_frame| *prepared_frame)
        else {
            continue;
        };
        let layer = &resolved.layers()[layer_index];
        let sheet = &sheets[layer_index];
        let page = sheet
            .pages
            .get(usize::from(frame_record.page))
            .ok_or_else(|| GearComposeError::InvalidFrame {
                reason: format!(
                    "component {} frame page {} is out of bounds",
                    layer.component(),
                    frame_record.page
                ),
            })?;
        let indices = sheet
            .page_indices(usize::from(frame_record.page))
            .ok_or_else(|| GearComposeError::InvalidFrame {
                reason: "page palette-index payload is out of bounds".to_string(),
            })?;
        let page_width =
            usize::try_from(page.size.width).map_err(|_| GearComposeError::InvalidFrame {
                reason: "page width does not fit usize".to_string(),
            })?;
        let source_x =
            usize::try_from(frame_record.source.x).map_err(|_| GearComposeError::InvalidFrame {
                reason: "source x does not fit usize".to_string(),
            })?;
        let source_y =
            usize::try_from(frame_record.source.y).map_err(|_| GearComposeError::InvalidFrame {
                reason: "source y does not fit usize".to_string(),
            })?;
        let layer_width = usize::try_from(frame_record.source.width).map_err(|_| {
            GearComposeError::InvalidFrame {
                reason: "source width does not fit usize".to_string(),
            }
        })?;
        let layer_height = usize::try_from(frame_record.source.height).map_err(|_| {
            GearComposeError::InvalidFrame {
                reason: "source height does not fit usize".to_string(),
            }
        })?;
        let left_rel = i32::from(frame_record.offset_x)
            .checked_sub(min_x)
            .ok_or_else(|| GearComposeError::InvalidFrame {
                reason: "layer left relative coordinate overflows".to_string(),
            })?;
        let top_rel = i32::from(frame_record.offset_y)
            .checked_sub(min_y)
            .ok_or_else(|| GearComposeError::InvalidFrame {
                reason: "layer top relative coordinate overflows".to_string(),
            })?;
        let left_rel = usize::try_from(left_rel).map_err(|_| GearComposeError::InvalidFrame {
            reason: "layer left is outside computed union".to_string(),
        })?;
        let top_rel = usize::try_from(top_rel).map_err(|_| GearComposeError::InvalidFrame {
            reason: "layer top is outside computed union".to_string(),
        })?;
        let layer_right =
            left_rel
                .checked_add(layer_width)
                .ok_or_else(|| GearComposeError::InvalidFrame {
                    reason: "layer right overflows".to_string(),
                })?;
        let layer_bottom =
            top_rel
                .checked_add(layer_height)
                .ok_or_else(|| GearComposeError::InvalidFrame {
                    reason: "layer bottom overflows".to_string(),
                })?;
        if layer_right > width_usize || layer_bottom > height_usize {
            return Err(GearComposeError::InvalidFrame {
                reason: "layer rectangle leaves computed union".to_string(),
            }
            .into());
        }
        let tint_map = match layer.tint() {
            Some(tint) => {
                let map = metadata.color_map(tint.transform()).ok_or_else(|| {
                    GearComposeError::UnknownTransform {
                        transform: tint.transform().to_string(),
                    }
                })?;
                Some((map, tint.color_index(), tint.transform()))
            }
            None => None,
        };
        for sy in 0..layer_height {
            for sx in 0..layer_width {
                let source_row = (source_y + sy).checked_mul(page_width).ok_or_else(|| {
                    GearComposeError::InvalidFrame {
                        reason: "source pixel row overflows".to_string(),
                    }
                })?;
                let source_index = source_row.checked_add(source_x + sx).ok_or_else(|| {
                    GearComposeError::InvalidFrame {
                        reason: "source pixel index overflows".to_string(),
                    }
                })?;
                let palette_index =
                    *indices
                        .get(source_index)
                        .ok_or_else(|| GearComposeError::InvalidFrame {
                            reason: "source pixel index leaves page payload".to_string(),
                        })?;
                if palette_index == 0 {
                    continue;
                }
                let mapped_index = if let Some((map, color_index, transform)) = tint_map {
                    let mapped = map.remap(color_index, palette_index).ok_or_else(|| {
                        GearComposeError::InvalidFrame {
                            reason: "tint remap index is out of bounds".to_string(),
                        }
                    })?;
                    if mapped == 0 {
                        return Err(GearComposeError::TransparentRemap {
                            component: layer.component(),
                            source_index: palette_index,
                            transform: transform.to_string(),
                            color_index,
                        }
                        .into());
                    }
                    mapped
                } else {
                    palette_index
                };
                let rgb = metadata.palette_rgb()[usize::from(mapped_index)];
                let out_x =
                    left_rel
                        .checked_add(sx)
                        .ok_or_else(|| GearComposeError::InvalidFrame {
                            reason: "output x overflows".to_string(),
                        })?;
                let out_y =
                    top_rel
                        .checked_add(sy)
                        .ok_or_else(|| GearComposeError::InvalidFrame {
                            reason: "output y overflows".to_string(),
                        })?;
                let out_index = out_y
                    .checked_mul(width_usize)
                    .and_then(|row| row.checked_add(out_x))
                    .and_then(|index| index.checked_mul(4))
                    .ok_or_else(|| GearComposeError::InvalidFrame {
                        reason: "output pixel index overflows".to_string(),
                    })?;
                let out_end =
                    out_index
                        .checked_add(4)
                        .ok_or_else(|| GearComposeError::InvalidFrame {
                            reason: "output pixel end overflows".to_string(),
                        })?;
                let destination = pixels.get_mut(out_index..out_end).ok_or_else(|| {
                    GearComposeError::InvalidFrame {
                        reason: "output pixel leaves tight buffer".to_string(),
                    }
                })?;
                destination[0] = rgb[0];
                destination[1] = rgb[1];
                destination[2] = rgb[2];
                destination[3] = 255;
            }
        }
    }

    let opaque_pixels = pixels
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|pixel| pixel[3] != 0)
        .count();
    Ok(GearComposedFrame {
        image: RgbaImage::from_rgba8(width_u32, height_u32, pixels),
        bounds: GearBounds {
            x: min_x,
            y: min_y,
            width: width_u32,
            height: height_u32,
        },
        opaque_pixels,
    })
}

fn validate_layer_frame(
    sheet: &GearBinSheet,
    frame: &GearBinFrame,
    max_layer_pixels: u64,
) -> Result<(), ClassicAssetError> {
    let page =
        sheet
            .pages
            .get(usize::from(frame.page))
            .ok_or_else(|| GearComposeError::InvalidFrame {
                reason: format!("frame page {} is out of bounds", frame.page),
            })?;
    if frame.source.width == 0 || frame.source.height == 0 {
        return Err(GearComposeError::InvalidFrame {
            reason: "drawable frame has zero-width or zero-height source".to_string(),
        }
        .into());
    }
    if !frame.source.is_within(page.size) {
        return Err(GearComposeError::InvalidFrame {
            reason: format!(
                "source {}x{}+{},{} leaves page {}x{}",
                frame.source.width,
                frame.source.height,
                frame.source.x,
                frame.source.y,
                page.size.width,
                page.size.height
            ),
        }
        .into());
    }
    let layer_pixels = u64::from(frame.source.width)
        .checked_mul(u64::from(frame.source.height))
        .ok_or_else(|| GearComposeError::InvalidFrame {
            reason: "layer source pixel count overflows".to_string(),
        })?;
    if layer_pixels > max_layer_pixels {
        return Err(ClassicAssetError::LimitExceeded {
            subject: "layer source pixels".to_string(),
            limit: max_layer_pixels,
            actual: layer_pixels,
        });
    }
    let indices = sheet.page_indices(usize::from(frame.page)).ok_or_else(|| {
        GearComposeError::InvalidFrame {
            reason: "page palette-index payload is out of bounds".to_string(),
        }
    })?;
    let page_width =
        usize::try_from(page.size.width).map_err(|_| GearComposeError::InvalidFrame {
            reason: "page width does not fit usize".to_string(),
        })?;
    let source_x = usize::try_from(frame.source.x).map_err(|_| GearComposeError::InvalidFrame {
        reason: "source x does not fit usize".to_string(),
    })?;
    let source_y = usize::try_from(frame.source.y).map_err(|_| GearComposeError::InvalidFrame {
        reason: "source y does not fit usize".to_string(),
    })?;
    let width =
        usize::try_from(frame.source.width).map_err(|_| GearComposeError::InvalidFrame {
            reason: "source width does not fit usize".to_string(),
        })?;
    let height =
        usize::try_from(frame.source.height).map_err(|_| GearComposeError::InvalidFrame {
            reason: "source height does not fit usize".to_string(),
        })?;
    let max_x = source_x
        .checked_add(width - 1)
        .ok_or_else(|| GearComposeError::InvalidFrame {
            reason: "source x extent overflows".to_string(),
        })?;
    let max_y = source_y
        .checked_add(height - 1)
        .ok_or_else(|| GearComposeError::InvalidFrame {
            reason: "source y extent overflows".to_string(),
        })?;
    let last_index = max_y
        .checked_mul(page_width)
        .and_then(|row| row.checked_add(max_x))
        .ok_or_else(|| GearComposeError::InvalidFrame {
            reason: "source pixel index overflows".to_string(),
        })?;
    if last_index >= indices.len() {
        return Err(GearBinError::SourceOutOfBounds {
            index: 0,
            page: u16::from(frame.page),
            source: frame.source,
            page_size: page.size,
        }
        .into());
    }
    Ok(())
}
