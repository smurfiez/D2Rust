//! Renderer-local prepared Classic probe scene: pure data, no Bevy or
//! filesystem dependency.
//!
//! The native loader (`pack.rs`) builds this bounded description synchronously
//! before the Bevy app starts; the Bevy plugin (`scene.rs`) only inserts the
//! prepared `Image`/`TextureAtlasLayout` assets and spawns the camera and
//! sprites. Bevy handles never appear in this data and are never used as game
//! identities.
//!
//! All counts, byte sizes, dimensions, atlas rect bounds and placement values
//! are validated by [`PreparedClassicScene::validate`]; invalid prepared data
//! is a typed failure rather than a partial scene.

use d2s_classic_assets::geometry::URect;
use d2s_classic_assets::path::AssetRelPath;

use super::placement::{
    ClassicCameraConfig, ClassicDepthKey, FLOOR_Z, LogicalPoint, actor_depth_z,
    sprite_bevy_translation,
};
use super::visual::{
    CLASSIC_PROBE_VISUAL_MAP_VERSION, ClassicFrameKey, ClassicSceneError, PROBE_FLOOR_GRID_RADIUS,
};

/// Maximum prepared `Image` assets in the bounded probe.
pub const MAX_PREPARED_IMAGES: usize = 16;
/// Maximum prepared `TextureAtlasLayout` assets in the bounded probe.
pub const MAX_PREPARED_ATLASES: usize = 8;
/// Maximum prepared sprite spawns in the bounded probe.
pub const MAX_PREPARED_SPRITES: usize = 512;
/// Maximum total RGBA bytes across prepared images in the bounded probe.
pub const MAX_PREPARED_IMAGE_BYTES: u64 = 16 * 1024 * 1024;
/// Longest recognized safe provenance build label (`YYYYMMDD.N`: 8 decimal
/// date digits, one dot and up to 8 decimal digits).
pub const MAX_SAFE_PACK_BUILD_LABEL_LEN: usize = 17;
/// Fixed label printed instead of unrecognized provenance build metadata.
pub const REDACTED_PACK_BUILD_LABEL: &str = "<redacted>";

/// Return the safe display label for provenance `build_pin.build` metadata.
///
/// Provenance accepts any build string, so the value is untrusted text that
/// may embed private paths, markup or an unbounded payload. Only the
/// documented package build shape (`YYYYMMDD.N`, 8 decimal date digits, a dot
/// and 1..=8 decimal digits, at most [`MAX_SAFE_PACK_BUILD_LABEL_LEN`] ASCII
/// bytes) is echoed verbatim; every other value — including the valid-pack
/// fallback — is replaced by [`REDACTED_PACK_BUILD_LABEL`]. Unrecognized
/// metadata never fails the scene; it simply is never echoed.
pub fn safe_pack_build_label(raw: &str) -> &str {
    let bytes = raw.as_bytes();
    let valid = bytes.len() >= 10
        && bytes.len() <= MAX_SAFE_PACK_BUILD_LABEL_LEN
        && bytes[..8].iter().all(u8::is_ascii_digit)
        && bytes[8] == b'.'
        && bytes[9..].iter().all(u8::is_ascii_digit);
    if valid {
        raw
    } else {
        REDACTED_PACK_BUILD_LABEL
    }
}

/// Presentation asset key for one prepared image. This is an authored
/// presentation key, not a game/entity id and not a Bevy handle.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ClassicImageKey {
    ActorImage { frame: ClassicFrameKey },
    Page { path: AssetRelPath },
}

/// One decoded/prepared RGBA8 image to upload as a Bevy `Image`.
#[derive(Debug, Clone, PartialEq)]
pub struct PreparedImage {
    pub key: ClassicImageKey,
    pub width: u32,
    pub height: u32,
    pub rgba8: Vec<u8>,
}

/// One prepared `TextureAtlasLayout` keyed to a prepared page image.
#[derive(Debug, Clone, PartialEq)]
pub struct PreparedAtlas {
    pub page_key: ClassicImageKey,
    pub page_width: u32,
    pub page_height: u32,
    pub rects: Vec<URect>,
}

/// Authored presentation role of a prepared sprite (not a simulation identity).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClassicActorRole {
    RootCalibrationSorceress,
    CalibrationFallen1,
}

/// Authored sprite role for diagnostics/tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClassicSpriteRole {
    FloorTile { tx: i32, ty: i32, tile_index: usize },
    Actor(ClassicActorRole),
}

/// One prepared sprite spawn. `logical_center` is derived from the actor/tile
/// foot point plus the visible center offset; the Bevy plugin re-derives the
/// Bevy translation from `foot_logical`, `center_offset` and `z` and checks it
/// equals `logical_center`.
#[derive(Debug, Clone, PartialEq)]
pub struct PreparedSprite {
    pub role: ClassicSpriteRole,
    pub image_key: ClassicImageKey,
    /// Index into the matching prepared atlas for atlas sprites; `None` for a
    /// full tight image sprite.
    pub atlas_region: Option<usize>,
    /// Pixel size of the rendered sprite (visible/trim size).
    pub visible_size: [f32; 2],
    /// Logical right/down anchor: actor foot point, or tile center for floor.
    pub foot_logical: LogicalPoint,
    /// Visible center relative to `foot_logical` (zero for floor tiles).
    pub center_offset: LogicalPoint,
    /// Resolved logical right/down visible center (`foot + offset`).
    pub logical_center: LogicalPoint,
    pub z: f32,
    pub depth_key: ClassicDepthKey,
}

/// Diagnostic summary of one resolved actor frame (bounded evidence only).
#[derive(Debug, Clone, PartialEq)]
pub struct ClassicActorReport {
    pub role: ClassicActorRole,
    pub visual: u32,
    pub variant: u16,
    pub direction: u8,
    pub frame: u32,
    pub width: u32,
    pub height: u32,
    pub center_offset: LogicalPoint,
    pub fps: f64,
    pub bounds_xy: Option<(i32, i32)>,
    pub opaque_pixels: Option<usize>,
    pub source_rect: Option<URect>,
    pub trim: Option<URect>,
    pub frame_box: Option<(u32, u32, i32, i32)>,
    pub sha256: String,
}

/// Diagnostic summary of the bounded floor grid.
#[derive(Debug, Clone, PartialEq)]
pub struct ClassicFloorReport {
    pub area: String,
    pub atlas_path: AssetRelPath,
    pub atlas_width: u32,
    pub atlas_height: u32,
    pub grid_radius: i32,
    pub cell_count: usize,
    pub distinct_tile_indices: usize,
    pub distinct_source_rects: usize,
}

/// Aggregate bounded probe report.
#[derive(Debug, Clone, PartialEq)]
pub struct ClassicSceneReport {
    pub map_version: u32,
    pub pack_build: String,
    pub sorceress: ClassicActorReport,
    pub fallen1: ClassicActorReport,
    pub floor: ClassicFloorReport,
    pub image_count: usize,
    pub image_bytes: u64,
    pub atlas_count: usize,
    pub sprite_count: usize,
}

impl ClassicSceneReport {
    /// Safe bounded provenance build label for logs and summaries.
    ///
    /// The raw [`ClassicSceneReport::pack_build`] field carries provenance
    /// metadata verbatim for equality/reset checks; outward output must use
    /// this checked label so arbitrary or private build text is never echoed.
    pub fn safe_pack_build_label(&self) -> &str {
        safe_pack_build_label(&self.pack_build)
    }

    /// Human-readable bounded lines printed by the native debug entrypoint.
    ///
    /// Every echoed field has a fixed shape or validated type: numeric
    /// counts/sizes, enum role names, hash-length hex digests, validated
    /// relative [`AssetRelPath`] values and the checked provenance build
    /// label ([`Self::safe_pack_build_label`]); raw provenance metadata is
    /// never interpolated.
    pub fn summary_lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        lines.push(format!(
            "[classic-scene] visual_map_v{} pack_build={} images={} bytes={} atlases={} sprites={}",
            self.map_version,
            self.safe_pack_build_label(),
            self.image_count,
            self.image_bytes,
            self.atlas_count,
            self.sprite_count
        ));
        for actor in [&self.sorceress, &self.fallen1] {
            let mut line = format!(
                "[classic-scene] actor={:?} visual={} variant={} dir={} frame={} visible={}x{} center=({:.1},{:.1}) fps={} sha256={}",
                actor.role,
                actor.visual,
                actor.variant,
                actor.direction,
                actor.frame,
                actor.width,
                actor.height,
                actor.center_offset.x,
                actor.center_offset.y,
                actor.fps,
                actor.sha256
            );
            if let (Some((x, y)), Some(opaque)) = (actor.bounds_xy, actor.opaque_pixels) {
                line.push_str(&format!(
                    " bounds=({x},{y}) {}x{} opaque={opaque}",
                    actor.width, actor.height
                ));
            }
            if let (Some(source), Some(trim), Some((fw, fh, ox, oy))) =
                (actor.source_rect, actor.trim, actor.frame_box)
            {
                line.push_str(&format!(
                    " page_region=({},{},{}x{}) trim=({},{},{}x{}) frame_box={}x{} origin=({},{})",
                    source.x,
                    source.y,
                    source.width,
                    source.height,
                    trim.x,
                    trim.y,
                    trim.width,
                    trim.height,
                    fw,
                    fh,
                    ox,
                    oy
                ));
            }
            lines.push(line);
        }
        lines.push(format!(
            "[classic-scene] floor area={} atlas={} size={}x{} grid_radius={} cells={} distinct_tiles={} distinct_rects={}",
            self.floor.area,
            self.floor.atlas_path.as_str(),
            self.floor.atlas_width,
            self.floor.atlas_height,
            self.floor.grid_radius,
            self.floor.cell_count,
            self.floor.distinct_tile_indices,
            self.floor.distinct_source_rects
        ));
        lines
    }
}

/// Prepared bounded Classic probe scene.
#[derive(Debug, Clone, PartialEq)]
pub struct PreparedClassicScene {
    pub camera: ClassicCameraConfig,
    pub images: Vec<PreparedImage>,
    pub atlases: Vec<PreparedAtlas>,
    pub sprites: Vec<PreparedSprite>,
    pub report: ClassicSceneReport,
}

impl PreparedClassicScene {
    /// Validate every bound and invariant of the prepared scene.
    pub fn validate(&self) -> Result<(), ClassicSceneError> {
        let _ = self.camera.camera_bevy_translation()?;
        if self.images.len() > MAX_PREPARED_IMAGES {
            return Err(ClassicSceneError::InvalidPreparedScene {
                reason: format!(
                    "{} prepared images exceed bound {MAX_PREPARED_IMAGES}",
                    self.images.len()
                ),
            });
        }
        if self.atlases.len() > MAX_PREPARED_ATLASES {
            return Err(ClassicSceneError::InvalidPreparedScene {
                reason: format!(
                    "{} prepared atlases exceed bound {MAX_PREPARED_ATLASES}",
                    self.atlases.len()
                ),
            });
        }
        if self.sprites.len() > MAX_PREPARED_SPRITES {
            return Err(ClassicSceneError::InvalidPreparedScene {
                reason: format!(
                    "{} prepared sprites exceed bound {MAX_PREPARED_SPRITES}",
                    self.sprites.len()
                ),
            });
        }
        let mut total_bytes = 0u64;
        let mut image_sizes: std::collections::BTreeMap<&ClassicImageKey, (u32, u32)> =
            std::collections::BTreeMap::new();
        for image in &self.images {
            if image.width == 0 || image.height == 0 {
                return Err(ClassicSceneError::InvalidPreparedScene {
                    reason: "prepared image has zero dimension".to_string(),
                });
            }
            let expected = u64::from(image.width)
                .checked_mul(u64::from(image.height))
                .and_then(|pixels| pixels.checked_mul(4))
                .ok_or_else(|| ClassicSceneError::InvalidPreparedScene {
                    reason: "prepared image byte size overflowed".to_string(),
                })?;
            if expected != image.rgba8.len() as u64 {
                return Err(ClassicSceneError::InvalidPreparedScene {
                    reason: format!(
                        "prepared image {:?} has {} bytes, expected {expected}",
                        image.key,
                        image.rgba8.len()
                    ),
                });
            }
            total_bytes = total_bytes.checked_add(expected).ok_or_else(|| {
                ClassicSceneError::InvalidPreparedScene {
                    reason: "prepared image byte total overflowed".to_string(),
                }
            })?;
            if total_bytes > MAX_PREPARED_IMAGE_BYTES {
                return Err(ClassicSceneError::InvalidPreparedScene {
                    reason: format!(
                        "prepared image byte total {total_bytes} exceeds bound {MAX_PREPARED_IMAGE_BYTES}"
                    ),
                });
            }
            if image_sizes
                .insert(&image.key, (image.width, image.height))
                .is_some()
            {
                return Err(ClassicSceneError::InvalidPreparedScene {
                    reason: format!("duplicate prepared image key {:?}", image.key),
                });
            }
        }
        let mut atlas_rects: std::collections::BTreeMap<&ClassicImageKey, &PreparedAtlas> =
            std::collections::BTreeMap::new();
        for atlas in &self.atlases {
            let Some(&(page_width, page_height)) = image_sizes.get(&atlas.page_key) else {
                return Err(ClassicSceneError::InvalidPreparedScene {
                    reason: format!("atlas references missing image {:?}", atlas.page_key),
                });
            };
            if atlas.page_width != page_width || atlas.page_height != page_height {
                return Err(ClassicSceneError::InvalidPreparedScene {
                    reason: format!(
                        "atlas page dimensions {}x{} differ from image {}x{}",
                        atlas.page_width, atlas.page_height, page_width, page_height
                    ),
                });
            }
            if atlas_rects.insert(&atlas.page_key, atlas).is_some() {
                return Err(ClassicSceneError::InvalidPreparedScene {
                    reason: format!("duplicate atlas for image {:?}", atlas.page_key),
                });
            }
            for (index, rect) in atlas.rects.iter().enumerate() {
                let page = d2s_classic_assets::PixelSize::new(page_width, page_height);
                if !rect.is_within(page) {
                    return Err(ClassicSceneError::InvalidPreparedScene {
                        reason: format!(
                            "atlas rect {index} {:?} is outside page {}x{}",
                            rect, page_width, page_height
                        ),
                    });
                }
            }
        }
        for (index, sprite) in self.sprites.iter().enumerate() {
            let Some(&(image_width, image_height)) = image_sizes.get(&sprite.image_key) else {
                return Err(ClassicSceneError::InvalidPreparedScene {
                    reason: format!(
                        "sprite {index} references missing image {:?}",
                        sprite.image_key
                    ),
                });
            };
            let expected_size = match sprite.atlas_region {
                Some(region) => {
                    let Some(atlas) = atlas_rects.get(&sprite.image_key) else {
                        return Err(ClassicSceneError::InvalidPreparedScene {
                            reason: format!(
                                "sprite {index} references atlas region {region} without an atlas"
                            ),
                        });
                    };
                    let Some(rect) = atlas.rects.get(region) else {
                        return Err(ClassicSceneError::InvalidPreparedScene {
                            reason: format!(
                                "sprite {index} atlas region {region} is out of bounds for {} rects",
                                atlas.rects.len()
                            ),
                        });
                    };
                    [rect.width as f32, rect.height as f32]
                }
                None => [image_width as f32, image_height as f32],
            };
            if sprite.visible_size != expected_size {
                return Err(ClassicSceneError::InvalidPreparedScene {
                    reason: format!(
                        "sprite {index} visible size {:?} differs from source size {:?}",
                        sprite.visible_size, expected_size
                    ),
                });
            }
            if !sprite.visible_size[0].is_finite()
                || !sprite.visible_size[1].is_finite()
                || sprite.visible_size[0] <= 0.0
                || sprite.visible_size[1] <= 0.0
            {
                return Err(ClassicSceneError::InvalidPreparedScene {
                    reason: format!("sprite {index} has invalid visible size"),
                });
            }
            let derived =
                sprite_bevy_translation(sprite.foot_logical, sprite.center_offset, sprite.z)?;
            let expected_center = sprite.foot_logical.checked_add(sprite.center_offset)?;
            if expected_center != sprite.logical_center {
                return Err(ClassicSceneError::InvalidPreparedScene {
                    reason: format!(
                        "sprite {index} logical_center {:?} differs from foot+offset {:?}",
                        sprite.logical_center, expected_center
                    ),
                });
            }
            if derived[0] != sprite.logical_center.x || derived[1] != -sprite.logical_center.y {
                return Err(ClassicSceneError::InvalidPreparedScene {
                    reason: format!(
                        "sprite {index} Bevy translation disagrees with logical center"
                    ),
                });
            }
            match sprite.role {
                ClassicSpriteRole::FloorTile { .. } => {
                    if sprite.z != FLOOR_Z {
                        return Err(ClassicSceneError::InvalidPreparedScene {
                            reason: format!(
                                "floor sprite {index} has z {} instead of {FLOOR_Z}",
                                sprite.z
                            ),
                        });
                    }
                    if sprite.foot_logical.y != sprite.depth_key.world_y {
                        return Err(ClassicSceneError::InvalidPreparedScene {
                            reason: format!(
                                "floor sprite {index} depth key disagrees with tile center"
                            ),
                        });
                    }
                }
                ClassicSpriteRole::Actor(_) => {
                    let expected_z = actor_depth_z(sprite.foot_logical.y)?;
                    if sprite.z != expected_z {
                        return Err(ClassicSceneError::InvalidPreparedScene {
                            reason: format!(
                                "actor sprite {index} z {} differs from depth formula {expected_z}",
                                sprite.z
                            ),
                        });
                    }
                    if sprite.foot_logical.y != sprite.depth_key.world_y {
                        return Err(ClassicSceneError::InvalidPreparedScene {
                            reason: format!("actor sprite {index} depth key disagrees with foot y"),
                        });
                    }
                }
            }
        }
        if self.report.map_version != CLASSIC_PROBE_VISUAL_MAP_VERSION {
            return Err(ClassicSceneError::InvalidPreparedScene {
                reason: "report visual map version does not match probe version".to_string(),
            });
        }
        if self.report.image_count != self.images.len()
            || self.report.atlas_count != self.atlases.len()
            || self.report.sprite_count != self.sprites.len()
            || self.report.image_bytes != total_bytes
        {
            return Err(ClassicSceneError::InvalidPreparedScene {
                reason: "report counts/bytes disagree with prepared scene data".to_string(),
            });
        }
        if self.report.floor.grid_radius != PROBE_FLOOR_GRID_RADIUS {
            return Err(ClassicSceneError::InvalidPreparedScene {
                reason: "report floor grid radius disagrees with probe bound".to_string(),
            });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::classic::placement::ClassicDepthKey;
    use crate::classic::visual::{
        CLASSIC_PROBE_DOWN_DIRECTION, CLASSIC_PROBE_FALLEN1_FOOT, CLASSIC_PROBE_FRAME,
        CLASSIC_PROBE_SORCERESS_FOOT, CLASSIC_PROBE_VARIANT, CLASSIC_PROBE_VISUAL_FALLEN1,
        CLASSIC_PROBE_VISUAL_SORCERESS, PROBE_TERRAIN_AREA,
    };

    fn tiny_scene() -> PreparedClassicScene {
        let page_path = AssetRelPath::parse("tiles/test.png").unwrap();
        let page_key = ClassicImageKey::Page {
            path: page_path.clone(),
        };
        let frame = ClassicFrameKey::new(
            CLASSIC_PROBE_VISUAL_SORCERESS,
            CLASSIC_PROBE_VARIANT,
            CLASSIC_PROBE_DOWN_DIRECTION,
            CLASSIC_PROBE_FRAME,
        );
        let actor_key = ClassicImageKey::ActorImage { frame };
        let offset = LogicalPoint::new(-13.0, -32.0);
        let actor_foot = CLASSIC_PROBE_SORCERESS_FOOT;
        let center = actor_foot.checked_add(offset).unwrap();
        let z = actor_depth_z(actor_foot.y).unwrap();
        PreparedClassicScene {
            camera: ClassicCameraConfig::classic_probe(),
            images: vec![
                PreparedImage {
                    key: actor_key.clone(),
                    width: 1,
                    height: 1,
                    rgba8: vec![10, 20, 30, 255],
                },
                PreparedImage {
                    key: page_key.clone(),
                    width: 2,
                    height: 1,
                    rgba8: vec![1, 2, 3, 255, 4, 5, 6, 255],
                },
            ],
            atlases: vec![PreparedAtlas {
                page_key: page_key.clone(),
                page_width: 2,
                page_height: 1,
                rects: vec![URect::new(0, 0, 1, 1)],
            }],
            sprites: vec![
                PreparedSprite {
                    role: ClassicSpriteRole::Actor(ClassicActorRole::RootCalibrationSorceress),
                    image_key: actor_key,
                    atlas_region: None,
                    visible_size: [1.0, 1.0],
                    foot_logical: actor_foot,
                    center_offset: offset,
                    logical_center: center,
                    z,
                    depth_key: ClassicDepthKey::new(actor_foot.y, 0).unwrap(),
                },
                PreparedSprite {
                    role: ClassicSpriteRole::Actor(ClassicActorRole::CalibrationFallen1),
                    image_key: page_key.clone(),
                    atlas_region: Some(0),
                    visible_size: [1.0, 1.0],
                    foot_logical: CLASSIC_PROBE_FALLEN1_FOOT,
                    center_offset: LogicalPoint::ORIGIN,
                    logical_center: CLASSIC_PROBE_FALLEN1_FOOT,
                    z: actor_depth_z(CLASSIC_PROBE_FALLEN1_FOOT.y).unwrap(),
                    depth_key: ClassicDepthKey::new(CLASSIC_PROBE_FALLEN1_FOOT.y, 1).unwrap(),
                },
            ],
            report: ClassicSceneReport {
                map_version: CLASSIC_PROBE_VISUAL_MAP_VERSION,
                pack_build: "test".to_string(),
                sorceress: ClassicActorReport {
                    role: ClassicActorRole::RootCalibrationSorceress,
                    visual: CLASSIC_PROBE_VISUAL_SORCERESS,
                    variant: CLASSIC_PROBE_VARIANT,
                    direction: CLASSIC_PROBE_DOWN_DIRECTION,
                    frame: CLASSIC_PROBE_FRAME,
                    width: 1,
                    height: 1,
                    center_offset: offset,
                    fps: 12.5,
                    bounds_xy: None,
                    opaque_pixels: None,
                    source_rect: None,
                    trim: None,
                    frame_box: None,
                    sha256: "00".to_string(),
                },
                fallen1: ClassicActorReport {
                    role: ClassicActorRole::CalibrationFallen1,
                    visual: CLASSIC_PROBE_VISUAL_FALLEN1,
                    variant: CLASSIC_PROBE_VARIANT,
                    direction: CLASSIC_PROBE_DOWN_DIRECTION,
                    frame: CLASSIC_PROBE_FRAME,
                    width: 1,
                    height: 1,
                    center_offset: LogicalPoint::ORIGIN,
                    fps: 25.0,
                    bounds_xy: None,
                    opaque_pixels: None,
                    source_rect: None,
                    trim: None,
                    frame_box: None,
                    sha256: "00".to_string(),
                },
                floor: ClassicFloorReport {
                    area: PROBE_TERRAIN_AREA.to_string(),
                    atlas_path: page_path,
                    atlas_width: 2,
                    atlas_height: 1,
                    grid_radius: PROBE_FLOOR_GRID_RADIUS,
                    cell_count: 0,
                    distinct_tile_indices: 0,
                    distinct_source_rects: 1,
                },
                image_count: 2,
                image_bytes: 4 + 8,
                atlas_count: 1,
                sprite_count: 2,
            },
        }
    }

    #[test]
    fn valid_prepared_scene_passes_validation() {
        let scene = tiny_scene();
        scene.validate().unwrap();
        let lines = scene.report.summary_lines();
        assert!(lines[0].contains("visual_map_v1"));
        assert!(
            lines
                .iter()
                .any(|line| line.contains("actor=RootCalibrationSorceress"))
        );
        assert!(
            lines
                .iter()
                .any(|line| line.contains("floor area=blood-moor"))
        );
    }

    #[test]
    fn summary_lines_echo_only_bounded_safe_pack_build_metadata() {
        assert_eq!(safe_pack_build_label("20261224.1"), "20261224.1");
        assert_eq!(
            safe_pack_build_label("20261224.12345678"),
            "20261224.12345678"
        );
        for bad in [
            "hello",
            "",
            "test",
            "unit-test",
            "20261224",
            "20261224.",
            "20261224.1 ",
            "20261224.1\n",
            "20261224.123456789",
            "202612241.1",
            "20261224.1.2",
            "20261224.1\u{0}",
            "２０２６１２２４.1",
            "/Users/smurf/games/d2-survivors-web/<img src=x onerror=alert(1)>",
            "v20261224.1",
            " 20261224.1",
        ] {
            assert_eq!(
                safe_pack_build_label(bad),
                REDACTED_PACK_BUILD_LABEL,
                "build {bad:?} must not be echoed"
            );
        }

        let mut scene = tiny_scene();
        scene.report.pack_build = "20261224.1".to_string();
        let lines = scene.report.summary_lines();
        assert_eq!(lines.len(), 4);
        assert!(lines[0].starts_with(
            "[classic-scene] visual_map_v1 pack_build=20261224.1 images=2 bytes=12 atlases=1 sprites=2"
        ));

        // Unrecognized build metadata with a private path, markup and a long
        // payload is neither echoed nor a hard failure: the scene still
        // validates and every summary line stays bounded.
        let malicious = format!(
            "/Users/smurf/games/d2-survivors-web/<img src=x onerror=alert(1)>{}",
            "B".repeat(1024)
        );
        scene.report.pack_build = malicious;
        scene
            .validate()
            .expect("unrecognized build metadata must not fail scene validation");
        assert_eq!(scene.report.pack_build.as_bytes()[0], b'/');
        assert_eq!(
            scene.report.safe_pack_build_label(),
            REDACTED_PACK_BUILD_LABEL
        );
        let lines = scene.report.summary_lines();
        assert!(
            lines[0].contains("pack_build=<redacted> images=2 bytes=12 atlases=1 sprites=2"),
            "unexpected first summary line: {}",
            lines[0]
        );
        for line in &lines {
            assert!(line.len() < 256, "summary line exceeds bound: {line}");
            for forbidden in [
                "/Users",
                "d2-survivors-web",
                "smurf",
                "<img",
                "onerror",
                "BBBB",
            ] {
                assert!(
                    !line.contains(forbidden),
                    "summary line leaked {forbidden:?}: {line}"
                );
            }
        }

        for bad in ["hello", "test", "unit-test", "20261224"] {
            scene.report.pack_build = bad.to_string();
            let lines = scene.report.summary_lines();
            assert!(lines[0].contains("pack_build=<redacted> "));
            assert!(!lines[0].contains(bad));
        }
    }

    #[test]
    fn invalid_prepared_scene_is_rejected_without_fallback() {
        let mut bad_bytes = tiny_scene();
        bad_bytes.images[0].rgba8.pop();
        assert!(matches!(
            bad_bytes.validate(),
            Err(ClassicSceneError::InvalidPreparedScene { .. })
        ));

        let mut duplicate = tiny_scene();
        duplicate.images.push(duplicate.images[0].clone());
        duplicate.report.image_count += 1;
        duplicate.report.image_bytes += 4;
        assert!(matches!(
            duplicate.validate(),
            Err(ClassicSceneError::InvalidPreparedScene { .. })
        ));

        let mut missing_atlas = tiny_scene();
        missing_atlas.sprites[1].atlas_region = None;
        assert!(matches!(
            missing_atlas.validate(),
            Err(ClassicSceneError::InvalidPreparedScene { .. })
        ));

        let mut wrong_center = tiny_scene();
        wrong_center.sprites[0].logical_center.x += 1.0;
        assert!(matches!(
            wrong_center.validate(),
            Err(ClassicSceneError::InvalidPreparedScene { .. })
        ));

        let mut wrong_z = tiny_scene();
        wrong_z.sprites[0].z += 1.0;
        assert!(matches!(
            wrong_z.validate(),
            Err(ClassicSceneError::InvalidPreparedScene { .. })
        ));
    }
}
