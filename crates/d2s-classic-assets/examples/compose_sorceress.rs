//! Bounded empty-Sorceress gear composition example (read-only, no writes).
//!
//! Usage:
//!   cargo run -p d2s-classic-assets --locked --example compose_sorceress -- \
//!     <snapshot-root> [provenance.json]
//!
//! It verifies the local gear manifest hashes, resolves the empty Sorceress
//! STF/NU loadout, reads the eight actual compressed `.bin` pages through
//! `LocalClassicPack` retained containment, decompresses them with the bounded
//! workspace flate2 path, composes direction 4 frame 0 into a tight RGBA8
//! image and prints the exact bounds/opaque/SHA-256 plus one measured sample.
//! No image, archive or other output file is written and no network is used.

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use d2s_classic_assets::{
    AssetRelPath, GearBinLimits, GearClassManifest, GearClassProfile, GearComposeLimits,
    GearCompositionPass, GearEquipment, GearMetadata, LocalClassicPack, SLICE_MAX_FILE_BYTES,
    compose_resolved_gear_frame, load_resolved_gear_sheets_with_stats, resolve_idle_gear_animation,
    sha256_bytes, to_hex,
};

const EXPECTED_GEAR_JSON_BYTES: usize = 133_296;
const EXPECTED_GEAR_JSON_SHA: &str =
    "efa4981362548191726d26cf79f8561510c55d284b2528c6f47bad7edb553ead";
const EXPECTED_SORCERESS_JSON_BYTES: usize = 190_596;
const EXPECTED_SORCERESS_JSON_SHA: &str =
    "4dec08435b7e661d154b2922aa223ecd92a758f43c9053351e976b466ec5279f";
const EXPECTED_OUTPUT_SHA: &str =
    "17a71143f5acaefc515a2afc793ce4ec85d6304c5f497ba3222271ded8e5612c";

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let Some(root) = args.next() else {
        eprintln!("usage: compose_sorceress <snapshot-root> [provenance.json]");
        return ExitCode::from(2);
    };
    let root = PathBuf::from(root);
    let provenance = match args.next() {
        Some(path) => PathBuf::from(path),
        None => {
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
    let started = Instant::now();
    let pack = match LocalClassicPack::open(&root, &provenance) {
        Ok(pack) => pack,
        Err(error) => {
            eprintln!("open failed: {error}");
            return ExitCode::from(1);
        }
    };
    let result = (|| -> Result<(), String> {
        let gear_rel = AssetRelPath::parse("gear.json").map_err(|e| e.to_string())?;
        let gear_bytes = pack
            .read_verified_manifest(&gear_rel, SLICE_MAX_FILE_BYTES)
            .map_err(|e| format!("read verified gear.json: {e}"))?;
        let gear_sha = to_hex(&sha256_bytes(&gear_bytes));
        if gear_bytes.len() != EXPECTED_GEAR_JSON_BYTES || gear_sha != EXPECTED_GEAR_JSON_SHA {
            return Err(format!(
                "gear.json provenance/content mismatch: {} bytes sha {gear_sha}",
                gear_bytes.len()
            ));
        }
        let sorceress_rel =
            AssetRelPath::parse("gear/sorceress.json").map_err(|e| e.to_string())?;
        let sorceress_bytes = pack
            .read_retained_file(&sorceress_rel, SLICE_MAX_FILE_BYTES)
            .map_err(|e| format!("read retained gear/sorceress.json: {e}"))?;
        let sorceress_sha = to_hex(&sha256_bytes(&sorceress_bytes));
        if sorceress_bytes.len() != EXPECTED_SORCERESS_JSON_BYTES
            || sorceress_sha != EXPECTED_SORCERESS_JSON_SHA
        {
            return Err(format!(
                "gear/sorceress.json content mismatch: {} bytes sha {sorceress_sha}",
                sorceress_bytes.len()
            ));
        }
        let metadata =
            GearMetadata::from_json_bytes(&gear_bytes).map_err(|e| format!("gear.json: {e}"))?;
        let manifest = GearClassManifest::from_json_bytes(&sorceress_bytes)
            .map_err(|e| format!("gear/sorceress.json: {e}"))?;
        let profile = GearClassProfile::sorceress_evidenced();
        let resolved =
            resolve_idle_gear_animation(&metadata, &manifest, &profile, &GearEquipment::new())
                .map_err(|e| format!("resolve empty Sorceress: {e}"))?;
        let load_started = Instant::now();
        let loaded = load_resolved_gear_sheets_with_stats(
            &pack,
            profile.class_id(),
            &resolved,
            GearBinLimits::default(),
        )
        .map_err(|e| format!("load gear sheets: {e}"))?;
        let compressed_bytes: usize = loaded
            .iter()
            .flatten()
            .map(|page| page.compressed_bytes())
            .sum();
        let decompressed_bytes: usize = loaded
            .iter()
            .flatten()
            .map(|page| page.decompressed_bytes())
            .sum();
        let payload_bytes: usize = loaded
            .iter()
            .flatten()
            .map(|page| page.sheet().pixel_payload_len())
            .sum();
        let loaded_count = loaded.iter().filter(|slot| slot.is_some()).count();
        let sheets: Vec<Option<_>> = loaded
            .into_iter()
            .map(|slot| slot.map(|page| page.sheet().clone()))
            .collect();
        let load_ms = load_started.elapsed().as_secs_f64() * 1000.0;
        let compose_started = Instant::now();
        let composed = compose_resolved_gear_frame(
            &metadata,
            &resolved,
            &sheets,
            4,
            0,
            GearCompositionPass::Normal,
            GearComposeLimits::default(),
        )
        .map_err(|e| format!("compose frame: {e}"))?;
        let compose_ms = compose_started.elapsed().as_secs_f64() * 1000.0;
        let bounds = composed.bounds();
        let output_sha = to_hex(&sha256_bytes(composed.image().pixels()));
        println!(
            "verified gear.json {gear_sha} ({EXPECTED_GEAR_JSON_BYTES} B), gear/sorceress.json {sorceress_sha} ({EXPECTED_SORCERESS_JSON_BYTES} B)"
        );
        println!(
            "resolved {} {} ({} layers):",
            resolved.weapon_class(),
            resolved.mode(),
            resolved.layers().len()
        );
        for layer in resolved.layers() {
            println!(
                "  layer {} {} key={} stem={} unloaded={:?} shadow={} blend={:?}",
                layer.layer_index(),
                layer.component(),
                layer
                    .sheet_key()
                    .map(ToString::to_string)
                    .unwrap_or_else(|| "UNLOADED".to_string()),
                layer.sheet_stem().unwrap_or("UNLOADED"),
                layer.unloaded_reason(),
                layer.shadow(),
                layer.blend()
            );
        }
        println!(
            "order d=4 f=0: {}",
            resolved
                .draw_order(4, 0)
                .map(|chunk| chunk
                    .iter()
                    .map(|&index| resolved.layers()[usize::from(index)].component().code())
                    .collect::<Vec<_>>()
                    .join(","))
                .map_err(|e| e.to_string())?
        );
        println!(
            "loaded {loaded_count} sheets: compressed {compressed_bytes} B, decompressed {decompressed_bytes} B, palette index payload {payload_bytes} B"
        );
        println!(
            "tight RGBA8 at({}, {}) {}x{}, {} opaque pixels, {} bytes, SHA-256 {output_sha}",
            bounds.x,
            bounds.y,
            bounds.width,
            bounds.height,
            composed.opaque_pixels(),
            composed.image().pixels().len()
        );
        println!(
            "timing: load {load_ms:.2} ms, compose {compose_ms:.2} ms, total {:.2} ms (one bounded sample; not a large-run FPS claim)",
            started.elapsed().as_secs_f64() * 1000.0
        );
        println!("output files written: none; network used: none");
        if (bounds.x, bounds.y) != (-40, -68)
            || (bounds.width, bounds.height) != (54, 72)
            || composed.opaque_pixels() != 1_132
            || output_sha != EXPECTED_OUTPUT_SHA
        {
            return Err(format!(
                "golden mismatch: at({}, {}) {}x{}, opaque {}, sha {output_sha} (expected at(-40, -68) 54x72, opaque 1132, sha {EXPECTED_OUTPUT_SHA})",
                bounds.x,
                bounds.y,
                bounds.width,
                bounds.height,
                composed.opaque_pixels()
            ));
        }
        Ok(())
    })();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("composition failed: {error}");
            ExitCode::from(1)
        }
    }
}
