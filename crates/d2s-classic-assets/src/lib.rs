//! Validated local classic media/metadata foundation.
//!
//! This crate supplies renderer-independent classic sprite manifests, typed
//! sheet geometry, direction tables, provenance-gated local reads, bounded
//! PNG page decoding, bounded zlib gear `.bin` decompression/parsing, strict
//! gear metadata parsing, typed loadout/tint resolution and tight RGBA8
//! multi-layer gear composition (including explicitly unloaded/absent hand
//! layers and retry-safe sheet-slot APIs), plus strict `tiles.json` terrain
//! parsing, deterministic slot-weighted floor selection and atlas cell
//! geometry. It never substitutes unknown media,
//! mutates snapshot contents, hardcodes a home directory or eagerly loads the
//! whole monster media tree. Full feature boundaries (affix/set colors, shadow
//! rendering pass, any layer blend presence including 0, Necromancer S3 layers
//! and Items-metadata aliases/two-hand flags) fail explicitly instead of
//! guessing or drawing a stand-in. Only the Sorceress evidenced class profile
//! is curated; other class manifests parse structurally but require explicit
//! first-class metadata profiles.
//!
//! Selected pack roots are canonicalized at open and every nested read rejects
//! symlink components, non-regular/non-directory types and canonical escapes
//! before returning bytes; see `provenance` for the immutable-root/
//! concurrent-mutation contract. `AssetRelPath` rejects `%` and `#` so manifest
//! strings are never silently URL-decoded or turned into fragments.
//!
//! [`ClassicPackReader`] is the synchronous read-only pack seam. On native
//! targets [`LocalClassicPack`] implements it with the guarded filesystem
//! reader; on native and WASM [`MemoryClassicPack`] implements the same
//! interface from staged, bounded, immutable in-memory bytes with an explicit
//! seal step. The memory reader uses no filesystem, network or ambient host
//! state and enters no simulation state; see `source` for the staged request
//! protocol and retained-subset trust scope. `LocalClassicPack` is not
//! compiled for `wasm32`.
//!
//! # Real-media opt-in validation
//!
//! No real media is embedded or committed. Unit tests use in-memory PNG
//! fixtures and synthetic metadata. To validate a small bounded slice of a
//! real local classic snapshot, set `D2S_CLASSIC_ASSETS_ROOT` to the snapshot
//! directory (the directory containing `monsters.json`); provenance is read
//! from `D2S_CLASSIC_ASSETS_PROVENANCE` when set, otherwise from
//! `<root>/../provenance.json` (the import directory layout) or
//! `<root>/provenance.json`. Then run:
//!
//! ```text
//! D2S_CLASSIC_ASSETS_ROOT=/path/to/snapshot \
//!   cargo test -p d2s-classic-assets --locked real_snapshot_opt_in -- --nocapture
//! ```
//!
//! or use the example:
//!
//! ```text
//! cargo run -p d2s-classic-assets --locked --example validate_slice -- \
//!   /path/to/snapshot /path/to/provenance.json
//! ```
//!
//! The slice verifies provenance hashes for `monsters.json`, `timings.json`,
//! `classes.json` and `missiles.json`, parses the flat missile manifest and
//! validates the `firebolt` page header (without decoding every missile page),
//! cross-indexes all `fallen1` modes against declared page RGBA byte totals and
//! timings, decodes `fallen1` `NU`/`A1`/`DD` pages, and validates and decodes
//! the Sorceress `NU` class grid page. It performs no writes and no network
//! access.
//!
//! The bounded real gear opt-in uses the same environment variables:
//!
//! ```text
//! D2S_CLASSIC_ASSETS_ROOT=/path/to/classic-sorceress-snapshot \
//! D2S_CLASSIC_ASSETS_PROVENANCE=/path/to/provenance.json \
//!   cargo test -p d2s-classic-assets --locked real_gear_sorceress_opt_in -- --nocapture
//! ```
//!
//! or the read-only example:
//!
//! ```text
//! cargo run -p d2s-classic-assets --locked --example compose_sorceress -- \
//!   /path/to/classic-sorceress-snapshot /path/to/provenance.json
//! ```

#![forbid(unsafe_code)]

pub mod direction;
pub mod error;
pub mod gear;
pub mod gear_compose;
pub mod gear_metadata;
pub mod geometry;
pub mod manifest;
pub mod missiles;
pub mod path;
pub mod png_decode;
pub mod provenance;
pub mod source;
pub mod terrain;
pub mod ui;
pub mod validate;

pub use direction::{
    DirectionLut, INVERSE_LUT8, INVERSE_LUT16, LUT8, LUT16, clockwise_direction_lut,
};
pub use error::{
    ClassicAssetError, GearBinError, GearComposeError, GearMetadataError, GeometryError,
    ManifestError,
};
pub use gear::{
    GEAR_BIN_LAYOUT_VERSION, GEAR_BIN_RECORD_BYTES, GearBinFrame, GearBinLimits, GearBinPage,
    GearBinSheet, compose_gear_frame_rgba8, decompress_gear_bin_zlib, parse_gear_bin_file,
};
pub use gear_compose::{
    EquippedGearItem, GearBounds, GearClassProfile, GearComposeLimits, GearComposedFrame,
    GearCompositionPass, GearEquipment, GearFacing, GearItemTint, GearOffHand, GearTint,
    GearUnloadedReason, LoadedGearSheet, ResolvedGearAnimation, ResolvedGearLayer,
    compose_resolved_gear_frame, gear_bin_asset_path, load_gear_bin_sheet,
    load_gear_bin_sheet_with_stats, load_resolved_gear_sheets,
    load_resolved_gear_sheets_with_stats, resolve_gear_animation, resolve_idle_gear_animation,
};
pub use gear_metadata::{
    DEFAULT_ARMOR_VARIANT, GEAR_COLOR_COUNT, GEAR_COLOR_MAP_BYTES, GEAR_COLOR_MAP_COUNT,
    GEAR_PALETTE_BYTES, GearAnimation, GearAnimationLayer, GearClassManifest, GearColorMap,
    GearComponent, GearItemDef, GearLoadout, GearMetadata, GearSheetKey, normalize_unique_name,
};
pub use geometry::{
    FrameBox, FrameEvents, GridSheet, PackedFrame, PackedSheet, PixelSize, SheetFrame, SourceRef,
    URect,
};
pub use manifest::{
    AnimationTiming, FlatGridSheetManifest, GridSheetManifest, MonsterByteTotals, TimingsDocument,
    parse_grid_sheet, parse_packed_sheet,
};
pub use path::{AssetPathError, AssetRelPath, MAX_ASSET_REL_PATH_LEN};
pub use png_decode::{
    DecodedPng, PngDecodeLimits, PngInputEncoding, RgbaImage, decode_png_rgba8, read_png_dimensions,
};
#[cfg(not(target_arch = "wasm32"))]
pub use provenance::LocalClassicPack;
pub use provenance::{PackProvenance, SourceDigest, sha256_bytes, to_hex};
pub use source::{
    ClassicPackReader, DEFAULT_MEMORY_MAX_FILE_BYTES, DEFAULT_MEMORY_MAX_TOTAL_BYTES,
    MemoryClassicPack, MemoryPackLimits, PackRequest, PackRequestKind,
};
pub use terrain::{
    MAX_TERRAIN_AREAS, MAX_TERRAIN_BORDER_ENTRIES, MAX_TERRAIN_PATH_ENTRIES, MAX_TERRAIN_SLOTS,
    MAX_TERRAIN_TILES, TERRAIN_API_VERSION, TILE_CELL_HEIGHT, TILE_CELL_WIDTH, TILE_STRIDE_X,
    TILE_STRIDE_Y, TerrainArea, TerrainBorderKind, TerrainBorderTile, TerrainError,
    TerrainManifest, TerrainSlot, TerrainSlotSource, TerrainTile, floor_cell_hash, tile_center,
};
pub use validate::{
    DecodedPageReport, FlatSheetReport, LookReport, SLICE_MAX_FILE_BYTES, SliceReport,
    decode_grid_sheet_page, decode_packed_page, validate_grid_sheet_page,
    validate_packed_sheet_totals, validate_slice,
};

/// Version of this crate's typed asset interface.
pub const SCHEMA_VERSION: u32 = 1;

#[test]
fn crate_schema_version_is_pinned() {
    assert_eq!(SCHEMA_VERSION, 1);
    assert_eq!(GEAR_BIN_LAYOUT_VERSION, 1);
    assert_eq!(GEAR_BIN_RECORD_BYTES, 13);
}
