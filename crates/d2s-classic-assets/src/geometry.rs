//! Renderer-independent sheet geometry.
//!
//! Two classic manifest geometries are represented:
//!
//! * [`GridSheet`]: a single page divided into a direction-major grid
//!   (`directions` rows x `framesPerDirection` columns). Each direction/frame
//!   maps to a 2D grid rect relative to the page; `frames_relative` exposes
//!   that rect and `index_of` returns the resolved source reference.
//! * [`PackedSheet`]: one or more pages with a direction-major frame table.
//!   Each manifest record is the extractor's 7-number tuple
//!   `[page, x, y, width, height, trimOffsetX, trimOffsetY]`; the extractor's
//!   empty-frame sentinel `[0,0,0,1,1,0,0]` is represented as
//!   [`PackedFrame::Empty`] rather than as a drawable 1x1 source.
//!
//! All indexing is bounds checked and all arithmetic that could overflow is
//! checked. The renderer receives [`SheetFrame::Drawable`] references with the
//! page index, source rect, trim rect inside the frame box, and the frame box
//! anchor; geometry never loads pixels.

use std::collections::BTreeMap;

use crate::error::GeometryError;
use crate::path::AssetRelPath;

/// Pixel dimensions for a decoded page or expected sheet page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PixelSize {
    pub width: u32,
    pub height: u32,
}

impl PixelSize {
    pub const fn new(width: u32, height: u32) -> Self {
        Self { width, height }
    }

    pub fn area(self) -> Option<u64> {
        u64::from(self.width).checked_mul(u64::from(self.height))
    }

    pub fn rgba_bytes(self) -> Option<u64> {
        self.area()?.checked_mul(4)
    }
}

impl std::fmt::Display for PixelSize {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}x{}", self.width, self.height)
    }
}

/// Unsigned rectangle in page pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct URect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl URect {
    pub const fn new(x: u32, y: u32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub fn right(&self) -> Option<u32> {
        self.x.checked_add(self.width)
    }

    pub fn bottom(&self) -> Option<u32> {
        self.y.checked_add(self.height)
    }

    pub fn is_within(&self, size: PixelSize) -> bool {
        self.width > 0
            && self.height > 0
            && matches!(self.right(), Some(r) if r <= size.width)
            && matches!(self.bottom(), Some(b) if b <= size.height)
    }
}

/// Full, untrimmed frame box and its anchor origin in frame-box pixels.
///
/// Classic sheets place `originX`/`originY` inside the full `frameWidth` x
/// `frameHeight` cell; the renderer anchors at `origin / frame size`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FrameBox {
    pub width: u32,
    pub height: u32,
    pub origin_x: i32,
    pub origin_y: i32,
}

impl FrameBox {
    pub fn new(
        width: u32,
        height: u32,
        origin_x: i32,
        origin_y: i32,
    ) -> Result<Self, GeometryError> {
        let frame_box = Self {
            width,
            height,
            origin_x,
            origin_y,
        };
        frame_box.validate()?;
        Ok(frame_box)
    }

    /// Validate zero dimensions and RGBA-byte representability for this box.
    pub fn validate(&self) -> Result<(), GeometryError> {
        if self.width == 0 {
            return Err(GeometryError::ZeroFrameWidth);
        }
        if self.height == 0 {
            return Err(GeometryError::ZeroFrameHeight);
        }
        self.size()
            .rgba_bytes()
            .ok_or(GeometryError::AreaOverflow)?;
        Ok(())
    }

    pub fn size(&self) -> PixelSize {
        PixelSize::new(self.width, self.height)
    }

    pub fn origin(&self) -> (i32, i32) {
        (self.origin_x, self.origin_y)
    }

    /// Normalized anchor in `[0..]` frame-box space; presentation only.
    pub fn anchor(&self) -> (f32, f32) {
        (
            self.origin_x as f32 / self.width as f32,
            self.origin_y as f32 / self.height as f32,
        )
    }

    pub fn trim_rect(&self, x: u32, y: u32, width: u32, height: u32) -> URect {
        URect::new(x, y, width, height)
    }

    pub fn contains_trim(&self, trim: URect) -> bool {
        trim.is_within(self.size())
    }
}

/// Per-frame event map (`frame index -> event code`), as stored by the
/// extractor's `events` object.
pub type FrameEvents = BTreeMap<u32, u16>;

/// Resolved, bounds-checked source reference for one drawable frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourceRef {
    /// Page index (`0` for single-page grid sheets).
    pub page: u32,
    /// Source rectangle on that page.
    pub source: URect,
    /// Trimmed rectangle inside the full frame box (`orig` in classic sprites).
    pub trim: URect,
    /// Full untrimmed frame box and origin anchor.
    pub frame_box: FrameBox,
}

impl SourceRef {
    pub fn anchor(&self) -> (f32, f32) {
        self.frame_box.anchor()
    }
}

/// Result of a bounds-checked frame lookup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SheetFrame {
    /// Drawable source reference.
    Drawable(SourceRef),
    /// The packed metadata represents an explicitly empty frame.
    Empty,
}

/// Direction-major grid sheet (`file`, `directions` rows, `framesPerDirection`
/// columns, `frameWidth` x `frameHeight` cells).
#[derive(Debug, Clone, PartialEq)]
pub struct GridSheet {
    file: AssetRelPath,
    directions: u32,
    frames_per_direction: u32,
    frame_box: FrameBox,
    fps: Option<f64>,
    events: FrameEvents,
    shadow: Option<AssetRelPath>,
}

impl GridSheet {
    pub fn new(
        file: AssetRelPath,
        directions: u32,
        frames_per_direction: u32,
        frame_box: FrameBox,
        fps: Option<f64>,
        events: FrameEvents,
        shadow: Option<AssetRelPath>,
    ) -> Result<Self, GeometryError> {
        if directions == 0 {
            return Err(GeometryError::ZeroDirections);
        }
        if frames_per_direction == 0 {
            return Err(GeometryError::ZeroFramesPerDirection);
        }
        validate_fps(fps)?;
        validate_events(&events, frames_per_direction)?;
        let sheet = Self {
            file,
            directions,
            frames_per_direction,
            frame_box,
            fps,
            events,
            shadow,
        };
        sheet.checked_frame_count()?;
        // Reject page, edge or RGBA-byte overflow at construction so every
        // successful GridSheet has valid metrics for all frames_relative calls.
        sheet.expected_page_size()?;
        sheet.expected_rgba_bytes()?;
        Ok(sheet)
    }

    fn checked_frame_count(&self) -> Result<(), GeometryError> {
        // FrameBox fields are public; validate even when a literal bypassed
        // FrameBox::new.
        self.frame_box.validate()?;
        // Ensure the direction x frame product is representable up front.
        self.directions
            .checked_mul(self.frames_per_direction)
            .ok_or(GeometryError::FrameCountOverflow)?;
        Ok(())
    }

    pub fn file(&self) -> &AssetRelPath {
        &self.file
    }

    pub fn directions(&self) -> u32 {
        self.directions
    }

    pub fn frames_per_direction(&self) -> u32 {
        self.frames_per_direction
    }

    pub fn frame_box(&self) -> FrameBox {
        self.frame_box
    }

    pub fn fps(&self) -> Option<f64> {
        self.fps
    }

    pub fn events(&self) -> &FrameEvents {
        &self.events
    }

    pub fn shadow(&self) -> Option<&AssetRelPath> {
        self.shadow.as_ref()
    }

    /// Expected page size for this grid sheet.
    pub fn expected_page_size(&self) -> Result<PixelSize, GeometryError> {
        let width = self
            .frame_box
            .width
            .checked_mul(self.frames_per_direction)
            .ok_or(GeometryError::DimensionOverflow)?;
        let height = self
            .frame_box
            .height
            .checked_mul(self.directions)
            .ok_or(GeometryError::DimensionOverflow)?;
        Ok(PixelSize::new(width, height))
    }

    /// Expected RGBA byte total for the grid page (`width * height * 4`).
    pub fn expected_rgba_bytes(&self) -> Result<u64, GeometryError> {
        self.expected_page_size()?
            .rgba_bytes()
            .ok_or(GeometryError::AreaOverflow)
    }

    /// Bounds-checked 2D grid rect relative to the sheet page.
    ///
    /// Direction selects the row (`y = direction * frameHeight`), frame selects
    /// the column (`x = frame * frameWidth`).
    pub fn frames_relative(&self, direction: u32, frame: u32) -> Result<URect, GeometryError> {
        self.check_bounds(direction, frame)?;
        let x = frame
            .checked_mul(self.frame_box.width)
            .ok_or(GeometryError::DimensionOverflow)?;
        let y = direction
            .checked_mul(self.frame_box.height)
            .ok_or(GeometryError::DimensionOverflow)?;
        let rect = URect::new(x, y, self.frame_box.width, self.frame_box.height);
        if rect.right().is_none() || rect.bottom().is_none() {
            return Err(GeometryError::EdgeOverflow);
        }
        Ok(rect)
    }

    /// Bounds-checked decoded source reference for `(direction, frame)`.
    pub fn index_of(&self, direction: u32, frame: u32) -> Result<SheetFrame, GeometryError> {
        let source = self.frames_relative(direction, frame)?;
        Ok(SheetFrame::Drawable(SourceRef {
            page: 0,
            source,
            trim: URect::new(0, 0, self.frame_box.width, self.frame_box.height),
            frame_box: self.frame_box,
        }))
    }

    fn check_bounds(&self, direction: u32, frame: u32) -> Result<(), GeometryError> {
        if direction >= self.directions {
            return Err(GeometryError::DirectionOutOfBounds {
                direction,
                directions: self.directions,
            });
        }
        if frame >= self.frames_per_direction {
            return Err(GeometryError::FrameOutOfBounds {
                frame,
                frames_per_direction: self.frames_per_direction,
            });
        }
        Ok(())
    }
}

/// One entry of a packed sheet's direction-major frame table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackedFrame {
    /// Extractor empty-frame sentinel `[0,0,0,1,1,0,0]`.
    Empty,
    /// Drawable trimmed source; `trim_offset` is the offset of the trimmed
    /// rect inside the full frame box.
    Drawable {
        page: u32,
        source: URect,
        trim_offset: (u32, u32),
    },
}

/// Direction-major packed sheet with one or more pages.
#[derive(Debug, Clone, PartialEq)]
pub struct PackedSheet {
    pages: Vec<AssetRelPath>,
    directions: u32,
    frames_per_direction: u32,
    frame_box: FrameBox,
    frames: Vec<PackedFrame>,
    fps: Option<f64>,
    events: FrameEvents,
}

impl PackedSheet {
    pub fn new(
        pages: Vec<AssetRelPath>,
        directions: u32,
        frames_per_direction: u32,
        frame_box: FrameBox,
        frames: Vec<PackedFrame>,
        fps: Option<f64>,
        events: FrameEvents,
    ) -> Result<Self, GeometryError> {
        if pages.is_empty() {
            return Err(GeometryError::PagesEmpty);
        }
        if directions == 0 {
            return Err(GeometryError::ZeroDirections);
        }
        if frames_per_direction == 0 {
            return Err(GeometryError::ZeroFramesPerDirection);
        }
        frame_box.validate()?;
        validate_fps(fps)?;
        validate_events(&events, frames_per_direction)?;
        let frame_count = directions
            .checked_mul(frames_per_direction)
            .ok_or(GeometryError::FrameCountOverflow)?;
        let expected = frame_count as usize;
        if frames.len() != expected {
            return Err(GeometryError::FrameCountMismatch {
                expected,
                actual: frames.len(),
            });
        }
        for (index, frame) in frames.iter().enumerate() {
            if let PackedFrame::Drawable {
                page,
                source,
                trim_offset,
            } = frame
            {
                if *page as usize >= pages.len() {
                    return Err(GeometryError::PageOutOfBounds {
                        page: *page,
                        pages: pages.len(),
                    });
                }
                if source.width == 0 || source.height == 0 {
                    return Err(GeometryError::InvalidFrameRecord {
                        index,
                        reason: "zero source width or height".to_string(),
                    });
                }
                if source.right().is_none() || source.bottom().is_none() {
                    return Err(GeometryError::EdgeOverflow);
                }
                let trim =
                    frame_box.trim_rect(trim_offset.0, trim_offset.1, source.width, source.height);
                if !frame_box.contains_trim(trim) {
                    return Err(GeometryError::TrimOutOfBounds {
                        frame_index: index,
                        trim,
                        frame_width: frame_box.width,
                        frame_height: frame_box.height,
                    });
                }
            }
        }
        Ok(Self {
            pages,
            directions,
            frames_per_direction,
            frame_box,
            frames,
            fps,
            events,
        })
    }

    pub fn pages(&self) -> &[AssetRelPath] {
        &self.pages
    }

    pub fn directions(&self) -> u32 {
        self.directions
    }

    pub fn frames_per_direction(&self) -> u32 {
        self.frames_per_direction
    }

    pub fn frame_box(&self) -> FrameBox {
        self.frame_box
    }

    pub fn frames(&self) -> &[PackedFrame] {
        &self.frames
    }

    pub fn fps(&self) -> Option<f64> {
        self.fps
    }

    pub fn events(&self) -> &FrameEvents {
        &self.events
    }

    /// Bounds-checked decoded source reference for `(direction, frame)`.
    ///
    /// Frame storage is direction-major:
    /// `index = direction * frames_per_direction + frame`.
    pub fn index_of(&self, direction: u32, frame: u32) -> Result<SheetFrame, GeometryError> {
        if direction >= self.directions {
            return Err(GeometryError::DirectionOutOfBounds {
                direction,
                directions: self.directions,
            });
        }
        if frame >= self.frames_per_direction {
            return Err(GeometryError::FrameOutOfBounds {
                frame,
                frames_per_direction: self.frames_per_direction,
            });
        }
        let index = (direction as usize)
            .checked_mul(self.frames_per_direction as usize)
            .and_then(|base| base.checked_add(frame as usize))
            .ok_or(GeometryError::FrameCountOverflow)?;
        let packed = self.frames.get(index).copied().ok_or({
            GeometryError::InvalidFrameRecord {
                index,
                reason: "frame index is missing from frame table".to_string(),
            }
        })?;
        match packed {
            PackedFrame::Empty => Ok(SheetFrame::Empty),
            PackedFrame::Drawable {
                page,
                source,
                trim_offset,
            } => Ok(SheetFrame::Drawable(SourceRef {
                page,
                source,
                trim: URect::new(trim_offset.0, trim_offset.1, source.width, source.height),
                frame_box: self.frame_box,
            })),
        }
    }

    /// Validate page count, page sizes and every drawable source rect against
    /// actual page dimensions (for example PNG IHDR dimensions).
    pub fn validate_with_page_sizes(&self, page_sizes: &[PixelSize]) -> Result<(), GeometryError> {
        if page_sizes.len() != self.pages.len() {
            return Err(GeometryError::PageCountMismatch {
                expected: self.pages.len(),
                actual: page_sizes.len(),
            });
        }
        for (page, size) in page_sizes.iter().enumerate() {
            if size.width == 0 || size.height == 0 {
                return Err(GeometryError::PageZeroSize { page });
            }
            if size.rgba_bytes().is_none() {
                return Err(GeometryError::AreaOverflow);
            }
        }
        for (frame_index, frame) in self.frames.iter().enumerate() {
            if let PackedFrame::Drawable {
                page,
                source,
                trim_offset: _,
            } = frame
            {
                let size = page_sizes.get(*page as usize).copied().ok_or(
                    GeometryError::PageOutOfBounds {
                        page: *page,
                        pages: page_sizes.len(),
                    },
                )?;
                if !source.is_within(size) {
                    return Err(GeometryError::SourceOutOfBounds {
                        frame_index,
                        page: *page,
                        source: *source,
                        page_size: size,
                    });
                }
            }
        }
        Ok(())
    }

    /// Per-page RGBA area totals (`width * height * 4`) for the declared pages.
    pub fn rgba_area_totals(&self, page_sizes: &[PixelSize]) -> Result<Vec<u64>, GeometryError> {
        self.validate_with_page_sizes(page_sizes)?;
        page_sizes
            .iter()
            .map(|size| size.rgba_bytes().ok_or(GeometryError::AreaOverflow))
            .collect()
    }

    /// Sum of per-page RGBA area totals (matches `monsters.json` byte counts).
    pub fn total_rgba_bytes(&self, page_sizes: &[PixelSize]) -> Result<u64, GeometryError> {
        let mut total = 0u64;
        for bytes in self.rgba_area_totals(page_sizes)? {
            total = total
                .checked_add(bytes)
                .ok_or(GeometryError::AreaOverflow)?;
        }
        Ok(total)
    }

    /// Validate this packed sheet against a separate timing record
    /// (`timings.json`): framesPerDirection, fps and events must match exactly.
    pub fn validate_against_timing(
        &self,
        timing: &crate::manifest::AnimationTiming,
    ) -> Result<(), GeometryError> {
        if self.frames_per_direction != timing.frames_per_direction {
            return Err(GeometryError::TimingFramesPerDirectionMismatch {
                sheet: self.frames_per_direction,
                timing: timing.frames_per_direction,
            });
        }
        if self.fps != Some(timing.fps) {
            return Err(GeometryError::TimingFpsMismatch {
                sheet: self.fps,
                timing: timing.fps,
            });
        }
        if self.events != timing.events {
            return Err(GeometryError::TimingEventsMismatch {
                sheet: self.events.clone(),
                timing: timing.events.clone(),
            });
        }
        Ok(())
    }
}

fn validate_fps(fps: Option<f64>) -> Result<(), GeometryError> {
    if let Some(fps) = fps
        && (!fps.is_finite() || fps <= 0.0)
    {
        return Err(GeometryError::InvalidFps { fps });
    }
    Ok(())
}

fn validate_events(events: &FrameEvents, frames_per_direction: u32) -> Result<(), GeometryError> {
    if events.len() > frames_per_direction as usize {
        return Err(GeometryError::InvalidFrameRecord {
            index: 0,
            reason: "event count exceeds framesPerDirection".to_string(),
        });
    }
    for (&frame, &value) in events {
        if frame >= frames_per_direction {
            return Err(GeometryError::InvalidEventFrame {
                frame,
                frames_per_direction,
            });
        }
        if value == 0 {
            return Err(GeometryError::InvalidEventValue { frame, value });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rel(s: &str) -> AssetRelPath {
        AssetRelPath::parse(s).unwrap()
    }

    fn frame_box() -> FrameBox {
        FrameBox::new(54, 62, 27, 57).unwrap()
    }

    #[test]
    fn grid_sheet_frames_relative_is_2d_rect() {
        let sheet = GridSheet::new(
            rel("sprites/classes/sorceress-STF-NU.png"),
            16,
            8,
            FrameBox::new(88, 91, 44, 84).unwrap(),
            Some(12.5),
            FrameEvents::new(),
            None,
        )
        .unwrap();
        assert_eq!(
            sheet.frames_relative(0, 0).unwrap(),
            URect::new(0, 0, 88, 91)
        );
        assert_eq!(
            sheet.frames_relative(3, 2).unwrap(),
            URect::new(176, 273, 88, 91)
        );
        assert_eq!(
            sheet.expected_page_size().unwrap(),
            PixelSize::new(704, 1456)
        );
        let lookup = sheet.index_of(4, 7).unwrap();
        match lookup {
            SheetFrame::Drawable(source) => {
                assert_eq!(source.page, 0);
                assert_eq!(source.source, URect::new(616, 364, 88, 91));
                assert_eq!(source.trim, URect::new(0, 0, 88, 91));
                assert_eq!(source.frame_box.origin(), (44, 84));
            }
            SheetFrame::Empty => panic!("grid frame cannot be empty"),
        }
    }

    #[test]
    fn grid_index_bounds_errors() {
        let sheet = GridSheet::new(
            rel("sprites/units/fallen-WL.png"),
            8,
            10,
            frame_box(),
            None,
            FrameEvents::new(),
            None,
        )
        .unwrap();
        assert_eq!(
            sheet.index_of(8, 0).unwrap_err(),
            GeometryError::DirectionOutOfBounds {
                direction: 8,
                directions: 8
            }
        );
        assert_eq!(
            sheet.index_of(0, 10).unwrap_err(),
            GeometryError::FrameOutOfBounds {
                frame: 10,
                frames_per_direction: 10
            }
        );
    }

    #[test]
    fn packed_sheet_index_of_uses_direction_major_order_and_trim() {
        let pages = vec![
            rel("sprites/monsters/a.png"),
            rel("sprites/monsters/a-1.png"),
        ];
        let mut frames = vec![PackedFrame::Empty; 8 * 2];
        frames[0] = PackedFrame::Drawable {
            page: 0,
            source: URect::new(1, 1, 31, 58),
            trim_offset: (7, 4),
        };
        // direction 3, frame 1
        frames[3 * 2 + 1] = PackedFrame::Drawable {
            page: 1,
            source: URect::new(10, 20, 11, 12),
            trim_offset: (2, 3),
        };
        let sheet = PackedSheet::new(
            pages,
            8,
            2,
            frame_box(),
            frames,
            Some(25.0),
            FrameEvents::new(),
        )
        .unwrap();

        match sheet.index_of(0, 0).unwrap() {
            SheetFrame::Drawable(source) => {
                assert_eq!(source.page, 0);
                assert_eq!(source.source, URect::new(1, 1, 31, 58));
                assert_eq!(source.trim, URect::new(7, 4, 31, 58));
                assert_eq!(source.frame_box, frame_box());
                assert_eq!(source.anchor(), (27.0 / 54.0, 57.0 / 62.0));
            }
            SheetFrame::Empty => panic!("expected drawable"),
        }
        assert_eq!(sheet.index_of(0, 1).unwrap(), SheetFrame::Empty);
        match sheet.index_of(3, 1).unwrap() {
            SheetFrame::Drawable(source) => {
                assert_eq!(source.page, 1);
                assert_eq!(source.source, URect::new(10, 20, 11, 12));
                assert_eq!(source.trim, URect::new(2, 3, 11, 12));
            }
            SheetFrame::Empty => panic!("expected drawable"),
        }
        assert!(matches!(
            sheet.index_of(8, 0),
            Err(GeometryError::DirectionOutOfBounds { .. })
        ));
        assert!(matches!(
            sheet.index_of(0, 2),
            Err(GeometryError::FrameOutOfBounds { .. })
        ));
    }

    #[test]
    fn packed_validation_checks_page_dims_and_rect_bounds() {
        let pages = vec![rel("sprites/monsters/a.png")];
        let frames = vec![
            PackedFrame::Drawable {
                page: 0,
                source: URect::new(335, 244, 31, 58),
                trim_offset: (7, 4),
            },
            PackedFrame::Empty,
        ];
        let sheet = PackedSheet::new(
            pages,
            1,
            2,
            frame_box(),
            frames,
            Some(25.0),
            FrameEvents::new(),
        )
        .unwrap();
        assert_eq!(
            sheet.validate_with_page_sizes(&[PixelSize::new(610, 645)]),
            Ok(())
        );
        assert_eq!(
            sheet.rgba_area_totals(&[PixelSize::new(610, 645)]).unwrap(),
            vec![1_573_800]
        );
        assert_eq!(
            sheet.validate_with_page_sizes(&[PixelSize::new(340, 645)]),
            Err(GeometryError::SourceOutOfBounds {
                frame_index: 0,
                page: 0,
                source: URect::new(335, 244, 31, 58),
                page_size: PixelSize::new(340, 645),
            })
        );
        assert_eq!(
            sheet.validate_with_page_sizes(&[PixelSize::new(610, 645), PixelSize::new(1, 1)]),
            Err(GeometryError::PageCountMismatch {
                expected: 1,
                actual: 2
            })
        );
    }

    #[test]
    fn packed_rejects_trim_outside_frame_box_and_frame_count_mismatch() {
        let page = vec![rel("sprites/monsters/a.png")];
        let mut frames = vec![PackedFrame::Empty; 4];
        frames[0] = PackedFrame::Drawable {
            page: 0,
            source: URect::new(0, 0, 50, 10),
            trim_offset: (7, 0),
        };
        assert_eq!(
            PackedSheet::new(
                page.clone(),
                2,
                2,
                frame_box(),
                frames,
                None,
                FrameEvents::new()
            )
            .unwrap_err(),
            GeometryError::TrimOutOfBounds {
                frame_index: 0,
                trim: URect::new(7, 0, 50, 10),
                frame_width: 54,
                frame_height: 62,
            }
        );
        let short = vec![PackedFrame::Empty; 3];
        assert_eq!(
            PackedSheet::new(page, 2, 2, frame_box(), short, None, FrameEvents::new()).unwrap_err(),
            GeometryError::FrameCountMismatch {
                expected: 4,
                actual: 3,
            }
        );
    }

    #[test]
    fn events_and_fps_are_validated() {
        let mut events = FrameEvents::new();
        events.insert(10, 1);
        assert_eq!(
            GridSheet::new(rel("a/b.png"), 8, 10, frame_box(), None, events, None).unwrap_err(),
            GeometryError::InvalidEventFrame {
                frame: 10,
                frames_per_direction: 10
            }
        );
        let mut events = FrameEvents::new();
        events.insert(7, 0);
        assert_eq!(
            GridSheet::new(rel("a/b.png"), 8, 10, frame_box(), None, events, None).unwrap_err(),
            GeometryError::InvalidEventValue { frame: 7, value: 0 }
        );
        assert_eq!(
            GridSheet::new(
                rel("a/b.png"),
                8,
                10,
                frame_box(),
                Some(0.0),
                FrameEvents::new(),
                None
            )
            .unwrap_err(),
            GeometryError::InvalidFps { fps: 0.0 }
        );
    }
    #[test]
    fn max_u32_dimensions_return_typed_overflow_instead_of_invalid_rects() {
        assert!(matches!(
            FrameBox::new(u32::MAX, u32::MAX, 0, 0),
            Err(GeometryError::AreaOverflow)
        ));

        // Literal field construction bypasses FrameBox::new; GridSheet::new
        // must still validate the box, page dimensions and RGBA byte totals.
        let huge_box = FrameBox {
            width: u32::MAX,
            height: u32::MAX,
            origin_x: 0,
            origin_y: 0,
        };
        assert!(matches!(
            GridSheet::new(
                rel("a/b.png"),
                1,
                1,
                huge_box,
                None,
                FrameEvents::new(),
                None
            ),
            Err(GeometryError::AreaOverflow)
        ));

        let wide_box = FrameBox {
            width: u32::MAX,
            height: 1,
            origin_x: 0,
            origin_y: 0,
        };
        assert!(matches!(
            GridSheet::new(
                rel("a/b.png"),
                1,
                2,
                wide_box,
                None,
                FrameEvents::new(),
                None
            ),
            Err(GeometryError::DimensionOverflow)
        ));

        let tall_box = FrameBox {
            width: 1,
            height: u32::MAX,
            origin_x: 0,
            origin_y: 0,
        };
        assert!(matches!(
            GridSheet::new(
                rel("a/b.png"),
                2,
                1,
                tall_box,
                None,
                FrameEvents::new(),
                None
            ),
            Err(GeometryError::DimensionOverflow)
        ));

        // Non-overflowing max-width page: rect edge is exactly representable.
        let max_width = GridSheet::new(
            rel("a/b.png"),
            1,
            1,
            wide_box,
            None,
            FrameEvents::new(),
            None,
        )
        .unwrap();
        let rect = max_width.frames_relative(0, 0).unwrap();
        assert_eq!(rect, URect::new(0, 0, u32::MAX, 1));
        assert_eq!(rect.right(), Some(u32::MAX));
        assert_eq!(rect.bottom(), Some(1));
        assert_eq!(
            max_width.expected_rgba_bytes().unwrap(),
            u64::from(u32::MAX) * 4
        );
        assert_eq!(
            max_width.expected_page_size().unwrap(),
            PixelSize::new(u32::MAX, 1)
        );

        // URect edge overflow never yields an apparently valid rect.
        let edge = URect::new(u32::MAX, 0, 2, 1);
        assert_eq!(edge.right(), None);
        assert!(!edge.is_within(PixelSize::new(u32::MAX, u32::MAX)));
        let edge_bottom = URect::new(0, u32::MAX, 1, 2);
        assert_eq!(edge_bottom.bottom(), None);
        assert!(!edge_bottom.is_within(PixelSize::new(u32::MAX, u32::MAX)));

        // Packed constructor rejects source edge overflow and frame-count
        // overflow identically.
        assert!(matches!(
            PackedSheet::new(
                vec![rel("a/b.png")],
                1,
                1,
                frame_box(),
                vec![PackedFrame::Drawable {
                    page: 0,
                    source: URect::new(u32::MAX, 0, 2, 1),
                    trim_offset: (0, 0),
                }],
                None,
                FrameEvents::new()
            ),
            Err(GeometryError::EdgeOverflow)
        ));
        assert!(matches!(
            PackedSheet::new(
                vec![rel("a/b.png")],
                u32::MAX,
                2,
                frame_box(),
                vec![],
                None,
                FrameEvents::new()
            ),
            Err(GeometryError::FrameCountOverflow)
        ));

        let packed_ok = PackedSheet::new(
            vec![rel("a/b.png")],
            1,
            1,
            frame_box(),
            vec![PackedFrame::Empty],
            None,
            FrameEvents::new(),
        )
        .unwrap();
        assert!(matches!(
            packed_ok.validate_with_page_sizes(&[PixelSize::new(u32::MAX, u32::MAX)]),
            Err(GeometryError::AreaOverflow)
        ));
        assert!(matches!(
            packed_ok.rgba_area_totals(&[PixelSize::new(u32::MAX, u32::MAX)]),
            Err(GeometryError::AreaOverflow)
        ));
        assert!(matches!(
            packed_ok.total_rgba_bytes(&[PixelSize::new(u32::MAX, u32::MAX)]),
            Err(GeometryError::AreaOverflow)
        ));
    }
}
