//! Native Classic probe scene loader/resolver over an explicit
//! [`LocalClassicPack`] root and provenance file.
//!
//! This module is compiled only for non-WASM targets: all reads go through the
//! validated pack guard (`LocalClassicPack` canonical root, symlink rejection,
//! retained media group checks, bounded reads, verified manifest hashes). The
//! loader is synchronous for the bounded native debug scene; no browser asset
//! transport is implied. Pure visual mapping, placement and prepared-scene
//! types remain available on WASM.
//!
//! # Lazy, bounded loading
//!
//! * Gear metadata/class manifest/layer `.bin` sheets are loaded once on the
//!   first Sorceress frame request and retained in one `GearState`.
//! * Fallen1 `monsters.json`/`timings.json` cross-indexes and the packed sheet
//!   metadata are loaded once on the first Fallen1 frame request.
//! * `tiles.json` is verified/parsed once on the first floor build.
//! * Resolved frames are cached per [`ClassicFrameKey`] in a bounded LRU
//!   (`MAX_CACHED_FRAMES`); decoded pages are cached per asset path in a
//!   separate bounded LRU (`MAX_CACHED_PAGES`). Full atlases are never
//!   duplicated per frame.
//! * Every decoded/prepared asset is bounded by
//!   `SLICE_MAX_FILE_BYTES`/`PngDecodeLimits::default()` and the prepared-scene
//!   caps in `prepared.rs`.
//!
//! The Sorceress golden frame is produced by the validated gear functions
//! (`resolve_idle_gear_animation` + `load_resolved_gear_sheets_with_stats` +
//! `compose_resolved_gear_frame`), never from the raw class PNG and never from
//! a procedural placeholder.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use d2s_classic_assets::direction::DirectionLut;
use d2s_classic_assets::geometry::PixelSize;
use d2s_classic_assets::{
    AssetRelPath, ClassicAssetError, GearBinLimits, GearClassManifest, GearClassProfile,
    GearComposeLimits, GearCompositionPass, GearEquipment, GearFacing, GearMetadata,
    LocalClassicPack, MonsterByteTotals, PackedSheet, PngDecodeLimits, SLICE_MAX_FILE_BYTES,
    SheetFrame, TerrainManifest, TimingsDocument, compose_resolved_gear_frame, decode_png_rgba8,
    load_resolved_gear_sheets_with_stats, read_png_dimensions, resolve_idle_gear_animation,
    sha256_bytes, to_hex, validate_packed_sheet_totals,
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
    CLASSIC_PROBE_VISUAL_MAP_VERSION, CLASSIC_PROBE_VISUAL_SORCERESS, ClassicFrameDiagnostics,
    ClassicFrameKey, ClassicPageImage, ClassicResolvedFrame, ClassicResolvedSurface,
    ClassicSceneError, ClassicVisualProfile, FALLEN1_MANIFEST_PATH, GEAR_METADATA_PATH,
    MAX_CACHED_FRAMES, MAX_CACHED_PAGES, PROBE_FLOOR_GRID_RADIUS, PROBE_TERRAIN_AREA,
    SORCERESS_GEAR_MANIFEST_PATH, TERRAIN_MANIFEST_PATH,
};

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
}

struct FallenState {
    sheet: PackedSheet,
    page_sizes: Vec<PixelSize>,
    timing_fps: f64,
}

/// Renderer-local Classic probe frame resolver with lazy bounded caches.
pub struct ClassicFrameResolver {
    pack: LocalClassicPack,
    gear: Option<GearState>,
    fallen: Option<FallenState>,
    terrain: Option<TerrainManifest>,
    frame_cache: BoundedLruCache<ClassicFrameKey, Arc<ClassicResolvedFrame>>,
    page_cache: BoundedLruCache<AssetRelPath, Arc<ClassicPageImage>>,
    stats: ClassicResolverStats,
}

impl ClassicFrameResolver {
    /// Open an explicit root + provenance file through the validated pack guard.
    pub fn open(root: &Path, provenance: &Path) -> Result<Self, ClassicSceneError> {
        let pack = LocalClassicPack::open(root, provenance)?;
        Ok(Self::from_pack(pack))
    }

    /// Wrap an already-opened validated local pack.
    pub fn from_pack(pack: LocalClassicPack) -> Self {
        Self {
            pack,
            gear: None,
            fallen: None,
            terrain: None,
            frame_cache: BoundedLruCache::new(MAX_CACHED_FRAMES),
            page_cache: BoundedLruCache::new(MAX_CACHED_PAGES),
            stats: ClassicResolverStats {
                frame_cache_capacity: MAX_CACHED_FRAMES,
                page_cache_capacity: MAX_CACHED_PAGES,
                ..Default::default()
            },
        }
    }

    pub fn pack(&self) -> &LocalClassicPack {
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

    /// Lazily resolve one classic frame, caching it by [`ClassicFrameKey`].
    pub fn resolve_frame(
        &mut self,
        visual: u32,
        variant: u16,
        direction: u8,
        frame: u32,
    ) -> Result<Arc<ClassicResolvedFrame>, ClassicSceneError> {
        let profile = ClassicVisualProfile::resolve_probe_visual(visual, variant)?;
        let key = ClassicFrameKey::new(visual, variant, direction, frame);
        if let Some(cached) = self.frame_cache.get(&key) {
            self.stats.frame_hits = self.stats.frame_hits.saturating_add(1);
            return Ok(cached.clone());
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
        self.frame_cache.insert(key, resolved.clone());
        Ok(resolved)
    }

    fn load_gear_state(&mut self) -> Result<(), ClassicSceneError> {
        if self.gear.is_some() {
            return Ok(());
        }
        let gear_bytes = self.read_verified_manifest(GEAR_METADATA_PATH)?;
        let metadata = GearMetadata::from_json_bytes(&gear_bytes)?;
        let sorceress_rel = AssetRelPath::parse(SORCERESS_GEAR_MANIFEST_PATH)?;
        let sorceress_bytes = self.read_retained(&sorceress_rel)?;
        let manifest = GearClassManifest::from_json_bytes(&sorceress_bytes)?;
        let profile = GearClassProfile::sorceress_evidenced();
        let resolved =
            resolve_idle_gear_animation(&metadata, &manifest, &profile, &GearEquipment::new())?;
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
        self.gear = Some(GearState {
            metadata,
            resolved,
            sheets,
        });
        Ok(())
    }

    fn resolve_gear_frame(
        &mut self,
        key: ClassicFrameKey,
        direction: u8,
        frame: u32,
    ) -> Result<ClassicResolvedFrame, ClassicSceneError> {
        self.load_gear_state()?;
        let gear = self
            .gear
            .as_ref()
            .ok_or_else(|| ClassicSceneError::InvalidPreparedScene {
                reason: "gear state was not loaded".to_string(),
            })?;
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
                subject: format!("sorceress STF-NU direction {direction} frame {frame}"),
                reason: "composed gear frame has no opaque pixels".to_string(),
            });
        }
        let center_offset = gear_frame_center(bounds)?;
        let image = composed.image();
        let width = image.width();
        let height = image.height();
        let rgba8 = image.pixels().to_vec();
        let fps = gear.resolved.fps();
        Ok(ClassicResolvedFrame {
            key,
            profile: ClassicVisualProfile::SorceressEmptyIdle,
            width,
            height,
            center_offset,
            fps: Some(fps),
            direction_order_index: facing.order_index,
            surface: ClassicResolvedSurface::TightImage {
                width,
                height,
                rgba8,
            },
            diagnostics: ClassicFrameDiagnostics::Gear {
                bounds,
                opaque_pixels,
            },
        })
    }

    fn load_fallen_state(&mut self) -> Result<(), ClassicSceneError> {
        if self.fallen.is_some() {
            return Ok(());
        }
        let monsters_bytes = self.read_verified_manifest("monsters.json")?;
        let totals = MonsterByteTotals::from_json_bytes(&monsters_bytes)?;
        let timings_bytes = self.read_verified_manifest("timings.json")?;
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
        let nu = modes
            .get("NU")
            .ok_or_else(|| ClassicSceneError::MissingRequiredContent {
                subject: format!("{FALLEN1_MANIFEST_PATH} mode NU"),
            })?;
        let sheet = PackedSheet::from_manifest_value(nu)?;
        let declared = totals.declared("fallen1", "NU").ok_or_else(|| {
            ClassicSceneError::MissingRequiredContent {
                subject: "monsters.json fallen1.NU".to_string(),
            }
        })?;
        let mut page_sizes = Vec::with_capacity(sheet.pages().len());
        for page in sheet.pages() {
            let bytes = self.read_retained(page)?;
            let size = read_png_dimensions(&bytes, PngDecodeLimits::default().max_internal_bytes)?;
            page_sizes.push(size);
        }
        validate_packed_sheet_totals(&sheet, &page_sizes, "monsters.json fallen1.NU", declared)?;
        timings.validate_sheet("fallen1", "NU", &sheet)?;
        sheet.validate_with_page_sizes(&page_sizes)?;
        let timing = timings.timing("fallen1", "NU").ok_or_else(|| {
            ClassicSceneError::MissingRequiredContent {
                subject: "timings.json fallen1.NU".to_string(),
            }
        })?;
        self.fallen = Some(FallenState {
            sheet,
            page_sizes,
            timing_fps: timing.fps,
        });
        Ok(())
    }

    fn resolve_fallen_frame(
        &mut self,
        key: ClassicFrameKey,
        direction: u8,
        frame: u32,
    ) -> Result<ClassicResolvedFrame, ClassicSceneError> {
        self.load_fallen_state()?;
        let (source, order_index, page_path, page_size, fps) = {
            let fallen =
                self.fallen
                    .as_ref()
                    .ok_or_else(|| ClassicSceneError::InvalidPreparedScene {
                        reason: "fallen state was not loaded".to_string(),
                    })?;
            let frame_entry = fallen.sheet.index_of(u32::from(direction), frame)?;
            let source = match frame_entry {
                SheetFrame::Empty => {
                    return Err(ClassicSceneError::EmptyFrame {
                        subject: "fallen1 NU".to_string(),
                        direction: u32::from(direction),
                        frame,
                    });
                }
                SheetFrame::Drawable(source) => source,
            };
            let lut =
                DirectionLut::from_directions(fallen.sheet.directions()).ok_or_else(|| {
                    ClassicSceneError::UnsupportedAsset {
                        subject: "sprites/monsters/fallen1.json".to_string(),
                        reason: format!(
                            "directions {} have no classic direction LUT",
                            fallen.sheet.directions()
                        ),
                    }
                })?;
            let order_index = lut.order_index(u32::from(direction)).ok_or(
                ClassicSceneError::UnsupportedAsset {
                    subject: "fallen1 NU direction".to_string(),
                    reason: format!("direction {direction} has no order index"),
                },
            )?;
            let page_path = fallen
                .sheet
                .pages()
                .get(source.page as usize)
                .ok_or_else(|| ClassicSceneError::UnsupportedAsset {
                    subject: "fallen1 NU page".to_string(),
                    reason: format!("frame references page {} out of bounds", source.page),
                })?
                .clone();
            let page_size = fallen.page_sizes.get(source.page as usize).copied().ok_or(
                ClassicSceneError::UnsupportedAsset {
                    subject: "fallen1 NU page".to_string(),
                    reason: "page size is missing for packed frame".to_string(),
                },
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
/// Classic probe scene synchronously.
pub fn prepare_classic_probe_scene(
    root: &Path,
    provenance: &Path,
) -> Result<PreparedClassicScene, ClassicSceneError> {
    let mut resolver = ClassicFrameResolver::open(root, provenance)?;
    resolver.build_probe_scene()
}

/// Build the bounded probe scene from an already-open validated pack.
pub fn prepare_classic_probe_scene_from_pack(
    pack: LocalClassicPack,
) -> Result<PreparedClassicScene, ClassicSceneError> {
    let mut resolver = ClassicFrameResolver::from_pack(pack);
    resolver.build_probe_scene()
}

#[cfg(test)]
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
