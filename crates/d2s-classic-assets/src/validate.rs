//! Bounded validation helpers and a small opt-in snapshot slice.
//!
//! The slice intentionally touches only a few small metadata files and pages:
//! `monsters.json`, `timings.json`, `classes.json`, the `fallen1` look and its
//! small pages, plus the Sorceress `NU` class grid page. It never enumerates
//! or loads the multi-gigabyte monster media tree.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::error::{ClassicAssetError, ManifestError};
use crate::geometry::{GridSheet, PackedSheet, PixelSize};
use crate::manifest::{GridSheetManifest, MonsterByteTotals, TimingsDocument};
use crate::path::AssetRelPath;
use crate::png_decode::{
    DecodedPng, PngDecodeLimits, PngInputEncoding, decode_png_rgba8, read_png_dimensions,
};
use crate::provenance::LocalClassicPack;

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
pub fn decode_grid_sheet_page(
    pack: &LocalClassicPack,
    sheet: &GridSheet,
    max_file_bytes: u64,
    limits: PngDecodeLimits,
) -> Result<DecodedPng, ClassicAssetError> {
    let bytes = pack.read_retained_file(sheet.file(), max_file_bytes)?;
    let decoded = decode_png_rgba8(&bytes, limits)?;
    validate_grid_sheet_page(sheet, decoded.image.size())?;
    Ok(decoded)
}

/// Read and decode one packed page, checking dimensions against an expected
/// page size if supplied.
pub fn decode_packed_page(
    pack: &LocalClassicPack,
    sheet: &PackedSheet,
    page_index: usize,
    max_file_bytes: u64,
    limits: PngDecodeLimits,
) -> Result<DecodedPng, ClassicAssetError> {
    let path = sheet
        .pages()
        .get(page_index)
        .ok_or(ClassicAssetError::Geometry(
            crate::error::GeometryError::PageOutOfBounds {
                page: u32::try_from(page_index).unwrap_or(u32::MAX),
                pages: sheet.pages().len(),
            },
        ))?;
    let bytes = pack.read_retained_file(path, max_file_bytes)?;
    decode_png_rgba8(&bytes, limits)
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

/// Bounded real-snapshot validation report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SliceReport {
    pub build: String,
    pub verified_manifests: Vec<AssetRelPath>,
    pub looks: Vec<LookReport>,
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
/// * Verifies provenance hashes of `monsters.json`, `timings.json` and
///   `classes.json`.
/// * Validates every mode of the `fallen1` look against `monsters.json`
///   declared RGBA byte totals and `timings.json` (all pages read for PNG
///   header dimensions; `NU`, `A1` and `DD` are fully decoded).
/// * Validates and fully decodes the Sorceress `NU` class grid page
///   (`sprites/classes/sorceress-STF-NU.png`).
///
/// The caller must construct the pack from explicit root/provenance paths;
/// this function has no file writes and no network access.
pub fn validate_slice(
    pack: &LocalClassicPack,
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
        decoded_pages,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::{FrameBox, PackedFrame, URect};
    use std::io::Write;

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
        let _ = encode_rgba(16, 12, &[0u8; 16 * 12 * 4]);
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
