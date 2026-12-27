//! Dual-target Classic probe scene loader/resolver over an explicit pack
//! reader, plus the staged browser asset-plan driver.
//!
//! All reads go through the synchronous read-only [`ClassicPackReader`] seam.
//! Native hosts use `LocalClassicPack` (canonical root, symlink rejection,
//! retained media group checks, bounded reads, verified manifest hashes)
//! through `ClassicFrameResolver::open` and `prepare_classic_probe_scene`.
//! Browser hosts derive the exact bounded
//! requests from Rust and stage immutable bytes into `MemoryClassicPack`
//! through [`ClassicBrowserPackPlan`], which builds and validates the same
//! [`PreparedClassicScene`] before sealing successfully loaded media. The generic resolver and plan compile on native
//! and WASM; no browser fetch, network or filesystem fallback exists here and
//! the native filesystem factory is `cfg`-gated to non-WASM targets.
//!
//! # Lazy, bounded loading
//!
//! * Static probe map version 1 resolves the empty Sorceress `STF-NU` idle and
//!   Fallen1 `NU` look exactly as before.
//! * Bounded live pose resolution (`resolve_live_frame`,
//!   `resolve_live_hero_frame`, `resolve_live_fallen1_frame`,
//!   `live_animation_metadata`) accepts only the closed profiles in
//!   [`super::visual`]: empty Sorceress STF `NU`/`RN` and Fallen1 `NU`/`A1`/
//!   `A2`. Gear metadata/class manifest/layer `.bin` sheets are retained at
//!   most once per accepted hero mode (2-state cap); Fallen1
//!   `monsters.json`/`timings.json`/raw mode sheet metadata are validated and
//!   retained at most once per accepted Fallen1 mode (3-state cap). Source
//!   manifest/timing validation failures fail typed before mode state is
//!   inserted and never fall back to `NU`.
//! * `tiles.json` is verified/parsed once on the first floor build.
//! * Resolved frames are cached per probe [`ClassicFrameKey`] or live
//!   [`ClassicLiveFrameKey`] (closed profile incl. mode + direction + frame)
//!   in one bounded LRU (`MAX_CACHED_FRAMES`); decoded pages are cached per
//!   asset path in a separate bounded LRU (`MAX_CACHED_PAGES`). Full atlases
//!   are never duplicated per frame.
//! * Every decoded/prepared asset is bounded by
//!   `SLICE_MAX_FILE_BYTES`/`PngDecodeLimits::default()` and the prepared-scene
//!   caps in `prepared.rs`.
//!
//! The Sorceress golden frame is produced by the validated gear functions
//! (`resolve_gear_animation` with the evidenced profile and empty equipment +
//! `load_resolved_gear_sheets_with_stats` + `compose_resolved_gear_frame`),
//! never from the raw class PNG and never from a procedural placeholder.

use std::collections::{BTreeMap, BTreeSet};
#[cfg(not(target_arch = "wasm32"))]
use std::path::Path;
use std::sync::Arc;

#[cfg(not(target_arch = "wasm32"))]
use d2s_classic_assets::LocalClassicPack;
use d2s_classic_assets::direction::DirectionLut;
use d2s_classic_assets::geometry::PixelSize;
use d2s_classic_assets::missiles::{
    ClassicProjectileProfile, MISSILES_MANIFEST_PATH, MissileManifest, MissileSheet,
};
use d2s_classic_assets::{
    AssetRelPath, ClassicAssetError, ClassicPackReader, GearBinLimits, GearBounds,
    GearClassManifest, GearClassProfile, GearComposeLimits, GearCompositionPass, GearEquipment,
    GearFacing, GearMetadata, MemoryClassicPack, MemoryPackLimits, MonsterByteTotals,
    PackProvenance, PackRequest, PackedSheet, PngDecodeLimits, SLICE_MAX_FILE_BYTES, SheetFrame,
    TerrainManifest, TimingsDocument, compose_resolved_gear_frame, decode_png_rgba8,
    gear_bin_asset_path, load_resolved_gear_sheets_with_stats, read_png_dimensions,
    resolve_gear_animation, resolve_idle_gear_animation, sha256_bytes, to_hex,
    validate_grid_sheet_page, validate_packed_sheet_totals,
};

use super::live_scene::live_projectiles::{
    ClassicLiveProjectileError, ClassicLiveProjectilePreparedProfile,
    ClassicLiveProjectileResolvedFrame, ClassicLiveProjectileVisualKey, ClassicProjectilePageKey,
    ClassicProjectilePageVerifier, expected_primary_page_size, expected_primary_source_ref,
    validate_resolved_projectile_frame_with_verifier,
};
use super::live_scene::{
    CLASSIC_LIVE_PREPARED_PROFILES, ClassicLiveFloor, ClassicLiveFrameProvider,
    ClassicLiveSceneError, PreparedClassicLiveScene,
};
use super::placement::{
    ClassicDepthKey, FLOOR_Z, LogicalPoint, actor_depth_z, gear_frame_center, packed_frame_center,
    tile_center_logical,
};
use super::prepared::{
    ClassicActorReport, ClassicActorRole, ClassicFloorReport, ClassicImageKey, ClassicSceneReport,
    ClassicSpriteRole, PreparedAtlas, PreparedClassicScene, PreparedImage, PreparedSprite,
};
use super::visual::{
    BoundedLruCache, CLASSIC_PROBE_DOWN_DIRECTION, CLASSIC_PROBE_FALLEN1_FOOT, CLASSIC_PROBE_FRAME,
    CLASSIC_PROBE_SORCERESS_FOOT, CLASSIC_PROBE_VARIANT, CLASSIC_PROBE_VISUAL_FALLEN1,
    CLASSIC_PROBE_VISUAL_MAP_VERSION, CLASSIC_PROBE_VISUAL_SORCERESS, ClassicFallen1Mode,
    ClassicFrameDiagnostics, ClassicFrameKey, ClassicHeroMode, ClassicLiveAnimationMetadata,
    ClassicLiveFrameKey, ClassicLiveProfile, ClassicLiveResolvedFrame, ClassicPageImage,
    ClassicResolvedFrame, ClassicResolvedSurface, ClassicSceneError, ClassicVisualProfile,
    FALLEN1_MANIFEST_PATH, GEAR_METADATA_PATH, MAX_CACHED_FRAMES, MAX_CACHED_PAGES,
    PROBE_FLOOR_GRID_RADIUS, PROBE_TERRAIN_AREA, SORCERESS_GEAR_MANIFEST_PATH,
    TERRAIN_MANIFEST_PATH,
};

/// Prepared actor metadata map plus closed primary-projectile prepared
/// profiles produced by one preflight pass.
pub type PreparedLiveSceneBundle = (
    BTreeMap<ClassicLiveProfile, ClassicLiveAnimationMetadata>,
    BTreeMap<ClassicProjectileProfile, ClassicLiveProjectilePreparedProfile>,
);

/// Stats snapshot of the lazily bounded resolver caches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ClassicResolverStats {
    pub frame_hits: u64,
    pub frame_misses: u64,
    pub page_hits: u64,
    pub page_misses: u64,
    pub frame_cache_len: usize,
    pub frame_cache_capacity: usize,
    pub page_cache_len: usize,
    pub page_cache_capacity: usize,
}

struct GearState {
    metadata: GearMetadata,
    resolved: d2s_classic_assets::ResolvedGearAnimation,
    sheets: Vec<Option<d2s_classic_assets::GearBinSheet>>,
    live: ClassicLiveAnimationMetadata,
}

struct FallenState {
    sheet: PackedSheet,
    page_sizes: Vec<PixelSize>,
    timing_fps: f64,
    live: ClassicLiveAnimationMetadata,
}

const MONSTERS_MANIFEST_PATH: &str = "monsters.json";
const TIMINGS_MANIFEST_PATH: &str = "timings.json";
const FALLEN1_LIVE_DIRECTIONS: u32 = 8;
const MAX_LIVE_GEAR_MODE_STATES: usize = 2;
const MAX_LIVE_FALLEN1_MODE_STATES: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum ResolvedFrameCacheKey {
    Probe(ClassicFrameKey),
    Live(ClassicLiveFrameKey),
}

#[derive(Clone)]
enum CachedResolvedFrame {
    Probe(Arc<ClassicResolvedFrame>),
    Live(Arc<ClassicLiveResolvedFrame>),
}

struct ComposedGearState {
    width: u32,
    height: u32,
    center_offset: LogicalPoint,
    direction_order_index: u8,
    bounds: GearBounds,
    opaque_pixels: usize,
    rgba8: Vec<u8>,
    fps: f64,
}

/// Target-default pack reader for a bare `ClassicFrameResolver`.
///
/// On native targets bare `ClassicFrameResolver` means
/// `ClassicFrameResolver<LocalClassicPack>` exactly as before; on WASM (where
/// `LocalClassicPack` is not compiled) it means
/// `ClassicFrameResolver<MemoryClassicPack>`. Explicit generic parameters
/// (`ClassicFrameResolver<MemoryClassicPack>`, `ClassicFrameResolver<&MemoryClassicPack>`)
/// always work on both targets.
#[cfg(not(target_arch = "wasm32"))]
pub type ClassicDefaultPackReader = LocalClassicPack;
/// Target-default pack reader for a bare `ClassicFrameResolver` (WASM).
#[cfg(target_arch = "wasm32")]
pub type ClassicDefaultPackReader = MemoryClassicPack;

/// Renderer-local Classic probe frame resolver with lazy bounded caches.
///
/// Generic over the synchronous read-only [`ClassicPackReader`] seam with a
/// target-specific default: native bare `ClassicFrameResolver` is
/// `ClassicFrameResolver<LocalClassicPack>` (preserving `open`/`pack`), while
/// browser hosts use explicit `ClassicFrameResolver<MemoryClassicPack>` /
/// `ClassicFrameResolver<&MemoryClassicPack>` or drive a sealed
/// `MemoryClassicPack` through [`ClassicBrowserPackPlan`]. Loading/caching
/// behavior is identical for every reader; no filesystem, network, clock or
/// simulation state is touched here.
struct ProjectileResolverState {
    sheet: MissileSheet,
    prepared: ClassicLiveProjectilePreparedProfile,
    page: Arc<ClassicPageImage>,
    page_key: ClassicProjectilePageKey,
}

struct ClassicResolverSeed {
    gear: BTreeMap<ClassicHeroMode, GearState>,
    fallen: BTreeMap<ClassicFallen1Mode, FallenState>,
    terrain: Option<TerrainManifest>,
    frame_cache: BoundedLruCache<ResolvedFrameCacheKey, CachedResolvedFrame>,
    page_cache: BoundedLruCache<AssetRelPath, Arc<ClassicPageImage>>,
    projectile_manifest: Option<MissileManifest>,
    projectile_states: BTreeMap<ClassicProjectileProfile, ProjectileResolverState>,
    projectile_frames:
        BoundedLruCache<ClassicLiveProjectileVisualKey, Arc<ClassicLiveProjectileResolvedFrame>>,
    projectile_page_verifier: ClassicProjectilePageVerifier,
}

/// Maximum cached resolved primary-projectile frames in the resolver.
const MAX_CACHED_PROJECTILE_FRAMES: usize = 64;

pub struct ClassicFrameResolver<P: ClassicPackReader = ClassicDefaultPackReader> {
    pack: P,
    gear: BTreeMap<ClassicHeroMode, GearState>,
    fallen: BTreeMap<ClassicFallen1Mode, FallenState>,
    terrain: Option<TerrainManifest>,
    frame_cache: BoundedLruCache<ResolvedFrameCacheKey, CachedResolvedFrame>,
    page_cache: BoundedLruCache<AssetRelPath, Arc<ClassicPageImage>>,
    stats: ClassicResolverStats,
    projectile_manifest: Option<MissileManifest>,
    projectile_states: BTreeMap<ClassicProjectileProfile, ProjectileResolverState>,
    projectile_frames:
        BoundedLruCache<ClassicLiveProjectileVisualKey, Arc<ClassicLiveProjectileResolvedFrame>>,
    projectile_page_verifier: ClassicProjectilePageVerifier,
}

#[cfg(not(target_arch = "wasm32"))]
impl ClassicFrameResolver<LocalClassicPack> {
    /// Open an explicit root + provenance file through the validated pack guard.
    pub fn open(root: &Path, provenance: &Path) -> Result<Self, ClassicSceneError> {
        let pack = LocalClassicPack::open(root, provenance)?;
        Ok(Self::from_pack(pack))
    }
}

impl<P: ClassicPackReader> ClassicFrameResolver<P> {
    /// Wrap an already-opened validated pack (native `LocalClassicPack` or
    /// sealed `MemoryClassicPack`, borrowed or owned).
    pub fn from_pack(pack: P) -> Self {
        Self {
            pack,
            gear: BTreeMap::new(),
            fallen: BTreeMap::new(),
            terrain: None,
            frame_cache: BoundedLruCache::new(MAX_CACHED_FRAMES),
            page_cache: BoundedLruCache::new(MAX_CACHED_PAGES),
            stats: ClassicResolverStats {
                frame_cache_capacity: MAX_CACHED_FRAMES,
                page_cache_capacity: MAX_CACHED_PAGES,
                ..Default::default()
            },
            projectile_manifest: None,
            projectile_states: BTreeMap::new(),
            projectile_frames: BoundedLruCache::new(MAX_CACHED_PROJECTILE_FRAMES),
            projectile_page_verifier: ClassicProjectilePageVerifier::new(),
        }
    }

    /// Construct a resolver over a newly owned pack (for example the sealed
    /// `MemoryClassicPack`) carrying the already-decoded pages, metadata and
    /// caches from the unsealed preflight resolver so the first live frame
    /// never re-decodes a full source page.
    fn from_pack_with_seed(pack: P, seed: ClassicResolverSeed) -> Self {
        Self {
            pack,
            gear: seed.gear,
            fallen: seed.fallen,
            terrain: seed.terrain,
            frame_cache: seed.frame_cache,
            page_cache: seed.page_cache,
            stats: ClassicResolverStats {
                frame_cache_capacity: MAX_CACHED_FRAMES,
                page_cache_capacity: MAX_CACHED_PAGES,
                ..Default::default()
            },
            projectile_manifest: seed.projectile_manifest,
            projectile_states: seed.projectile_states,
            projectile_frames: seed.projectile_frames,
            projectile_page_verifier: seed.projectile_page_verifier,
        }
    }

    fn into_seed(self) -> ClassicResolverSeed {
        ClassicResolverSeed {
            gear: self.gear,
            fallen: self.fallen,
            terrain: self.terrain,
            frame_cache: self.frame_cache,
            page_cache: self.page_cache,
            projectile_manifest: self.projectile_manifest,
            projectile_states: self.projectile_states,
            projectile_frames: self.projectile_frames,
            projectile_page_verifier: self.projectile_page_verifier,
        }
    }

    pub fn pack(&self) -> &P {
        &self.pack
    }

    /// Snapshot cache statistics.
    pub fn stats(&self) -> ClassicResolverStats {
        ClassicResolverStats {
            frame_cache_len: self.frame_cache.len(),
            page_cache_len: self.page_cache.len(),
            ..self.stats
        }
    }

    fn read_verified_manifest(&self, path: &str) -> Result<Vec<u8>, ClassicSceneError> {
        let rel = AssetRelPath::parse(path)?;
        Ok(self
            .pack
            .read_verified_manifest(&rel, SLICE_MAX_FILE_BYTES)?)
    }

    fn read_retained(&self, rel: &AssetRelPath) -> Result<Vec<u8>, ClassicSceneError> {
        Ok(self.pack.read_retained_file(rel, SLICE_MAX_FILE_BYTES)?)
    }

    /// Lazily resolve one classic probe frame, caching it by [`ClassicFrameKey`]
    /// under the separate static-probe cache namespace (unchanged v1 map).
    pub fn resolve_frame(
        &mut self,
        visual: u32,
        variant: u16,
        direction: u8,
        frame: u32,
    ) -> Result<Arc<ClassicResolvedFrame>, ClassicSceneError> {
        let profile = ClassicVisualProfile::resolve_probe_visual(visual, variant)?;
        let key = ClassicFrameKey::new(visual, variant, direction, frame);
        let cache_key = ResolvedFrameCacheKey::Probe(key);
        if let Some(cached) = self.frame_cache.get(&cache_key) {
            self.stats.frame_hits = self.stats.frame_hits.saturating_add(1);
            return match cached {
                CachedResolvedFrame::Probe(frame) => Ok(frame.clone()),
                CachedResolvedFrame::Live(_) => Err(ClassicSceneError::InvalidPreparedScene {
                    reason: "probe frame cache key collided with live frame".to_string(),
                }),
            };
        }
        self.stats.frame_misses = self.stats.frame_misses.saturating_add(1);
        let resolved = match profile {
            ClassicVisualProfile::SorceressEmptyIdle => {
                self.resolve_gear_frame(key, direction, frame)?
            }
            ClassicVisualProfile::Fallen1Idle => {
                self.resolve_fallen_frame(key, direction, frame)?
            }
        };
        let resolved = Arc::new(resolved);
        self.frame_cache
            .insert(cache_key, CachedResolvedFrame::Probe(resolved.clone()));
        Ok(resolved)
    }

    /// Lazily resolve one live classic frame. The cache key includes the full
    /// closed profile (class + mode) plus direction/frame, so `NU`/`RN` and
    /// `NU`/`A1`/`A2` frames can never alias. Failures never populate the frame
    /// cache and never fall back to another mode.
    pub fn resolve_live_frame(
        &mut self,
        profile: ClassicLiveProfile,
        direction: u8,
        frame: u32,
    ) -> Result<Arc<ClassicLiveResolvedFrame>, ClassicSceneError> {
        let key = ClassicLiveFrameKey::new(profile, direction, frame);
        let cache_key = ResolvedFrameCacheKey::Live(key);
        if let Some(cached) = self.frame_cache.get(&cache_key) {
            self.stats.frame_hits = self.stats.frame_hits.saturating_add(1);
            return match cached {
                CachedResolvedFrame::Live(frame) => Ok(frame.clone()),
                CachedResolvedFrame::Probe(_) => Err(ClassicSceneError::InvalidPreparedScene {
                    reason: "live frame cache key collided with probe frame".to_string(),
                }),
            };
        }
        self.stats.frame_misses = self.stats.frame_misses.saturating_add(1);
        let resolved = match profile {
            ClassicLiveProfile::SorceressEmpty { mode } => {
                self.resolve_live_gear_frame(key, mode, direction, frame)?
            }
            ClassicLiveProfile::Fallen1 { mode } => {
                self.resolve_live_fallen_frame(key, mode, direction, frame)?
            }
        };
        let resolved = Arc::new(resolved);
        self.frame_cache
            .insert(cache_key, CachedResolvedFrame::Live(resolved.clone()));
        Ok(resolved)
    }

    /// Typed live hero pose frame (empty Sorceress STF `NU`/`RN` only).
    pub fn resolve_live_hero_frame(
        &mut self,
        mode: ClassicHeroMode,
        direction: u8,
        frame: u32,
    ) -> Result<Arc<ClassicLiveResolvedFrame>, ClassicSceneError> {
        self.resolve_live_frame(
            ClassicLiveProfile::SorceressEmpty { mode },
            direction,
            frame,
        )
    }

    /// Typed live Fallen1 packed-look frame (`NU`/`A1`/`A2` only).
    pub fn resolve_live_fallen1_frame(
        &mut self,
        mode: ClassicFallen1Mode,
        direction: u8,
        frame: u32,
    ) -> Result<Arc<ClassicLiveResolvedFrame>, ClassicSceneError> {
        self.resolve_live_frame(ClassicLiveProfile::Fallen1 { mode }, direction, frame)
    }

    /// Strictly parse and verify `missiles.json` once for this resolver.
    fn ensure_projectile_manifest(&mut self) -> Result<(), ClassicLiveProjectileError> {
        if self.projectile_manifest.is_some() {
            return Ok(());
        }
        let rel = AssetRelPath::parse(MISSILES_MANIFEST_PATH)
            .map_err(|error| ClassicLiveProjectileError::ClassicAsset(error.into()))?;
        let bytes = self
            .pack
            .read_verified_manifest(&rel, SLICE_MAX_FILE_BYTES)
            .map_err(ClassicLiveProjectileError::ClassicAsset)?;
        let value =
            d2s_classic_assets::terrain::parse_strict_json_bytes(&bytes, MISSILES_MANIFEST_PATH)
                .map_err(|error| ClassicLiveProjectileError::ManifestStrictJson {
                    reason: error.to_string(),
                })?;
        let manifest = MissileManifest::from_value(&value)?;
        self.projectile_manifest = Some(manifest);
        Ok(())
    }

    /// Load, decode and validate one closed primary projectile profile.
    /// Reads the exact retained PNG once, verifies the grid page size, binds
    /// both PNG and decoded RGBA8 digests and validates every source frame.
    fn load_projectile_profile(
        &mut self,
        profile: ClassicProjectileProfile,
    ) -> Result<(), ClassicLiveProjectileError> {
        if self.projectile_states.contains_key(&profile) {
            return Ok(());
        }
        self.ensure_projectile_manifest()?;
        let sheet = self
            .projectile_manifest
            .as_ref()
            .and_then(|manifest| manifest.sheet(profile.asset_token()))
            .cloned()
            .ok_or_else(|| ClassicLiveProjectileError::ManifestProfile {
                profile,
                reason: format!(
                    "missiles.json lacks exact closed token {}",
                    profile.asset_token()
                ),
            })?;
        if sheet.file().as_str() != profile.asset_path() {
            return Err(ClassicLiveProjectileError::ManifestProfile {
                profile,
                reason: format!(
                    "missiles.json token {} declares path {}, expected {}",
                    profile.asset_token(),
                    sheet.file().as_str(),
                    profile.asset_path()
                ),
            });
        }
        let page_path = AssetRelPath::parse(profile.asset_path())
            .map_err(|error| ClassicLiveProjectileError::ClassicAsset(error.into()))?;
        let bytes = self
            .pack
            .read_retained_file(&page_path, SLICE_MAX_FILE_BYTES)
            .map_err(ClassicLiveProjectileError::ClassicAsset)?;
        let png_sha256 = sha256_bytes(&bytes);
        let decoded = decode_png_rgba8(&bytes, PngDecodeLimits::default())
            .map_err(ClassicLiveProjectileError::ClassicAsset)?;
        let page_size = validate_grid_sheet_page(sheet.sheet(), decoded.image.size())
            .map_err(ClassicLiveProjectileError::ClassicAsset)?;
        let rgba8 = decoded.image.pixels().to_vec();
        let rgba8_sha256 = sha256_bytes(&rgba8);
        let page = Arc::new(ClassicPageImage {
            path: page_path.clone(),
            width: page_size.width,
            height: page_size.height,
            rgba8,
        });
        let page_key = ClassicProjectilePageKey {
            profile,
            asset_path: page_path,
            png_sha256,
            rgba8_sha256,
            width: page_size.width,
            height: page_size.height,
        };
        let prepared =
            ClassicLiveProjectilePreparedProfile::from_sheet(profile, &sheet, page_key.clone())?;
        // Validate every direction/frame source and anchored quad geometry
        // against the decoded page before the profile becomes usable.
        for direction in 0..prepared.timing.directions {
            for frame in 0..prepared.timing.frames_per_direction {
                let source = sheet.frame_source(direction, frame)?;
                let expected = expected_primary_source_ref(&prepared.timing, direction, frame)?;
                if source != expected {
                    return Err(ClassicLiveProjectileError::ResolvedFrameMismatch {
                        profile,
                        reason: format!(
                            "sheet source frame {direction}/{frame} disagrees with closed grid formula"
                        ),
                    });
                }
                let direction_u8 = u8::try_from(direction).map_err(|_| {
                    ClassicLiveProjectileError::ResolvedFrameMismatch {
                        profile,
                        reason: "direction exceeds u8".to_string(),
                    }
                })?;
                let center_offset = packed_frame_center(source.trim, source.frame_box)
                    .map_err(ClassicLiveProjectileError::Placement)?;
                let resolved = ClassicLiveProjectileResolvedFrame {
                    profile,
                    direction: direction_u8,
                    frame,
                    source,
                    page_key: page_key.clone(),
                    page: page.clone(),
                    center_offset,
                };
                let _ = validate_resolved_projectile_frame_with_verifier(
                    &prepared,
                    direction_u8,
                    frame,
                    &resolved,
                    &mut self.projectile_page_verifier,
                )?;
            }
        }
        self.projectile_states.insert(
            profile,
            ProjectileResolverState {
                sheet,
                prepared,
                page,
                page_key,
            },
        );
        Ok(())
    }

    /// Eagerly validate, decode and precompile the three closed
    /// primary-projectile profiles and resolve one representative frame for
    /// each. Called before sealing the memory pack.
    pub fn preflight_live_projectiles(
        &mut self,
    ) -> Result<
        BTreeMap<ClassicProjectileProfile, ClassicLiveProjectilePreparedProfile>,
        ClassicLiveProjectileError,
    > {
        let mut prepared = BTreeMap::new();
        for profile in ClassicProjectileProfile::ALL {
            self.load_projectile_profile(profile)?;
            let state = self
                .projectile_states
                .get(&profile)
                .ok_or(ClassicLiveProjectileError::MissingPreparedProfile { profile })?;
            prepared.insert(profile, state.prepared.clone());
        }
        for profile in ClassicProjectileProfile::ALL {
            let _ = self.resolve_projectile_frame(
                profile,
                CLASSIC_PROBE_DOWN_DIRECTION,
                CLASSIC_PROBE_FRAME,
            )?;
        }
        Ok(prepared)
    }

    /// Lazily resolve one closed primary-projectile source frame, bounded by
    /// the resolver's deterministic projectile frame cache. The decoded page
    /// is shared (`Arc`) across every frame of the profile; no full-page PNG
    /// decode or read happens per frame after the profile is loaded.
    pub fn resolve_projectile_frame(
        &mut self,
        profile: ClassicProjectileProfile,
        direction: u8,
        frame: u32,
    ) -> Result<Arc<ClassicLiveProjectileResolvedFrame>, ClassicLiveProjectileError> {
        self.load_projectile_profile(profile)?;
        let key = ClassicLiveProjectileVisualKey::new(profile, direction, frame);
        if let Some(cached) = self.projectile_frames.get(&key) {
            return Ok(cached.clone());
        }
        let resolved = {
            let state = self
                .projectile_states
                .get(&profile)
                .ok_or(ClassicLiveProjectileError::MissingPreparedProfile { profile })?;
            if u32::from(direction) >= state.prepared.timing.directions {
                return Err(ClassicLiveProjectileError::ResolvedFrameMismatch {
                    profile,
                    reason: format!("direction {direction} is out of range"),
                });
            }
            if frame >= state.prepared.timing.frames_per_direction {
                return Err(ClassicLiveProjectileError::ResolvedFrameMismatch {
                    profile,
                    reason: format!("frame {frame} is out of range"),
                });
            }
            let source = state.sheet.frame_source(u32::from(direction), frame)?;
            let center_offset = packed_frame_center(source.trim, source.frame_box)
                .map_err(ClassicLiveProjectileError::Placement)?;
            let resolved = ClassicLiveProjectileResolvedFrame {
                profile,
                direction,
                frame,
                source,
                page_key: state.page_key.clone(),
                page: state.page.clone(),
                center_offset,
            };
            let _ = validate_resolved_projectile_frame_with_verifier(
                &state.prepared,
                direction,
                frame,
                &resolved,
                &mut self.projectile_page_verifier,
            )?;
            Arc::new(resolved)
        };
        self.projectile_frames.insert(key, resolved.clone());
        Ok(resolved)
    }

    /// Load/validate one accepted live profile and return its grounded source
    /// metadata (fps, directions, framesPerDirection, event map) without
    /// resolving a frame. Unknown/corrupt source metadata fails typed.
    pub fn live_animation_metadata(
        &mut self,
        profile: ClassicLiveProfile,
    ) -> Result<ClassicLiveAnimationMetadata, ClassicSceneError> {
        match profile {
            ClassicLiveProfile::SorceressEmpty { mode } => {
                self.load_gear_state(mode)?;
                self.gear
                    .get(&mode)
                    .map(|state| state.live.clone())
                    .ok_or_else(|| ClassicSceneError::InvalidPreparedScene {
                        reason: "gear state was not loaded".to_string(),
                    })
            }
            ClassicLiveProfile::Fallen1 { mode } => {
                self.load_fallen_state(mode)?;
                self.fallen
                    .get(&mode)
                    .map(|state| state.live.clone())
                    .ok_or_else(|| ClassicSceneError::InvalidPreparedScene {
                        reason: "fallen state was not loaded".to_string(),
                    })
            }
        }
    }

    fn load_gear_state(&mut self, mode: ClassicHeroMode) -> Result<(), ClassicSceneError> {
        if self.gear.contains_key(&mode) {
            return Ok(());
        }
        if self.gear.len() >= MAX_LIVE_GEAR_MODE_STATES {
            return Err(ClassicSceneError::InvalidLiveAnimation {
                subject: "sorceress empty STF".to_string(),
                reason: "live gear mode state bound was exceeded".to_string(),
            });
        }
        let gear_bytes = self.read_verified_manifest(GEAR_METADATA_PATH)?;
        let metadata = GearMetadata::from_json_bytes(&gear_bytes)?;
        let sorceress_rel = AssetRelPath::parse(SORCERESS_GEAR_MANIFEST_PATH)?;
        let sorceress_bytes = self.read_retained(&sorceress_rel)?;
        let manifest = GearClassManifest::from_json_bytes(&sorceress_bytes)?;
        let profile = GearClassProfile::sorceress_evidenced();
        let mode_code = mode.mode_code();
        let expected_key = format!("STF-{mode_code}");
        let resolved = resolve_gear_animation(
            &metadata,
            &manifest,
            &profile,
            &GearEquipment::new(),
            mode_code,
        )?;
        if resolved.animation_key() != expected_key || resolved.mode() != mode_code {
            let requirement = if mode == ClassicHeroMode::Neutral {
                "probe profile requires empty STF-NU idle".to_string()
            } else {
                format!("live profile requires empty {expected_key}")
            };
            return Err(ClassicSceneError::UnsupportedAsset {
                subject: profile.class_id().to_string(),
                reason: format!(
                    "{requirement}, resolved {} / {}",
                    resolved.animation_key(),
                    resolved.mode()
                ),
            });
        }
        let live = live_gear_metadata(mode, &resolved, &manifest)?;
        let loaded = load_resolved_gear_sheets_with_stats(
            &self.pack,
            profile.class_id(),
            &resolved,
            GearBinLimits::default(),
        )?;
        let sheets: Vec<Option<d2s_classic_assets::GearBinSheet>> = loaded
            .into_iter()
            .map(|slot| slot.map(|page| page.sheet().clone()))
            .collect();
        self.gear.insert(
            mode,
            GearState {
                metadata,
                resolved,
                sheets,
                live,
            },
        );
        Ok(())
    }

    fn compose_gear_state(
        gear: &GearState,
        direction: u8,
        frame: u32,
    ) -> Result<ComposedGearState, ClassicSceneError> {
        let facing =
            GearFacing::from_sprite_direction(gear.resolved.directions(), u32::from(direction))
                .map_err(ClassicAssetError::GearCompose)?;
        let composed = compose_resolved_gear_frame(
            &gear.metadata,
            &gear.resolved,
            &gear.sheets,
            u32::from(direction),
            frame,
            GearCompositionPass::Normal,
            GearComposeLimits::default(),
        )?;
        let bounds = composed.bounds();
        let opaque_pixels = composed.opaque_pixels();
        if opaque_pixels == 0 {
            return Err(ClassicSceneError::UnsupportedAsset {
                subject: format!(
                    "sorceress {} direction {direction} frame {frame}",
                    gear.live.animation_key
                ),
                reason: "composed gear frame has no opaque pixels".to_string(),
            });
        }
        let center_offset = gear_frame_center(bounds)?;
        let image = composed.image();
        let width = image.width();
        let height = image.height();
        let rgba8 = image.pixels().to_vec();
        Ok(ComposedGearState {
            width,
            height,
            center_offset,
            direction_order_index: facing.order_index,
            bounds,
            opaque_pixels,
            rgba8,
            fps: gear.live.fps,
        })
    }

    fn resolve_gear_frame(
        &mut self,
        key: ClassicFrameKey,
        direction: u8,
        frame: u32,
    ) -> Result<ClassicResolvedFrame, ClassicSceneError> {
        self.load_gear_state(ClassicHeroMode::Neutral)?;
        let gear = self.gear.get(&ClassicHeroMode::Neutral).ok_or_else(|| {
            ClassicSceneError::InvalidPreparedScene {
                reason: "gear state was not loaded".to_string(),
            }
        })?;
        let composed = Self::compose_gear_state(gear, direction, frame)?;
        Ok(ClassicResolvedFrame {
            key,
            profile: ClassicVisualProfile::SorceressEmptyIdle,
            width: composed.width,
            height: composed.height,
            center_offset: composed.center_offset,
            fps: Some(composed.fps),
            direction_order_index: composed.direction_order_index,
            surface: ClassicResolvedSurface::TightImage {
                width: composed.width,
                height: composed.height,
                rgba8: composed.rgba8,
            },
            diagnostics: ClassicFrameDiagnostics::Gear {
                bounds: composed.bounds,
                opaque_pixels: composed.opaque_pixels,
            },
        })
    }

    fn resolve_live_gear_frame(
        &mut self,
        key: ClassicLiveFrameKey,
        mode: ClassicHeroMode,
        direction: u8,
        frame: u32,
    ) -> Result<ClassicLiveResolvedFrame, ClassicSceneError> {
        self.load_gear_state(mode)?;
        let (composed, animation) = {
            let gear =
                self.gear
                    .get(&mode)
                    .ok_or_else(|| ClassicSceneError::InvalidPreparedScene {
                        reason: "gear state was not loaded".to_string(),
                    })?;
            (
                Self::compose_gear_state(gear, direction, frame)?,
                gear.live.clone(),
            )
        };
        Ok(ClassicLiveResolvedFrame {
            key,
            profile: ClassicLiveProfile::SorceressEmpty { mode },
            width: composed.width,
            height: composed.height,
            center_offset: composed.center_offset,
            fps: animation.fps,
            direction_order_index: composed.direction_order_index,
            surface: ClassicResolvedSurface::TightImage {
                width: composed.width,
                height: composed.height,
                rgba8: composed.rgba8,
            },
            diagnostics: ClassicFrameDiagnostics::Gear {
                bounds: composed.bounds,
                opaque_pixels: composed.opaque_pixels,
            },
            animation,
        })
    }

    fn load_fallen_state(&mut self, mode: ClassicFallen1Mode) -> Result<(), ClassicSceneError> {
        if self.fallen.contains_key(&mode) {
            return Ok(());
        }
        if self.fallen.len() >= MAX_LIVE_FALLEN1_MODE_STATES {
            return Err(ClassicSceneError::InvalidLiveAnimation {
                subject: "fallen1".to_string(),
                reason: "live fallen1 mode state bound was exceeded".to_string(),
            });
        }
        let mode_code = mode.mode_code();
        let monsters_bytes = self.read_verified_manifest(MONSTERS_MANIFEST_PATH)?;
        let totals = MonsterByteTotals::from_json_bytes(&monsters_bytes)?;
        let timings_bytes = self.read_verified_manifest(TIMINGS_MANIFEST_PATH)?;
        let timings = TimingsDocument::from_json_bytes(&timings_bytes)?;
        let fallen_rel = AssetRelPath::parse(FALLEN1_MANIFEST_PATH)?;
        let fallen_bytes = self.read_retained(&fallen_rel)?;
        // Strict duplicate-key JSON parse: a raw monster look manifest is not
        // protected by the top-level monsters.json/timings.json hashes and
        // `serde_json::Value` would silently overwrite duplicate mode keys.
        let fallen_value = d2s_classic_assets::terrain::parse_strict_json_bytes(
            &fallen_bytes,
            FALLEN1_MANIFEST_PATH,
        )?;
        let modes =
            fallen_value
                .as_object()
                .ok_or_else(|| ClassicSceneError::UnsupportedAsset {
                    subject: FALLEN1_MANIFEST_PATH.to_string(),
                    reason: "monster look manifest is not a mode map object".to_string(),
                })?;
        let mode_value =
            modes
                .get(mode_code)
                .ok_or_else(|| ClassicSceneError::MissingRequiredContent {
                    subject: format!("{FALLEN1_MANIFEST_PATH} mode {mode_code}"),
                })?;
        let sheet = PackedSheet::from_manifest_value(mode_value)?;
        let declared = totals.declared("fallen1", mode_code).ok_or_else(|| {
            ClassicSceneError::MissingRequiredContent {
                subject: format!("monsters.json fallen1.{mode_code}"),
            }
        })?;
        let mut page_sizes = Vec::with_capacity(sheet.pages().len());
        for page in sheet.pages() {
            let bytes = self.read_retained(page)?;
            let size = read_png_dimensions(&bytes, PngDecodeLimits::default().max_internal_bytes)?;
            page_sizes.push(size);
        }
        validate_packed_sheet_totals(
            &sheet,
            &page_sizes,
            &format!("monsters.json fallen1.{mode_code}"),
            declared,
        )?;
        if sheet.directions() != FALLEN1_LIVE_DIRECTIONS {
            return Err(ClassicSceneError::UnsupportedAsset {
                subject: format!("{FALLEN1_MANIFEST_PATH} mode {mode_code}"),
                reason: format!(
                    "live fallen1 mode requires {FALLEN1_LIVE_DIRECTIONS} directions, got {}",
                    sheet.directions()
                ),
            });
        }
        let timing = timings.timing("fallen1", mode_code).ok_or_else(|| {
            ClassicSceneError::MissingRequiredContent {
                subject: format!("timings.json fallen1.{mode_code}"),
            }
        })?;
        timings.validate_sheet("fallen1", mode_code, &sheet)?;
        sheet.validate_with_page_sizes(&page_sizes)?;
        let live = ClassicLiveAnimationMetadata::new(
            ClassicLiveProfile::Fallen1 { mode },
            format!("fallen1-{mode_code}"),
            sheet.directions(),
            sheet.frames_per_direction(),
            timing.fps,
            timing.events.clone(),
        )?
        .with_exact_source_fps(timing.fps_exact)?;
        self.fallen.insert(
            mode,
            FallenState {
                sheet,
                page_sizes,
                timing_fps: timing.fps,
                live,
            },
        );
        Ok(())
    }

    fn fallen_frame_lookup(
        sheet: &PackedSheet,
        page_sizes: &[PixelSize],
        mode: ClassicFallen1Mode,
        direction: u8,
        frame: u32,
    ) -> Result<(d2s_classic_assets::SourceRef, u8, AssetRelPath, PixelSize), ClassicSceneError>
    {
        let mode_code = mode.mode_code();
        let frame_entry = sheet.index_of(u32::from(direction), frame)?;
        let source = match frame_entry {
            SheetFrame::Empty => {
                return Err(ClassicSceneError::EmptyFrame {
                    subject: format!("fallen1 {mode_code}"),
                    direction: u32::from(direction),
                    frame,
                });
            }
            SheetFrame::Drawable(source) => source,
        };
        let lut = DirectionLut::from_directions(sheet.directions()).ok_or_else(|| {
            ClassicSceneError::UnsupportedAsset {
                subject: "sprites/monsters/fallen1.json".to_string(),
                reason: format!(
                    "directions {} have no classic direction LUT",
                    sheet.directions()
                ),
            }
        })?;
        let order_index =
            lut.order_index(u32::from(direction))
                .ok_or(ClassicSceneError::UnsupportedAsset {
                    subject: format!("fallen1 {mode_code} direction"),
                    reason: format!("direction {direction} has no order index"),
                })?;
        let page_path = sheet
            .pages()
            .get(source.page as usize)
            .ok_or_else(|| ClassicSceneError::UnsupportedAsset {
                subject: format!("fallen1 {mode_code} page"),
                reason: format!("frame references page {} out of bounds", source.page),
            })?
            .clone();
        let page_size = page_sizes
            .get(source.page as usize)
            .copied()
            .ok_or_else(|| ClassicSceneError::UnsupportedAsset {
                subject: format!("fallen1 {mode_code} page"),
                reason: "page size is missing for packed frame".to_string(),
            })?;
        Ok((source, order_index, page_path, page_size))
    }

    fn resolve_fallen_frame(
        &mut self,
        key: ClassicFrameKey,
        direction: u8,
        frame: u32,
    ) -> Result<ClassicResolvedFrame, ClassicSceneError> {
        let mode = ClassicFallen1Mode::Nu;
        self.load_fallen_state(mode)?;
        let (source, order_index, page_path, page_size, fps) = {
            let fallen =
                self.fallen
                    .get(&mode)
                    .ok_or_else(|| ClassicSceneError::InvalidPreparedScene {
                        reason: "fallen state was not loaded".to_string(),
                    })?;
            let (source, order_index, page_path, page_size) = Self::fallen_frame_lookup(
                &fallen.sheet,
                &fallen.page_sizes,
                mode,
                direction,
                frame,
            )?;
            let fps = fallen.sheet.fps().unwrap_or(fallen.timing_fps);
            (source, order_index, page_path, page_size, fps)
        };
        let page = self.decode_page_cached(&page_path, Some(page_size))?;
        // Re-validate the source rect against the decoded page (defence in depth).
        if !source
            .source
            .is_within(PixelSize::new(page.width, page.height))
        {
            return Err(ClassicSceneError::Geometry(
                d2s_classic_assets::GeometryError::SourceOutOfBounds {
                    frame_index: 0,
                    page: source.page,
                    source: source.source,
                    page_size: PixelSize::new(page.width, page.height),
                },
            ));
        }
        let center_offset = packed_frame_center(source.trim, source.frame_box)?;
        Ok(ClassicResolvedFrame {
            key,
            profile: ClassicVisualProfile::Fallen1Idle,
            width: source.source.width,
            height: source.source.height,
            center_offset,
            fps: Some(fps),
            direction_order_index: order_index,
            surface: ClassicResolvedSurface::PageRegion {
                page: page.clone(),
                source: source.source,
            },
            diagnostics: ClassicFrameDiagnostics::Packed {
                source_rect: source.source,
                trim: source.trim,
                frame_box: source.frame_box,
                page_size: (page_size.width, page_size.height),
            },
        })
    }

    fn resolve_live_fallen_frame(
        &mut self,
        key: ClassicLiveFrameKey,
        mode: ClassicFallen1Mode,
        direction: u8,
        frame: u32,
    ) -> Result<ClassicLiveResolvedFrame, ClassicSceneError> {
        self.load_fallen_state(mode)?;
        let (source, order_index, page_path, page_size, animation) = {
            let fallen =
                self.fallen
                    .get(&mode)
                    .ok_or_else(|| ClassicSceneError::InvalidPreparedScene {
                        reason: "fallen state was not loaded".to_string(),
                    })?;
            let (source, order_index, page_path, page_size) = Self::fallen_frame_lookup(
                &fallen.sheet,
                &fallen.page_sizes,
                mode,
                direction,
                frame,
            )?;
            (
                source,
                order_index,
                page_path,
                page_size,
                fallen.live.clone(),
            )
        };
        let page = self.decode_page_cached(&page_path, Some(page_size))?;
        // Re-validate the source rect against the decoded page (defence in depth).
        if !source
            .source
            .is_within(PixelSize::new(page.width, page.height))
        {
            return Err(ClassicSceneError::Geometry(
                d2s_classic_assets::GeometryError::SourceOutOfBounds {
                    frame_index: 0,
                    page: source.page,
                    source: source.source,
                    page_size: PixelSize::new(page.width, page.height),
                },
            ));
        }
        let center_offset = packed_frame_center(source.trim, source.frame_box)?;
        Ok(ClassicLiveResolvedFrame {
            key,
            profile: ClassicLiveProfile::Fallen1 { mode },
            width: source.source.width,
            height: source.source.height,
            center_offset,
            fps: animation.fps,
            direction_order_index: order_index,
            surface: ClassicResolvedSurface::PageRegion {
                page: page.clone(),
                source: source.source,
            },
            diagnostics: ClassicFrameDiagnostics::Packed {
                source_rect: source.source,
                trim: source.trim,
                frame_box: source.frame_box,
                page_size: (page_size.width, page_size.height),
            },
            animation,
        })
    }

    fn decode_page_cached(
        &mut self,
        path: &AssetRelPath,
        expected_size: Option<PixelSize>,
    ) -> Result<Arc<ClassicPageImage>, ClassicSceneError> {
        if let Some(cached) = self.page_cache.get(path) {
            if let Some(expected) = expected_size
                && (cached.width, cached.height) != (expected.width, expected.height)
            {
                return Err(ClassicSceneError::Asset(ClassicAssetError::DimsMismatch {
                    subject: path.to_string(),
                    expected,
                    actual: PixelSize::new(cached.width, cached.height),
                }));
            }
            self.stats.page_hits = self.stats.page_hits.saturating_add(1);
            return Ok(cached.clone());
        }
        self.stats.page_misses = self.stats.page_misses.saturating_add(1);
        let bytes = self.read_retained(path)?;
        let decoded = decode_png_rgba8(&bytes, PngDecodeLimits::default())?;
        let size = decoded.image.size();
        if let Some(expected) = expected_size
            && size != expected
        {
            return Err(ClassicSceneError::Asset(ClassicAssetError::DimsMismatch {
                subject: path.to_string(),
                expected,
                actual: size,
            }));
        }
        let page = Arc::new(ClassicPageImage {
            path: path.clone(),
            width: size.width,
            height: size.height,
            rgba8: decoded.image.pixels().to_vec(),
        });
        self.page_cache.insert(path.clone(), page.clone());
        Ok(page)
    }

    fn load_terrain_manifest(&mut self) -> Result<(), ClassicSceneError> {
        if self.terrain.is_some() {
            return Ok(());
        }
        let bytes = self.read_verified_manifest(TERRAIN_MANIFEST_PATH)?;
        let manifest = TerrainManifest::from_json_bytes(&bytes)?;
        self.terrain = Some(manifest);
        Ok(())
    }

    fn build_floor(
        &mut self,
    ) -> Result<
        (
            PreparedImage,
            PreparedAtlas,
            Vec<PreparedSprite>,
            ClassicFloorReport,
        ),
        ClassicSceneError,
    > {
        self.load_terrain_manifest()?;
        let area_id = PROBE_TERRAIN_AREA.to_string();
        let area = {
            let manifest =
                self.terrain
                    .as_ref()
                    .ok_or_else(|| ClassicSceneError::InvalidPreparedScene {
                        reason: "terrain manifest was not loaded".to_string(),
                    })?;
            let area = manifest.area(PROBE_TERRAIN_AREA).ok_or_else(|| {
                ClassicSceneError::MissingRequiredContent {
                    subject: format!("{TERRAIN_MANIFEST_PATH} area {PROBE_TERRAIN_AREA}"),
                }
            })?;
            area.ensure_floor_probe_supported(&area_id)?;
            area.clone()
        };
        let page = self.decode_page_cached(&area.file, None)?;
        let atlas_size = PixelSize::new(page.width, page.height);
        // Strictly validate every manifest tile rect against the decoded atlas,
        // not only the cells selected for the bounded grid.
        for tile_index in 0..area.tiles.len() {
            area.tile_source_rect(tile_index, atlas_size)?;
        }
        let mut cells = Vec::new();
        let mut used_indices = BTreeSet::new();
        let radius = PROBE_FLOOR_GRID_RADIUS;
        for tx in -radius..=radius {
            for ty in -radius..=radius {
                let (tile_index, _tile) = area.select_floor_tile(tx, ty, None)?;
                let center = tile_center_logical(tx, ty)?;
                used_indices.insert(tile_index);
                cells.push((tx, ty, tile_index, center));
            }
        }
        let mut rects = Vec::with_capacity(used_indices.len());
        let mut region_by_tile = BTreeMap::new();
        for tile_index in &used_indices {
            let rect = area.tile_source_rect(*tile_index, atlas_size)?;
            let region = rects.len();
            rects.push(rect);
            region_by_tile.insert(*tile_index, region);
        }
        let page_key = ClassicImageKey::Page {
            path: area.file.clone(),
        };
        let prepared_image = PreparedImage {
            key: page_key.clone(),
            width: page.width,
            height: page.height,
            rgba8: page.rgba8.clone(),
        };
        let prepared_atlas = PreparedAtlas {
            page_key: page_key.clone(),
            page_width: page.width,
            page_height: page.height,
            rects: rects.clone(),
        };
        let mut sprites = Vec::with_capacity(cells.len());
        let mut ordinal = 0u32;
        for (tx, ty, tile_index, center) in &cells {
            let region = *region_by_tile.get(tile_index).ok_or_else(|| {
                ClassicSceneError::InvalidPreparedScene {
                    reason: "floor tile region was not prepared".to_string(),
                }
            })?;
            let depth_key = ClassicDepthKey::new(center.y, ordinal)?;
            sprites.push(PreparedSprite {
                role: ClassicSpriteRole::FloorTile {
                    tx: *tx,
                    ty: *ty,
                    tile_index: *tile_index,
                },
                image_key: page_key.clone(),
                atlas_region: Some(region),
                visible_size: [
                    d2s_classic_assets::TILE_CELL_WIDTH as f32,
                    d2s_classic_assets::TILE_CELL_HEIGHT as f32,
                ],
                foot_logical: *center,
                center_offset: LogicalPoint::ORIGIN,
                logical_center: *center,
                z: FLOOR_Z,
                depth_key,
            });
            ordinal = ordinal.saturating_add(1);
        }
        let report = ClassicFloorReport {
            area: area_id,
            atlas_path: area.file.clone(),
            atlas_width: page.width,
            atlas_height: page.height,
            grid_radius: radius,
            cell_count: cells.len(),
            distinct_tile_indices: used_indices.len(),
            distinct_source_rects: rects.len(),
        };
        Ok((prepared_image, prepared_atlas, sprites, report))
    }

    /// Build the bounded probe scene: Sorceress golden gear frame, Fallen1
    /// packed frame and a bounded Blood Moor floor grid around the origin.
    pub fn build_probe_scene(&mut self) -> Result<PreparedClassicScene, ClassicSceneError> {
        let sorceress = self.resolve_frame(
            CLASSIC_PROBE_VISUAL_SORCERESS,
            CLASSIC_PROBE_VARIANT,
            CLASSIC_PROBE_DOWN_DIRECTION,
            CLASSIC_PROBE_FRAME,
        )?;
        let fallen = self.resolve_frame(
            CLASSIC_PROBE_VISUAL_FALLEN1,
            CLASSIC_PROBE_VARIANT,
            CLASSIC_PROBE_DOWN_DIRECTION,
            CLASSIC_PROBE_FRAME,
        )?;
        let (floor_image, floor_atlas, mut floor_sprites, floor_report) = self.build_floor()?;

        let mut images: BTreeMap<ClassicImageKey, PreparedImage> = BTreeMap::new();
        let mut atlas_rects: BTreeMap<ClassicImageKey, (u32, u32, Vec<d2s_classic_assets::URect>)> =
            BTreeMap::new();
        let mut actor_specs = Vec::new();

        for (role, foot, stable_order, resolved) in [
            (
                ClassicActorRole::RootCalibrationSorceress,
                CLASSIC_PROBE_SORCERESS_FOOT,
                0u32,
                sorceress.clone(),
            ),
            (
                ClassicActorRole::CalibrationFallen1,
                CLASSIC_PROBE_FALLEN1_FOOT,
                1u32,
                fallen.clone(),
            ),
        ] {
            if resolved.profile
                != ClassicVisualProfile::resolve_probe_visual(
                    resolved.key.visual,
                    resolved.key.variant,
                )?
            {
                return Err(ClassicSceneError::InvalidPreparedScene {
                    reason: "resolved profile disagrees with visual map".to_string(),
                });
            }
            let (image_key, atlas_region) = match &resolved.surface {
                ClassicResolvedSurface::TightImage {
                    width,
                    height,
                    rgba8,
                } => {
                    let key = ClassicImageKey::ActorImage {
                        frame: resolved.key,
                    };
                    images.entry(key.clone()).or_insert_with(|| PreparedImage {
                        key: key.clone(),
                        width: *width,
                        height: *height,
                        rgba8: rgba8.clone(),
                    });
                    (key, None)
                }
                ClassicResolvedSurface::PageRegion { page, source } => {
                    let key = ClassicImageKey::Page {
                        path: page.path.clone(),
                    };
                    images.entry(key.clone()).or_insert_with(|| PreparedImage {
                        key: key.clone(),
                        width: page.width,
                        height: page.height,
                        rgba8: page.rgba8.clone(),
                    });
                    let entry = atlas_rects
                        .entry(key.clone())
                        .or_insert_with(|| (page.width, page.height, Vec::new()));
                    let region =
                        if let Some(existing) = entry.2.iter().position(|rect| rect == source) {
                            existing
                        } else {
                            let region = entry.2.len();
                            entry.2.push(*source);
                            region
                        };
                    (key, Some(region))
                }
            };
            let center = foot.checked_add(resolved.center_offset)?;
            let depth_key = ClassicDepthKey::new(foot.y, stable_order)?;
            let z = actor_depth_z(foot.y)?;
            actor_specs.push((
                role,
                foot,
                depth_key,
                PreparedSprite {
                    role: ClassicSpriteRole::Actor(role),
                    image_key,
                    atlas_region,
                    visible_size: [resolved.width as f32, resolved.height as f32],
                    foot_logical: foot,
                    center_offset: resolved.center_offset,
                    logical_center: center,
                    z,
                    depth_key,
                },
            ));
        }

        images.insert(floor_image.key.clone(), floor_image);
        atlas_rects.insert(
            floor_atlas.page_key.clone(),
            (
                floor_atlas.page_width,
                floor_atlas.page_height,
                floor_atlas.rects.clone(),
            ),
        );

        let atlases: Vec<PreparedAtlas> = atlas_rects
            .iter()
            .map(
                |(page_key, (page_width, page_height, rects))| PreparedAtlas {
                    page_key: page_key.clone(),
                    page_width: *page_width,
                    page_height: *page_height,
                    rects: rects.clone(),
                },
            )
            .collect();

        // Deterministic actor spawn order: depth key (world_y, stable ordinal).
        actor_specs.sort_by_key(|(_, _, depth_key, _)| *depth_key);
        let mut prepared_sprites = std::mem::take(&mut floor_sprites);
        prepared_sprites.extend(actor_specs.into_iter().map(|(_, _, _, sprite)| sprite));

        let sorceress_report =
            actor_report(ClassicActorRole::RootCalibrationSorceress, &sorceress)?;
        let fallen_report = actor_report(ClassicActorRole::CalibrationFallen1, &fallen)?;

        let images: Vec<PreparedImage> = images.into_values().collect();
        let image_bytes = images
            .iter()
            .try_fold(0u64, |total, image| {
                total.checked_add(image.rgba8.len() as u64)
            })
            .ok_or_else(|| ClassicSceneError::InvalidPreparedScene {
                reason: "prepared image byte total overflowed".to_string(),
            })?;
        let report = ClassicSceneReport {
            map_version: CLASSIC_PROBE_VISUAL_MAP_VERSION,
            pack_build: self.pack.provenance().build().to_string(),
            sorceress: sorceress_report,
            fallen1: fallen_report,
            floor: floor_report,
            image_count: images.len(),
            image_bytes,
            atlas_count: atlases.len(),
            sprite_count: prepared_sprites.len(),
        };
        let scene = PreparedClassicScene {
            camera: super::placement::ClassicCameraConfig::classic_probe(),
            images,
            atlases,
            sprites: prepared_sprites,
            report,
        };
        scene.validate()?;
        Ok(scene)
    }

    /// Build the bounded radius-8 live floor by reusing the existing probe
    /// floor helper (`build_floor`). The result is the same 289-cell Blood
    /// Moor grid; the live scene never fabricates additional terrain.
    pub fn build_live_floor(&mut self) -> Result<ClassicLiveFloor, ClassicSceneError> {
        let (image, atlas, sprites, report) = self.build_floor()?;
        Ok(ClassicLiveFloor {
            image,
            atlas,
            sprites,
            report,
        })
    }

    /// Eagerly validate and precompile every bounded live profile before the
    /// memory pack is sealed.
    ///
    /// This loads/parses `gear.json`, the class manifest, the STF `NU`/`RN`
    /// source gear layers, `monsters.json`, `timings.json`, the Fallen1
    /// `NU`/`A1`/`A2` manifests and timings, decodes every source page for
    /// those accepted modes and resolves one representative live frame per
    /// profile. Any missing/corrupt source asset fails typed before boot; no
    /// fallback or guessed profile is substituted.
    pub fn preflight_live_scene(
        &mut self,
    ) -> Result<BTreeMap<ClassicLiveProfile, ClassicLiveAnimationMetadata>, ClassicSceneError> {
        let (metadata, _projectiles) = self.preflight_live_scene_bundle()?;
        Ok(metadata)
    }

    /// Eagerly preflight the closed actor profiles plus the three closed
    /// primary-projectile profiles/pages before the memory pack is sealed.
    pub fn preflight_live_scene_bundle(
        &mut self,
    ) -> Result<PreparedLiveSceneBundle, ClassicSceneError> {
        let mut metadata = BTreeMap::new();
        for profile in CLASSIC_LIVE_PREPARED_PROFILES {
            let entry = self.live_animation_metadata(profile)?;
            metadata.insert(profile, entry);
        }
        for mode in [
            ClassicFallen1Mode::Nu,
            ClassicFallen1Mode::Attack1,
            ClassicFallen1Mode::Attack2,
        ] {
            let pages: Vec<(AssetRelPath, PixelSize)> = {
                let fallen = self.fallen.get(&mode).ok_or_else(|| {
                    ClassicSceneError::InvalidPreparedScene {
                        reason: "fallen state was not loaded during live preflight".to_string(),
                    }
                })?;
                fallen
                    .sheet
                    .pages()
                    .iter()
                    .cloned()
                    .zip(fallen.page_sizes.iter().copied())
                    .collect()
            };
            for (path, size) in pages {
                let _ = self.decode_page_cached(&path, Some(size))?;
            }
        }
        for profile in CLASSIC_LIVE_PREPARED_PROFILES {
            let _ = self.resolve_live_frame(
                profile,
                CLASSIC_PROBE_DOWN_DIRECTION,
                CLASSIC_PROBE_FRAME,
            )?;
        }
        let projectiles = self.preflight_live_projectiles()?;
        Ok((metadata, projectiles))
    }
}

impl<P: ClassicPackReader + Send + Sync> ClassicLiveFrameProvider for ClassicFrameResolver<P> {
    fn live_animation_metadata(
        &mut self,
        profile: ClassicLiveProfile,
    ) -> Result<ClassicLiveAnimationMetadata, ClassicSceneError> {
        ClassicFrameResolver::<P>::live_animation_metadata(self, profile)
    }

    fn resolve_live_frame(
        &mut self,
        profile: ClassicLiveProfile,
        direction: u8,
        frame: u32,
    ) -> Result<Arc<ClassicLiveResolvedFrame>, ClassicSceneError> {
        ClassicFrameResolver::<P>::resolve_live_frame(self, profile, direction, frame)
    }

    fn resolve_live_projectile_frame(
        &mut self,
        profile: ClassicProjectileProfile,
        direction: u8,
        frame: u32,
    ) -> Result<Arc<ClassicLiveProjectileResolvedFrame>, ClassicLiveProjectileError> {
        ClassicFrameResolver::<P>::resolve_projectile_frame(self, profile, direction, frame)
    }
}

fn live_gear_metadata(
    mode: ClassicHeroMode,
    resolved: &d2s_classic_assets::ResolvedGearAnimation,
    manifest: &GearClassManifest,
) -> Result<ClassicLiveAnimationMetadata, ClassicSceneError> {
    let mode_code = mode.mode_code();
    let expected_key = format!("STF-{mode_code}");
    let profile = GearClassProfile::sorceress_evidenced();
    if resolved.animation_key() != expected_key || resolved.mode() != mode_code {
        return Err(ClassicSceneError::InvalidLiveAnimation {
            subject: format!("{SORCERESS_GEAR_MANIFEST_PATH} {expected_key}"),
            reason: format!(
                "resolved {} / {} instead of the closed mode",
                resolved.animation_key(),
                resolved.mode()
            ),
        });
    }
    if resolved.weapon_class() != profile.default_weapon_class() {
        return Err(ClassicSceneError::InvalidLiveAnimation {
            subject: format!("{SORCERESS_GEAR_MANIFEST_PATH} {expected_key}"),
            reason: format!(
                "expected empty {} weapon class, resolved {}",
                profile.default_weapon_class(),
                resolved.weapon_class()
            ),
        });
    }
    let animation = manifest.anims().get(&expected_key).ok_or_else(|| {
        ClassicSceneError::MissingRequiredContent {
            subject: format!("{SORCERESS_GEAR_MANIFEST_PATH} anims.{expected_key}"),
        }
    })?;
    if resolved.directions() != animation.directions()
        || resolved.frames() != animation.frames()
        || resolved.fps() != animation.fps()
    {
        return Err(ClassicSceneError::InvalidLiveAnimation {
            subject: format!("{SORCERESS_GEAR_MANIFEST_PATH} {expected_key}"),
            reason: format!(
                "resolved directions/frames/fps ({}/{}/{}) disagree with manifest ({}/{}/{})",
                resolved.directions(),
                resolved.frames(),
                resolved.fps(),
                animation.directions(),
                animation.frames(),
                animation.fps()
            ),
        });
    }
    if DirectionLut::from_directions(resolved.directions()).is_none() {
        return Err(ClassicSceneError::InvalidLiveAnimation {
            subject: format!("{SORCERESS_GEAR_MANIFEST_PATH} {expected_key}"),
            reason: format!(
                "directions {} have no classic direction LUT",
                resolved.directions()
            ),
        });
    }
    ClassicLiveAnimationMetadata::new(
        ClassicLiveProfile::SorceressEmpty { mode },
        expected_key,
        resolved.directions(),
        resolved.frames(),
        resolved.fps(),
        animation.events().clone(),
    )
}

/// Explicit phase of a [`ClassicBrowserPackPlan`].
///
/// Requests only ever move forward (`TopLevelManifests` -> `RootRetained` ->
/// `LeafRetained` -> `Ready`); any staging or parse failure leaves the phase at
/// its previous value so the host can recover by supplying the correct bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClassicBrowserPackPhase {
    /// The provenance-hashed top-level manifests are pending/supplied:
    /// `gear.json`, `monsters.json`, `tiles.json`, `timings.json` and (for
    /// the live scope only) `missiles.json`.
    TopLevelManifests,
    /// Retained root files derived from the top-level manifests
    /// (`gear/sorceress.json`, `sprites/monsters/fallen1.json` and the Blood
    /// Moor atlas path from `tiles.json`) are pending/supplied.
    RootRetained,
    /// Gear `.bin` sheets and packed monster pages derived from the retained
    /// manifests are pending/supplied.
    LeafRetained,
    /// Every derived request is staged; [`finish`] validates the complete
    /// scene, then seals only after successful construction.
    ///
    /// [`finish`]: ClassicBrowserPackPlan::finish
    Ready,
}

/// Scope of a [`ClassicBrowserPackPlan`].
///
/// The probe scope preserves the reviewed static-probe request derivation
/// (`STF-NU` + Fallen1 `NU` only). The live scope derives all live-scene source
/// layers (`STF-NU`/`STF-RN` and Fallen1 `NU`/`A1`/`A2`) so
/// [`ClassicBrowserPackPlan::finish_live`] can preflight and construct the
/// bounded live scene without a deep pack clone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClassicBrowserPackScope {
    /// Original static probe request derivation.
    Probe,
    /// Bounded live-scene request derivation.
    Live,
}

/// Rust-driven staged asset plan for the bounded Classic scene on WASM or any
/// host that supplies pack bytes without filesystem reads. The host only ever
/// sees typed [`PackRequest`] values derived by Rust:
///
/// 1. [`ClassicBrowserPackPlan::from_provenance_bytes`] parses provenance and
///    requests the hashed top-level manifests (four for the probe, plus
///    `missiles.json` for the live scope).
/// 2. Repeatedly call [`ClassicBrowserPackPlan::pending_requests`]; fetch or
///    read every returned relative path exactly, then call
///    [`ClassicBrowserPackPlan::stage_file`] once with its bytes. After the
///    current phase is fully staged, the next request pass validates the
///    already-supplied manifests and derives the next retained requests.
///    Paths never come from JavaScript, enumeration or a guessed tree.
///    Stage/parse errors return typed [`ClassicSceneError`] without fallback.
/// 3. Once requests are exhausted, [`ClassicBrowserPackPlan::finish`] validates
///    the bounded probe from the staged bytes, seals the memory pack and
///    returns [`PreparedClassicScene`]. The bounded live-scene counterpart is
///    [`ClassicBrowserPackPlan::finish_live`]. A failed finish propagates its
///    error without returning pixels, leaves the staged state inspectable and
///    requires [`ClassicBrowserPackPlan::reset`] before a corrected full retry.
///    Re-supplying a staged path or changing source bytes is rejected; no
///    ambient reads are introduced after a successful seal.
///
/// Default budgets come from [`MemoryPackLimits::default()`]: 4 MiB per file
/// and 16 MiB total, not a whole-game budget. The staged pack holds only
/// verified, immutable bytes and resolved metadata; no filesystem, network,
/// clock or simulation access occurs here.
pub struct ClassicBrowserPackPlan {
    pack: MemoryClassicPack,
    phase: ClassicBrowserPackPhase,
    scope: ClassicBrowserPackScope,
    gear_metadata: Option<GearMetadata>,
    monster_totals: Option<MonsterByteTotals>,
    timings: Option<TimingsDocument>,
}

impl ClassicBrowserPackPlan {
    const MAX_PHASE_TRANSITIONS: usize = 4;

    /// Initialize from provenance bytes with the bounded default budgets.
    ///
    /// Equivalent to `from_provenance_bytes_with_limits(bytes,
    /// MemoryPackLimits::default())`; fails typed (`UnverifiedPack`, or
    /// `MissingHash` when any required scene manifest (the four probe
    /// manifests for the probe scope, plus `missiles.json` for live) is not
    /// hashed by provenance).
    pub fn from_provenance_bytes(provenance_bytes: &[u8]) -> Result<Self, ClassicSceneError> {
        Self::from_provenance_bytes_with_limits(provenance_bytes, MemoryPackLimits::default())
    }

    /// Initialize from provenance bytes with explicit per-file/total staging
    /// budgets (see [`MemoryPackLimits`]).
    pub fn from_provenance_bytes_with_limits(
        provenance_bytes: &[u8],
        limits: MemoryPackLimits,
    ) -> Result<Self, ClassicSceneError> {
        Self::from_provenance_bytes_with_scope(
            provenance_bytes,
            limits,
            ClassicBrowserPackScope::Probe,
        )
    }

    /// Initialize a **live-scene scoped** plan from provenance bytes with the
    /// bounded default budgets.
    ///
    /// Request derivation matches the probe top-level/root manifests, then
    /// derives STF `NU`/`RN` class gear layers and Fallen1 `NU`/`A1`/`A2`
    /// packed pages from the verified manifests. Use
    /// [`Self::finish_live`] to preflight all accepted live profiles/pages,
    /// seal and consume the plan into a [`PreparedClassicLiveScene`].
    pub fn from_live_provenance_bytes(provenance_bytes: &[u8]) -> Result<Self, ClassicSceneError> {
        Self::from_live_provenance_bytes_with_limits(provenance_bytes, MemoryPackLimits::default())
    }

    /// Initialize a live-scene scoped plan with explicit staging budgets.
    pub fn from_live_provenance_bytes_with_limits(
        provenance_bytes: &[u8],
        limits: MemoryPackLimits,
    ) -> Result<Self, ClassicSceneError> {
        Self::from_provenance_bytes_with_scope(
            provenance_bytes,
            limits,
            ClassicBrowserPackScope::Live,
        )
    }

    fn from_provenance_bytes_with_scope(
        provenance_bytes: &[u8],
        limits: MemoryPackLimits,
        scope: ClassicBrowserPackScope,
    ) -> Result<Self, ClassicSceneError> {
        let mut pack =
            MemoryClassicPack::from_provenance_bytes_with_limits(provenance_bytes, limits)?;
        let mut manifests = vec![
            GEAR_METADATA_PATH,
            MONSTERS_MANIFEST_PATH,
            TERRAIN_MANIFEST_PATH,
            TIMINGS_MANIFEST_PATH,
        ];
        if scope == ClassicBrowserPackScope::Live {
            manifests.push(MISSILES_MANIFEST_PATH);
        }
        for path in manifests {
            let rel = AssetRelPath::parse(path)?;
            pack.require_manifest(&rel)?;
        }
        Ok(Self {
            pack,
            phase: ClassicBrowserPackPhase::TopLevelManifests,
            scope,
            gear_metadata: None,
            monster_totals: None,
            timings: None,
        })
    }

    /// Plan scope (static probe or bounded live scene).
    pub fn scope(&self) -> ClassicBrowserPackScope {
        self.scope
    }

    /// Current explicit driver phase.
    pub fn phase(&self) -> ClassicBrowserPackPhase {
        self.phase
    }

    /// Whether [`finish`](Self::finish) has successfully sealed the memory pack.
    pub fn is_sealed(&self) -> bool {
        self.pack.is_sealed()
    }

    /// Configured per-file/total staging budgets.
    pub fn limits(&self) -> MemoryPackLimits {
        self.pack.limits()
    }

    /// Total bytes currently held in immutable staged storage.
    pub fn staged_total_bytes(&self) -> u64 {
        self.pack.staged_total_bytes()
    }

    /// All Rust-derived requests (staged and pending), stably ordered with
    /// manifests first, then retained files by path.
    pub fn requests(&self) -> Vec<PackRequest> {
        self.pack.requests()
    }

    /// Advance Rust-side request derivation when the current phase is fully
    /// staged, then return the requests still awaiting host supply.
    ///
    /// Safe to call repeatedly: it is idempotent while requests are pending.
    /// Stage/parse failures from derived manifests propagate as typed errors
    /// without advancing the phase or sealing the pack.
    pub fn pending_requests(&mut self) -> Result<Vec<PackRequest>, ClassicSceneError> {
        let mut transitions = 0usize;
        loop {
            let pending = self.pack.pending_requests();
            if !pending.is_empty() {
                return Ok(pending);
            }
            match self.phase {
                ClassicBrowserPackPhase::Ready => return Ok(pending),
                ClassicBrowserPackPhase::TopLevelManifests => {
                    if transitions >= Self::MAX_PHASE_TRANSITIONS {
                        return Err(ClassicSceneError::InvalidPreparedScene {
                            reason: "browser pack plan phase transitions exceeded bound"
                                .to_string(),
                        });
                    }
                    transitions += 1;
                    self.derive_root_retained_requests()?;
                }
                ClassicBrowserPackPhase::RootRetained => {
                    if transitions >= Self::MAX_PHASE_TRANSITIONS {
                        return Err(ClassicSceneError::InvalidPreparedScene {
                            reason: "browser pack plan phase transitions exceeded bound"
                                .to_string(),
                        });
                    }
                    transitions += 1;
                    self.derive_leaf_retained_requests()?;
                }
                ClassicBrowserPackPhase::LeafRetained => {
                    self.phase = ClassicBrowserPackPhase::Ready;
                }
            }
        }
    }

    /// Supply one requested file exactly once.
    ///
    /// All failure modes are the typed `MemoryClassicPack::stage_file` errors
    /// (`SourceAfterSeal`, `UnexpectedSource`, `DuplicateSource`,
    /// `MissingRetained`, `LimitExceeded`, `HashMismatch`). Failures are atomic:
    /// no bytes or budget are consumed and the current phase/previous good
    /// state is preserved so the host may retry with the correct bytes.
    pub fn stage_file(
        &mut self,
        path: &AssetRelPath,
        bytes: &[u8],
    ) -> Result<(), ClassicSceneError> {
        self.pack.stage_file(path, bytes)?;
        Ok(())
    }

    /// Validate and build the bounded probe scene from the staged bytes, then
    /// seal the memory pack.
    ///
    /// Refuses typed before seal when any request is still pending
    /// (`MissingRequiredContent` for the first pending path), preserving the
    /// resumable unsealed state. When every request is staged, the complete
    /// scene is built through a requested-path reader over the unsealed
    /// `MemoryClassicPack` (whose read methods are valid before seal), so any
    /// corrupt retained bytes, decode/gear failure or geometry error surfaces
    /// as the original typed error with no scene/pixels and `is_sealed()` still
    /// `false`, phase `Ready`, and staged bytes unchanged. Only after a
    /// successful build is `MemoryClassicPack::seal()` called; a repeated
    /// successful `finish` is idempotent and returns the same scene.
    ///
    /// Recovery from a failed `finish` is the explicit full
    /// [`reset`](Self::reset) (fresh immutable bytes), never in-place mutation
    /// of already-staged buffers.
    pub fn finish(&mut self) -> Result<PreparedClassicScene, ClassicSceneError> {
        let pending = self.pending_requests()?;
        if let Some(request) = pending.first() {
            return Err(ClassicSceneError::Asset(
                ClassicAssetError::MissingRequiredContent {
                    path: request.path.clone(),
                },
            ));
        }
        let scene = {
            let requested: BTreeSet<AssetRelPath> = self
                .pack
                .requests()
                .into_iter()
                .map(|request| request.path)
                .collect();
            let reader = PlanReader {
                pack: &self.pack,
                requested,
            };
            let mut resolver = ClassicFrameResolver::from_pack(reader);
            resolver.build_probe_scene()?
        };
        self.pack.seal()?;
        Ok(scene)
    }

    /// Preflight, seal and consume a **live-scoped** plan into a
    /// [`PreparedClassicLiveScene`] (owned sealed-memory provider plus
    /// validated bounded floor and precompiled metadata).
    ///
    /// Refuses typed when the plan was created with the probe scope, when any
    /// request is still pending, or when any accepted live profile/page/frame
    /// fails validation before sealing. Every accepted source page for the
    /// closed hero `NU`/`RN` + Fallen1 `NU`/`A1`/`A2` profiles is eagerly
    /// decoded and the closed metadata set is precompiled while the pack is
    /// still unsealed so corrupt retained media cannot produce a sealed
    /// partial scene. The consuming signature moves the existing
    /// `MemoryClassicPack` into the provider without cloning staged media.
    /// The original static-probe [`Self::finish`] is unchanged.
    pub fn finish_live(mut self) -> Result<PreparedClassicLiveScene, ClassicLiveSceneError> {
        if self.scope != ClassicBrowserPackScope::Live {
            return Err(ClassicLiveSceneError::Classic(
                ClassicSceneError::InvalidPreparedScene {
                    reason: "finish_live requires a live-scoped ClassicBrowserPackPlan constructed with from_live_provenance_bytes".to_string(),
                },
            ));
        }
        let pending = self.pending_requests()?;
        if let Some(request) = pending.first() {
            return Err(ClassicLiveSceneError::Classic(ClassicSceneError::Asset(
                ClassicAssetError::MissingRequiredContent {
                    path: request.path.clone(),
                },
            )));
        }
        let (metadata, floor, projectiles, seed) = {
            let requested: BTreeSet<AssetRelPath> = self
                .pack
                .requests()
                .into_iter()
                .map(|request| request.path)
                .collect();
            let reader = PlanReader {
                pack: &self.pack,
                requested,
            };
            let mut resolver = ClassicFrameResolver::from_pack(reader);
            let (metadata, projectiles) = resolver.preflight_live_scene_bundle()?;
            let floor = resolver.build_live_floor()?;
            let seed = resolver.into_seed();
            (metadata, floor, projectiles, seed)
        };
        self.pack.seal()?;
        let provider = ClassicFrameResolver::from_pack_with_seed(self.pack, seed);
        PreparedClassicLiveScene::new_with_projectiles(
            Box::new(provider),
            floor,
            metadata,
            projectiles,
        )
    }

    /// Explicitly discard the entire current plan and start over from
    /// `provenance_bytes` with the same [`MemoryPackLimits`].
    ///
    /// This is the recovery path after a failed [`finish`](Self::finish)
    /// (corrupt retained bytes, decode or gear failure) or to restart from
    /// scratch: already-staged immutable bytes, derived manifest metadata and
    /// sealed state are dropped together and never mutated in place. The
    /// candidate is built and verified first; its parsed provenance must equal
    /// the active plan's provenance (probe, build identity, manifest digests,
    /// media roots), so a reset cannot silently switch to a different pack.
    /// On any validation or provenance-mismatch error the active plan is left
    /// completely untouched and the typed error is returned. On success the
    /// plan is `TopLevelManifests`, unsealed, holds zero staged bytes and
    /// requests exactly the scope's hashed top-level manifests again
    /// (four for probe, five including `missiles.json` for live); previously
    /// retained-only paths must be rediscovered through the normal
    /// manifest -> retained -> leaf sequence before they can be staged, and no
    /// prior image/scene state survives. Valid reset is idempotent.
    pub fn reset(&mut self, provenance_bytes: &[u8]) -> Result<(), ClassicSceneError> {
        let candidate = Self::from_provenance_bytes_with_scope(
            provenance_bytes,
            self.pack.limits(),
            self.scope,
        )?;
        if candidate.pack.provenance() != self.pack.provenance() {
            return Err(ClassicSceneError::Asset(ClassicAssetError::UnverifiedPack {
                reason: "reset provenance differs from the active plan provenance (build/content identity)"
                    .to_string(),
            }));
        }
        *self = candidate;
        Ok(())
    }

    fn read_manifest(&self, path: &str) -> Result<Vec<u8>, ClassicSceneError> {
        let rel = AssetRelPath::parse(path)?;
        Ok(self
            .pack
            .read_verified_manifest(&rel, SLICE_MAX_FILE_BYTES)?)
    }

    fn derive_root_retained_requests(&mut self) -> Result<(), ClassicSceneError> {
        let gear_bytes = self.read_manifest(GEAR_METADATA_PATH)?;
        let gear_metadata = GearMetadata::from_json_bytes(&gear_bytes)?;
        let monsters_bytes = self.read_manifest(MONSTERS_MANIFEST_PATH)?;
        let monster_totals = MonsterByteTotals::from_json_bytes(&monsters_bytes)?;
        let timings_bytes = self.read_manifest(TIMINGS_MANIFEST_PATH)?;
        let timings = TimingsDocument::from_json_bytes(&timings_bytes)?;
        let tiles_bytes = self.read_manifest(TERRAIN_MANIFEST_PATH)?;
        let terrain = TerrainManifest::from_json_bytes(&tiles_bytes)?;
        let area_id = PROBE_TERRAIN_AREA.to_string();
        let area = terrain.require_area(PROBE_TERRAIN_AREA)?;
        area.ensure_floor_probe_supported(&area_id)?;
        let paths = [
            AssetRelPath::parse(SORCERESS_GEAR_MANIFEST_PATH)?,
            AssetRelPath::parse(FALLEN1_MANIFEST_PATH)?,
            area.file.clone(),
        ];
        for path in &paths {
            self.pack.provenance().ensure_retained(path)?;
        }
        for path in &paths {
            self.pack.require_retained_file(path)?;
        }
        self.gear_metadata = Some(gear_metadata);
        self.monster_totals = Some(monster_totals);
        self.timings = Some(timings);
        self.phase = ClassicBrowserPackPhase::RootRetained;
        Ok(())
    }

    fn derive_leaf_retained_requests(&mut self) -> Result<(), ClassicSceneError> {
        if self.scope == ClassicBrowserPackScope::Live {
            return self.derive_live_leaf_retained_requests();
        }
        let gear_metadata =
            self.gear_metadata
                .as_ref()
                .ok_or_else(|| ClassicSceneError::InvalidPreparedScene {
                    reason: "browser pack plan gear metadata is missing".to_string(),
                })?;
        let monster_totals = self.monster_totals.as_ref().ok_or_else(|| {
            ClassicSceneError::InvalidPreparedScene {
                reason: "browser pack plan monster totals are missing".to_string(),
            }
        })?;
        let timings =
            self.timings
                .as_ref()
                .ok_or_else(|| ClassicSceneError::InvalidPreparedScene {
                    reason: "browser pack plan timings are missing".to_string(),
                })?;

        let sorceress_rel = AssetRelPath::parse(SORCERESS_GEAR_MANIFEST_PATH)?;
        let sorceress_bytes = self
            .pack
            .read_retained_file(&sorceress_rel, SLICE_MAX_FILE_BYTES)?;
        let manifest = GearClassManifest::from_json_bytes(&sorceress_bytes)?;
        let profile = GearClassProfile::sorceress_evidenced();
        let resolved =
            resolve_idle_gear_animation(gear_metadata, &manifest, &profile, &GearEquipment::new())?;
        if resolved.animation_key() != "STF-NU" || resolved.mode() != "NU" {
            return Err(ClassicSceneError::UnsupportedAsset {
                subject: profile.class_id().to_string(),
                reason: format!(
                    "probe profile requires empty STF-NU idle, resolved {} / {}",
                    resolved.animation_key(),
                    resolved.mode()
                ),
            });
        }
        let mut paths = Vec::new();
        for layer in resolved.layers() {
            if let Some(stem) = layer.sheet_stem() {
                paths.push(gear_bin_asset_path(profile.class_id(), stem)?);
            }
        }

        let fallen_rel = AssetRelPath::parse(FALLEN1_MANIFEST_PATH)?;
        let fallen_bytes = self
            .pack
            .read_retained_file(&fallen_rel, SLICE_MAX_FILE_BYTES)?;
        let fallen_value = d2s_classic_assets::terrain::parse_strict_json_bytes(
            &fallen_bytes,
            FALLEN1_MANIFEST_PATH,
        )?;
        let modes =
            fallen_value
                .as_object()
                .ok_or_else(|| ClassicSceneError::UnsupportedAsset {
                    subject: FALLEN1_MANIFEST_PATH.to_string(),
                    reason: "monster look manifest is not a mode map object".to_string(),
                })?;
        let nu = modes
            .get("NU")
            .ok_or_else(|| ClassicSceneError::MissingRequiredContent {
                subject: format!("{FALLEN1_MANIFEST_PATH} mode NU"),
            })?;
        let sheet = PackedSheet::from_manifest_value(nu)?;
        if monster_totals.declared("fallen1", "NU").is_none() {
            return Err(ClassicSceneError::MissingRequiredContent {
                subject: "monsters.json fallen1.NU".to_string(),
            });
        }
        timings.validate_sheet("fallen1", "NU", &sheet)?;
        if timings.timing("fallen1", "NU").is_none() {
            return Err(ClassicSceneError::MissingRequiredContent {
                subject: "timings.json fallen1.NU".to_string(),
            });
        }
        for page in sheet.pages() {
            paths.push(page.clone());
        }

        for path in &paths {
            self.pack.provenance().ensure_retained(path)?;
        }
        for path in &paths {
            self.pack.require_retained_file(path)?;
        }
        self.phase = ClassicBrowserPackPhase::LeafRetained;
        Ok(())
    }

    fn derive_live_leaf_retained_requests(&mut self) -> Result<(), ClassicSceneError> {
        let gear_metadata =
            self.gear_metadata
                .clone()
                .ok_or_else(|| ClassicSceneError::InvalidPreparedScene {
                    reason: "live pack plan gear metadata is missing".to_string(),
                })?;
        let monster_totals =
            self.monster_totals
                .clone()
                .ok_or_else(|| ClassicSceneError::InvalidPreparedScene {
                    reason: "live pack plan monster totals are missing".to_string(),
                })?;
        let timings =
            self.timings
                .clone()
                .ok_or_else(|| ClassicSceneError::InvalidPreparedScene {
                    reason: "live pack plan timings are missing".to_string(),
                })?;
        let mut paths: BTreeSet<AssetRelPath> = BTreeSet::new();

        // Hero empty STF NU and RN: resolve each real gear animation through
        // the same validated gear chain and request every source class layer.
        let sorceress_rel = AssetRelPath::parse(SORCERESS_GEAR_MANIFEST_PATH)?;
        let sorceress_bytes = self
            .pack
            .read_retained_file(&sorceress_rel, SLICE_MAX_FILE_BYTES)?;
        let manifest = GearClassManifest::from_json_bytes(&sorceress_bytes)?;
        let profile = GearClassProfile::sorceress_evidenced();
        for mode in ClassicHeroMode::ALL {
            let resolved = resolve_gear_animation(
                &gear_metadata,
                &manifest,
                &profile,
                &GearEquipment::new(),
                mode.mode_code(),
            )?;
            live_gear_metadata(mode, &resolved, &manifest)?;
            for layer in resolved.layers() {
                if let Some(stem) = layer.sheet_stem() {
                    paths.insert(gear_bin_asset_path(profile.class_id(), stem)?);
                }
            }
        }

        // Fallen1 bounded live modes NU/A1/A2: strict manifest/timing
        // validation and metadata precompilation before any seal.
        let fallen_rel = AssetRelPath::parse(FALLEN1_MANIFEST_PATH)?;
        let fallen_bytes = self
            .pack
            .read_retained_file(&fallen_rel, SLICE_MAX_FILE_BYTES)?;
        let fallen_value = d2s_classic_assets::terrain::parse_strict_json_bytes(
            &fallen_bytes,
            FALLEN1_MANIFEST_PATH,
        )?;
        let modes =
            fallen_value
                .as_object()
                .ok_or_else(|| ClassicSceneError::UnsupportedAsset {
                    subject: FALLEN1_MANIFEST_PATH.to_string(),
                    reason: "monster look manifest is not a mode map object".to_string(),
                })?;
        for mode in ClassicFallen1Mode::ALL {
            let mode_code = mode.mode_code();
            let mode_value =
                modes
                    .get(mode_code)
                    .ok_or_else(|| ClassicSceneError::MissingRequiredContent {
                        subject: format!("{FALLEN1_MANIFEST_PATH} mode {mode_code}"),
                    })?;
            let sheet = PackedSheet::from_manifest_value(mode_value)?;
            if monster_totals.declared("fallen1", mode_code).is_none() {
                return Err(ClassicSceneError::MissingRequiredContent {
                    subject: format!("monsters.json fallen1.{mode_code}"),
                });
            }
            if sheet.directions() != FALLEN1_LIVE_DIRECTIONS {
                return Err(ClassicSceneError::UnsupportedAsset {
                    subject: format!("{FALLEN1_MANIFEST_PATH} mode {mode_code}"),
                    reason: format!(
                        "live fallen1 mode requires {FALLEN1_LIVE_DIRECTIONS} directions, got {}",
                        sheet.directions()
                    ),
                });
            }
            let timing = timings.timing("fallen1", mode_code).ok_or_else(|| {
                ClassicSceneError::MissingRequiredContent {
                    subject: format!("timings.json fallen1.{mode_code}"),
                }
            })?;
            timings.validate_sheet("fallen1", mode_code, &sheet)?;
            ClassicLiveAnimationMetadata::new(
                ClassicLiveProfile::Fallen1 { mode },
                format!("fallen1-{mode_code}"),
                sheet.directions(),
                sheet.frames_per_direction(),
                timing.fps,
                timing.events.clone(),
            )?
            .with_exact_source_fps(timing.fps_exact)?;
            for page in sheet.pages() {
                paths.insert(page.clone());
            }
        }

        // Closed primary opening projectile bodies: strict `missiles.json`
        // parsing, exact token/path/layout/fps/blend/policy validation and
        // exact retained page request derivation (never a JS-supplied path).
        let missiles_bytes = self.read_manifest(MISSILES_MANIFEST_PATH)?;
        let missiles_value = d2s_classic_assets::terrain::parse_strict_json_bytes(
            &missiles_bytes,
            MISSILES_MANIFEST_PATH,
        )?;
        let missiles = MissileManifest::from_value(&missiles_value)
            .map_err(ClassicLiveProjectileError::from)?;
        for profile in ClassicProjectileProfile::ALL {
            let sheet = missiles.sheet(profile.asset_token()).ok_or_else(|| {
                ClassicLiveProjectileError::ManifestProfile {
                    profile,
                    reason: format!(
                        "missiles.json lacks exact closed token {}",
                        profile.asset_token()
                    ),
                }
            })?;
            let page_size = expected_primary_page_size(profile)?;
            let page_path = AssetRelPath::parse(profile.asset_path())?;
            let placeholder_key = ClassicProjectilePageKey {
                profile,
                asset_path: page_path.clone(),
                png_sha256: [0u8; 32],
                rgba8_sha256: [0u8; 32],
                width: page_size.width,
                height: page_size.height,
            };
            // Validates exact token/path, pinned layout/loop/fps/additive
            // blend, empty events, no class-restricted alias, no unknown
            // fields and the pinned deferred-effect metadata before seal.
            let _prepared =
                ClassicLiveProjectilePreparedProfile::from_sheet(profile, sheet, placeholder_key)?;
            paths.insert(page_path);
        }

        for path in &paths {
            self.pack.provenance().ensure_retained(path)?;
        }
        for path in &paths {
            self.pack.require_retained_file(path)?;
        }
        self.phase = ClassicBrowserPackPhase::LeafRetained;
        Ok(())
    }
}

/// Requested-path reader view over the plan's memory pack.
///
/// Used by [`ClassicBrowserPackPlan::finish`] while the pack is still
/// unsealed (staged bytes are readable before seal) and after success while
/// sealed. Reads only paths Rust requested before build; a newly needed path
/// is `MissingRequiredContent` before seal and the typed `SourceAfterSeal`
/// failure after seal, never a silent request or ambient fallback.
struct PlanReader<'a> {
    pack: &'a MemoryClassicPack,
    requested: BTreeSet<AssetRelPath>,
}

impl PlanReader<'_> {
    fn ensure_requested(&self, rel: &AssetRelPath) -> Result<(), ClassicAssetError> {
        if self.requested.contains(rel) {
            Ok(())
        } else if self.pack.is_sealed() {
            Err(ClassicAssetError::SourceAfterSeal { path: rel.clone() })
        } else {
            Err(ClassicAssetError::MissingRequiredContent { path: rel.clone() })
        }
    }
}

impl ClassicPackReader for PlanReader<'_> {
    fn provenance(&self) -> &PackProvenance {
        self.pack.provenance()
    }

    fn read_verified_manifest(
        &self,
        rel: &AssetRelPath,
        max_bytes: u64,
    ) -> Result<Vec<u8>, ClassicAssetError> {
        self.ensure_requested(rel)?;
        self.pack.read_verified_manifest(rel, max_bytes)
    }

    fn read_retained_file(
        &self,
        rel: &AssetRelPath,
        max_bytes: u64,
    ) -> Result<Vec<u8>, ClassicAssetError> {
        self.ensure_requested(rel)?;
        self.pack.read_retained_file(rel, max_bytes)
    }
}

fn actor_report(
    role: ClassicActorRole,
    resolved: &ClassicResolvedFrame,
) -> Result<ClassicActorReport, ClassicSceneError> {
    let fps = resolved
        .fps
        .ok_or_else(|| ClassicSceneError::MissingRequiredContent {
            subject: format!("{} playback fps", resolved.profile.profile_name()),
        })?;
    let (sha256, bounds_xy, opaque_pixels, source_rect, trim, frame_box) =
        match (&resolved.surface, &resolved.diagnostics) {
            (
                ClassicResolvedSurface::TightImage { rgba8, .. },
                ClassicFrameDiagnostics::Gear {
                    bounds,
                    opaque_pixels,
                },
            ) => (
                to_hex(&sha256_bytes(rgba8)),
                Some((bounds.x, bounds.y)),
                Some(*opaque_pixels),
                None,
                None,
                None,
            ),
            (
                ClassicResolvedSurface::PageRegion { page, .. },
                ClassicFrameDiagnostics::Packed {
                    source_rect,
                    trim,
                    frame_box,
                    ..
                },
            ) => (
                to_hex(&sha256_bytes(&page.rgba8)),
                None,
                None,
                Some(*source_rect),
                Some(*trim),
                Some((
                    frame_box.width,
                    frame_box.height,
                    frame_box.origin_x,
                    frame_box.origin_y,
                )),
            ),
            _ => {
                return Err(ClassicSceneError::InvalidPreparedScene {
                    reason: "resolved frame diagnostics disagree with surface kind".to_string(),
                });
            }
        };
    Ok(ClassicActorReport {
        role,
        visual: resolved.key.visual,
        variant: resolved.key.variant,
        direction: resolved.key.direction,
        frame: resolved.key.frame,
        width: resolved.width,
        height: resolved.height,
        center_offset: resolved.center_offset,
        fps,
        bounds_xy,
        opaque_pixels,
        source_rect,
        trim,
        frame_box,
        sha256,
    })
}

/// Open an explicit snapshot root + provenance path and build the bounded
/// Classic probe scene synchronously (native filesystem factory only).
#[cfg(not(target_arch = "wasm32"))]
pub fn prepare_classic_probe_scene(
    root: &Path,
    provenance: &Path,
) -> Result<PreparedClassicScene, ClassicSceneError> {
    let mut resolver = ClassicFrameResolver::open(root, provenance)?;
    resolver.build_probe_scene()
}

/// Build the bounded probe scene from an already-open validated pack
/// (native `LocalClassicPack` or a sealed `MemoryClassicPack`).
pub fn prepare_classic_probe_scene_from_pack<P: ClassicPackReader>(
    pack: P,
) -> Result<PreparedClassicScene, ClassicSceneError> {
    let mut resolver = ClassicFrameResolver::from_pack(pack);
    resolver.build_probe_scene()
}

/// Open an explicit snapshot root + provenance path and prepare the bounded
/// real Classic live scene (owned validated provider + bounded floor +
/// precompiled live metadata). Native filesystem factory only; WASM hosts use
/// [`prepare_classic_live_scene_from_pack`] with a sealed
/// `MemoryClassicPack` or [`ClassicBrowserPackPlan::finish_live`].
#[cfg(not(target_arch = "wasm32"))]
pub fn prepare_classic_live_scene(
    root: &Path,
    provenance: &Path,
) -> Result<PreparedClassicLiveScene, ClassicLiveSceneError> {
    let pack = LocalClassicPack::open(root, provenance).map_err(ClassicSceneError::from)?;
    prepare_classic_live_scene_from_pack(pack)
}

/// Prepare the bounded real Classic live scene from an already-open validated
/// pack (native `LocalClassicPack` or an owned sealed `MemoryClassicPack`).
///
/// The pack is owned by the resulting provider; preparation eagerly
/// preflights all accepted live profiles/pages and builds the bounded radius-8
/// floor before returning. No OS/browser read occurs in the generic live
/// scene itself.
pub fn prepare_classic_live_scene_from_pack<P>(
    pack: P,
) -> Result<PreparedClassicLiveScene, ClassicLiveSceneError>
where
    P: ClassicPackReader + Send + Sync + 'static,
{
    let mut resolver = ClassicFrameResolver::from_pack(pack);
    let (metadata, projectiles) = resolver.preflight_live_scene_bundle()?;
    let floor = resolver.build_live_floor()?;
    PreparedClassicLiveScene::new_with_projectiles(Box::new(resolver), floor, metadata, projectiles)
}

// WASM compile-time contract: the explicit memory reader and browser plan are
// constructible without `LocalClassicPack` or any native filesystem factory.
#[cfg(target_arch = "wasm32")]
const _: fn(&[u8]) -> Result<ClassicBrowserPackPlan, ClassicSceneError> =
    ClassicBrowserPackPlan::from_provenance_bytes;
#[cfg(target_arch = "wasm32")]
const _: fn(MemoryClassicPack) -> ClassicFrameResolver<MemoryClassicPack> =
    ClassicFrameResolver::<MemoryClassicPack>::from_pack;
#[cfg(target_arch = "wasm32")]
const _: Option<ClassicFrameResolver> = None;
#[cfg(target_arch = "wasm32")]
const _: fn(MemoryClassicPack) -> Result<PreparedClassicScene, ClassicSceneError> =
    prepare_classic_probe_scene_from_pack::<MemoryClassicPack>;

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use std::io::Write;

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!(
            "d2s-bevy-pack-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(path.join("root")).unwrap();
        path
    }

    fn provenance_bytes(manifest_path: &str, bytes: u64, sha_hex: &str) -> Vec<u8> {
        format!(
            r#"{{
                "probe": "Matching player-owned CLASSIC-install bounded test fixture",
                "build_pin": {{"build": "test-build"}},
                "run_status": {{"exitCode": 0, "error": null}},
                "checks": {{
                    "all_selected_manifests_present_and_valid_json": true,
                    "all_selected_pinned_manifest_names_match": true
                }},
                "parts": [{{
                    "part": "Floor tiles",
                    "manifests": [{{"path": "{manifest_path}", "bytes": {bytes}, "sha256": "{sha_hex}"}}],
                    "media": [{{"path": "tiles", "files": 1}}]
                }}]
            }}"#
        )
        .into_bytes()
    }

    fn provenance_bytes_multi(manifests: &[(&str, &[u8])], media: &[(&str, u64)]) -> Vec<u8> {
        let manifest_json = manifests
            .iter()
            .map(|(path, bytes)| {
                format!(
                    r#"{{"path": "{path}", "bytes": {}, "sha256": "{}"}}"#,
                    bytes.len(),
                    to_hex(&sha256_bytes(bytes))
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        let media_json = media
            .iter()
            .map(|(path, files)| format!(r#"{{"path": "{path}", "files": {files}}}"#))
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            r#"{{
                "probe": "Matching player-owned CLASSIC-install bounded test fixture",
                "build_pin": {{"build": "test-build"}},
                "run_status": {{"exitCode": 0, "error": null}},
                "checks": {{
                    "all_selected_manifests_present_and_valid_json": true,
                    "all_selected_pinned_manifest_names_match": true
                }},
                "parts": [{{
                    "part": "Monsters",
                    "manifests": [{manifest_json}],
                    "media": [{media_json}]
                }}]
            }}"#
        )
        .into_bytes()
    }

    fn write(path: &std::path::Path, bytes: &[u8]) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        let mut file = std::fs::File::create(path).unwrap();
        file.write_all(bytes).unwrap();
    }

    #[test]
    fn unknown_visual_is_typed_unsupported_before_any_asset_read() {
        let base = temp_dir("unknown-visual");
        let root = base.join("root");
        write(&root.join("gear.json"), b"{}");
        let prov = provenance_bytes("gear.json", 2, &to_hex(&sha256_bytes(b"{}")));
        let prov_path = base.join("provenance.json");
        write(&prov_path, &prov);
        let mut resolver = ClassicFrameResolver::open(&root, &prov_path).unwrap();
        let error = resolver.resolve_frame(999, 0, 4, 0).unwrap_err();
        assert!(matches!(
            error,
            ClassicSceneError::UnsupportedVisual { visual: 999, .. }
        ));
        let error = resolver
            .resolve_frame(CLASSIC_PROBE_VISUAL_SORCERESS, 3, 4, 0)
            .unwrap_err();
        assert!(matches!(
            error,
            ClassicSceneError::UnsupportedVisual { variant: 3, .. }
        ));
        assert_eq!(resolver.stats().frame_misses, 0);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn manifest_hash_mismatch_fails_typed_instead_of_falling_back() {
        let base = temp_dir("hash-mismatch");
        let root = base.join("root");
        write(&root.join("gear.json"), b"{}");
        let wrong_sha = "0".repeat(64);
        let prov = provenance_bytes("gear.json", 2, &wrong_sha);
        let prov_path = base.join("provenance.json");
        write(&prov_path, &prov);
        let error = prepare_classic_probe_scene(&root, &prov_path).unwrap_err();
        match error {
            ClassicSceneError::Asset(ClassicAssetError::HashMismatch { path, .. }) => {
                assert_eq!(path.as_str(), "gear.json");
            }
            other => panic!("expected typed gear.json hash mismatch, got {other:?}"),
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn absent_pack_manifest_is_typed_missing_content() {
        let base = temp_dir("missing-content");
        let root = base.join("root");
        let prov = provenance_bytes("gear.json", 2, &to_hex(&sha256_bytes(b"{}")));
        let prov_path = base.join("provenance.json");
        write(&prov_path, &prov);
        let error = prepare_classic_probe_scene(&root, &prov_path).unwrap_err();
        match error {
            ClassicSceneError::Asset(ClassicAssetError::MissingRequiredContent { path }) => {
                assert_eq!(path.as_str(), "gear.json");
            }
            other => panic!("expected typed missing content, got {other:?}"),
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn plan_reader_reads_requested_paths_before_and_after_seal_and_rejects_new_paths() {
        let prov = provenance_bytes_multi(&[("gear.json", b"{}")], &[("tiles", 1)]);
        let mut pack = d2s_classic_assets::MemoryClassicPack::from_provenance_bytes(&prov).unwrap();
        let gear_rel = AssetRelPath::parse("gear.json").unwrap();
        let tile_rel = AssetRelPath::parse("tiles/scene.png").unwrap();
        pack.require_manifest(&gear_rel).unwrap();
        pack.require_retained_file(&tile_rel).unwrap();
        pack.stage_file(&gear_rel, b"{}").unwrap();
        pack.stage_file(&tile_rel, b"png-bytes").unwrap();
        assert!(!pack.is_sealed());

        let requested = BTreeSet::from([gear_rel.clone(), tile_rel.clone()]);
        let reader = PlanReader {
            pack: &pack,
            requested: requested.clone(),
        };
        // Staged bytes are readable through the requested-path reader before
        // seal, so finish can validate the full build before sealing.
        assert_eq!(
            reader
                .read_verified_manifest(&gear_rel, SLICE_MAX_FILE_BYTES)
                .unwrap(),
            b"{}"
        );
        assert_eq!(
            reader
                .read_retained_file(&tile_rel, SLICE_MAX_FILE_BYTES)
                .unwrap(),
            b"png-bytes"
        );
        let before_seal_extra = AssetRelPath::parse("tiles/other.png").unwrap();
        match reader
            .read_retained_file(&before_seal_extra, SLICE_MAX_FILE_BYTES)
            .unwrap_err()
        {
            ClassicAssetError::MissingRequiredContent { path } => {
                assert_eq!(path, before_seal_extra);
            }
            other => panic!("expected MissingRequiredContent before seal, got {other:?}"),
        }
        assert!(matches!(
            reader
                .read_verified_manifest(&tile_rel, SLICE_MAX_FILE_BYTES)
                .unwrap_err(),
            ClassicAssetError::MissingHash { .. }
        ));
        drop(reader);

        pack.seal().unwrap();
        match pack.require_retained_file(&before_seal_extra).unwrap_err() {
            ClassicAssetError::SourceAfterSeal { path } => assert_eq!(path, before_seal_extra),
            other => panic!("expected SourceAfterSeal from require, got {other:?}"),
        }
        match pack.stage_file(&before_seal_extra, b"x").unwrap_err() {
            ClassicAssetError::SourceAfterSeal { path } => assert_eq!(path, before_seal_extra),
            other => panic!("expected SourceAfterSeal from stage, got {other:?}"),
        }

        let reader = PlanReader {
            pack: &pack,
            requested,
        };
        assert_eq!(
            reader
                .read_verified_manifest(&gear_rel, SLICE_MAX_FILE_BYTES)
                .unwrap(),
            b"{}"
        );
        assert_eq!(
            reader
                .read_retained_file(&tile_rel, SLICE_MAX_FILE_BYTES)
                .unwrap(),
            b"png-bytes"
        );
        match reader
            .read_retained_file(&before_seal_extra, SLICE_MAX_FILE_BYTES)
            .unwrap_err()
        {
            ClassicAssetError::SourceAfterSeal { path } => {
                assert_eq!(path, before_seal_extra);
            }
            other => panic!("expected SourceAfterSeal from sealed reader, got {other:?}"),
        }
    }

    #[test]
    fn hash_correct_duplicate_fallen1_manifest_is_rejected_strictly() {
        let base = temp_dir("fallen-dup");
        let root = base.join("root");
        let monsters = br#"{"fallen1":{"NU":4}}"#;
        let timings =
            br#"{"version":1,"looks":{"fallen1":{"NU":{"framesPerDirection":1,"fps":25,"events":{}}}}}"#;
        // Valid JSON that a loose serde_json::Value parse would collapse
        // (last NU wins); the strict guard must reject the duplicate key.
        let fallen = br#"{"NU":0,"NU":0}"#;
        write(&root.join("monsters.json"), monsters);
        write(&root.join("timings.json"), timings);
        write(&root.join("sprites/monsters/fallen1.json"), fallen);
        let prov = provenance_bytes_multi(
            &[("monsters.json", monsters), ("timings.json", timings)],
            &[("sprites/monsters", 1)],
        );
        let prov_path = base.join("provenance.json");
        write(&prov_path, &prov);
        // The pack guard accepts the hash-correct fixture before parsing.
        let pack = LocalClassicPack::open(&root, &prov_path).expect("open hash-correct fixture");
        let verified = pack
            .read_verified_manifest(
                &AssetRelPath::parse("monsters.json").unwrap(),
                SLICE_MAX_FILE_BYTES,
            )
            .unwrap();
        assert_eq!(verified, monsters);
        let mut resolver = ClassicFrameResolver::open(&root, &prov_path).unwrap();
        let error = resolver.resolve_frame(2, 0, 4, 0).unwrap_err();
        match error {
            ClassicSceneError::Terrain(d2s_classic_assets::TerrainError::DuplicateJsonKey {
                subject,
                key,
            }) => {
                assert_eq!(subject, "sprites/monsters/fallen1.json");
                assert_eq!(key, "NU");
            }
            other => panic!("expected typed duplicate-key terrain error, got {other:?}"),
        }
        // Loose serde_json parsing would have silently overwritten the key.
        let loose: serde_json::Value = serde_json::from_slice(fallen).unwrap();
        assert_eq!(loose["NU"], serde_json::json!(0));
        let _ = std::fs::remove_dir_all(&base);
    }
}
