//! Bounded validation helpers and a small opt-in snapshot slice.
//!
//! The slice intentionally touches only a few small metadata files and pages:
//! `monsters.json`, `timings.json`, `classes.json`, `missiles.json` (metadata
//! only), the `fallen1` look and its small pages, the Sorceress `NU` class grid
//! page, and the `firebolt` missile page header. It never enumerates or loads
//! the multi-gigabyte monster media tree or all missile pages.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::error::{ClassicAssetError, GeometryError, ManifestError};
use crate::geometry::{GridSheet, PackedSheet, PixelSize};
use crate::manifest::{
    FlatGridSheetManifest, GridSheetManifest, MonsterByteTotals, TimingsDocument,
};
use crate::path::AssetRelPath;
use crate::png_decode::{
    DecodedPng, PngDecodeLimits, PngInputEncoding, decode_png_rgba8, read_png_dimensions,
};
use crate::source::ClassicPackReader;

/// Maximum bytes read for one metadata or PNG file in the bounded slice.
pub const SLICE_MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;

/// Validate a grid sheet's expected page size against actual page dimensions.
pub fn validate_grid_sheet_page(
    sheet: &GridSheet,
    actual: PixelSize,
) -> Result<PixelSize, ClassicAssetError> {
    let expected = sheet
        .expected_page_size()
        .map_err(ClassicAssetError::Geometry)?;
    if expected != actual {
        return Err(ClassicAssetError::DimsMismatch {
            subject: sheet.file().to_string(),
            expected,
            actual,
        });
    }
    Ok(expected)
}

/// Validate a packed sheet's page sizes and declared `monsters.json` RGBA
/// byte totals.
pub fn validate_packed_sheet_totals(
    sheet: &PackedSheet,
    page_sizes: &[PixelSize],
    subject: &str,
    declared_bytes: u64,
) -> Result<u64, ClassicAssetError> {
    let computed = sheet
        .total_rgba_bytes(page_sizes)
        .map_err(ClassicAssetError::Geometry)?;
    if computed != declared_bytes {
        return Err(ClassicAssetError::DeclaredBytesMismatch {
            subject: subject.to_string(),
            declared: declared_bytes,
            computed,
        });
    }
    Ok(computed)
}

/// Read and decode one grid sheet page, checking its dimensions.
pub fn decode_grid_sheet_page<P: ClassicPackReader + ?Sized>(
    pack: &P,
    sheet: &GridSheet,
    max_file_bytes: u64,
    limits: PngDecodeLimits,
) -> Result<DecodedPng, ClassicAssetError> {
    let bytes = pack.read_retained_file(sheet.file(), max_file_bytes)?;
    let decoded = decode_png_rgba8(&bytes, limits)?;
    validate_grid_sheet_page(sheet, decoded.image.size())?;
    Ok(decoded)
}

/// Read and decode one packed page.
///
/// The PNG header dimensions are checked against the decoded frame size. When
/// `expected_size` is supplied, the header dimensions must also match it
/// (`DimsMismatch`); when `None`, no external expected size is claimed. This
/// function never silently skips the dimension check.
pub fn decode_packed_page<P: ClassicPackReader + ?Sized>(
    pack: &P,
    sheet: &PackedSheet,
    page_index: usize,
    expected_size: Option<PixelSize>,
    max_file_bytes: u64,
    limits: PngDecodeLimits,
) -> Result<DecodedPng, ClassicAssetError> {
    let path = sheet
        .pages()
        .get(page_index)
        .ok_or(ClassicAssetError::Geometry(
            GeometryError::PageOutOfBounds {
                page: u32::try_from(page_index).unwrap_or(u32::MAX),
                pages: sheet.pages().len(),
            },
        ))?;
    let bytes = pack.read_retained_file(path, max_file_bytes)?;
    let header_size = read_png_dimensions(&bytes, limits.max_internal_bytes)?;
    if let Some(expected) = expected_size
        && header_size != expected
    {
        return Err(ClassicAssetError::DimsMismatch {
            subject: path.to_string(),
            expected,
            actual: header_size,
        });
    }
    let decoded = decode_png_rgba8(&bytes, limits)?;
    if decoded.image.size() != header_size {
        return Err(ClassicAssetError::DimsMismatch {
            subject: path.to_string(),
            expected: header_size,
            actual: decoded.image.size(),
        });
    }
    Ok(decoded)
}

/// Report for one validated particle look (`token`/`mode`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LookReport {
    pub token: String,
    pub mode: String,
    pub pages: usize,
    pub frames: usize,
    pub declared_bytes: u64,
    pub page_sizes: Vec<PixelSize>,
    pub decoded_pages: usize,
}

/// Report for one actually decoded page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedPageReport {
    pub path: AssetRelPath,
    pub size: PixelSize,
    pub encoding: PngInputEncoding,
    pub decoded_bytes: usize,
}

/// Report for one validated flat grid sheet (`missiles.json`, header only).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlatSheetReport {
    pub token: String,
    pub path: AssetRelPath,
    pub page_size: PixelSize,
    pub directions: u32,
    pub frames_per_direction: u32,
}

/// Bounded real-snapshot validation report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SliceReport {
    pub build: String,
    pub verified_manifests: Vec<AssetRelPath>,
    pub looks: Vec<LookReport>,
    pub flat_sheet_tokens: usize,
    pub flat_sheets: Vec<FlatSheetReport>,
    pub decoded_pages: Vec<DecodedPageReport>,
}

impl SliceReport {
    pub fn decoded_bytes(&self) -> usize {
        self.decoded_pages
            .iter()
            .map(|page| page.decoded_bytes)
            .sum()
    }
}

/// Validate a small, bounded slice of a local classic snapshot.
///
/// * Verifies provenance hashes of `monsters.json`, `timings.json`,
///   `classes.json` and `missiles.json`.
/// * Parses `classes.json` as a strict nested grid manifest and
///   `missiles.json` as a strict flat grid manifest (metadata only for all
///   missile tokens); validates the `firebolt` page header dimensions without
///   decoding every missile page.
/// * Validates every mode of the `fallen1` look against `monsters.json`
///   declared RGBA byte totals and `timings.json` (all pages read for PNG
///   header dimensions; `NU`, `A1` and `DD` are fully decoded).
/// * Validates and fully decodes the Sorceress `NU` class grid page
///   (`sprites/classes/sorceress-STF-NU.png`).
///
/// The caller must construct the pack from explicit root/provenance paths;
/// this function has no file writes and no network access.
pub fn validate_slice<P: ClassicPackReader + ?Sized>(
    pack: &P,
    limits: PngDecodeLimits,
) -> Result<SliceReport, ClassicAssetError> {
    let mut verified_manifests = Vec::new();

    let monsters_rel = AssetRelPath::parse("monsters.json")?;
    let monsters_bytes = pack.read_verified_manifest(&monsters_rel, SLICE_MAX_FILE_BYTES)?;
    verified_manifests.push(monsters_rel);
    let totals = MonsterByteTotals::from_json_bytes(&monsters_bytes)?;

    let timings_rel = AssetRelPath::parse("timings.json")?;
    let timings_bytes = pack.read_verified_manifest(&timings_rel, SLICE_MAX_FILE_BYTES)?;
    verified_manifests.push(timings_rel);
    let timings = TimingsDocument::from_json_bytes(&timings_bytes)?;

    let classes_rel = AssetRelPath::parse("classes.json")?;
    let classes_bytes = pack.read_verified_manifest(&classes_rel, SLICE_MAX_FILE_BYTES)?;
    verified_manifests.push(classes_rel);
    let classes = GridSheetManifest::from_json_bytes(&classes_bytes, "classes.json")?;

    let missiles_rel = AssetRelPath::parse("missiles.json")?;
    let missiles_bytes = pack.read_verified_manifest(&missiles_rel, SLICE_MAX_FILE_BYTES)?;
    verified_manifests.push(missiles_rel);
    let missiles = FlatGridSheetManifest::from_json_bytes(&missiles_bytes, "missiles.json")?;
    let flat_sheet_tokens = missiles.sheets.len();
    let firebolt = missiles.sheet("firebolt").ok_or_else(|| {
        ClassicAssetError::Manifest(ManifestError::MissingField {
            subject: "missiles.json",
            field: "firebolt".to_string(),
        })
    })?;
    let firebolt_bytes = pack.read_retained_file(firebolt.file(), SLICE_MAX_FILE_BYTES)?;
    let firebolt_size = read_png_dimensions(&firebolt_bytes, limits.max_internal_bytes)?;
    validate_grid_sheet_page(firebolt, firebolt_size)?;
    let flat_sheets = vec![FlatSheetReport {
        token: "firebolt".to_string(),
        path: firebolt.file().clone(),
        page_size: firebolt_size,
        directions: firebolt.directions(),
        frames_per_direction: firebolt.frames_per_direction(),
    }];

    let mut looks = Vec::new();
    let mut decoded_pages = Vec::new();

    // Bounded monster slice: one small token, every mode cross-indexed against
    // monsters.json and timings.json.
    let fallen_rel = AssetRelPath::parse("sprites/monsters/fallen1.json")?;
    let fallen_bytes = pack.read_retained_file(&fallen_rel, SLICE_MAX_FILE_BYTES)?;
    let fallen_value: Value = serde_json::from_slice(&fallen_bytes).map_err(|error| {
        ClassicAssetError::Manifest(ManifestError::Json(format!(
            "sprites/monsters/fallen1.json: {error}"
        )))
    })?;
    let fallen_obj = fallen_value.as_object().ok_or({
        ClassicAssetError::Manifest(ManifestError::NotAnObject {
            subject: "sprites/monsters/fallen1.json",
        })
    })?;
    let modes: BTreeMap<String, Value> = fallen_obj
        .iter()
        .map(|(mode, value)| (mode.clone(), value.clone()))
        .collect();
    for (mode, value) in &modes {
        let sheet = PackedSheet::from_manifest_value(value)?;
        let mut page_sizes = Vec::with_capacity(sheet.pages().len());
        for page in sheet.pages() {
            let page_bytes = pack.read_retained_file(page, SLICE_MAX_FILE_BYTES)?;
            let size = read_png_dimensions(&page_bytes, limits.max_internal_bytes)?;
            page_sizes.push(size);
        }
        let declared = totals.declared("fallen1", mode).ok_or_else(|| {
            ClassicAssetError::Manifest(ManifestError::MissingField {
                subject: "monsters.json",
                field: format!("fallen1.{mode}"),
            })
        })?;
        validate_packed_sheet_totals(
            &sheet,
            &page_sizes,
            &format!("monsters.json fallen1.{mode}"),
            declared,
        )?;
        timings.validate_sheet("fallen1", mode, &sheet)?;

        let decode_mode = matches!(mode.as_str(), "NU" | "A1" | "DD");
        let mut decoded_count = 0usize;
        if decode_mode {
            for (page_index, path) in sheet.pages().iter().enumerate() {
                let page_bytes = pack.read_retained_file(path, SLICE_MAX_FILE_BYTES)?;
                let decoded = decode_png_rgba8(&page_bytes, limits)?;
                if decoded.image.size() != page_sizes[page_index] {
                    return Err(ClassicAssetError::DimsMismatch {
                        subject: path.to_string(),
                        expected: page_sizes[page_index],
                        actual: decoded.image.size(),
                    });
                }
                decoded_pages.push(DecodedPageReport {
                    path: path.clone(),
                    size: decoded.image.size(),
                    encoding: decoded.encoding,
                    decoded_bytes: decoded.image.pixels().len(),
                });
                decoded_count += 1;
            }
            // Exercise the first resolved frame for the main idle look.
            if mode == "NU" {
                match sheet.index_of(0, 0).map_err(ClassicAssetError::Geometry)? {
                    crate::geometry::SheetFrame::Drawable(source) => {
                        let size = page_sizes.get(source.page as usize).copied().ok_or(
                            ClassicAssetError::Geometry(
                                crate::error::GeometryError::PageOutOfBounds {
                                    page: source.page,
                                    pages: page_sizes.len(),
                                },
                            ),
                        )?;
                        if !source.source.is_within(size) {
                            return Err(ClassicAssetError::Geometry(
                                crate::error::GeometryError::SourceOutOfBounds {
                                    frame_index: 0,
                                    page: source.page,
                                    source: source.source,
                                    page_size: size,
                                },
                            ));
                        }
                    }
                    crate::geometry::SheetFrame::Empty => {
                        return Err(ClassicAssetError::Manifest(ManifestError::InvalidField {
                            subject: "sprites/monsters/fallen1.json",
                            field: "NU.frames[0]".to_string(),
                            reason: "first idle frame is unexpectedly empty".to_string(),
                        }));
                    }
                }
            }
        }
        looks.push(LookReport {
            token: "fallen1".to_string(),
            mode: mode.clone(),
            pages: sheet.pages().len(),
            frames: sheet.frames().len(),
            declared_bytes: declared,
            page_sizes,
            decoded_pages: decoded_count,
        });
    }

    // Sorceress grid slice: NU mode is the early self-cast/standing sheet.
    let sorceress_nu = classes
        .sheet("sorceress", "NU")
        .ok_or_else(|| {
            ClassicAssetError::Manifest(ManifestError::MissingField {
                subject: "classes.json",
                field: "sorceress.NU".to_string(),
            })
        })?
        .clone();
    let decoded = decode_grid_sheet_page(pack, &sorceress_nu, SLICE_MAX_FILE_BYTES, limits)?;
    // Exercise the grid indexing interface and bounds checks for real data.
    let _ = sorceress_nu
        .frames_relative(0, 0)
        .map_err(ClassicAssetError::Geometry)?;
    let _ = sorceress_nu
        .index_of(0, 0)
        .map_err(ClassicAssetError::Geometry)?;
    decoded_pages.push(DecodedPageReport {
        path: sorceress_nu.file().clone(),
        size: decoded.image.size(),
        encoding: decoded.encoding,
        decoded_bytes: decoded.image.pixels().len(),
    });

    Ok(SliceReport {
        build: pack.provenance().build().to_string(),
        verified_manifests,
        looks,
        flat_sheet_tokens,
        flat_sheets,
        decoded_pages,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::{FrameBox, PackedFrame, URect};
    use crate::provenance::LocalClassicPack;
    use std::fs;
    use std::io::Write;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(tag: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "d2s-classic-assets-validate-{tag}-{}-{}",
                std::process::id(),
                NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn encode_rgba(width: u32, height: u32, pixels: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut out, width, height);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(pixels).unwrap();
        }
        let _ = out.flush();
        out
    }

    fn fixture_provenance(media_root: &str) -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({
            "probe": "Matching player-owned CLASSIC-install bounded reference snapshot",
            "build_pin": {"build": "20261224.1"},
            "run_status": {"exitCode": 0, "error": null},
            "checks": {
                "all_selected_manifests_present_and_valid_json": true,
                "all_selected_pinned_manifest_names_match": true
            },
            "parts": [{
                "part": "Fixture",
                "manifests": [{
                    "path": "units.json",
                    "bytes": 2,
                    "sha256": "44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a"
                }],
                "media": [{"path": media_root, "files": 1, "tree_sha256": "00"}]
            }]
        }))
        .unwrap()
    }

    fn write_file(path: &Path, bytes: &[u8]) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, bytes).unwrap();
    }

    #[test]
    fn grid_dimension_mismatch_is_typed() {
        let sheet = GridSheet::new(
            AssetRelPath::parse("sprites/classes/test.png").unwrap(),
            2,
            2,
            FrameBox::new(8, 6, 4, 5).unwrap(),
            Some(12.5),
            Default::default(),
            None,
        )
        .unwrap();
        assert_eq!(
            validate_grid_sheet_page(&sheet, PixelSize::new(16, 12)).unwrap(),
            PixelSize::new(16, 12)
        );
        assert!(matches!(
            validate_grid_sheet_page(&sheet, PixelSize::new(16, 11)),
            Err(ClassicAssetError::DimsMismatch { .. })
        ));
    }

    #[test]
    fn actual_grid_decoder_validates_page_dimensions_from_file() {
        let temp = TempDir::new("grid-decode");
        let root = temp.path().join("root");
        let png = encode_rgba(16, 12, &[7u8, 7, 7, 255].repeat(16 * 12));
        write_file(&root.join("sprites/classes/test.png"), &png);
        let provenance = fixture_provenance("sprites/classes");
        let pack = LocalClassicPack::from_provenance_bytes(&root, &provenance).unwrap();

        let sheet = GridSheet::new(
            AssetRelPath::parse("sprites/classes/test.png").unwrap(),
            2,
            2,
            FrameBox::new(8, 6, 4, 5).unwrap(),
            Some(12.5),
            Default::default(),
            None,
        )
        .unwrap();
        let decoded =
            decode_grid_sheet_page(&pack, &sheet, 1024, PngDecodeLimits::default()).unwrap();
        assert_eq!(decoded.encoding, PngInputEncoding::Rgba8);
        assert_eq!(decoded.image.size(), PixelSize::new(16, 12));
        assert_eq!(decoded.image.pixel(0, 0), Some([7, 7, 7, 255]));

        // Same PNG but sheet expects a different page size -> typed mismatch.
        let wrong_sheet = GridSheet::new(
            AssetRelPath::parse("sprites/classes/test.png").unwrap(),
            2,
            2,
            FrameBox::new(8, 5, 4, 5).unwrap(),
            Some(12.5),
            Default::default(),
            None,
        )
        .unwrap();
        assert!(matches!(
            decode_grid_sheet_page(&pack, &wrong_sheet, 1024, PngDecodeLimits::default()),
            Err(ClassicAssetError::DimsMismatch { .. })
        ));
    }

    #[test]
    fn actual_packed_decoder_checks_optional_expected_size_and_header() {
        let temp = TempDir::new("packed-decode");
        let root = temp.path().join("root");
        let png = encode_rgba(4, 3, &[9u8, 9, 9, 255].repeat(4 * 3));
        write_file(&root.join("sprites/monsters/page.png"), &png);
        let provenance = fixture_provenance("sprites/monsters");
        let pack = LocalClassicPack::from_provenance_bytes(&root, &provenance).unwrap();
        let sheet = PackedSheet::new(
            vec![AssetRelPath::parse("sprites/monsters/page.png").unwrap()],
            1,
            1,
            FrameBox::new(4, 3, 2, 2).unwrap(),
            vec![PackedFrame::Drawable {
                page: 0,
                source: URect::new(0, 0, 4, 3),
                trim_offset: (0, 0),
            }],
            Some(25.0),
            Default::default(),
        )
        .unwrap();

        let decoded = decode_packed_page(
            &pack,
            &sheet,
            0,
            Some(PixelSize::new(4, 3)),
            1024,
            PngDecodeLimits::default(),
        )
        .unwrap();
        assert_eq!(decoded.image.size(), PixelSize::new(4, 3));
        assert_eq!(decoded.image.pixel(3, 2), Some([9, 9, 9, 255]));

        // Wrong expected metadata size is caught before claiming validation.
        assert!(matches!(
            decode_packed_page(
                &pack,
                &sheet,
                0,
                Some(PixelSize::new(5, 3)),
                1024,
                PngDecodeLimits::default()
            ),
            Err(ClassicAssetError::DimsMismatch { .. })
        ));
        // None means no expected-size claim, but header vs decoded size is
        // still checked and decoding still happens.
        let decoded_no_expected =
            decode_packed_page(&pack, &sheet, 0, None, 1024, PngDecodeLimits::default()).unwrap();
        assert_eq!(decoded_no_expected.image.size(), PixelSize::new(4, 3));
        assert!(matches!(
            decode_packed_page(&pack, &sheet, 1, None, 1024, PngDecodeLimits::default()),
            Err(ClassicAssetError::Geometry(
                GeometryError::PageOutOfBounds { .. }
            ))
        ));
    }

    #[test]
    fn packed_total_mismatch_is_typed() {
        let sheet = PackedSheet::new(
            vec![AssetRelPath::parse("sprites/monsters/x.png").unwrap()],
            1,
            1,
            FrameBox::new(10, 10, 5, 5).unwrap(),
            vec![PackedFrame::Drawable {
                page: 0,
                source: URect::new(1, 1, 2, 2),
                trim_offset: (0, 0),
            }],
            Some(25.0),
            Default::default(),
        )
        .unwrap();
        assert_eq!(
            validate_packed_sheet_totals(&sheet, &[PixelSize::new(4, 4)], "fixture", 64).unwrap(),
            64
        );
        assert!(matches!(
            validate_packed_sheet_totals(&sheet, &[PixelSize::new(4, 4)], "fixture", 60),
            Err(ClassicAssetError::DeclaredBytesMismatch { .. })
        ));
    }
}
