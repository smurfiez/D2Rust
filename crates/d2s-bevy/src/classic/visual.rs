//! Renderer-local Classic visual mapping, bounded frame cache and resolved
//! frame data types.
//!
//! This module is independent of the filesystem and Bevy: it compiles for
//! native and `wasm32`, carries no simulation state and never treats a Bevy
//! handle or entity id as a game identity.
//!
//! # Versioned bounded visual map (probe version 1)
//!
//! The client-api projection supplies an opaque numeric `visual` id and
//! `variant`. For this bounded Classic probe only the following explicit
//! mapping exists ([`CLASSIC_PROBE_VISUAL_MAP_VERSION`] = 1):
//!
//! | visual | variant | asset profile |
//! |---|---|---|
//! | `1` | `0` | Sorceress empty default loadout (`class sorceress`, evidenced `GearClassProfile::sorceress_evidenced`, empty `GearEquipment`, mode `NU`), composed through the validated gear functions |
//! | `2` | `0` | Fallen1 monster look (`fallen1` `NU` packed sheet from `sprites/monsters/fallen1.json`) |
//!
//! Any other visual/variant is a typed [`ClassicSceneError::UnsupportedVisual`];
//! an unknown asset referenced by a mapped profile is a typed
//! `MissingRequiredContent`/`UnsupportedAsset`. There is no silent colored
//! rectangle fallback.
//!
//! # Cache bound
//!
//! Resolved frames are cached lazily by [`ClassicFrameKey`] in a deterministic
//! bounded LRU ([`MAX_CACHED_FRAMES`]). Decoded atlas pages are cached by
//! asset path in a separate bounded LRU (`MAX_CACHED_PAGES`). Nothing eagerly
//! loads a whole media tree or creates one full-atlas asset per frame; the
//! native loader owns those caches in `pack.rs`.

use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

use d2s_classic_assets::geometry::{FrameBox, URect};
use d2s_classic_assets::path::AssetRelPath;
use d2s_classic_assets::{
    AssetPathError, ClassicAssetError, GearBounds, GearMetadataError, GeometryError, ManifestError,
    TerrainError,
};

use super::placement::{LogicalPoint, PlacementError};

/// Version of the bounded visual/variant -> classic asset profile map.
pub const CLASSIC_PROBE_VISUAL_MAP_VERSION: u32 = 1;
/// Probe visual id mapped to the empty-default Sorceress gear composition.
pub const CLASSIC_PROBE_VISUAL_SORCERESS: u32 = 1;
/// Probe visual id mapped to the Fallen1 packed monster look.
pub const CLASSIC_PROBE_VISUAL_FALLEN1: u32 = 2;
/// The single variant value accepted by probe map version 1.
pub const CLASSIC_PROBE_VARIANT: u16 = 0;
/// Classic sprite direction used for the downward-facing calibration frame
/// (`DirectionLut::Eight`/`Sixteen` both map down to direction 4).
pub const CLASSIC_PROBE_DOWN_DIRECTION: u8 = 4;
/// Calibration frame index (first idle frame).
pub const CLASSIC_PROBE_FRAME: u32 = 0;
/// Root calibration actor foot point for the Sorceress (logical right/down).
pub const CLASSIC_PROBE_SORCERESS_FOOT: LogicalPoint = LogicalPoint::new(0.0, 0.0);
/// Calibration foot point for the Fallen1 probe actor (right/down, below the
/// root actor so deterministic foreground depth ordering is exercised).
pub const CLASSIC_PROBE_FALLEN1_FOOT: LogicalPoint = LogicalPoint::new(140.0, 40.0);
/// Bounded per-frame resolved cache capacity.
pub const MAX_CACHED_FRAMES: usize = 16;
/// Bounded decoded-page cache capacity.
pub const MAX_CACHED_PAGES: usize = 4;
/// Bounded probe floor grid half extent in logical tile cells: `tx`, `ty`
/// both iterate `-8..=8` (289 cells; covers the corners of the 800x600
/// logical viewport around the origin).
pub const PROBE_FLOOR_GRID_RADIUS: i32 = 8;
/// Asset id key for the Fallen1 packed sheet manifest file.
pub const FALLEN1_MANIFEST_PATH: &str = "sprites/monsters/fallen1.json";
/// Asset id key for the Sorceress class gear manifest file.
pub const SORCERESS_GEAR_MANIFEST_PATH: &str = "gear/sorceress.json";
/// Asset id key for the top-level gear metadata manifest.
pub const GEAR_METADATA_PATH: &str = "gear.json";
/// Asset id key for the terrain tile manifest.
pub const TERRAIN_MANIFEST_PATH: &str = "tiles.json";
/// Probe terrain area id (Blood Moor).
pub const PROBE_TERRAIN_AREA: &str = "blood-moor";

/// Typed renderer-local failure. Failures are visible and never replaced by a
/// stand-in sprite, color card, guessed tile or synthetic asset.
#[derive(Debug)]
pub enum ClassicSceneError {
    Asset(ClassicAssetError),
    Terrain(TerrainError),
    Geometry(GeometryError),
    Placement(PlacementError),
    MissingRequiredContent {
        subject: String,
    },
    UnsupportedVisual {
        visual: u32,
        variant: u16,
        map_version: u32,
    },
    UnsupportedAsset {
        subject: String,
        reason: String,
    },
    EmptyFrame {
        subject: String,
        direction: u32,
        frame: u32,
    },
    InvalidPreparedScene {
        reason: String,
    },
    InvalidCapturePath {
        reason: String,
    },
}

impl std::fmt::Display for ClassicSceneError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Asset(error) => write!(f, "classic asset failure: {error}"),
            Self::Terrain(error) => write!(f, "classic terrain failure: {error}"),
            Self::Geometry(error) => write!(f, "classic frame geometry failure: {error}"),
            Self::Placement(error) => write!(f, "classic placement failure: {error}"),
            Self::MissingRequiredContent { subject } => {
                write!(f, "required classic content is missing: {subject}")
            }
            Self::UnsupportedVisual {
                visual,
                variant,
                map_version,
            } => write!(
                f,
                "visual {visual} variant {variant} is not in probe visual map version {map_version}"
            ),
            Self::UnsupportedAsset { subject, reason } => {
                write!(f, "classic asset {subject} is unsupported: {reason}")
            }
            Self::EmptyFrame {
                subject,
                direction,
                frame,
            } => write!(
                f,
                "{subject} direction {direction} frame {frame} is an explicit empty frame"
            ),
            Self::InvalidPreparedScene { reason } => {
                write!(f, "prepared classic scene is invalid: {reason}")
            }
            Self::InvalidCapturePath { reason } => {
                write!(f, "classic capture path is invalid: {reason}")
            }
        }
    }
}

impl std::error::Error for ClassicSceneError {}

impl From<ClassicAssetError> for ClassicSceneError {
    fn from(error: ClassicAssetError) -> Self {
        Self::Asset(error)
    }
}

impl From<ManifestError> for ClassicSceneError {
    fn from(error: ManifestError) -> Self {
        Self::Asset(ClassicAssetError::Manifest(error))
    }
}

impl From<AssetPathError> for ClassicSceneError {
    fn from(error: AssetPathError) -> Self {
        Self::Asset(ClassicAssetError::Path(error))
    }
}

impl From<GearMetadataError> for ClassicSceneError {
    fn from(error: GearMetadataError) -> Self {
        Self::Asset(ClassicAssetError::GearMetadata(error))
    }
}

impl From<TerrainError> for ClassicSceneError {
    fn from(error: TerrainError) -> Self {
        Self::Terrain(error)
    }
}

impl From<GeometryError> for ClassicSceneError {
    fn from(error: GeometryError) -> Self {
        Self::Geometry(error)
    }
}

impl From<PlacementError> for ClassicSceneError {
    fn from(error: PlacementError) -> Self {
        Self::Placement(error)
    }
}

/// Bounded, evidenced classic asset profile resolved from a probe visual id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ClassicVisualProfile {
    /// Empty-default Sorceress loadout composed from validated gear layers.
    SorceressEmptyIdle,
    /// Fallen1 idle packed sheet.
    Fallen1Idle,
}

impl ClassicVisualProfile {
    /// Resolve a probe visual/variant pair with the versioned bounded map.
    pub fn resolve_probe_visual(visual: u32, variant: u16) -> Result<Self, ClassicSceneError> {
        if variant != CLASSIC_PROBE_VARIANT {
            return Err(ClassicSceneError::UnsupportedVisual {
                visual,
                variant,
                map_version: CLASSIC_PROBE_VISUAL_MAP_VERSION,
            });
        }
        match visual {
            CLASSIC_PROBE_VISUAL_SORCERESS => Ok(Self::SorceressEmptyIdle),
            CLASSIC_PROBE_VISUAL_FALLEN1 => Ok(Self::Fallen1Idle),
            _ => Err(ClassicSceneError::UnsupportedVisual {
                visual,
                variant,
                map_version: CLASSIC_PROBE_VISUAL_MAP_VERSION,
            }),
        }
    }

    pub const fn profile_name(self) -> &'static str {
        match self {
            Self::SorceressEmptyIdle => "sorceress-stf-nu-empty-idle",
            Self::Fallen1Idle => "fallen1-nu-idle",
        }
    }

    /// Number of sheet directions declared by the evidenced animation.
    pub const fn directions(self) -> u32 {
        match self {
            Self::SorceressEmptyIdle => 16,
            Self::Fallen1Idle => 8,
        }
    }
}

/// Key of one lazily resolved classic frame. Direction/frame are separate from
/// placement coordinates; frames are cached per key, never per atlas.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ClassicFrameKey {
    pub visual: u32,
    pub variant: u16,
    pub direction: u8,
    pub frame: u32,
}

impl ClassicFrameKey {
    pub const fn new(visual: u32, variant: u16, direction: u8, frame: u32) -> Self {
        Self {
            visual,
            variant,
            direction,
            frame,
        }
    }
}

/// Decoded RGBA8 page held once behind an `Arc`; shared by every packed frame
/// that references the page.
#[derive(Debug, Clone, PartialEq)]
pub struct ClassicPageImage {
    pub path: AssetRelPath,
    pub width: u32,
    pub height: u32,
    pub rgba8: Vec<u8>,
}

impl ClassicPageImage {
    /// Checked RGBAPixel lookup for tests/diagnostics.
    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let index = ((y as usize)
            .checked_mul(self.width as usize)?
            .checked_add(x as usize)?)
        .checked_mul(4)?;
        let bytes = self.rgba8.get(index..index + 4)?;
        Some([bytes[0], bytes[1], bytes[2], bytes[3]])
    }
}

/// Resolved pixel surface for a frame.
#[derive(Debug, Clone, PartialEq)]
pub enum ClassicResolvedSurface {
    /// Tight composed RGBA8 image (gear layers composed into bounds).
    TightImage {
        width: u32,
        height: u32,
        rgba8: Vec<u8>,
    },
    /// Region of a shared decoded atlas page (packed sheet frame / tile atlas).
    PageRegion {
        page: Arc<ClassicPageImage>,
        source: URect,
    },
}

/// White-box source geometry retained for diagnostics/tests; placement uses
/// only the derived `center_offset` and visible size.
#[derive(Debug, Clone, PartialEq)]
pub enum ClassicFrameDiagnostics {
    Gear {
        bounds: GearBounds,
        opaque_pixels: usize,
    },
    Packed {
        source_rect: URect,
        trim: URect,
        frame_box: FrameBox,
        page_size: (u32, u32),
    },
}

/// One lazily resolved classic frame with visible-center placement metadata.
#[derive(Debug, Clone, PartialEq)]
pub struct ClassicResolvedFrame {
    pub key: ClassicFrameKey,
    pub profile: ClassicVisualProfile,
    /// Visible width in pixels (trim size for packed frames).
    pub width: u32,
    /// Visible height in pixels (trim size for packed frames).
    pub height: u32,
    /// Visible center relative to the actor foot point in logical right/down px.
    pub center_offset: LogicalPoint,
    /// Evidenced playback fps from the manifest/timing record (metadata only;
    /// never drives simulation or authoritative tick timing).
    pub fps: Option<f64>,
    /// Validated COF/gear order index for the frame's sprite direction.
    pub direction_order_index: u8,
    pub surface: ClassicResolvedSurface,
    pub diagnostics: ClassicFrameDiagnostics,
}

impl ClassicResolvedFrame {
    pub fn page_region(&self) -> Option<(&Arc<ClassicPageImage>, URect)> {
        match &self.surface {
            ClassicResolvedSurface::PageRegion { page, source } => Some((page, *source)),
            ClassicResolvedSurface::TightImage { .. } => None,
        }
    }
}

/// Deterministic bounded LRU cache keyed by an ordered key type.
///
/// The cache never iterates a hash map: entries are stored in a `BTreeMap` and
/// the LRU order is an explicit `VecDeque`. This is presentation caching only.
#[derive(Debug, Clone)]
pub struct BoundedLruCache<K: Ord + Clone, V> {
    capacity: usize,
    entries: BTreeMap<K, V>,
    order: VecDeque<K>,
}

impl<K: Ord + Clone, V> BoundedLruCache<K, V> {
    /// Construct a cache with at least one entry capacity.
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            entries: BTreeMap::new(),
            order: VecDeque::new(),
        }
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn contains_key(&self, key: &K) -> bool {
        self.entries.contains_key(key)
    }

    pub fn peek(&self, key: &K) -> Option<&V> {
        self.entries.get(key)
    }

    /// Get and mark the entry most-recently-used.
    pub fn get(&mut self, key: &K) -> Option<&V> {
        if self.entries.contains_key(key) {
            self.touch(key);
            self.entries.get(key)
        } else {
            None
        }
    }

    /// Insert/replace an entry, evicting the least-recently-used entry when
    /// over capacity. Returns the evicted `(key, value)` if any.
    pub fn insert(&mut self, key: K, value: V) -> Option<(K, V)> {
        if let Some(existing) = self.entries.get_mut(&key) {
            *existing = value;
            self.touch(&key);
            return None;
        }
        let mut evicted = None;
        while self.entries.len() >= self.capacity {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some(value) = self.entries.remove(&oldest) {
                evicted = Some((oldest, value));
            }
        }
        self.entries.insert(key.clone(), value);
        self.order.push_back(key);
        evicted
    }

    fn touch(&mut self, key: &K) {
        if let Some(position) = self.order.iter().position(|entry| entry == key) {
            self.order.remove(position);
        }
        self.order.push_back(key.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_visual_map_is_versioned_bounded_and_explicit() {
        assert_eq!(CLASSIC_PROBE_VISUAL_MAP_VERSION, 1);
        assert_eq!(
            ClassicVisualProfile::resolve_probe_visual(1, 0).unwrap(),
            ClassicVisualProfile::SorceressEmptyIdle
        );
        assert_eq!(
            ClassicVisualProfile::resolve_probe_visual(2, 0).unwrap(),
            ClassicVisualProfile::Fallen1Idle
        );
        assert_eq!(ClassicVisualProfile::SorceressEmptyIdle.directions(), 16);
        assert_eq!(ClassicVisualProfile::Fallen1Idle.directions(), 8);
        for (visual, variant) in [(0, 0), (3, 0), (1, 1), (2, 7), (u32::MAX, 0)] {
            assert!(matches!(
                ClassicVisualProfile::resolve_probe_visual(visual, variant),
                Err(ClassicSceneError::UnsupportedVisual { .. })
            ));
        }
    }

    #[test]
    fn bounded_cache_evicts_lru_entries_deterministically() {
        let mut cache = BoundedLruCache::new(3);
        assert_eq!(cache.capacity(), 3);
        assert!(cache.is_empty());
        assert!(cache.insert(1, "a").is_none());
        assert!(cache.insert(2, "b").is_none());
        assert!(cache.insert(3, "c").is_none());
        assert_eq!(cache.len(), 3);
        // Touch 1 so 2 becomes least-recently-used.
        assert_eq!(cache.get(&1), Some(&"a"));
        let evicted = cache.insert(4, "d").unwrap();
        assert_eq!(evicted, (2, "b"));
        assert_eq!(cache.len(), 3);
        assert!(!cache.contains_key(&2));
        assert_eq!(cache.peek(&1), Some(&"a"));
        // Replacing an existing key updates in place without eviction.
        assert!(cache.insert(3, "C").is_none());
        assert_eq!(cache.peek(&3), Some(&"C"));
        assert_eq!(cache.len(), 3);
        // Deterministic key ordering is BTreeMap order, not hash order.
        assert_eq!(BoundedLruCache::<u32, &str>::new(0).capacity(), 1);
    }

    #[test]
    fn page_image_pixel_lookup_is_bounds_checked() {
        let page = ClassicPageImage {
            path: AssetRelPath::parse("tiles/blood-moor.png").unwrap(),
            width: 2,
            height: 2,
            rgba8: vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16],
        };
        assert_eq!(page.pixel(0, 0), Some([1, 2, 3, 4]));
        assert_eq!(page.pixel(1, 1), Some([13, 14, 15, 16]));
        assert_eq!(page.pixel(2, 0), None);
        assert_eq!(page.pixel(0, 2), None);
    }
}
