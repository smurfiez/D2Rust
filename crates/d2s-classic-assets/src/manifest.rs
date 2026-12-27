//! Typed parsing of classic manifest JSON.
//!
//! Only geometry/timing fields needed for presentation are typed. Unknown
//! presentation extras (for example `blend`, `light`, `velocity`, `loopStart`)
//! are intentionally ignored rather than guessed; core geometry and timing
//! fields are required and validated.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use crate::error::{ClassicAssetError, GeometryError, ManifestError};
use crate::geometry::{
    FrameBox, FrameEvents, GridSheet, PackedFrame, PackedSheet, PixelSize, URect,
};
use crate::path::AssetRelPath;

/// Exact reduced positive rational source frame rate preserved from a manifest
/// numeric `fps` field.
///
/// Display-only `f64` clip math may keep using [`AnimationTiming::fps`], but
/// authoritative source-timed animation (for example Classic Fallen1 `A1`/`A2`
/// attack timing) must use this exact rational so no decimal/float rounding can
/// change a frame clock. Components are stored reduced and validated non-zero;
/// values that cannot be represented exactly as a bounded rational are rejected
/// at parse time rather than guessed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ExactSourceFps {
    numerator: u64,
    denominator: u64,
}

impl ExactSourceFps {
    /// Construct a reduced positive rational, rejecting zero and any value
    /// that cannot be represented as a finite positive `f64` for display.
    pub fn new(numerator: u64, denominator: u64) -> Option<Self> {
        if numerator == 0 || denominator == 0 {
            return None;
        }
        let divisor = gcd_u64(numerator, denominator);
        let rate = Self {
            numerator: numerator / divisor,
            denominator: denominator / divisor,
        };
        let display = rate.to_f64();
        if !display.is_finite() || display <= 0.0 {
            return None;
        }
        Some(rate)
    }

    /// Preserve the exact rational value of a finite positive `f64`'s shortest
    /// decimal representation (for example `12.5` -> `25/2`,
    /// `20.3125` -> `325/16`). Non-positive, non-finite or unrepresentable
    /// values return `None`.
    pub fn from_f64(fps: f64) -> Option<Self> {
        if !fps.is_finite() || fps <= 0.0 {
            return None;
        }
        let (numerator, denominator) = parse_decimal_rational(&fps.to_string())?;
        Self::new(
            u64::try_from(numerator).ok()?,
            u64::try_from(denominator).ok()?,
        )
    }

    pub const fn numerator(self) -> u64 {
        self.numerator
    }

    pub const fn denominator(self) -> u64 {
        self.denominator
    }

    pub fn to_f64(self) -> f64 {
        self.numerator as f64 / self.denominator as f64
    }

    pub const fn is_valid(self) -> bool {
        self.numerator > 0 && self.denominator > 0 && gcd_u64(self.numerator, self.denominator) == 1
    }
}

const fn gcd_u64(mut left: u64, mut right: u64) -> u64 {
    while right != 0 {
        let remainder = left % right;
        left = right;
        right = remainder;
    }
    left
}

fn parse_decimal_rational(text: &str) -> Option<(u128, u128)> {
    let text = text.strip_prefix('+').unwrap_or(text);
    if text.is_empty() || text.starts_with('-') {
        return None;
    }
    let (mantissa, exponent) = match text.find(['e', 'E']) {
        Some(index) => {
            let exponent: i32 = text[index + 1..].parse().ok()?;
            if !(-400..=400).contains(&exponent) {
                return None;
            }
            (&text[..index], exponent)
        }
        None => (text, 0),
    };
    if mantissa.is_empty() {
        return None;
    }
    let mut digits = String::with_capacity(mantissa.len());
    let mut fractional_digits = 0i32;
    let mut seen_dot = false;
    for ch in mantissa.chars() {
        match ch {
            '0'..='9' => {
                digits.push(ch);
                if seen_dot {
                    fractional_digits = fractional_digits.checked_add(1)?;
                }
            }
            '.' if !seen_dot && !digits.is_empty() => seen_dot = true,
            _ => return None,
        }
    }
    if digits.is_empty() || digits.len() > 40 {
        return None;
    }
    let base: u128 = digits.parse().ok()?;
    if base == 0 {
        return None;
    }
    let scale = exponent.checked_sub(fractional_digits)?;
    let (mut numerator, mut denominator) = if scale >= 0 {
        (base.checked_mul(pow10(scale as u32)?)?, 1u128)
    } else {
        (base, pow10(scale.unsigned_abs())?)
    };
    let mut a = numerator;
    let mut b = denominator;
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    if a == 0 {
        return None;
    }
    numerator /= a;
    denominator /= a;
    Some((numerator, denominator))
}

fn pow10(exponent: u32) -> Option<u128> {
    let mut value = 1u128;
    for _ in 0..exponent {
        value = value.checked_mul(10)?;
    }
    Some(value)
}

/// Separate timing record for one animation (`timings.json` / sheet `events`).
#[derive(Debug, Clone, PartialEq)]
pub struct AnimationTiming {
    pub frames_per_direction: u32,
    pub fps: f64,
    /// Exact reduced source fps provenance. Display-only clip math may keep
    /// reading `fps`; source-timed frames must use this rational.
    pub fps_exact: ExactSourceFps,
    pub events: FrameEvents,
}

/// Parsed `timings.json` (`version: 1`, `looks: token -> mode -> timing`).
#[derive(Debug, Clone, PartialEq)]
pub struct TimingsDocument {
    pub version: u32,
    pub looks: BTreeMap<String, BTreeMap<String, AnimationTiming>>,
}

impl TimingsDocument {
    pub fn from_json_bytes(bytes: &[u8]) -> Result<Self, ManifestError> {
        let value = parse_json(bytes, "timings.json")?;
        Self::from_value(&value)
    }

    pub fn from_value(value: &Value) -> Result<Self, ManifestError> {
        let root = as_object(value, "timings.json")?;
        let version = field_u32(root, "timings.json", "version")?;
        if version != 1 {
            return Err(ManifestError::UnsupportedVersion {
                subject: "timings.json",
                version,
            });
        }
        let looks_value = root
            .get("looks")
            .ok_or_else(|| ManifestError::MissingField {
                subject: "timings.json",
                field: "looks".to_string(),
            })?;
        let looks_obj = as_object(looks_value, "timings.json.looks")?;
        let mut looks = BTreeMap::new();
        for (token, modes_value) in looks_obj {
            let modes_obj = as_object(modes_value, "timings.json.looks")?;
            let mut modes = BTreeMap::new();
            for (mode, timing_value) in modes_obj {
                let timing = parse_animation_timing(timing_value, "timings.json timing")?;
                timing.validate().map_err(ManifestError::Geometry)?;
                modes.insert(mode.clone(), timing);
            }
            looks.insert(token.clone(), modes);
        }
        Ok(Self { version, looks })
    }

    pub fn timing(&self, token: &str, mode: &str) -> Option<&AnimationTiming> {
        self.looks.get(token)?.get(mode)
    }

    /// Validate one packed sheet against its cross-indexed timing record.
    pub fn validate_sheet(
        &self,
        token: &str,
        mode: &str,
        sheet: &PackedSheet,
    ) -> Result<(), ClassicAssetError> {
        let timing = self.timing(token, mode).ok_or_else(|| {
            ClassicAssetError::Manifest(ManifestError::MissingField {
                subject: "timings.json",
                field: format!("looks.{token}.{mode}"),
            })
        })?;
        sheet
            .validate_against_timing(timing)
            .map_err(ClassicAssetError::Geometry)
    }
}

impl AnimationTiming {
    pub fn validate(&self) -> Result<(), GeometryError> {
        if self.frames_per_direction == 0 {
            return Err(GeometryError::ZeroFramesPerDirection);
        }
        if !self.fps.is_finite() || self.fps <= 0.0 {
            return Err(GeometryError::InvalidFps { fps: self.fps });
        }
        if !self.fps_exact.is_valid() {
            return Err(GeometryError::InvalidFps { fps: self.fps });
        }
        let exact_display = self.fps_exact.to_f64();
        if !exact_display.is_finite() || exact_display <= 0.0 {
            return Err(GeometryError::InvalidFps { fps: self.fps });
        }
        if self.events.len() > self.frames_per_direction as usize {
            return Err(GeometryError::InvalidFrameRecord {
                index: 0,
                reason: "event count exceeds framesPerDirection".to_string(),
            });
        }
        for (&frame, &value) in &self.events {
            if frame >= self.frames_per_direction {
                return Err(GeometryError::InvalidEventFrame {
                    frame,
                    frames_per_direction: self.frames_per_direction,
                });
            }
            if value == 0 {
                return Err(GeometryError::InvalidEventValue { frame, value });
            }
        }
        Ok(())
    }
}

/// Parsed `monsters.json` per-page RGBA byte totals
/// (`token -> mode -> sum(page.width * page.height * 4)`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MonsterByteTotals {
    looks: BTreeMap<String, BTreeMap<String, u64>>,
}

impl MonsterByteTotals {
    pub fn from_json_bytes(bytes: &[u8]) -> Result<Self, ManifestError> {
        let value = parse_json(bytes, "monsters.json")?;
        Self::from_value(&value)
    }

    pub fn from_value(value: &Value) -> Result<Self, ManifestError> {
        let root = as_object(value, "monsters.json")?;
        let mut looks = BTreeMap::new();
        for (token, modes_value) in root {
            let modes_obj = as_object(modes_value, "monsters.json")?;
            let mut modes = BTreeMap::new();
            for (mode, bytes_value) in modes_obj {
                let bytes = bytes_value
                    .as_u64()
                    .ok_or_else(|| ManifestError::InvalidField {
                        subject: "monsters.json",
                        field: format!("{token}.{mode}"),
                        reason: "byte total must be a non-negative integer".to_string(),
                    })?;
                modes.insert(mode.clone(), bytes);
            }
            looks.insert(token.clone(), modes);
        }
        Ok(Self { looks })
    }

    pub fn declared(&self, token: &str, mode: &str) -> Option<u64> {
        self.looks.get(token)?.get(mode).copied()
    }

    /// Cross-index one packed sheet against `monsters.json` declared bytes and
    /// actual page dimensions.
    pub fn validate_sheet(
        &self,
        token: &str,
        mode: &str,
        sheet: &PackedSheet,
        page_sizes: &[PixelSize],
    ) -> Result<u64, ClassicAssetError> {
        let declared = self.declared(token, mode).ok_or_else(|| {
            ClassicAssetError::Manifest(ManifestError::MissingField {
                subject: "monsters.json",
                field: format!("{token}.{mode}"),
            })
        })?;
        let computed = sheet
            .total_rgba_bytes(page_sizes)
            .map_err(ClassicAssetError::Geometry)?;
        if computed != declared {
            return Err(ClassicAssetError::DeclaredBytesMismatch {
                subject: format!("monsters.json {token}.{mode}"),
                declared,
                computed,
            });
        }
        Ok(computed)
    }
}

/// Parsed nested direction-major grid manifest (`classes.json`, `units.json`,
/// `npcs.json`: `token -> mode -> sheet`).
///
/// The wrapper validates the two-level shape strictly: a flat
/// `token -> sheet` record (the `missiles.json` shape) is rejected with a
/// typed shape error instead of propagating sheet fields as mode names. Use
/// [`FlatGridSheetManifest`] for flat grid documents.
#[derive(Debug, Clone, PartialEq)]
pub struct GridSheetManifest {
    pub sheets: BTreeMap<String, BTreeMap<String, GridSheet>>,
}

impl GridSheetManifest {
    pub fn from_json_bytes(bytes: &[u8], subject: &'static str) -> Result<Self, ManifestError> {
        let value = parse_json(bytes, subject)?;
        Self::from_value(&value, subject)
    }

    pub fn from_value(value: &Value, subject: &'static str) -> Result<Self, ManifestError> {
        let root = as_object(value, subject)?;
        let mut sheets = BTreeMap::new();
        for (token, modes_value) in root {
            let modes_obj = as_object(modes_value, subject)?;
            if looks_like_flat_grid_sheet(modes_obj) {
                return Err(ManifestError::InvalidField {
                    subject,
                    field: token.clone(),
                    reason: "expected nested token -> mode -> sheet map, found a flat grid-sheet record; use FlatGridSheetManifest".to_string(),
                });
            }
            let mut modes = BTreeMap::new();
            for (mode, sheet_value) in modes_obj {
                if !sheet_value.is_object() {
                    return Err(ManifestError::InvalidField {
                        subject,
                        field: format!("{token}.{mode}"),
                        reason: "mode record must be a grid-sheet object".to_string(),
                    });
                }
                let sheet = parse_grid_sheet(sheet_value)?;
                modes.insert(mode.clone(), sheet);
            }
            sheets.insert(token.clone(), modes);
        }
        Ok(Self { sheets })
    }

    pub fn sheet(&self, token: &str, mode: &str) -> Option<&GridSheet> {
        self.sheets.get(token)?.get(mode)
    }
}

/// Parsed flat direction-major grid manifest (`missiles.json`:
/// `token -> sheet`).
#[derive(Debug, Clone, PartialEq)]
pub struct FlatGridSheetManifest {
    pub sheets: BTreeMap<String, GridSheet>,
}

impl FlatGridSheetManifest {
    pub fn from_json_bytes(bytes: &[u8], subject: &'static str) -> Result<Self, ManifestError> {
        let value = parse_json(bytes, subject)?;
        Self::from_value(&value, subject)
    }

    pub fn from_value(value: &Value, subject: &'static str) -> Result<Self, ManifestError> {
        let root = as_object(value, subject)?;
        let mut sheets = BTreeMap::new();
        for (token, sheet_value) in root {
            let obj = as_object(sheet_value, subject)?;
            if !obj.contains_key("file")
                && obj
                    .values()
                    .filter_map(Value::as_object)
                    .any(looks_like_flat_grid_sheet)
            {
                return Err(ManifestError::InvalidField {
                    subject,
                    field: token.clone(),
                    reason: "expected a flat token -> sheet grid record, found a nested mode map; use GridSheetManifest".to_string(),
                });
            }
            let sheet = parse_grid_sheet(sheet_value)?;
            sheets.insert(token.clone(), sheet);
        }
        Ok(Self { sheets })
    }

    pub fn sheet(&self, token: &str) -> Option<&GridSheet> {
        self.sheets.get(token)
    }

    pub fn tokens(&self) -> impl Iterator<Item = &str> {
        self.sheets.keys().map(String::as_str)
    }
}

fn looks_like_flat_grid_sheet(obj: &Map<String, Value>) -> bool {
    obj.get("file").is_some_and(Value::is_string)
        || obj.get("pages").is_some_and(Value::is_array)
        || (obj.contains_key("directions") && obj.contains_key("framesPerDirection"))
}

pub fn parse_grid_sheet(value: &Value) -> Result<GridSheet, ManifestError> {
    let obj = as_object(value, "grid sheet")?;
    let file = parse_path_field(obj, "grid sheet", "file")?;
    let directions = field_u32(obj, "grid sheet", "directions")?;
    let frames_per_direction = field_u32(obj, "grid sheet", "framesPerDirection")?;
    let frame_width = field_u32(obj, "grid sheet", "frameWidth")?;
    let frame_height = field_u32(obj, "grid sheet", "frameHeight")?;
    let origin_x = field_i32(obj, "grid sheet", "originX")?;
    let origin_y = field_i32(obj, "grid sheet", "originY")?;
    let frame_box = FrameBox::new(frame_width, frame_height, origin_x, origin_y)?;
    let fps = optional_fps(obj, "grid sheet")?;
    let events = optional_events(obj, "grid sheet")?;
    let shadow = optional_path_field(obj, "grid sheet", "shadow")?;
    Ok(GridSheet::new(
        file,
        directions,
        frames_per_direction,
        frame_box,
        fps,
        events,
        shadow,
    )?)
}

pub fn parse_packed_sheet(value: &Value) -> Result<PackedSheet, ManifestError> {
    let obj = as_object(value, "packed sheet")?;
    let pages_value = obj
        .get("pages")
        .ok_or_else(|| ManifestError::MissingField {
            subject: "packed sheet",
            field: "pages".to_string(),
        })?;
    let pages_array = pages_value
        .as_array()
        .ok_or_else(|| ManifestError::InvalidField {
            subject: "packed sheet",
            field: "pages".to_string(),
            reason: "must be an array of page URIs".to_string(),
        })?;
    if pages_array.is_empty() {
        return Err(GeometryError::PagesEmpty.into());
    }
    let mut pages = Vec::with_capacity(pages_array.len());
    for page in pages_array {
        let raw = page.as_str().ok_or_else(|| ManifestError::InvalidField {
            subject: "packed sheet",
            field: "pages".to_string(),
            reason: "page URI must be a string".to_string(),
        })?;
        let path = AssetRelPath::parse(raw).map_err(|source| ManifestError::Path {
            field: "pages".to_string(),
            source,
        })?;
        pages.push(path);
    }
    let directions = field_u32(obj, "packed sheet", "directions")?;
    let frames_per_direction = field_u32(obj, "packed sheet", "framesPerDirection")?;
    let frame_width = field_u32(obj, "packed sheet", "frameWidth")?;
    let frame_height = field_u32(obj, "packed sheet", "frameHeight")?;
    let origin_x = field_i32(obj, "packed sheet", "originX")?;
    let origin_y = field_i32(obj, "packed sheet", "originY")?;
    let frame_box = FrameBox::new(frame_width, frame_height, origin_x, origin_y)?;
    let fps = optional_fps(obj, "packed sheet")?;
    let events = optional_events(obj, "packed sheet")?;

    let frames_value = obj
        .get("frames")
        .ok_or_else(|| ManifestError::MissingField {
            subject: "packed sheet",
            field: "frames".to_string(),
        })?;
    let frames_array = frames_value
        .as_array()
        .ok_or_else(|| ManifestError::InvalidField {
            subject: "packed sheet",
            field: "frames".to_string(),
            reason: "must be a flat array of 7-number frame tuples".to_string(),
        })?;
    let frame_count = directions
        .checked_mul(frames_per_direction)
        .ok_or(GeometryError::FrameCountOverflow)?;
    let expected_numbers = (frame_count as usize)
        .checked_mul(7)
        .ok_or(GeometryError::FrameCountOverflow)?;
    if frames_array.len() != expected_numbers {
        return Err(ManifestError::InvalidField {
            subject: "packed sheet",
            field: "frames".to_string(),
            reason: format!(
                "expected {expected_numbers} numbers ({} frames x 7), got {}",
                expected_numbers / 7,
                frames_array.len()
            ),
        });
    }
    let mut frames = Vec::with_capacity(expected_numbers / 7);
    for (frame_index, chunk) in frames_array.as_chunks::<7>().0.iter().enumerate() {
        let mut numbers = [0u32; 7];
        for (slot, value) in numbers.iter_mut().zip(chunk) {
            let number = value.as_u64().ok_or_else(|| {
                invalid_frame(
                    frame_index,
                    "frame tuple values must be non-negative integers",
                )
            })?;
            *slot = u32::try_from(number)
                .map_err(|_| invalid_frame(frame_index, "frame tuple value exceeds u32"))?;
        }
        // Extractor `packedFrameList`: empty frames are
        // `[0, 0, 0, 1, 1, 0, 0]`.
        if numbers == [0, 0, 0, 1, 1, 0, 0] {
            frames.push(PackedFrame::Empty);
            continue;
        }
        let [page, x, y, width, height, trim_x, trim_y] = numbers;
        if width == 0 || height == 0 {
            return Err(invalid_frame(
                frame_index,
                "drawable frame has zero width or height",
            ));
        }
        frames.push(PackedFrame::Drawable {
            page,
            source: URect::new(x, y, width, height),
            trim_offset: (trim_x, trim_y),
        });
    }
    Ok(PackedSheet::new(
        pages,
        directions,
        frames_per_direction,
        frame_box,
        frames,
        fps,
        events,
    )?)
}

impl GridSheet {
    pub fn from_manifest_value(value: &Value) -> Result<Self, ManifestError> {
        parse_grid_sheet(value)
    }
}

impl PackedSheet {
    pub fn from_manifest_value(value: &Value) -> Result<Self, ManifestError> {
        parse_packed_sheet(value)
    }
}

fn parse_animation_timing(
    value: &Value,
    subject: &'static str,
) -> Result<AnimationTiming, ManifestError> {
    let obj = as_object(value, subject)?;
    let frames_per_direction = field_u32(obj, subject, "framesPerDirection")?;
    let fps_value = obj.get("fps").ok_or_else(|| ManifestError::MissingField {
        subject,
        field: "fps".to_string(),
    })?;
    let fps = field_f64(obj, subject, "fps")?;
    if !fps.is_finite() || fps <= 0.0 {
        return Err(GeometryError::InvalidFps { fps }.into());
    }
    let fps_exact = if let Some(integer) = fps_value.as_u64() {
        ExactSourceFps::new(integer, 1)
    } else {
        ExactSourceFps::from_f64(fps)
    }
    .ok_or_else(|| ManifestError::InvalidField {
        subject,
        field: "fps".to_string(),
        reason: format!("fps {fps} cannot be preserved as an exact bounded positive rational"),
    })?;
    let events = optional_events(obj, subject)?;
    Ok(AnimationTiming {
        frames_per_direction,
        fps,
        fps_exact,
        events,
    })
}

fn parse_json(bytes: &[u8], subject: &'static str) -> Result<Value, ManifestError> {
    serde_json::from_slice(bytes)
        .map_err(|error| ManifestError::Json(format!("{subject}: {error}")))
}

fn as_object<'a>(
    value: &'a Value,
    subject: &'static str,
) -> Result<&'a Map<String, Value>, ManifestError> {
    value
        .as_object()
        .ok_or(ManifestError::NotAnObject { subject })
}

fn field_u32(
    obj: &Map<String, Value>,
    subject: &'static str,
    field: &'static str,
) -> Result<u32, ManifestError> {
    let value = obj.get(field).ok_or_else(|| ManifestError::MissingField {
        subject,
        field: field.to_string(),
    })?;
    let number = value.as_u64().ok_or_else(|| ManifestError::InvalidField {
        subject,
        field: field.to_string(),
        reason: "must be a non-negative integer".to_string(),
    })?;
    u32::try_from(number).map_err(|_| ManifestError::InvalidField {
        subject,
        field: field.to_string(),
        reason: "exceeds u32".to_string(),
    })
}

fn field_i32(
    obj: &Map<String, Value>,
    subject: &'static str,
    field: &'static str,
) -> Result<i32, ManifestError> {
    let value = obj.get(field).ok_or_else(|| ManifestError::MissingField {
        subject,
        field: field.to_string(),
    })?;
    let number = value.as_i64().ok_or_else(|| ManifestError::InvalidField {
        subject,
        field: field.to_string(),
        reason: "must be an integer".to_string(),
    })?;
    i32::try_from(number).map_err(|_| ManifestError::InvalidField {
        subject,
        field: field.to_string(),
        reason: "exceeds i32".to_string(),
    })
}

fn field_f64(
    obj: &Map<String, Value>,
    subject: &'static str,
    field: &'static str,
) -> Result<f64, ManifestError> {
    let value = obj.get(field).ok_or_else(|| ManifestError::MissingField {
        subject,
        field: field.to_string(),
    })?;
    let number = value.as_f64().ok_or_else(|| ManifestError::InvalidField {
        subject,
        field: field.to_string(),
        reason: "must be a number".to_string(),
    })?;
    Ok(number)
}

fn optional_fps(
    obj: &Map<String, Value>,
    subject: &'static str,
) -> Result<Option<f64>, ManifestError> {
    match obj.get("fps") {
        None | Some(Value::Null) => Ok(None),
        Some(value) => {
            let fps = value.as_f64().ok_or_else(|| ManifestError::InvalidField {
                subject,
                field: "fps".to_string(),
                reason: "must be a number".to_string(),
            })?;
            if !fps.is_finite() || fps <= 0.0 {
                return Err(ManifestError::InvalidField {
                    subject,
                    field: "fps".to_string(),
                    reason: format!("must be finite and positive, got {fps}"),
                });
            }
            Ok(Some(fps))
        }
    }
}

fn optional_events(
    obj: &Map<String, Value>,
    subject: &'static str,
) -> Result<FrameEvents, ManifestError> {
    let Some(value) = obj.get("events") else {
        return Ok(FrameEvents::new());
    };
    if value.is_null() {
        return Ok(FrameEvents::new());
    }
    let events_obj = as_object(value, subject)?;
    let mut events = FrameEvents::new();
    for (key, event_value) in events_obj {
        let frame = key
            .parse::<u32>()
            .map_err(|_| ManifestError::InvalidField {
                subject,
                field: "events".to_string(),
                reason: format!("frame key {key:?} is not an integer"),
            })?;
        let raw = event_value
            .as_u64()
            .ok_or_else(|| ManifestError::InvalidField {
                subject,
                field: "events".to_string(),
                reason: format!("event value at frame {frame} must be a non-negative integer"),
            })?;
        let code = u16::try_from(raw).map_err(|_| ManifestError::InvalidField {
            subject,
            field: "events".to_string(),
            reason: format!("event value at frame {frame} exceeds u16"),
        })?;
        if events.insert(frame, code).is_some() {
            return Err(ManifestError::InvalidField {
                subject,
                field: "events".to_string(),
                reason: format!("duplicate event frame {frame}"),
            });
        }
    }
    Ok(events)
}

fn parse_path_field(
    obj: &Map<String, Value>,
    subject: &'static str,
    field: &'static str,
) -> Result<AssetRelPath, ManifestError> {
    let value = obj.get(field).ok_or_else(|| ManifestError::MissingField {
        subject,
        field: field.to_string(),
    })?;
    let raw = value.as_str().ok_or_else(|| ManifestError::InvalidField {
        subject,
        field: field.to_string(),
        reason: "must be a string".to_string(),
    })?;
    AssetRelPath::parse(raw).map_err(|source| ManifestError::Path {
        field: field.to_string(),
        source,
    })
}

fn optional_path_field(
    obj: &Map<String, Value>,
    subject: &'static str,
    field: &'static str,
) -> Result<Option<AssetRelPath>, ManifestError> {
    match obj.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => {
            let raw = value.as_str().ok_or_else(|| ManifestError::InvalidField {
                subject,
                field: field.to_string(),
                reason: "must be a string".to_string(),
            })?;
            let path = AssetRelPath::parse(raw).map_err(|source| ManifestError::Path {
                field: field.to_string(),
                source,
            })?;
            Ok(Some(path))
        }
    }
}

fn invalid_frame(frame_index: usize, reason: impl Into<String>) -> ManifestError {
    ManifestError::InvalidField {
        subject: "packed sheet",
        field: "frames".to_string(),
        reason: format!("frame {frame_index}: {}", reason.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_actual_grid_record_shape_and_rejects_bad_fields() {
        let value = json!({
            "file": "sprites/classes/sorceress-STF-NU.png",
            "directions": 16,
            "framesPerDirection": 8,
            "frameWidth": 88,
            "frameHeight": 91,
            "originX": 44,
            "originY": 84,
            "fps": 12.5
        });
        let sheet = parse_grid_sheet(&value).unwrap();
        assert_eq!(sheet.directions(), 16);
        assert_eq!(sheet.frames_per_direction(), 8);
        assert_eq!(sheet.frame_box().origin(), (44, 84));
        assert_eq!(sheet.fps(), Some(12.5));
        assert_eq!(
            sheet.frames_relative(7, 5).unwrap(),
            URect::new(440, 637, 88, 91)
        );

        let bad_path = json!({
            "file": "../escape.png",
            "directions": 8,
            "framesPerDirection": 1,
            "frameWidth": 1,
            "frameHeight": 1,
            "originX": 0,
            "originY": 0
        });
        assert!(matches!(
            parse_grid_sheet(&bad_path),
            Err(ManifestError::Path { .. })
        ));

        let bad_type = json!({
            "file": "a/b.png",
            "directions": "8",
            "framesPerDirection": 1,
            "frameWidth": 1,
            "frameHeight": 1,
            "originX": 0,
            "originY": 0
        });
        assert!(matches!(
            parse_grid_sheet(&bad_type),
            Err(ManifestError::InvalidField { .. })
        ));
    }

    #[test]
    fn parses_packed_records_trim_and_empty_sentinel() {
        // direction 0 frame 0 drawable, direction 0 frame 1 empty sentinel.
        let value = json!({
            "pages": ["sprites/monsters/a.png"],
            "directions": 1,
            "framesPerDirection": 2,
            "frameWidth": 54,
            "frameHeight": 62,
            "originX": 27,
            "originY": 57,
            "frames": [0, 335, 244, 31, 58, 7, 4, 0, 0, 0, 1, 1, 0, 0],
            "fps": 25
        });
        let sheet = parse_packed_sheet(&value).unwrap();
        assert_eq!(sheet.pages().len(), 1);
        assert_eq!(sheet.frames().len(), 2);
        assert_eq!(
            sheet.index_of(0, 1).unwrap(),
            crate::geometry::SheetFrame::Empty
        );
        match sheet.index_of(0, 0).unwrap() {
            crate::geometry::SheetFrame::Drawable(source) => {
                assert_eq!(source.source, URect::new(335, 244, 31, 58));
                assert_eq!(source.trim, URect::new(7, 4, 31, 58));
            }
            crate::geometry::SheetFrame::Empty => panic!("expected drawable"),
        }

        let bad_count = json!({
            "pages": ["sprites/monsters/a.png"],
            "directions": 1,
            "framesPerDirection": 2,
            "frameWidth": 54,
            "frameHeight": 62,
            "originX": 27,
            "originY": 57,
            "frames": [0, 0, 0, 1, 1, 0, 0]
        });
        assert!(matches!(
            parse_packed_sheet(&bad_count),
            Err(ManifestError::InvalidField { .. })
        ));

        let bad_page = json!({
            "pages": ["sprites/monsters/a.png"],
            "directions": 1,
            "framesPerDirection": 1,
            "frameWidth": 54,
            "frameHeight": 62,
            "originX": 27,
            "originY": 57,
            "frames": [1, 0, 0, 1, 1, 0, 0]
        });
        assert!(matches!(
            parse_packed_sheet(&bad_page),
            Err(ManifestError::Geometry(
                GeometryError::PageOutOfBounds { .. }
            ))
        ));
    }

    #[test]
    fn parses_multi_page_packed_metadata_and_validates_rects() {
        let value = json!({
            "pages": ["sprites/monsters/a.png", "sprites/monsters/a-1.png"],
            "directions": 1,
            "framesPerDirection": 2,
            "frameWidth": 16,
            "frameHeight": 20,
            "originX": 8,
            "originY": 18,
            "frames": [1, 10, 20, 5, 6, 0, 0, 0, 0, 0, 1, 1, 0, 0],
            "fps": 10
        });
        let sheet = parse_packed_sheet(&value).unwrap();
        assert_eq!(sheet.pages().len(), 2);
        match sheet.index_of(0, 0).unwrap() {
            crate::geometry::SheetFrame::Drawable(source) => {
                assert_eq!(source.page, 1);
                assert_eq!(source.source, URect::new(10, 20, 5, 6));
                assert_eq!(source.trim, URect::new(0, 0, 5, 6));
            }
            crate::geometry::SheetFrame::Empty => panic!("expected drawable"),
        }
        assert_eq!(
            sheet.index_of(0, 1).unwrap(),
            crate::geometry::SheetFrame::Empty
        );
        let sizes = [PixelSize::new(4, 4), PixelSize::new(16, 30)];
        assert_eq!(
            sheet.total_rgba_bytes(&sizes).unwrap(),
            4 * 4 * 4 + 16 * 30 * 4
        );
        assert!(matches!(
            sheet.validate_with_page_sizes(&[PixelSize::new(4, 4), PixelSize::new(14, 30)]),
            Err(GeometryError::SourceOutOfBounds {
                frame_index: 0,
                page: 1,
                ..
            })
        ));
        assert!(matches!(
            sheet.validate_with_page_sizes(&[PixelSize::new(4, 4)]),
            Err(GeometryError::PageCountMismatch {
                expected: 2,
                actual: 1
            })
        ));
    }

    #[test]
    fn timings_size_check_cross_index() {
        let timings = TimingsDocument::from_value(&json!({
            "version": 1,
            "looks": {
                "fallen1": {
                    "A1": {"framesPerDirection": 10, "fps": 25, "events": {"7": 1}}
                }
            }
        }))
        .unwrap();
        let sheet_ok = parse_packed_sheet(&json!({
            "pages": ["sprites/monsters/fallen1-A1.png"],
            "directions": 1,
            "framesPerDirection": 10,
            "frameWidth": 54,
            "frameHeight": 62,
            "originX": 27,
            "originY": 57,
            "frames": (0..10).flat_map(|_| [0, 0, 0, 1, 1, 0, 0]).collect::<Vec<_>>(),
            "fps": 25,
            "events": {"7": 1}
        }))
        .unwrap();
        timings.validate_sheet("fallen1", "A1", &sheet_ok).unwrap();

        let wrong_fpd = TimingsDocument::from_value(&json!({
            "version": 1,
            "looks": {
                "fallen1": {
                    "A1": {"framesPerDirection": 9, "fps": 25, "events": {"7": 1}}
                }
            }
        }))
        .unwrap();
        assert!(matches!(
            wrong_fpd.validate_sheet("fallen1", "A1", &sheet_ok),
            Err(ClassicAssetError::Geometry(
                GeometryError::TimingFramesPerDirectionMismatch { .. }
            ))
        ));

        let wrong_fps = TimingsDocument::from_value(&json!({
            "version": 1,
            "looks": {
                "fallen1": {
                    "A1": {"framesPerDirection": 10, "fps": 12.5, "events": {"7": 1}}
                }
            }
        }))
        .unwrap();
        assert!(matches!(
            wrong_fps.validate_sheet("fallen1", "A1", &sheet_ok),
            Err(ClassicAssetError::Geometry(
                GeometryError::TimingFpsMismatch { .. }
            ))
        ));

        let wrong_events = TimingsDocument::from_value(&json!({
            "version": 1,
            "looks": {
                "fallen1": {
                    "A1": {"framesPerDirection": 10, "fps": 25, "events": {"8": 1}}
                }
            }
        }))
        .unwrap();
        assert!(matches!(
            wrong_events.validate_sheet("fallen1", "A1", &sheet_ok),
            Err(ClassicAssetError::Geometry(
                GeometryError::TimingEventsMismatch { .. }
            ))
        ));

        assert!(matches!(
            TimingsDocument::from_value(&json!({"version": 2, "looks": {}})),
            Err(ManifestError::UnsupportedVersion { .. })
        ));
    }

    #[test]
    fn monsters_area_totals_cross_index_checks_dimensions_and_bytes() {
        let totals = MonsterByteTotals::from_value(&json!({
            "fallen1": {"NU": 1573800}
        }))
        .unwrap();
        let sheet = PackedSheet::new(
            vec![AssetRelPath::parse("sprites/monsters/fallen1-NU.png").unwrap()],
            1,
            1,
            FrameBox::new(54, 62, 27, 57).unwrap(),
            vec![PackedFrame::Drawable {
                page: 0,
                source: URect::new(335, 244, 31, 58),
                trim_offset: (7, 4),
            }],
            Some(25.0),
            FrameEvents::new(),
        )
        .unwrap();
        assert_eq!(
            totals
                .validate_sheet("fallen1", "NU", &sheet, &[PixelSize::new(610, 645)])
                .unwrap(),
            1_573_800
        );
        assert!(matches!(
            totals.validate_sheet("fallen1", "NU", &sheet, &[PixelSize::new(610, 644)]),
            Err(ClassicAssetError::DeclaredBytesMismatch { .. })
        ));
        let wrong = MonsterByteTotals::from_value(&json!({
            "fallen1": {"NU": 1573804}
        }))
        .unwrap();
        assert!(matches!(
            wrong.validate_sheet("fallen1", "NU", &sheet, &[PixelSize::new(610, 645)]),
            Err(ClassicAssetError::DeclaredBytesMismatch { .. })
        ));
    }

    #[test]
    fn parses_timings_events_validation() {
        assert!(matches!(
            TimingsDocument::from_value(&json!({
                "version": 1,
                "looks": {"fallen1": {"NU": {"framesPerDirection": 20, "fps": 25, "events": {"20": 1}}}}
            })),
            Err(ManifestError::Geometry(
                GeometryError::InvalidEventFrame { .. }
            ))
        ));
    }
    #[test]
    fn timings_preserve_exact_reduced_source_fps_rationals() {
        for (fps_json, expected_num, expected_den) in [
            (json!(25), 25u64, 1u64),
            (json!(25.0), 25, 1),
            (json!(12.5), 25, 2),
            (json!(20.3125), 325, 16),
            (json!(7.8125), 125, 16),
            (json!(14.84375), 475, 32),
        ] {
            let timings = TimingsDocument::from_value(&json!({
                "version": 1,
                "looks": {"fallen1": {"A1": {
                    "framesPerDirection": 10,
                    "fps": fps_json,
                    "events": {"7": 1}
                }}}
            }))
            .unwrap();
            let timing = timings.timing("fallen1", "A1").unwrap();
            assert_eq!(timing.fps_exact.numerator(), expected_num);
            assert_eq!(timing.fps_exact.denominator(), expected_den);
            assert_eq!(
                timing.fps_exact,
                ExactSourceFps::new(expected_num, expected_den).unwrap()
            );
            assert!(timing.fps_exact.is_valid());
        }
        // Non-positive / non-finite rates remain typed invalid fps errors.
        assert!(matches!(
            TimingsDocument::from_value(&json!({
                "version": 1,
                "looks": {"fallen1": {"A1": {
                    "framesPerDirection": 10, "fps": 0
                }}}
            })),
            Err(ManifestError::Geometry(GeometryError::InvalidFps { .. }))
        ));
        assert!(matches!(
            TimingsDocument::from_value(&json!({
                "version": 1,
                "looks": {"fallen1": {"A1": {
                    "framesPerDirection": 10, "fps": -25
                }}}
            })),
            Err(ManifestError::Geometry(GeometryError::InvalidFps { .. }))
        ));
        // Exact rationals are reduced and can reject unrepresentable input.
        assert_eq!(ExactSourceFps::new(50, 2).unwrap().numerator(), 25);
        assert_eq!(ExactSourceFps::new(50, 2).unwrap().denominator(), 1);
        assert_eq!(ExactSourceFps::new(0, 1), None);
        assert_eq!(ExactSourceFps::new(1, 0), None);
        assert_eq!(ExactSourceFps::from_f64(f64::NAN), None);
        assert_eq!(ExactSourceFps::from_f64(0.0), None);
    }
    #[test]
    fn nested_and_flat_grid_documents_reject_each_others_shape() {
        let sheet = json!({
            "file": "sprites/missiles/firebolt.png",
            "directions": 16,
            "framesPerDirection": 5,
            "frameWidth": 116,
            "frameHeight": 66,
            "originX": 58,
            "originY": 76,
            "fps": 25,
            "blend": "add",
            "light": {"radius": 7, "color": 7}
        });
        let flat_doc = json!({ "firebolt": sheet.clone(), "icebolt": sheet.clone() });
        let flat = FlatGridSheetManifest::from_value(&flat_doc, "missiles.json").unwrap();
        assert_eq!(
            flat.tokens().collect::<Vec<_>>(),
            vec!["firebolt", "icebolt"]
        );
        let firebolt = flat.sheet("firebolt").unwrap();
        assert_eq!(firebolt.directions(), 16);
        assert_eq!(firebolt.frames_per_direction(), 5);
        assert_eq!(
            firebolt.expected_page_size().unwrap(),
            PixelSize::new(580, 1056)
        );
        assert_eq!(flat.sheet("missing"), None);

        // Passing a flat missile document to the nested wrapper must fail on
        // the shape instead of treating `file`/`directions`/... as mode names.
        let nested_err = GridSheetManifest::from_value(&flat_doc, "missiles.json").unwrap_err();
        match nested_err {
            ManifestError::InvalidField { field, reason, .. } => {
                assert_eq!(field, "firebolt");
                assert!(reason.contains("flat grid-sheet record"));
            }
            other => panic!("unexpected nested error: {other:?}"),
        }

        // A nested classes-like document stays valid on the nested wrapper and
        // is rejected as a flat document.
        let nested_doc = json!({ "sorceress": { "NU": sheet.clone(), "A1": sheet.clone() } });
        let nested = GridSheetManifest::from_value(&nested_doc, "classes.json").unwrap();
        assert!(nested.sheet("sorceress", "NU").is_some());
        assert!(nested.sheet("sorceress", "A1").is_some());
        assert!(nested.sheet("sorceress", "file").is_none());
        let flat_err = FlatGridSheetManifest::from_value(&nested_doc, "classes.json").unwrap_err();
        match flat_err {
            ManifestError::InvalidField { field, reason, .. } => {
                assert_eq!(field, "sorceress");
                assert!(reason.contains("nested mode map"));
            }
            other => panic!("unexpected flat error: {other:?}"),
        }

        // Scalar or malformed mode values fail explicitly, never become modes
        // or sheets.
        assert!(matches!(
            GridSheetManifest::from_value(
                &json!({"sorceress": {"NU": "sprites/classes/x.png"}}),
                "classes.json"
            ),
            Err(ManifestError::InvalidField { .. })
        ));
        assert!(matches!(
            GridSheetManifest::from_value(&json!({"sorceress": 7}), "classes.json"),
            Err(ManifestError::NotAnObject { .. })
        ));
        assert!(matches!(
            FlatGridSheetManifest::from_value(
                &json!({"firebolt": "sprites/missiles/x.png"}),
                "missiles.json"
            ),
            Err(ManifestError::NotAnObject { .. })
        ));
        assert!(matches!(
            FlatGridSheetManifest::from_value(
                &json!({"firebolt": {"directions": 16, "framesPerDirection": 5}}),
                "missiles.json"
            ),
            Err(ManifestError::MissingField { .. })
        ));
    }

    #[test]
    fn percent_and_fragment_paths_fail_through_json_fields() {
        let base = |path: &str| {
            json!({
                "file": path,
                "directions": 1,
                "framesPerDirection": 1,
                "frameWidth": 4,
                "frameHeight": 4,
                "originX": 2,
                "originY": 2
            })
        };
        assert!(matches!(
            parse_grid_sheet(&base("sprites/%2e%2e/x.png")),
            Err(ManifestError::Path { .. })
        ));
        assert!(matches!(
            parse_grid_sheet(&base("sprites/x.png#frag")),
            Err(ManifestError::Path { .. })
        ));
        // Multibyte file and shadow paths remain valid JSON path inputs.
        let mut valid = base("sprites/a€.png");
        valid["shadow"] = json!("sprites/a€-shadow.png");
        assert_eq!(
            parse_grid_sheet(&valid).unwrap().file().as_str(),
            "sprites/a€.png"
        );
        assert!(parse_grid_sheet(&base("sprites/a€.png")).is_ok());

        let mut shadow_bad = base("sprites/a€.png");
        shadow_bad["shadow"] = json!("sprites/x.png#frag");
        assert!(matches!(
            parse_grid_sheet(&shadow_bad),
            Err(ManifestError::Path { .. })
        ));

        let bad_pages = json!({
            "pages": ["sprites/monsters/%2e%2e/secret.png"],
            "directions": 1,
            "framesPerDirection": 2,
            "frameWidth": 54,
            "frameHeight": 62,
            "originX": 27,
            "originY": 57,
            "frames": [0, 0, 0, 1, 1, 0, 0, 0, 0, 0, 1, 1, 0, 0]
        });
        assert!(matches!(
            parse_packed_sheet(&bad_pages),
            Err(ManifestError::Path { .. })
        ));
        let bad_page_frag = {
            let mut v = bad_pages;
            v["pages"] = json!(["sprites/monsters/a.png#frag"]);
            v
        };
        assert!(matches!(
            parse_packed_sheet(&bad_page_frag),
            Err(ManifestError::Path { .. })
        ));
        // A benign 4-byte UTF-8 filename is accepted through the packed
        // `$pages` field as well as through `$file`/`$shadow` above.
        let unicode_pages = json!({
            "pages": ["sprites/monsters/a€.png"],
            "directions": 1,
            "framesPerDirection": 2,
            "frameWidth": 54,
            "frameHeight": 62,
            "originX": 27,
            "originY": 57,
            "frames": [0, 0, 0, 1, 1, 0, 0, 0, 0, 0, 1, 1, 0, 0]
        });
        let parsed = parse_packed_sheet(&unicode_pages).unwrap();
        assert_eq!(parsed.pages()[0].as_str(), "sprites/monsters/a€.png");
    }
}
