//! Classic gear `.bin` layout parser.
//!
//! Evidence (`extract-worker.cjs` `packSheet`, and game `zCe`/`BCe` in
//! `d2-survivors-web/extracted/desktop/dist/web/assets/itemArt-B-9yAROa.js`):
//!
//! * The shipped `.bin` is zlib-deflated (`DecompressionStream("deflate")`).
//! * Gear manifests map sheet keys to `.bin` file names; aliases are allowed
//!   (`sorceress.json` has 1,289 sheet keys mapping to 1,256 files, 33 aliases).
//!   Across the seven class manifests an audit of unique referenced files found
//!   10,586 unique `.bin` paths and all 10,586 existed; the 33 count above is
//!   sheet-key aliasing, not missing files.
//! * The decompressed payload is a version-1 layout:
//!   `u8 directions`, `u16 LE framesPerDirection`, `u8 pageCount`,
//!   `pageCount * (u16 LE width, u16 LE height)`,
//!   `directions * framesPerDirection` 13-byte records, then one palette-index
//!   byte per pixel for each page in page order.
//! * Each 13-byte record is `u8 page`, `u16 LE x`, `u16 LE y`,
//!   `u16 LE width`, `u16 LE height`, `i16 LE offsetX`, `i16 LE offsetY`.
//!   `width == 0` is the empty-frame sentinel.
//!
//! This module parses the decompressed layout safely with a checked cursor
//! (no unchecked slicing) and exposes exact page-index payloads. Full gear
//! composition (palette remap/color transforms, COF `order` layer packing,
//! loadout resolution and tinting) is intentionally not implemented here:
//! attempting composition or reading a zlib-compressed `.bin` returns the
//! explicit typed [`ClassicAssetError::UnsupportedGearBin`] instead of silently
//! rendering a naked hero.

use crate::error::{ClassicAssetError, GearBinError};
use crate::geometry::{PixelSize, URect};

/// Layout version implemented for decompressed gear `.bin` payloads.
///
/// The shipped format has no in-band version field; this constant documents
/// the evidenced layout and is carried on every parsed sheet so a future
/// format change requires an explicit migration rather than guessing.
pub const GEAR_BIN_LAYOUT_VERSION: u32 = 1;

/// Fixed size of one gear frame record.
pub const GEAR_BIN_RECORD_BYTES: usize = 13;

/// Bounds applied while parsing a decompressed gear sheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GearBinLimits {
    pub max_bytes: usize,
    pub max_records: usize,
    pub max_pixels: u64,
}

impl Default for GearBinLimits {
    fn default() -> Self {
        Self {
            max_bytes: 64 * 1024 * 1024,
            max_records: 1_000_000,
            max_pixels: 64 * 1024 * 1024,
        }
    }
}

/// One packed page header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GearBinPage {
    pub size: PixelSize,
    /// Offset of this page's palette-index bytes inside the payload.
    pub payload_offset: usize,
}

/// One drawable gear frame record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GearBinFrame {
    pub page: u8,
    pub source: URect,
    pub offset_x: i16,
    pub offset_y: i16,
}

/// Parsed decompressed gear sheet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GearBinSheet {
    pub layout_version: u32,
    pub directions: u8,
    pub frames_per_direction: u16,
    pub pages: Vec<GearBinPage>,
    /// Direction-major frame table (`direction * frames_per_direction + frame`).
    pub frames: Vec<Option<GearBinFrame>>,
    pixels: Vec<u8>,
}

impl GearBinSheet {
    /// Parse a decompressed gear `.bin` payload.
    pub fn parse_decompressed(
        bytes: &[u8],
        limits: GearBinLimits,
    ) -> Result<Self, ClassicAssetError> {
        if bytes.len() > limits.max_bytes {
            return Err(ClassicAssetError::LimitExceeded {
                subject: "gear bin decompressed payload".to_string(),
                limit: limits.max_bytes as u64,
                actual: bytes.len() as u64,
            });
        }
        let header = bytes
            .get(0..4)
            .ok_or(ClassicAssetError::GearBin(GearBinError::TruncatedHeader))?;
        let directions = header[0];
        let frames_per_direction = u16::from_le_bytes([header[1], header[2]]);
        let page_count = header[3] as usize;
        if directions == 0 {
            return Err(GearBinError::ZeroDirections.into());
        }
        if frames_per_direction == 0 {
            return Err(GearBinError::ZeroFramesPerDirection.into());
        }
        if page_count == 0 {
            return Err(GearBinError::ZeroPages.into());
        }

        let mut cursor = 4usize;
        let mut pages = Vec::with_capacity(page_count);
        let mut total_pixels = 0u64;
        for page_index in 0..page_count {
            let raw = bytes
                .get(cursor..cursor + 4)
                .ok_or(GearBinError::TruncatedPages { page: page_index })?;
            cursor += 4;
            let width = u32::from(u16::from_le_bytes([raw[0], raw[1]]));
            let height = u32::from(u16::from_le_bytes([raw[2], raw[3]]));
            if width == 0 || height == 0 {
                return Err(GearBinError::ZeroPageSize { page: page_index }.into());
            }
            total_pixels = total_pixels
                .checked_add(u64::from(width) * u64::from(height))
                .ok_or(GearBinError::TooManyPixels {
                    limit: limits.max_pixels,
                    actual: u64::MAX,
                })?;
            if total_pixels > limits.max_pixels {
                return Err(GearBinError::TooManyPixels {
                    limit: limits.max_pixels,
                    actual: total_pixels,
                }
                .into());
            }
            pages.push(GearBinPage {
                size: PixelSize::new(width, height),
                payload_offset: 0,
            });
        }

        let record_count = usize::from(directions)
            .checked_mul(usize::from(frames_per_direction))
            .ok_or(GearBinError::TooManyRecords { count: usize::MAX })?;
        if record_count > limits.max_records {
            return Err(GearBinError::TooManyRecords {
                count: record_count,
            }
            .into());
        }
        let record_bytes = record_count.checked_mul(GEAR_BIN_RECORD_BYTES).ok_or(
            GearBinError::TooManyRecords {
                count: record_count,
            },
        )?;
        let payload_start =
            cursor
                .checked_add(record_bytes)
                .ok_or(GearBinError::TooManyRecords {
                    count: record_count,
                })?;
        if bytes.len() < payload_start {
            let complete = bytes.len().saturating_sub(cursor) / GEAR_BIN_RECORD_BYTES;
            return Err(GearBinError::TruncatedRecord { index: complete }.into());
        }

        let mut frames = Vec::with_capacity(record_count);
        for index in 0..record_count {
            let start = cursor + index * GEAR_BIN_RECORD_BYTES;
            let record = bytes
                .get(start..start + GEAR_BIN_RECORD_BYTES)
                .ok_or(GearBinError::TruncatedRecord { index })?;
            let page = record[0];
            let x = u16::from_le_bytes([record[1], record[2]]);
            let y = u16::from_le_bytes([record[3], record[4]]);
            let width = u16::from_le_bytes([record[5], record[6]]);
            let height = u16::from_le_bytes([record[7], record[8]]);
            let offset_x = i16::from_le_bytes([record[9], record[10]]);
            let offset_y = i16::from_le_bytes([record[11], record[12]]);
            if width == 0 {
                frames.push(None);
                continue;
            }
            if height == 0 {
                return Err(GearBinError::ZeroRecordSize {
                    index,
                    page: u16::from(page),
                }
                .into());
            }
            let page_info =
                pages
                    .get(usize::from(page))
                    .copied()
                    .ok_or(GearBinError::PageOutOfBounds {
                        index,
                        page: u16::from(page),
                        pages: pages.len(),
                    })?;
            let source = URect::new(
                u32::from(x),
                u32::from(y),
                u32::from(width),
                u32::from(height),
            );
            if !source.is_within(page_info.size) {
                return Err(GearBinError::SourceOutOfBounds {
                    index,
                    page: u16::from(page),
                    source,
                    page_size: page_info.size,
                }
                .into());
            }
            frames.push(Some(GearBinFrame {
                page,
                source,
                offset_x,
                offset_y,
            }));
        }

        let expected_payload =
            usize::try_from(total_pixels).map_err(|_| GearBinError::TooManyPixels {
                limit: limits.max_pixels,
                actual: total_pixels,
            })?;
        let actual_payload = bytes.len() - payload_start;
        if actual_payload != expected_payload {
            return Err(GearBinError::PayloadSizeMismatch {
                expected: expected_payload,
                actual: actual_payload,
            }
            .into());
        }
        let mut payload_offset = 0usize;
        for page in &mut pages {
            page.payload_offset = payload_offset;
            let page_bytes = (page.size.width as usize) * (page.size.height as usize);
            payload_offset += page_bytes;
        }
        let pixels = bytes
            .get(payload_start..)
            .ok_or(GearBinError::TruncatedHeader)?
            .to_vec();
        Ok(Self {
            layout_version: GEAR_BIN_LAYOUT_VERSION,
            directions,
            frames_per_direction,
            pages,
            frames,
            pixels,
        })
    }

    /// Bounds-checked direction-major frame lookup.
    pub fn index_of(
        &self,
        direction: u8,
        frame: u16,
    ) -> Result<Option<GearBinFrame>, GearBinError> {
        if direction >= self.directions {
            return Err(GearBinError::DirectionOutOfBounds {
                direction,
                directions: self.directions,
            });
        }
        if frame >= self.frames_per_direction {
            return Err(GearBinError::FrameOutOfBounds {
                frame,
                frames_per_direction: self.frames_per_direction,
            });
        }
        let index =
            usize::from(direction) * usize::from(self.frames_per_direction) + usize::from(frame);
        Ok(self.frames[index])
    }

    /// Palette-index bytes for one page (one byte per pixel; index 0 is the
    /// classic transparent remap slot once palette conversion is applied).
    pub fn page_indices(&self, page: usize) -> Option<&[u8]> {
        let page = self.pages.get(page)?;
        let len = (page.size.width as usize).checked_mul(page.size.height as usize)?;
        self.pixels
            .get(page.payload_offset..page.payload_offset.checked_add(len)?)
    }

    /// Total palette-index payload bytes.
    pub fn pixel_payload_len(&self) -> usize {
        self.pixels.len()
    }
}

/// Parse a `.bin` file as shipped (zlib-deflated).
///
/// The workspace has no approved zlib dependency; compressed gear files
/// return `UnsupportedGearBin` rather than an unchecked or guessed decode. A
/// host may decompress explicitly and call
/// [`GearBinSheet::parse_decompressed`].
pub fn parse_gear_bin_file(
    bytes: &[u8],
    _limits: GearBinLimits,
) -> Result<GearBinSheet, ClassicAssetError> {
    if looks_like_zlib(bytes) {
        return Err(ClassicAssetError::UnsupportedGearBin {
            reason: "gear .bin files are zlib-deflated; no zlib dependency is approved in this crate; decompress at the host boundary and call GearBinSheet::parse_decompressed".to_string(),
        });
    }
    Err(ClassicAssetError::UnsupportedGearBin {
        reason:
            "gear .bin is expected to be zlib-deflated and is not a decompressed layout payload"
                .to_string(),
    })
}

/// Gear layer composition is not implemented; calling this fails explicitly
/// so presentation cannot silently fall back to an unadorned hero.
pub fn compose_gear_frame_rgba8(
    sheet: &GearBinSheet,
    frame: &GearBinFrame,
    _palette_rgb: &[[u8; 3]; 256],
) -> Result<crate::png_decode::RgbaImage, ClassicAssetError> {
    let _ = (sheet, frame);
    Err(ClassicAssetError::UnsupportedGearBin {
        reason: "gear composition (palette remap/color transforms, COF order layer packing, loadout resolution and tinting) is not implemented".to_string(),
    })
}

fn looks_like_zlib(bytes: &[u8]) -> bool {
    // zlib stream header: CMF lower nibble 8 (deflate), CMF/FLG checksum
    // divisible by 31.
    let Some([cmf, flg]) = bytes.get(0..2) else {
        return false;
    };
    (cmf & 0x0f) == 8 && ((u16::from(*cmf) * 256 + u16::from(*flg)) % 31) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture_sheet() -> Vec<u8> {
        // directions=1, framesPerDirection=2, pages=1 (4x3), 2 records of 13
        // bytes, payload 12 palette indices.
        let mut out = vec![1, 2, 0, 1];
        out.extend_from_slice(&4u16.to_le_bytes());
        out.extend_from_slice(&3u16.to_le_bytes());
        // frame 0: page 0, source 1x2+1,1, offset (-2, 5)
        out.push(0);
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&2u16.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&(-2i16).to_le_bytes());
        out.extend_from_slice(&5i16.to_le_bytes());
        // frame 1: empty sentinel (width 0)
        out.extend_from_slice(&[0u8; 13]);
        out.extend((0u8..12).collect::<Vec<_>>());
        out
    }

    #[test]
    fn parses_decompressed_header_pages_records_and_payload() {
        let sheet =
            GearBinSheet::parse_decompressed(&fixture_sheet(), GearBinLimits::default()).unwrap();
        assert_eq!(sheet.layout_version, GEAR_BIN_LAYOUT_VERSION);
        assert_eq!(sheet.directions, 1);
        assert_eq!(sheet.frames_per_direction, 2);
        assert_eq!(sheet.pages.len(), 1);
        assert_eq!(sheet.pages[0].size, PixelSize::new(4, 3));
        let first = sheet.index_of(0, 0).unwrap().unwrap();
        assert_eq!(first.page, 0);
        assert_eq!(first.source, URect::new(1, 1, 2, 1));
        assert_eq!((first.offset_x, first.offset_y), (-2, 5));
        assert_eq!(sheet.index_of(0, 1).unwrap(), None);
        assert_eq!(
            sheet.page_indices(0).unwrap(),
            &(0u8..12).collect::<Vec<_>>()
        );
        assert_eq!(sheet.pixel_payload_len(), 12);
        assert!(matches!(
            sheet.index_of(1, 0),
            Err(GearBinError::DirectionOutOfBounds { .. })
        ));
        assert!(matches!(
            sheet.index_of(0, 2),
            Err(GearBinError::FrameOutOfBounds { .. })
        ));
    }

    #[test]
    fn rejects_truncated_and_out_of_bounds_layouts_without_panicking() {
        let valid = fixture_sheet();
        for len in 0..valid.len() {
            let prefix = &valid[..len];
            // Any truncation must be a typed error, never a panic.
            let _ = GearBinSheet::parse_decompressed(prefix, GearBinLimits::default());
        }
        assert!(matches!(
            GearBinSheet::parse_decompressed(&valid[..3], GearBinLimits::default()),
            Err(ClassicAssetError::GearBin(GearBinError::TruncatedHeader))
        ));

        let mut short = valid.clone();
        short.truncate(valid.len() - 1);
        assert!(matches!(
            GearBinSheet::parse_decompressed(&short, GearBinLimits::default()),
            Err(ClassicAssetError::GearBin(
                GearBinError::PayloadSizeMismatch { .. }
            ))
        ));

        let mut bad_page = valid.clone();
        // first record starts at offset 8; set page byte to 3
        bad_page[8] = 3;
        assert!(matches!(
            GearBinSheet::parse_decompressed(&bad_page, GearBinLimits::default()),
            Err(ClassicAssetError::GearBin(
                GearBinError::PageOutOfBounds { .. }
            ))
        ));

        let mut bad_rect = valid.clone();
        // first record width u16 at offset 8+5
        bad_rect[8 + 5] = 4; // x=1 + width=4 > page width 4
        assert!(matches!(
            GearBinSheet::parse_decompressed(&bad_rect, GearBinLimits::default()),
            Err(ClassicAssetError::GearBin(
                GearBinError::SourceOutOfBounds { .. }
            ))
        ));

        let mut zero_page = valid.clone();
        zero_page[4] = 0;
        assert!(matches!(
            GearBinSheet::parse_decompressed(&zero_page, GearBinLimits::default()),
            Err(ClassicAssetError::GearBin(
                GearBinError::ZeroPageSize { .. }
            ))
        ));
    }

    #[test]
    fn compressed_gear_bin_and_composition_fail_as_unsupported_gear_bin() {
        // zlib header for a deflate stream (0x78 0x9c).
        let fake_zlib = [0x78u8, 0x9c, 0x00, 0x00];
        assert!(matches!(
            parse_gear_bin_file(&fake_zlib, GearBinLimits::default()),
            Err(ClassicAssetError::UnsupportedGearBin { .. })
        ));
        let sheet =
            GearBinSheet::parse_decompressed(&fixture_sheet(), GearBinLimits::default()).unwrap();
        let frame = sheet.index_of(0, 0).unwrap().unwrap();
        let palette = [[0u8; 3]; 256];
        assert!(matches!(
            compose_gear_frame_rgba8(&sheet, &frame, &palette),
            Err(ClassicAssetError::UnsupportedGearBin { .. })
        ));
    }
}
