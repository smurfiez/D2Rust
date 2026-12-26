//! Opt-in real Classic probe validation. No real media is embedded or
//! committed. Set `D2S_CLASSIC_ASSETS_ROOT` to a local classic snapshot root
//! and optionally `D2S_CLASSIC_ASSETS_PROVENANCE` (defaults to the sibling
//! import-layout `<root>/../provenance.json` or `<root>/provenance.json`).
//! Without the environment variable this test does nothing and passes.
//!
//! The test exercises the real loader/compositor/decoder: it verifies the
//! golden Sorceress composed frame (54x72, bounds -40/-68, 1132 opaque pixels,
//! SHA-256 17a711...), the real Fallen1 NU packed frame geometry, the real
//! Blood Moor atlas decoded pixels, bounded caching, and a minimal headless
//! Bevy app that spawns the prepared scene.

use std::path::PathBuf;

use bevy::asset::Assets;
use bevy::prelude::*;
use d2s_bevy::{
    CLASSIC_PROBE_DOWN_DIRECTION, CLASSIC_PROBE_FRAME, ClassicActorRole, ClassicImageKey,
    ClassicScenePlugin, ClassicSceneState, ClassicSpriteInfo, ClassicSpriteRole, FLOOR_Z,
    image_from_rgba8, prepare_classic_probe_scene, prepare_classic_probe_scene_from_pack,
};
use d2s_classic_assets::{
    AssetRelPath, LocalClassicPack, PngDecodeLimits, decode_png_rgba8, sha256_bytes, to_hex,
};

const EXPECTED_SORCERESS_SHA: &str =
    "17a71143f5acaefc515a2afc793ce4ec85d6304c5f497ba3222271ded8e5612c";

fn opt_in_paths() -> Option<(PathBuf, PathBuf)> {
    let root = std::env::var("D2S_CLASSIC_ASSETS_ROOT").ok()?;
    let root = PathBuf::from(root);
    let provenance = match std::env::var("D2S_CLASSIC_ASSETS_PROVENANCE") {
        Ok(path) => PathBuf::from(path),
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
    Some((root, provenance))
}

#[test]
fn real_classic_scene_opt_in() {
    let Some((root, provenance)) = opt_in_paths() else {
        eprintln!("skipped real_classic_scene_opt_in: D2S_CLASSIC_ASSETS_ROOT is not set");
        return;
    };
    let pack = LocalClassicPack::open(&root, &provenance).expect("open validated classic pack");
    let scene = prepare_classic_probe_scene_from_pack(pack.clone()).expect("prepare probe scene");
    scene.validate().expect("prepared scene validates");

    // --- Golden Sorceress empty STF+NU down(d4) frame 0 ---
    let sorceress = &scene.report.sorceress;
    assert_eq!(sorceress.role, ClassicActorRole::RootCalibrationSorceress);
    assert_eq!(sorceress.visual, 1);
    assert_eq!(sorceress.variant, 0);
    assert_eq!(sorceress.direction, CLASSIC_PROBE_DOWN_DIRECTION);
    assert_eq!(sorceress.frame, CLASSIC_PROBE_FRAME);
    assert_eq!((sorceress.width, sorceress.height), (54, 72));
    assert_eq!(sorceress.bounds_xy, Some((-40, -68)));
    assert_eq!(sorceress.opaque_pixels, Some(1_132));
    assert_eq!(sorceress.sha256, EXPECTED_SORCERESS_SHA);
    assert_eq!(
        (sorceress.center_offset.x, sorceress.center_offset.y),
        (-13.0, -32.0)
    );
    assert_eq!(sorceress.fps, 12.5);

    let sorceress_image = scene
        .images
        .iter()
        .find(|image| matches!(image.key, ClassicImageKey::ActorImage { .. }))
        .expect("sorceress tight image");
    assert_eq!((sorceress_image.width, sorceress_image.height), (54, 72));
    assert_eq!(sorceress_image.rgba8.len(), 54 * 72 * 4);
    assert_eq!(
        to_hex(&sha256_bytes(&sorceress_image.rgba8)),
        EXPECTED_SORCERESS_SHA
    );
    let opaque = sorceress_image
        .rgba8
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|pixel| pixel[3] == 255)
        .count();
    assert_eq!(opaque, 1_132);
    assert_eq!(
        sorceress_image
            .rgba8
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|pixel| pixel[3] > 0)
            .count(),
        1_132
    );
    // Bevy image conversion preserves the exact RGBA8 bytes and pinned profile.
    let bevy_image = image_from_rgba8(
        sorceress_image.width,
        sorceress_image.height,
        sorceress_image.rgba8.clone(),
    )
    .unwrap();
    assert_eq!(
        bevy_image.data.as_deref(),
        Some(sorceress_image.rgba8.as_slice())
    );
    assert_eq!(
        bevy_image.texture_descriptor.format,
        bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb
    );

    // --- Real Fallen1 NU packed frame ---
    let fallen = &scene.report.fallen1;
    assert_eq!(fallen.role, ClassicActorRole::CalibrationFallen1);
    assert_eq!(fallen.visual, 2);
    assert_eq!(fallen.variant, 0);
    assert_eq!(fallen.direction, CLASSIC_PROBE_DOWN_DIRECTION);
    assert_eq!(fallen.frame, CLASSIC_PROBE_FRAME);
    assert_eq!((fallen.width, fallen.height), (34, 55));
    assert_eq!(
        fallen
            .source_rect
            .map(|rect| (rect.x, rect.y, rect.width, rect.height)),
        Some((81, 534, 34, 55))
    );
    assert_eq!(
        fallen
            .trim
            .map(|rect| (rect.x, rect.y, rect.width, rect.height)),
        Some((9, 6, 34, 55))
    );
    assert_eq!(fallen.frame_box, Some((54, 62, 27, 57)));
    assert_eq!(
        (fallen.center_offset.x, fallen.center_offset.y),
        (-1.0, -23.5)
    );
    assert_eq!(fallen.fps, 25.0);

    let fallen_page_key = ClassicImageKey::Page {
        path: AssetRelPath::parse("sprites/monsters/fallen1-NU.png").unwrap(),
    };
    let fallen_page = scene
        .images
        .iter()
        .find(|image| image.key == fallen_page_key)
        .expect("fallen1 NU page image");
    assert_eq!((fallen_page.width, fallen_page.height), (610, 645));
    assert_eq!(fallen_page.rgba8.len(), 610 * 645 * 4);
    // Independently decode the retained PNG and compare every RGBA byte.
    let fallen_png = pack
        .read_retained_file(
            &AssetRelPath::parse("sprites/monsters/fallen1-NU.png").unwrap(),
            d2s_classic_assets::SLICE_MAX_FILE_BYTES,
        )
        .unwrap();
    let decoded_fallen = decode_png_rgba8(&fallen_png, PngDecodeLimits::default()).unwrap();
    assert_eq!(decoded_fallen.image.pixels(), fallen_page.rgba8.as_slice());
    // The source frame region has real opaque art (not blank/placeholder).
    let mut region_opaque = 0usize;
    for y in 534..(534 + 55) {
        for x in 81..(81 + 34) {
            let index = ((y as usize) * 610 + x as usize) * 4;
            if fallen_page.rgba8[index + 3] == 255 {
                region_opaque += 1;
            }
        }
    }
    assert!(
        region_opaque > 0,
        "Fallen1 frame region must contain real pixels"
    );

    // Valid source mutation of the real raw monster look manifest: add a
    // duplicate top-level `NU` key. A loose Value parse would collapse it;
    // the strict raw-manifest reader must reject it with a typed duplicate key.
    let fallen_manifest_bytes = pack
        .read_retained_file(
            &AssetRelPath::parse("sprites/monsters/fallen1.json").unwrap(),
            d2s_classic_assets::SLICE_MAX_FILE_BYTES,
        )
        .unwrap();
    let fallen_manifest_text = String::from_utf8(fallen_manifest_bytes).unwrap();
    assert!(fallen_manifest_text.starts_with("{\"NU\":"));
    let mutated_fallen = fallen_manifest_text.replacen("{\"NU\":", "{\"NU\":null,\"NU\":", 1);
    let loose: serde_json::Value = serde_json::from_str(&mutated_fallen).unwrap();
    assert!(loose["NU"].is_object());
    match d2s_classic_assets::terrain::parse_strict_json_bytes(
        mutated_fallen.as_bytes(),
        "sprites/monsters/fallen1.json",
    )
    .unwrap_err()
    {
        d2s_classic_assets::TerrainError::DuplicateJsonKey { subject, key } => {
            assert_eq!(subject, "sprites/monsters/fallen1.json");
            assert_eq!(key, "NU");
        }
        other => panic!("expected duplicate key denial, got {other:?}"),
    }

    // --- Real Blood Moor terrain manifest + atlas ---
    let floor = &scene.report.floor;
    assert_eq!(floor.area, "blood-moor");
    assert_eq!(floor.atlas_path.as_str(), "tiles/blood-moor.png");
    assert_eq!((floor.atlas_width, floor.atlas_height), (1296, 738));
    assert_eq!(floor.grid_radius, 8);
    assert_eq!(floor.cell_count, 289);
    assert!(floor.distinct_tile_indices > 0);
    assert_eq!(floor.distinct_source_rects, floor.distinct_tile_indices);
    let terrain_page_key = ClassicImageKey::Page {
        path: AssetRelPath::parse("tiles/blood-moor.png").unwrap(),
    };
    let terrain_page = scene
        .images
        .iter()
        .find(|image| image.key == terrain_page_key)
        .expect("blood-moor atlas image");
    assert_eq!((terrain_page.width, terrain_page.height), (1296, 738));
    assert_eq!(terrain_page.rgba8.len(), 1296 * 738 * 4);
    let terrain_png = pack
        .read_retained_file(
            &AssetRelPath::parse("tiles/blood-moor.png").unwrap(),
            d2s_classic_assets::SLICE_MAX_FILE_BYTES,
        )
        .unwrap();
    let decoded_terrain = decode_png_rgba8(&terrain_png, PngDecodeLimits::default()).unwrap();
    assert_eq!(
        decoded_terrain.image.pixels(),
        terrain_page.rgba8.as_slice()
    );
    assert!(
        terrain_page
            .rgba8
            .as_chunks::<4>()
            .0
            .iter()
            .any(|pixel| pixel[3] > 0),
        "terrain atlas must contain real pixels"
    );
    let terrain_atlas = scene
        .atlases
        .iter()
        .find(|atlas| atlas.page_key == terrain_page_key)
        .expect("terrain atlas layout");
    assert_eq!(terrain_atlas.rects.len(), floor.distinct_source_rects);
    for rect in &terrain_atlas.rects {
        assert_eq!((rect.width, rect.height), (160, 80));
        assert!(rect.x % 162 == 0 && rect.y % 82 == 0);
    }
    let floor_sprites: Vec<_> = scene
        .sprites
        .iter()
        .filter(|sprite| matches!(sprite.role, ClassicSpriteRole::FloorTile { .. }))
        .collect();
    assert_eq!(floor_sprites.len(), 289);
    for sprite in &floor_sprites {
        assert_eq!(sprite.z, FLOOR_Z);
        assert_eq!(sprite.visible_size, [160.0, 80.0]);
        assert_eq!(sprite.foot_logical, sprite.logical_center);
    }
    // Geometry proof: rendered centers are source top-left + (80,40), so tile
    // (0,0) is the logical/camera origin and neighbor spacing is (80,40).
    let center_of = |tx: i32, ty: i32| {
        floor_sprites
            .iter()
            .find_map(|sprite| match sprite.role {
                ClassicSpriteRole::FloorTile {
                    tx: found_tx,
                    ty: found_ty,
                    ..
                } if found_tx == tx && found_ty == ty => {
                    Some((sprite.foot_logical.x, sprite.foot_logical.y))
                }
                _ => None,
            })
            .expect("probe grid contains requested cell")
    };
    assert_eq!(center_of(0, 0), (0.0, 0.0));
    assert_eq!(center_of(1, 0), (80.0, 40.0));
    assert_eq!(center_of(0, 1), (-80.0, 40.0));
    assert_eq!(center_of(1, 1), (0.0, 80.0));
    assert_eq!(center_of(-8, -8), (0.0, -640.0));
    assert_eq!(center_of(-8, 8), (-1280.0, 0.0));
    assert_eq!(center_of(8, 8), (0.0, 640.0));
    // Neighbor spacing equals half the 160x80 diamond size on each axis, so
    // adjacent tiles meet/overlap like the centered source sprites.
    assert_eq!(center_of(1, 0).0 - center_of(0, 0).0, 80.0);
    assert_eq!(center_of(1, 0).1 - center_of(0, 0).1, 40.0);
    let actor_sprites: Vec<_> = scene
        .sprites
        .iter()
        .filter(|sprite| matches!(sprite.role, ClassicSpriteRole::Actor(_)))
        .collect();
    assert_eq!(actor_sprites.len(), 2);
    assert!(actor_sprites[0].depth_key < actor_sprites[1].depth_key);
    assert!(actor_sprites[0].z > FLOOR_Z && actor_sprites[1].z > FLOOR_Z);
    assert!(actor_sprites[1].z > actor_sprites[0].z);
    assert!(scene.sprites.len() <= d2s_bevy::MAX_PREPARED_SPRITES);
    assert_eq!(scene.report.image_count, scene.images.len());
    assert_eq!(scene.report.atlas_count, scene.atlases.len());
    assert_eq!(scene.report.sprite_count, scene.sprites.len());

    // --- Lazy bounded cache verification through the public resolver ---
    let mut resolver =
        d2s_bevy::ClassicFrameResolver::open(&root, &provenance).expect("open resolver");
    let first = resolver
        .resolve_frame(1, 0, CLASSIC_PROBE_DOWN_DIRECTION, CLASSIC_PROBE_FRAME)
        .unwrap();
    let second = resolver
        .resolve_frame(1, 0, CLASSIC_PROBE_DOWN_DIRECTION, CLASSIC_PROBE_FRAME)
        .unwrap();
    assert!(std::sync::Arc::ptr_eq(&first, &second));
    let fallen_first = resolver.resolve_frame(2, 0, 4, 0).unwrap();
    let fallen_second = resolver.resolve_frame(2, 0, 4, 0).unwrap();
    assert!(std::sync::Arc::ptr_eq(&fallen_first, &fallen_second));
    // A different Fallen1 frame uses the same decoded page: frame miss, page hit.
    let fallen_next = resolver.resolve_frame(2, 0, 4, 1).unwrap();
    assert!(!std::sync::Arc::ptr_eq(&fallen_first, &fallen_next));
    let stats = resolver.stats();
    assert_eq!(stats.frame_misses, 3);
    assert_eq!(stats.frame_hits, 2);
    assert_eq!(stats.page_misses, 1);
    assert_eq!(stats.page_hits, 1);
    assert!(stats.frame_cache_len <= d2s_bevy::MAX_CACHED_FRAMES);
    assert!(stats.page_cache_len <= d2s_bevy::MAX_CACHED_PAGES);
    assert_eq!(stats.frame_cache_capacity, d2s_bevy::MAX_CACHED_FRAMES);
    assert_eq!(stats.page_cache_capacity, d2s_bevy::MAX_CACHED_PAGES);
    assert!(matches!(
        resolver.resolve_frame(999, 0, 4, 0),
        Err(d2s_bevy::ClassicSceneError::UnsupportedVisual { .. })
    ));
    // Rebuilding the probe scene through the same resolver uses cache hits
    // and produces the identical golden scene.
    let rebuilt = resolver.build_probe_scene().unwrap();
    assert_eq!(rebuilt.report.sorceress.sha256, EXPECTED_SORCERESS_SHA);
    assert_eq!(rebuilt, scene);

    // --- Minimal headless Bevy app consumes the real prepared scene ---
    let plugin = ClassicScenePlugin::new(scene.clone(), None).unwrap();
    let mut app = App::new();
    app.add_plugins(MinimalPlugins);
    app.insert_resource(Assets::<Image>::default());
    app.insert_resource(Assets::<TextureAtlasLayout>::default());
    app.add_plugins(plugin);
    app.update();
    app.update();
    let state = app.world().resource::<ClassicSceneState>().clone();
    assert!(state.loaded);
    assert_eq!(state.image_count, 3);
    assert_eq!(state.atlas_count, 2);
    assert_eq!(state.sprite_count, 291);
    assert_eq!(state.floor_sprite_count, 289);
    assert_eq!(state.actor_sprite_count, 2);
    assert!(state.camera_spawned);

    let images = app.world().resource::<Assets<Image>>();
    assert_eq!(images.len(), 3);
    for (_, image) in images.iter() {
        assert_eq!(
            image.texture_descriptor.format,
            bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb
        );
        match &image.sampler {
            bevy::image::ImageSampler::Descriptor(descriptor) => {
                assert_eq!(*descriptor, bevy::image::ImageSamplerDescriptor::nearest());
            }
            other => panic!("unexpected sampler {other:?}"),
        }
    }
    let atlases = app.world().resource::<Assets<TextureAtlasLayout>>();
    assert_eq!(atlases.len(), 2);

    let mut query = app
        .world_mut()
        .query::<(&Sprite, &Transform, &ClassicSpriteInfo)>();
    let mut rendered: Vec<_> = query
        .iter(app.world())
        .map(|(sprite, transform, info)| {
            (
                info.role,
                sprite.texture_atlas.as_ref().map(|atlas| atlas.index),
                transform.translation,
                info.center_offset,
                info.logical_center,
            )
        })
        .collect();
    assert_eq!(rendered.len(), 291);
    rendered.sort_by(|a, b| a.2.y.total_cmp(&b.2.y).then(a.2.x.total_cmp(&b.2.x)));
    let sorceress = rendered
        .iter()
        .find(|entry| {
            matches!(
                entry.0,
                ClassicSpriteRole::Actor(ClassicActorRole::RootCalibrationSorceress)
            )
        })
        .expect("sorceress sprite spawned");
    assert_eq!(sorceress.2, Vec3::new(-13.0, 32.0, 0.0));
    assert_eq!(sorceress.3.x, -13.0);
    assert_eq!(sorceress.3.y, -32.0);
    assert!(sorceress.1.is_none());
    let fallen = rendered
        .iter()
        .find(|entry| {
            matches!(
                entry.0,
                ClassicSpriteRole::Actor(ClassicActorRole::CalibrationFallen1)
            )
        })
        .expect("fallen1 sprite spawned");
    assert_eq!(fallen.2.x, 139.0);
    assert_eq!(fallen.2.y, -16.5);
    assert!(fallen.2.z > sorceress.2.z);
    assert!(fallen.1.is_some(), "Fallen1 uses a TextureAtlas region");
    assert_eq!(
        rendered
            .iter()
            .filter(|entry| matches!(entry.0, ClassicSpriteRole::FloorTile { .. }))
            .count(),
        289
    );
    // Real scene is built from a validated pack that was never mutated.
    let again = LocalClassicPack::open(&root, &provenance).expect("pack still readable");
    assert_eq!(
        again
            .read_verified_manifest(&AssetRelPath::parse("tiles.json").unwrap(), 4 * 1024 * 1024)
            .unwrap()
            .len(),
        222_408
    );
    let _ = prepare_classic_probe_scene(&root, &provenance).unwrap();

    eprintln!(
        "real classic probe verified: sorceress 54x72 opaque=1132 bytes={} sha={}; fallen1 NU d4f0 page 610x645 src=34x55 trim=(9,6) center=(-1,-23.5) fps=25 region_opaque={}; floor blood-moor 1296x738 cells=289 distinct_tiles={} z_floor={}",
        sorceress_image.rgba8.len(),
        EXPECTED_SORCERESS_SHA,
        region_opaque,
        floor.distinct_tile_indices,
        FLOOR_Z
    );
}
