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
//! (no unchecked slicing) and exposes exact page-index payloads. Shipped
//! zlib-compressed `.bin` files are decompressed in-process through the
//! workspace `flate2` dependency with hard input and decompressed-size caps,
//! then parsed through the same [`GearBinSheet::parse_decompressed`] path;
//! hosts may also submit already-decompressed bytes directly.
//!
//! Single-layer palette expansion is implemented by
//! [`compose_gear_frame_rgba8`]. Full loadout resolution, tint/color-map
//! remapping, COF `order` layer composition and tight union composition live
//! in [`crate::gear_compose`]. Unsupported full features (affix/set colors,
//! the full shadow rendering pass, any layer `blend` presence, Items-metadata
//! aliases and generic two-handed compatibility) return typed
//! `UnsupportedGearBin`/`UnsupportedBlend` rather than silently rendering an
//! unadorned hero.
//!
//! # Limit and memory semantics
//!
//! All `GearBinLimits` fields bound *logical* lengths, record counts and pixel
//! counts checked before the corresponding parse/allocation step. They are not
//! an exact process-RSS or allocator-capacity guarantee: `Vec` and
//! `Read::read_to_end` may grow capacity geometrically beyond the final
//! logical length (and allocators add overhead), so temporary allocated bytes
//! can exceed a cap even though the retained output length cannot. Decompression
//! uses `take(max_bytes + 1)` so the decoded length is capped; the byte input
//! is already in memory and bounded by `max_compressed_bytes`.

use std::io::Read;

use flate2::bufread::ZlibDecoder;

use crate::error::{ClassicAssetError, GearBinError};
use crate::geometry::{PixelSize, URect};
use crate::png_decode::RgbaImage;

/// Layout version implemented for decompressed gear `.bin` payloads.
///
/// The shipped format has no in-band version field; this constant documents
/// the evidenced layout and is carried on every parsed sheet so a future
/// format change requires an explicit migration rather than guessing.
pub const GEAR_BIN_LAYOUT_VERSION: u32 = 1;

/// Fixed size of one gear frame record.
pub const GEAR_BIN_RECORD_BYTES: usize = 13;

/// Bounds applied while decompressing and parsing a gear sheet.
///
/// `max_bytes` is the decompressed payload cap, `max_compressed_bytes` is the
/// zlib input cap, `max_records` caps the direction-major frame table,
/// `max_pixels` caps the total palette-index payload across all pages, and
/// `max_rect_pixels` caps one frame source rectangle (`width * height`).
///
/// These are logical-length/count caps checked before corresponding
/// allocations, not an exact allocator-capacity or process-RSS promise: `Vec`
/// growth (for example `read_to_end`) can temporarily allocate capacity above
/// the final length, and allocator overhead is outside these values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GearBinLimits {
    pub max_bytes: usize,
    pub max_compressed_bytes: usize,
    pub max_records: usize,
    pub max_pixels: u64,
    pub max_rect_pixels: u64,
}

impl Default for GearBinLimits {
    fn default() -> Self {
        Self {
            max_bytes: 64 * 1024 * 1024,
            max_compressed_bytes: 4 * 1024 * 1024,
            max_records: 1_000_000,
            max_pixels: 64 * 1024 * 1024,
            max_rect_pixels: 4 * 1024 * 1024,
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
    ///
    /// The input byte length is capped by `limits.max_bytes` before parsing.
    /// Page pixel totals, record counts, per-record source rectangles and
    /// payload sizes are checked with typed errors before the payload copy and
    /// frame-table allocation; the retained payload length equals the declared
    /// page pixel total and is at most `limits.max_pixels`. Vec capacity may
    /// exceed the logical length per the module limit/memory notes.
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
            let page_end = cursor
                .checked_add(4)
                .ok_or(GearBinError::TooManyRecords { count: usize::MAX })?;
            let raw = bytes
                .get(cursor..page_end)
                .ok_or(GearBinError::TruncatedPages { page: page_index })?;
            cursor = page_end;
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
            let record_offset = index
                .checked_mul(GEAR_BIN_RECORD_BYTES)
                .and_then(|offset| cursor.checked_add(offset))
                .ok_or(GearBinError::TooManyRecords {
                    count: record_count,
                })?;
            let record_end = record_offset.checked_add(GEAR_BIN_RECORD_BYTES).ok_or(
                GearBinError::TooManyRecords {
                    count: record_count,
                },
            )?;
            let record = bytes
                .get(record_offset..record_end)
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
            let rect_pixels = u64::from(width) * u64::from(height);
            if rect_pixels > limits.max_rect_pixels {
                return Err(GearBinError::FramePixelLimit {
                    index,
                    width: u32::from(width),
                    height: u32::from(height),
                    limit: limits.max_rect_pixels,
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
            let page_bytes = usize::try_from(page.size.width)
                .ok()
                .and_then(|width| {
                    usize::try_from(page.size.height)
                        .ok()
                        .and_then(|height| width.checked_mul(height))
                })
                .ok_or(GearBinError::TooManyPixels {
                    limit: limits.max_pixels,
                    actual: total_pixels,
                })?;
            payload_offset =
                payload_offset
                    .checked_add(page_bytes)
                    .ok_or(GearBinError::TooManyPixels {
                        limit: limits.max_pixels,
                        actual: total_pixels,
                    })?;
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
    ///
    /// `frames` is a public vector and may have been mutated out of sync with
    /// the header fields. This checks the table length and uses `get` so an
    /// inconsistent sheet returns typed [`GearBinError::InvalidFrameTable`]
    /// instead of panicking.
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
        let expected = usize::from(self.directions)
            .checked_mul(usize::from(self.frames_per_direction))
            .ok_or(GearBinError::TooManyRecords { count: usize::MAX })?;
        if self.frames.len() != expected {
            return Err(GearBinError::InvalidFrameTable {
                expected,
                actual: self.frames.len(),
            });
        }
        let index = usize::from(direction)
            .checked_mul(usize::from(self.frames_per_direction))
            .and_then(|base| base.checked_add(usize::from(frame)))
            .ok_or(GearBinError::TooManyRecords { count: usize::MAX })?;
        self.frames
            .get(index)
            .copied()
            .ok_or(GearBinError::InvalidFrameTable {
                expected,
                actual: self.frames.len(),
            })
    }

    /// Palette-index bytes for one page (one byte per pixel; index 0 is the
    /// classic transparent remap slot once palette conversion is applied).
    pub fn page_indices(&self, page: usize) -> Option<&[u8]> {
        let page = self.pages.get(page)?;
        let len = usize::try_from(page.size.width)
            .ok()?
            .checked_mul(usize::try_from(page.size.height).ok()?)?;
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
/// The compressed input length is capped by `limits.max_compressed_bytes`
/// before constructing the decoder, decompressed only up to
/// `limits.max_bytes` (plus one byte to detect overflow), checked for a
/// complete zlib stream with no trailing compressed bytes, and then passed
/// through [`GearBinSheet::parse_decompressed`]. Decompression failures are
/// typed [`GearBinError::Decompress`] errors; logical-size limits produce
/// `LimitExceeded`. Per the module notes, logical length caps do not bound
/// allocator capacity/RSS exactly.
pub fn parse_gear_bin_file(
    bytes: &[u8],
    limits: GearBinLimits,
) -> Result<GearBinSheet, ClassicAssetError> {
    if bytes.len() > limits.max_compressed_bytes {
        return Err(ClassicAssetError::LimitExceeded {
            subject: "gear bin compressed payload".to_string(),
            limit: limits.max_compressed_bytes as u64,
            actual: bytes.len() as u64,
        });
    }
    let decompressed = decompress_gear_bin_zlib(bytes, &limits)?;
    GearBinSheet::parse_decompressed(&decompressed, limits)
}

/// Bounded zlib decompression for a gear `.bin` payload using `flate2`.
///
/// The decoder is driven through a bounded `take(max_bytes + 1)` read so the
/// returned decompressed length cannot exceed `limits.max_bytes`; output is
/// rejected with `LimitExceeded` when the cap is exceeded. `read_to_end` grows
/// its `Vec` geometrically, so the logical length cap does not guarantee
/// capacity or process bytes at or below the cap. Trailing compressed bytes
/// after the first complete zlib member are rejected rather than ignored.
pub fn decompress_gear_bin_zlib(
    bytes: &[u8],
    limits: &GearBinLimits,
) -> Result<Vec<u8>, ClassicAssetError> {
    if bytes.len() > limits.max_compressed_bytes {
        return Err(ClassicAssetError::LimitExceeded {
            subject: "gear bin compressed payload".to_string(),
            limit: limits.max_compressed_bytes as u64,
            actual: bytes.len() as u64,
        });
    }
    let mut decoder = ZlibDecoder::new(bytes);
    let max_bytes = u64::try_from(limits.max_bytes).unwrap_or(u64::MAX);
    let mut out = Vec::new();
    {
        let mut bounded = (&mut decoder).take(max_bytes.saturating_add(1));
        bounded
            .read_to_end(&mut out)
            .map_err(|error| GearBinError::Decompress {
                reason: error.to_string(),
            })?;
    }
    if out.len() > limits.max_bytes {
        return Err(ClassicAssetError::LimitExceeded {
            subject: "gear bin decompressed payload".to_string(),
            limit: limits.max_bytes as u64,
            actual: out.len() as u64,
        });
    }
    let remaining = decoder.into_inner();
    if !remaining.is_empty() {
        return Err(GearBinError::TrailingCompressedBytes {
            count: remaining.len(),
        }
        .into());
    }
    Ok(out)
}

/// Expand one validated single-layer gear frame into a tight RGBA8 buffer.
///
/// The returned image has the frame source rectangle's dimensions (anchored at
/// `frame.offset_x`/`frame.offset_y` by the caller); palette index `0` is
/// transparent, other indices map directly to `palette_rgb` with alpha 255.
/// Color-map/tint transforms, multi-layer COF `order` overdraw and union
/// bounds are handled by [`crate::gear_compose`]. Invalid page indices,
/// rectangles or payload bounds fail with a typed error before allocation.
pub fn compose_gear_frame_rgba8(
    sheet: &GearBinSheet,
    frame: &GearBinFrame,
    palette_rgb: &[[u8; 3]; 256],
) -> Result<RgbaImage, ClassicAssetError> {
    let width = frame.source.width;
    let height = frame.source.height;
    if width == 0 || height == 0 {
        return Err(crate::error::GearComposeError::InvalidFrame {
            reason: "frame source rectangle has zero width or height".to_string(),
        }
        .into());
    }
    let page = sheet.pages.get(usize::from(frame.page)).ok_or_else(|| {
        crate::error::GearComposeError::InvalidFrame {
            reason: format!("page {} is out of bounds", frame.page),
        }
    })?;
    if !frame.source.is_within(page.size) {
        return Err(crate::error::GearComposeError::InvalidFrame {
            reason: format!(
                "source {}x{}+{},{} leaves page {}x{}",
                width, height, frame.source.x, frame.source.y, page.size.width, page.size.height
            ),
        }
        .into());
    }
    let limits = crate::gear_compose::GearComposeLimits::default();
    let output_pixels = u64::from(width)
        .checked_mul(u64::from(height))
        .ok_or_else(|| ClassicAssetError::LimitExceeded {
            subject: "single-layer output pixels".to_string(),
            limit: limits.max_canvas_pixels,
            actual: u64::MAX,
        })?;
    if output_pixels > limits.max_canvas_pixels {
        return Err(ClassicAssetError::LimitExceeded {
            subject: "single-layer gear frame pixels".to_string(),
            limit: limits.max_canvas_pixels,
            actual: output_pixels,
        });
    }
    let output_bytes =
        output_pixels
            .checked_mul(4)
            .ok_or_else(|| ClassicAssetError::LimitExceeded {
                subject: "single-layer output bytes".to_string(),
                limit: limits.max_output_bytes,
                actual: u64::MAX,
            })?;
    if output_bytes > limits.max_output_bytes {
        return Err(ClassicAssetError::LimitExceeded {
            subject: "single-layer gear RGBA bytes".to_string(),
            limit: limits.max_output_bytes,
            actual: output_bytes,
        });
    }
    let indices = sheet.page_indices(usize::from(frame.page)).ok_or_else(|| {
        crate::error::GearComposeError::InvalidFrame {
            reason: "page palette-index payload is out of bounds".to_string(),
        }
    })?;
    let page_width = usize::try_from(page.size.width).map_err(|_| {
        crate::error::GearComposeError::InvalidFrame {
            reason: "page width does not fit usize".to_string(),
        }
    })?;
    let out_pixels = usize::try_from(output_pixels).map_err(|_| {
        crate::error::GearComposeError::InvalidFrame {
            reason: "output pixel count does not fit usize".to_string(),
        }
    })?;
    let mut pixels = vec![0u8; out_pixels.saturating_mul(4)];
    let source_x = usize::try_from(frame.source.x).map_err(|_| {
        crate::error::GearComposeError::InvalidFrame {
            reason: "source x does not fit usize".to_string(),
        }
    })?;
    let source_y = usize::try_from(frame.source.y).map_err(|_| {
        crate::error::GearComposeError::InvalidFrame {
            reason: "source y does not fit usize".to_string(),
        }
    })?;
    let frame_width =
        usize::try_from(width).map_err(|_| crate::error::GearComposeError::InvalidFrame {
            reason: "frame width does not fit usize".to_string(),
        })?;
    let frame_height =
        usize::try_from(height).map_err(|_| crate::error::GearComposeError::InvalidFrame {
            reason: "frame height does not fit usize".to_string(),
        })?;
    for sy in 0..frame_height {
        for sx in 0..frame_width {
            let source_index = (source_y + sy)
                .checked_mul(page_width)
                .and_then(|row| row.checked_add(source_x + sx))
                .ok_or_else(|| crate::error::GearComposeError::InvalidFrame {
                    reason: "source pixel index overflows".to_string(),
                })?;
            let palette_index = *indices.get(source_index).ok_or_else(|| {
                crate::error::GearComposeError::InvalidFrame {
                    reason: "source pixel index leaves page payload".to_string(),
                }
            })?;
            if palette_index == 0 {
                continue;
            }
            let rgb = palette_rgb[usize::from(palette_index)];
            let out_index = (sy * frame_width + sx) * 4;
            pixels[out_index] = rgb[0];
            pixels[out_index + 1] = rgb[1];
            pixels[out_index + 2] = rgb[2];
            pixels[out_index + 3] = 255;
        }
    }
    Ok(RgbaImage::from_rgba8(width, height, pixels))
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
    fn index_of_reports_mutated_inconsistent_frames_table_instead_of_panicking() {
        let mut sheet =
            GearBinSheet::parse_decompressed(&fixture_sheet(), GearBinLimits::default()).unwrap();
        sheet.frames.clear();
        assert!(matches!(
            sheet.index_of(0, 0),
            Err(GearBinError::InvalidFrameTable {
                expected: 2,
                actual: 0
            })
        ));
        sheet.frames.push(None);
        assert!(matches!(
            sheet.index_of(0, 1),
            Err(GearBinError::InvalidFrameTable {
                expected: 2,
                actual: 1
            })
        ));
        let mut sheet =
            GearBinSheet::parse_decompressed(&fixture_sheet(), GearBinLimits::default()).unwrap();
        sheet.frames.push(None);
        assert!(matches!(
            sheet.index_of(0, 0),
            Err(GearBinError::InvalidFrameTable {
                expected: 2,
                actual: 3
            })
        ));
    }

    #[test]
    fn record_pixel_page_and_count_limits_are_enforced_with_typed_errors() {
        let valid = fixture_sheet();
        let max_rect = GearBinLimits {
            max_rect_pixels: 1,
            ..GearBinLimits::default()
        };
        assert!(matches!(
            GearBinSheet::parse_decompressed(&valid, max_rect),
            Err(ClassicAssetError::GearBin(GearBinError::FramePixelLimit {
                index: 0,
                width: 2,
                height: 1,
                limit: 1
            }))
        ));
        let max_records = GearBinLimits {
            max_records: 1,
            ..GearBinLimits::default()
        };
        assert!(matches!(
            GearBinSheet::parse_decompressed(&valid, max_records),
            Err(ClassicAssetError::GearBin(GearBinError::TooManyRecords {
                count: 2
            }))
        ));
        let max_pixels = GearBinLimits {
            max_pixels: 11,
            ..GearBinLimits::default()
        };
        assert!(matches!(
            GearBinSheet::parse_decompressed(&valid, max_pixels),
            Err(ClassicAssetError::GearBin(GearBinError::TooManyPixels {
                limit: 11,
                actual: 12
            }))
        ));
        let max_bytes = GearBinLimits {
            max_bytes: valid.len() - 1,
            ..GearBinLimits::default()
        };
        assert!(matches!(
            GearBinSheet::parse_decompressed(&valid, max_bytes),
            Err(ClassicAssetError::LimitExceeded { .. })
        ));
        // Page pixel product overflow is rejected before allocation.
        let mut huge_pages = vec![1u8, 1, 0, 1];
        huge_pages.extend_from_slice(&u16::MAX.to_le_bytes());
        huge_pages.extend_from_slice(&u16::MAX.to_le_bytes());
        let max_pixels_zero = GearBinLimits {
            max_pixels: 0,
            ..GearBinLimits::default()
        };
        assert!(matches!(
            GearBinSheet::parse_decompressed(&huge_pages, max_pixels_zero),
            Err(ClassicAssetError::GearBin(
                GearBinError::TooManyPixels { .. }
            ))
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
    fn compressed_gear_bin_decompresses_through_bounded_flate2_and_composes() {
        use flate2::Compression;
        use flate2::write::ZlibEncoder;
        use std::io::Write;

        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(&fixture_sheet()).unwrap();
        let compressed = encoder.finish().unwrap();
        let from_compressed = parse_gear_bin_file(&compressed, GearBinLimits::default()).unwrap();
        let direct =
            GearBinSheet::parse_decompressed(&fixture_sheet(), GearBinLimits::default()).unwrap();
        assert_eq!(from_compressed, direct);

        // Malformed zlib stream fails with a typed decompression error.
        let fake_zlib = [0x78u8, 0x9c, 0x00, 0x00];
        assert!(matches!(
            parse_gear_bin_file(&fake_zlib, GearBinLimits::default()),
            Err(ClassicAssetError::GearBin(GearBinError::Decompress { .. }))
        ));

        // Trailing bytes after a complete zlib member are rejected.
        let mut trailing = compressed.clone();
        trailing.extend_from_slice(b"junk");
        assert!(matches!(
            parse_gear_bin_file(&trailing, GearBinLimits::default()),
            Err(ClassicAssetError::GearBin(
                GearBinError::TrailingCompressedBytes { .. }
            ))
        ));

        // Input cap is enforced before any decompression allocation.
        let tiny_compressed = GearBinLimits {
            max_compressed_bytes: compressed.len() - 1,
            ..GearBinLimits::default()
        };
        assert!(matches!(
            parse_gear_bin_file(&compressed, tiny_compressed),
            Err(ClassicAssetError::LimitExceeded { .. })
        ));

        // Decompressed cap stops a stream that expands past the limit.
        let tiny_output = GearBinLimits {
            max_bytes: fixture_sheet().len() - 1,
            ..GearBinLimits::default()
        };
        assert!(matches!(
            parse_gear_bin_file(&compressed, tiny_output),
            Err(ClassicAssetError::LimitExceeded { .. })
        ));

        let sheet = direct;
        let frame = sheet.index_of(0, 0).unwrap().unwrap();
        let mut palette = [[0u8; 3]; 256];
        palette[5] = [11, 22, 33];
        palette[6] = [44, 55, 66];
        let image = compose_gear_frame_rgba8(&sheet, &frame, &palette).unwrap();
        assert_eq!(image.size(), PixelSize::new(2, 1));
        assert_eq!(image.pixels(), &[11, 22, 33, 255, 44, 55, 66, 255]);
    }
}
