//! Bounded, typed Classic missile metadata and frame selection.
//!
//! This module adds the actual `missiles.json` fields that the generic
//! [`crate::manifest::parse_grid_sheet`] parser intentionally ignores:
//! `blend`, `loopStart`, `loopEnd`, `overlay`, `explosion`, `light` and
//! `classes`. The grid geometry itself is still parsed by the existing
//! canonical `parse_grid_sheet`, and frame rectangles come from the existing
//! `GridSheet::frames_relative`/`index_of` implementation so no second generic
//! sprite-sheet helper is introduced.
//!
//! # Scope and explicit boundaries
//!
//! Only the three narrow opening-projectile profiles are curated:
//! [`ClassicProjectileProfile::FireBolt`] (`firebolt`),
//! [`ClassicProjectileProfile::IceBolt`] (`icebolt`) and
//! [`ClassicProjectileProfile::ChargedBolt`] (`chargedbolt`). The variants
//! correspond one-to-one with the three authoritative opening skill kinds
//! (`d2s_sim::skill_casts::SkillKind`); no invented missile kind or alias is
//! defined here. Asset metadata for every entry in `missiles.json` is parsed
//! so non-selected entries preserve their fields explicitly, but only those
//! three exact assets are mapped by [`ClassicProjectileProfile`].
//!
//! * `blend` is represented by [`ProjectileBlend`] (`add`, `normal`, or an
//!   explicit unknown string), never silently dropped or normalized.
//! * exact source frame rate is preserved as
//!   [`ExactProjectileSourceFps`] only from an integer JSON `fps` value
//!   (`25` -> `25/1`). A non-integer JSON `fps` (for example the real
//!   snapshot's `12.5` on unrelated entries) is preserved as
//!   [`ProjectileSourceFps::UnsupportedNonInteger`] rather than converted by
//!   a guessed or truncated float-to-rational shortcut; selecting a profile
//!   timing with it fails explicitly.
//! * `loopStart`/`loopEnd` must be present together and satisfy
//!   `0 <= loopStart <= loopEnd < framesPerDirection`; a half-declared loop
//!   is a typed manifest failure.
//! * `events` is represented as [`ProjectileEventPolicy`] (`Absent`,
//!   `Empty`, or `Declared(FrameEvents)`); declared events remain visible.
//! * `light` is a typed [`ProjectileLight`] (`radius`, `color`, optional
//!   `flicker`) and any unknown secondary key inside `light` (or any unknown
//!   top-level sheet key) is retained explicitly in `unmodeled_fields` rather
//!   than discarded.
//! * frame geometry is the grid row-major index
//!   `direction * framesPerDirection + frame` over the original decoded page
//!   rectangle; `originX`/`originY` are preserved exactly (the real Fire/Ice
//!   `originY` values exceed `frameHeight` and are not clamped or rejected).
//!
//! # Bounded asset playback policy (not a legacy animation schedule claim)
//!
//! The real source shows Fire Bolt and Ice Bolt with a full-range loop
//! (`loopStart = 0`, `loopEnd = framesPerDirection - 1`), `fps = 25`, and no
//! event map. For those two profiles this module implements only the bounded
//! *asset playback* selection policy
//!
//! ```text
//! frame = floor(elapsed_units * fps_numerator / (30000 * fps_denominator))
//!         modulo framesPerDirection
//! ```
//!
//! using checked integer arithmetic over the authoritative integer clock
//! domain of 30,000 units per second. This policy is deliberately an
//! evidence-bounded asset playback rule for the actual source records; it is
//! not a claim that legacy animation schedules for every missile were fully
//! reproduced. No wall clock, renderer frame time, `Time` resource or
//! simulation timer is read here: the caller must supply the authoritative
//! projectile elapsed clock (for example the fixed tick accumulation used by
//! the private projectile projection), and elapsed zero is an explicit input
//! (never an implicit fallback frame when no clock exists).
//!
//! Charged Bolt's real metadata has `loopStart = 2`, `loopEnd = 8`, an
//! overlay and a flickering light. That loop/metadata interplay is not
//! normalized here: Charged Bolt frame playback selection fails explicitly
//! and never substitutes idle, Fire Bolt, frame 0, or the 0..9 full-frame
//! range. Its metadata and geometry remain available for later evidenced
//! effect/frame handling.
//!
//! # Orientation
//!
//! Projectile sprite direction is derived from the exact previous
//! authoritative `Turn` raw position (`0..=65535`, `0 = +x` clockwise in
//! screen right/down coordinates) through the evidenced `DirectionLut::Sixteen`
//! table. The mapping from turn position to the 16 angular buckets is a
//! deterministic integer interval table; no runtime `atan2`, no velocity
//! re-derivation and no snapping/re-aiming is performed here.

use std::collections::BTreeMap;
use std::fmt;

use serde_json::{Map, Value};

use crate::direction::DirectionLut;
use crate::error::{ClassicAssetError, GeometryError, ManifestError};
use crate::geometry::{FrameBox, FrameEvents, GridSheet, PixelSize, SheetFrame, SourceRef, URect};
use crate::manifest::parse_grid_sheet;
use crate::path::{AssetPathError, AssetRelPath};
use crate::png_decode::{DecodedPng, PngDecodeLimits, RgbaImage};
use crate::source::ClassicPackReader;
use crate::validate::decode_grid_sheet_page;

/// Top-level manifest path containing missile metadata.
pub const MISSILES_MANIFEST_PATH: &str = "missiles.json";

/// Authoritative integer projectile clock domain: exactly 30,000 units per
/// second (30 Hz fixed ticks times 1,000 units per tick). No wall clock or
/// renderer elapsed time may be substituted for this domain.
pub const PROJECTILE_CLOCK_UNITS_PER_SECOND: u64 = 30_000;

/// Largest accepted authoritative projectile clock value (`2^53 - 1`, the
/// source-safe integer bound also used by the shared presentation protocol).
pub const MAX_PROJECTILE_CLOCK_UNITS: u64 = 9_007_199_254_740_991;

/// Number of directions required by the three curated missile assets.
pub const PROJECTILE_SOURCE_DIRECTIONS: u32 = 16;

const SUBJECT: &str = "missiles.json";

/// Narrow semantic profile for the three opening Sorceress projectiles.
///
/// Each variant has a one-to-one mapping to the authoritative opening
/// skill kind (`FireBolt`, `ChargedBolt`, `IceBolt`) and to the exact real
/// asset token/path below. No invented missile kind or alias exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ClassicProjectileProfile {
    FireBolt,
    ChargedBolt,
    IceBolt,
}

impl ClassicProjectileProfile {
    pub const ALL: [Self; 3] = [Self::FireBolt, Self::ChargedBolt, Self::IceBolt];

    /// Exact `missiles.json` key for this profile.
    pub const fn asset_token(self) -> &'static str {
        match self {
            Self::FireBolt => "firebolt",
            Self::ChargedBolt => "chargedbolt",
            Self::IceBolt => "icebolt",
        }
    }

    /// Exact retained asset path declared by `missiles.json` for this profile.
    pub const fn asset_path(self) -> &'static str {
        match self {
            Self::FireBolt => "sprites/missiles/firebolt.png",
            Self::ChargedBolt => "sprites/missiles/chargedbolt.png",
            Self::IceBolt => "sprites/missiles/icebolt.png",
        }
    }

    /// Strict manifest-token lookup. Only the three exact lowercase tokens
    /// are accepted; there are no case-folded or abbreviated aliases.
    pub fn from_asset_token(token: &str) -> Result<Self, ProjectileAssetError> {
        match token {
            "firebolt" => Ok(Self::FireBolt),
            "chargedbolt" => Ok(Self::ChargedBolt),
            "icebolt" => Ok(Self::IceBolt),
            other => Err(ProjectileAssetError::UnsupportedProfileToken {
                token: other.to_string(),
            }),
        }
    }
}

/// Exact reduced positive source frame rate preserved from an integer JSON
/// `fps` field (`25` -> `25/1`).
///
/// The real manifest uses integer `fps` values for the curated projectiles;
/// those are preserved as an exact ratio without a float round-trip. A
/// future arbitrary rational must be supplied through an exact parser and is
/// never guessed or truncated here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ExactProjectileSourceFps {
    numerator: u32,
    denominator: u32,
}

impl ExactProjectileSourceFps {
    /// Construct a reduced positive exact rational. Zero components fail.
    pub fn new(numerator: u32, denominator: u32) -> Result<Self, ProjectileAssetError> {
        if numerator == 0 || denominator == 0 {
            return Err(ProjectileAssetError::InvalidSourceFps {
                numerator,
                denominator,
            });
        }
        let divisor = gcd_u32(numerator, denominator);
        Ok(Self {
            numerator: numerator / divisor,
            denominator: denominator / divisor,
        })
    }

    /// Construct the exact integer ratio `numerator/1`.
    pub fn from_integer(numerator: u32) -> Result<Self, ProjectileAssetError> {
        Self::new(numerator, 1)
    }

    pub const fn numerator(self) -> u32 {
        self.numerator
    }

    pub const fn denominator(self) -> u32 {
        self.denominator
    }

    pub const fn is_reduced(self) -> bool {
        gcd_u32(self.numerator, self.denominator) == 1
            && self.numerator != 0
            && self.denominator != 0
    }
}

impl fmt::Display for ExactProjectileSourceFps {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.numerator, self.denominator)
    }
}

/// Parsed source `fps` value.
///
/// Integer JSON values are preserved exactly as reduced rational ratios.
/// Non-integer JSON values are explicitly typed as unsupported rather than
/// approximated; no selected profile may silently use one for timing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ProjectileSourceFps {
    Exact(ExactProjectileSourceFps),
    UnsupportedNonInteger { raw: f64 },
}

impl ProjectileSourceFps {
    pub const fn exact(self) -> Option<ExactProjectileSourceFps> {
        match self {
            Self::Exact(rate) => Some(rate),
            Self::UnsupportedNonInteger { .. } => None,
        }
    }

    pub fn describe(self) -> String {
        match self {
            Self::Exact(rate) => rate.to_string(),
            Self::UnsupportedNonInteger { raw } => {
                format!("{raw} (non-integer, unsupported exact ratio)")
            }
        }
    }
}

/// Parsed `blend` field. Unknown strings are preserved explicitly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectileBlend {
    Add,
    Normal,
    Other(String),
}

impl ProjectileBlend {
    pub fn as_str(&self) -> &str {
        match self {
            Self::Add => "add",
            Self::Normal => "normal",
            Self::Other(raw) => raw.as_str(),
        }
    }

    pub const fn is_add(&self) -> bool {
        matches!(self, Self::Add)
    }
}

/// Validated inclusive loop range (`loopStart..=loopEnd`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ProjectileLoopRange {
    pub start: u32,
    pub end: u32,
}

impl ProjectileLoopRange {
    /// Validate `start <= end < frames_per_direction`.
    pub fn new(
        start: u32,
        end: u32,
        frames_per_direction: u32,
    ) -> Result<Self, ProjectileAssetError> {
        if frames_per_direction == 0 || start > end || end >= frames_per_direction {
            return Err(ProjectileAssetError::InvalidLoopRange {
                start,
                end,
                frames_per_direction,
            });
        }
        Ok(Self { start, end })
    }

    /// Whether this is the full `0..=framesPerDirection-1` loop.
    pub fn is_full_range(self, frames_per_direction: u32) -> bool {
        self.start == 0
            && self
                .end
                .checked_add(1)
                .is_some_and(|next| next == frames_per_direction)
    }

    pub fn count(self) -> Option<u32> {
        self.end.checked_sub(self.start)?.checked_add(1)
    }
}

/// Explicit event policy preserved from the sheet's `events` field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectileEventPolicy {
    /// No `events` field (or explicit null) was declared.
    Absent,
    /// An explicit empty `events` object was declared.
    ExplicitEmpty,
    /// Non-empty event frames exactly as parsed/validated by the grid parser.
    Declared(FrameEvents),
}

impl ProjectileEventPolicy {
    pub fn is_empty(&self) -> bool {
        match self {
            Self::Absent | Self::ExplicitEmpty => true,
            Self::Declared(events) => events.is_empty(),
        }
    }

    pub fn event_count(&self) -> usize {
        match self {
            Self::Absent | Self::ExplicitEmpty => 0,
            Self::Declared(events) => events.len(),
        }
    }

    pub fn events(&self) -> Option<&FrameEvents> {
        match self {
            Self::Declared(events) => Some(events),
            Self::Absent | Self::ExplicitEmpty => None,
        }
    }
}

/// Typed `light` metadata. Unknown secondary fields are retained explicitly.
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectileLight {
    pub radius: u32,
    pub color: u32,
    pub flicker: Option<u32>,
    pub unmodeled_fields: BTreeMap<String, Value>,
}

/// One parsed missile manifest entry including all actual metadata fields.
#[derive(Debug, Clone, PartialEq)]
pub struct MissileSheet {
    token: String,
    sheet: GridSheet,
    fps: ProjectileSourceFps,
    blend: ProjectileBlend,
    loop_range: Option<ProjectileLoopRange>,
    overlay: Option<String>,
    explosion: Option<String>,
    light: Option<ProjectileLight>,
    classes: Option<Vec<String>>,
    events: ProjectileEventPolicy,
    unmodeled_fields: BTreeMap<String, Value>,
}

impl MissileSheet {
    pub fn token(&self) -> &str {
        &self.token
    }

    pub fn sheet(&self) -> &GridSheet {
        &self.sheet
    }

    pub fn file(&self) -> &AssetRelPath {
        self.sheet.file()
    }

    pub fn directions(&self) -> u32 {
        self.sheet.directions()
    }

    pub fn frames_per_direction(&self) -> u32 {
        self.sheet.frames_per_direction()
    }

    pub fn frame_box(&self) -> FrameBox {
        self.sheet.frame_box()
    }

    pub fn fps(&self) -> ProjectileSourceFps {
        self.fps
    }

    pub fn blend(&self) -> &ProjectileBlend {
        &self.blend
    }

    pub fn loop_range(&self) -> Option<ProjectileLoopRange> {
        self.loop_range
    }

    pub fn overlay(&self) -> Option<&str> {
        self.overlay.as_deref()
    }

    pub fn explosion(&self) -> Option<&str> {
        self.explosion.as_deref()
    }

    pub fn light(&self) -> Option<&ProjectileLight> {
        self.light.as_ref()
    }

    pub fn classes(&self) -> Option<&[String]> {
        self.classes.as_deref()
    }

    pub fn events(&self) -> &ProjectileEventPolicy {
        &self.events
    }

    /// Unknown top-level fields preserved explicitly (deterministic key order).
    pub fn unmodeled_fields(&self) -> &BTreeMap<String, Value> {
        &self.unmodeled_fields
    }

    /// Build the value-carrying validated timing record for this sheet.
    ///
    /// Fails explicitly if the source `fps` is not an exact integer ratio or
    /// any geometry/loop/event invariant is invalid.
    pub fn asset_timing(&self) -> Result<ClassicProjectileAssetTiming, ProjectileAssetError> {
        let exact_fps = match self.fps {
            ProjectileSourceFps::Exact(rate) => rate,
            ProjectileSourceFps::UnsupportedNonInteger { raw } => {
                return Err(ProjectileAssetError::UnsupportedSourceFps {
                    token: self.token.clone(),
                    raw,
                });
            }
        };
        let timing = ClassicProjectileAssetTiming {
            asset_path: self.sheet.file().clone(),
            directions: self.sheet.directions(),
            frames_per_direction: self.sheet.frames_per_direction(),
            frame_box: self.sheet.frame_box(),
            fps: exact_fps,
            loop_range: self.loop_range,
            events: self.events.clone(),
        };
        timing.validate()?;
        Ok(timing)
    }

    /// Bounds-checked source reference for `(direction, frame)` using the
    /// existing `GridSheet::index_of` geometry. Direction is the sprite row
    /// (`0..directions`) and frame is the column (`0..framesPerDirection`).
    pub fn frame_source(
        &self,
        direction: u32,
        frame: u32,
    ) -> Result<SourceRef, ProjectileAssetError> {
        match self.sheet.index_of(direction, frame)? {
            SheetFrame::Drawable(source) => Ok(source),
            SheetFrame::Empty => Err(ProjectileAssetError::EmptyGridFrame { direction, frame }),
        }
    }

    /// Resolve one playback frame using the bounded asset policy and exact
    /// authoritative turn raw position.
    pub fn resolve_playback_frame(
        &self,
        profile: ClassicProjectileProfile,
        turn_raw: u16,
        elapsed_units: u64,
    ) -> Result<ClassicProjectileFrame, ProjectileAssetError> {
        let timing = self.asset_timing()?;
        self.resolve_playback_frame_with_timing(profile, &timing, turn_raw, elapsed_units)
    }

    fn resolve_playback_frame_with_timing(
        &self,
        profile: ClassicProjectileProfile,
        timing: &ClassicProjectileAssetTiming,
        turn_raw: u16,
        elapsed_units: u64,
    ) -> Result<ClassicProjectileFrame, ProjectileAssetError> {
        timing.validate()?;
        if self.token != profile.asset_token() || self.sheet.file().as_str() != profile.asset_path()
        {
            return Err(ProjectileAssetError::ProfileAssetMismatch {
                profile,
                expected_token: profile.asset_token(),
                expected_path: profile.asset_path(),
                actual_token: self.token.clone(),
                actual_path: self.sheet.file().as_str().to_string(),
            });
        }
        if timing.directions != PROJECTILE_SOURCE_DIRECTIONS {
            return Err(ProjectileAssetError::UnsupportedDirections {
                profile,
                directions: timing.directions,
            });
        }
        let frame = match profile {
            ClassicProjectileProfile::FireBolt | ClassicProjectileProfile::IceBolt => {
                timing.bounded_full_range_loop_frame(elapsed_units)?
            }
            ClassicProjectileProfile::ChargedBolt => {
                return Err(ProjectileAssetError::UnsupportedProjectilePlayback {
                    profile,
                    reason: "Charged Bolt loop 2..8 with overlay/light metadata is not normalized; no idle/firebolt/0..9 fallback"
                        .to_string(),
                });
            }
        };
        let direction = sprite_direction_for_turn(turn_raw);
        let source = self.frame_source(u32::from(direction), frame)?;
        Ok(ClassicProjectileFrame {
            profile,
            turn_raw,
            elapsed_units,
            direction,
            frame,
            source,
        })
    }
}

/// Parsed flat `missiles.json` document (`token -> sheet`).
#[derive(Debug, Clone, PartialEq)]
pub struct MissileManifest {
    sheets: BTreeMap<String, MissileSheet>,
}

impl MissileManifest {
    pub fn from_json_bytes(bytes: &[u8]) -> Result<Self, ProjectileAssetError> {
        let value: Value = serde_json::from_slice(bytes)
            .map_err(|error| ManifestError::Json(format!("{SUBJECT}: {error}")))?;
        Self::from_value(&value)
    }

    pub fn from_value(value: &Value) -> Result<Self, ProjectileAssetError> {
        let root = value
            .as_object()
            .ok_or(ManifestError::NotAnObject { subject: SUBJECT })?;
        let mut sheets = BTreeMap::new();
        for (token, sheet_value) in root {
            let sheet = MissileSheet::from_value(token, sheet_value)?;
            sheets.insert(token.clone(), sheet);
        }
        Ok(Self { sheets })
    }

    pub fn sheet(&self, token: &str) -> Option<&MissileSheet> {
        self.sheets.get(token)
    }

    pub fn sheets(&self) -> &BTreeMap<String, MissileSheet> {
        &self.sheets
    }
}

/// Value-carrying validated timing/layout metadata for one missile sheet.
///
/// `fps` is an exact positive reduced source rational preserved without a
/// float round-trip; loop start/end and the event policy are kept explicit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassicProjectileAssetTiming {
    pub asset_path: AssetRelPath,
    pub directions: u32,
    pub frames_per_direction: u32,
    pub frame_box: FrameBox,
    pub fps: ExactProjectileSourceFps,
    pub loop_range: Option<ProjectileLoopRange>,
    pub events: ProjectileEventPolicy,
}

impl ClassicProjectileAssetTiming {
    /// Revalidate all invariants for this value-carrying record.
    pub fn validate(&self) -> Result<(), ProjectileAssetError> {
        if self.directions == 0 {
            return Err(ProjectileAssetError::Geometry(
                GeometryError::ZeroDirections,
            ));
        }
        if self.frames_per_direction == 0 {
            return Err(ProjectileAssetError::Geometry(
                GeometryError::ZeroFramesPerDirection,
            ));
        }
        self.frame_box.validate()?;
        if self.fps.numerator() == 0 || self.fps.denominator() == 0 || !self.fps.is_reduced() {
            return Err(ProjectileAssetError::InvalidSourceFps {
                numerator: self.fps.numerator(),
                denominator: self.fps.denominator(),
            });
        }
        if let Some(loop_range) = self.loop_range
            && (loop_range.start > loop_range.end || loop_range.end >= self.frames_per_direction)
        {
            return Err(ProjectileAssetError::InvalidLoopRange {
                start: loop_range.start,
                end: loop_range.end,
                frames_per_direction: self.frames_per_direction,
            });
        }
        if let ProjectileEventPolicy::Declared(events) = &self.events {
            if events.len() > self.frames_per_direction as usize {
                return Err(ProjectileAssetError::InvalidEvents {
                    reason: "event count exceeds framesPerDirection".to_string(),
                });
            }
            for (&frame, &value) in events {
                if frame >= self.frames_per_direction || value == 0 {
                    return Err(ProjectileAssetError::InvalidEvents {
                        reason: format!(
                            "event frame {frame} value {value} is invalid for framesPerDirection {}",
                            self.frames_per_direction
                        ),
                    });
                }
            }
        }
        // Ensure page dimensions remain representable for this layout.
        let _ = self
            .frame_box
            .width
            .checked_mul(self.frames_per_direction)
            .ok_or(ProjectileAssetError::Geometry(
                GeometryError::DimensionOverflow,
            ))?;
        let _ = self.frame_box.height.checked_mul(self.directions).ok_or(
            ProjectileAssetError::Geometry(GeometryError::DimensionOverflow),
        )?;
        Ok(())
    }

    /// Bounded ASSET PLAYBACK frame policy for evidenced full-range loops.
    ///
    /// `frame = floor(elapsed_units * fps_num / (30000 * fps_den)) % fpd`
    /// with checked arithmetic over the authoritative integer clock. This is
    /// an asset playback policy for the real full-range-loop records, not a
    /// complete legacy animation-schedule proof. Non-full-range loops and
    /// declared events fail explicitly (Charged Bolt is never normalized to
    /// `0..=9`). Elapsed zero is a real explicit input yielding frame zero for
    /// a full-range loop; no clock means no implicit frame selection.
    pub fn bounded_full_range_loop_frame(
        &self,
        elapsed_units: u64,
    ) -> Result<u32, ProjectileAssetError> {
        self.validate()?;
        if elapsed_units > MAX_PROJECTILE_CLOCK_UNITS {
            return Err(ProjectileAssetError::ClockOutOfRange {
                units: elapsed_units,
                max: MAX_PROJECTILE_CLOCK_UNITS,
            });
        }
        let loop_range = self
            .loop_range
            .ok_or(ProjectileAssetError::UnsupportedLoopPlayback {
                frames_per_direction: self.frames_per_direction,
                loop_range: None,
            })?;
        if !loop_range.is_full_range(self.frames_per_direction) {
            return Err(ProjectileAssetError::UnsupportedLoopPlayback {
                frames_per_direction: self.frames_per_direction,
                loop_range: Some(loop_range),
            });
        }
        let event_count = self.events.event_count();
        if event_count != 0 {
            return Err(ProjectileAssetError::UnsupportedEventPlayback {
                event_count,
                frames_per_direction: self.frames_per_direction,
            });
        }
        let numerator = u128::from(elapsed_units)
            .checked_mul(u128::from(self.fps.numerator()))
            .ok_or(ProjectileAssetError::ArithmeticOverflow)?;
        let denominator = u128::from(PROJECTILE_CLOCK_UNITS_PER_SECOND)
            .checked_mul(u128::from(self.fps.denominator()))
            .ok_or(ProjectileAssetError::ArithmeticOverflow)?;
        if denominator == 0 {
            return Err(ProjectileAssetError::InvalidSourceFps {
                numerator: self.fps.numerator(),
                denominator: self.fps.denominator(),
            });
        }
        let frame_index = numerator
            .checked_div(denominator)
            .ok_or(ProjectileAssetError::ArithmeticOverflow)?;
        let frame = frame_index
            .checked_rem(u128::from(self.frames_per_direction))
            .ok_or(ProjectileAssetError::ArithmeticOverflow)?;
        u32::try_from(frame).map_err(|_| ProjectileAssetError::ArithmeticOverflow)
    }
}

/// Resolved missile frame: exact turn, derived 16-way sprite direction,
/// bounded frame index and bounds-checked source reference.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClassicProjectileFrame {
    pub profile: ClassicProjectileProfile,
    pub turn_raw: u16,
    pub elapsed_units: u64,
    pub direction: u8,
    pub frame: u32,
    pub source: SourceRef,
}

impl ClassicProjectileFrame {
    pub fn anchor(&self) -> (f32, f32) {
        self.source.anchor()
    }
}

/// Loaded bounded projectile asset: verified manifest metadata, decoded page
/// and validated timing for one curated profile.
#[derive(Debug, Clone, PartialEq)]
pub struct LoadedClassicProjectile {
    pub profile: ClassicProjectileProfile,
    pub sheet: MissileSheet,
    pub timing: ClassicProjectileAssetTiming,
    pub decoded_page: DecodedPng,
}

impl LoadedClassicProjectile {
    pub fn page_size(&self) -> PixelSize {
        self.decoded_page.image.size()
    }

    /// Bounds-checked frame source reference for direct geometry tests.
    pub fn frame_source(
        &self,
        direction: u32,
        frame: u32,
    ) -> Result<SourceRef, ProjectileAssetError> {
        self.sheet.frame_source(direction, frame)
    }

    /// Resolve playback frame from exact authoritative turn + elapsed clock.
    pub fn resolve_playback_frame(
        &self,
        turn_raw: u16,
        elapsed_units: u64,
    ) -> Result<ClassicProjectileFrame, ProjectileAssetError> {
        self.sheet.resolve_playback_frame_with_timing(
            self.profile,
            &self.timing,
            turn_raw,
            elapsed_units,
        )
    }

    /// Exact RGBA8 crop of one resolved frame from the original decoded page.
    ///
    /// The crop copies original pixel bytes row by row, with no color-space
    /// conversion, alpha modification, premultiplication, tint or synthetic
    /// padding.
    pub fn crop_frame_rgba8(
        &self,
        frame: &ClassicProjectileFrame,
    ) -> Result<Vec<u8>, ProjectileAssetError> {
        if frame.profile != self.profile {
            return Err(ProjectileAssetError::FrameProfileMismatch {
                expected: self.profile,
                actual: frame.profile,
            });
        }
        crop_rgba8_rect(&self.decoded_page.image, frame.source.source)
    }
}

/// Crop one exact RGBA8 rectangle out of an already-decoded page.
pub fn crop_rgba8_rect(image: &RgbaImage, rect: URect) -> Result<Vec<u8>, ProjectileAssetError> {
    let page_size = image.size();
    if !rect.is_within(page_size) {
        return Err(ProjectileAssetError::CropOutOfBounds { rect, page_size });
    }
    let row_bytes = usize::try_from(rect.width)
        .ok()
        .and_then(|w| w.checked_mul(4))
        .ok_or(ProjectileAssetError::ArithmeticOverflow)?;
    let total_bytes = row_bytes
        .checked_mul(
            usize::try_from(rect.height).map_err(|_| ProjectileAssetError::ArithmeticOverflow)?,
        )
        .ok_or(ProjectileAssetError::ArithmeticOverflow)?;
    let mut output = Vec::with_capacity(total_bytes);
    let page_width =
        usize::try_from(image.width()).map_err(|_| ProjectileAssetError::ArithmeticOverflow)?;
    let pixels = image.pixels();
    let x_bytes = usize::try_from(rect.x)
        .ok()
        .and_then(|x| x.checked_mul(4))
        .ok_or(ProjectileAssetError::ArithmeticOverflow)?;
    for row in 0..rect.height {
        let y = rect
            .y
            .checked_add(row)
            .ok_or(ProjectileAssetError::ArithmeticOverflow)?;
        let row_start = usize::try_from(y)
            .ok()
            .and_then(|y| y.checked_mul(page_width))
            .and_then(|pixel| pixel.checked_mul(4))
            .and_then(|offset| offset.checked_add(x_bytes))
            .ok_or(ProjectileAssetError::ArithmeticOverflow)?;
        let row_end = row_start
            .checked_add(row_bytes)
            .ok_or(ProjectileAssetError::ArithmeticOverflow)?;
        let slice = pixels
            .get(row_start..row_end)
            .ok_or(ProjectileAssetError::CropOutOfBounds { rect, page_size })?;
        output.extend_from_slice(slice);
    }
    if output.len() != total_bytes {
        return Err(ProjectileAssetError::ArithmeticOverflow);
    }
    Ok(output)
}

/// Load one curated projectile profile from a validated classic pack.
///
/// The `missiles.json` manifest is read through the canonical
/// [`ClassicPackReader::read_verified_manifest`] path (provenance byte count
/// and SHA-256 verified), and the retained PNG page is read and decoded
/// through the existing bounded [`decode_grid_sheet_page`] helper which
/// checks the expected grid page dimensions. No filesystem or network access
/// and no `AssetServer` loader bypass exists here.
pub fn load_classic_projectile_asset<P: ClassicPackReader + ?Sized>(
    pack: &P,
    profile: ClassicProjectileProfile,
    max_file_bytes: u64,
    limits: PngDecodeLimits,
) -> Result<LoadedClassicProjectile, ProjectileAssetError> {
    let manifest_rel = AssetRelPath::parse(MISSILES_MANIFEST_PATH)?;
    let manifest_bytes = pack.read_verified_manifest(&manifest_rel, max_file_bytes)?;
    let manifest = MissileManifest::from_json_bytes(&manifest_bytes)?;
    let sheet = manifest
        .sheet(profile.asset_token())
        .ok_or(ManifestError::MissingField {
            subject: SUBJECT,
            field: profile.asset_token().to_string(),
        })?
        .clone();
    if sheet.file().as_str() != profile.asset_path() {
        return Err(ProjectileAssetError::ProfileAssetMismatch {
            profile,
            expected_token: profile.asset_token(),
            expected_path: profile.asset_path(),
            actual_token: sheet.token.clone(),
            actual_path: sheet.file().as_str().to_string(),
        });
    }
    let timing = sheet.asset_timing()?;
    if timing.directions != PROJECTILE_SOURCE_DIRECTIONS {
        return Err(ProjectileAssetError::UnsupportedDirections {
            profile,
            directions: timing.directions,
        });
    }
    // `decode_grid_sheet_page` reads the retained page, decodes RGBA8 and
    // validates the expected grid page dimensions via the canonical helper.
    let decoded_page = decode_grid_sheet_page(pack, sheet.sheet(), max_file_bytes, limits)?;
    Ok(LoadedClassicProjectile {
        profile,
        sheet,
        timing,
        decoded_page,
    })
}

/// Exact 16-way sprite direction for an authoritative `Turn` raw position.
///
/// Evidence: source `fn452(vx, vy, dirs)` maps
/// `atan2(vy - vx/2, vy + vx/2) - PI/4` through the `DirectionLut::Sixteen`
/// table; `d2s-classic-assets::direction` already preserves that formula and
/// table (`LUT16 = [4,8,0,9,5,10,1,11,6,12,2,13,7,14,3,15]`). The turn raw
/// angle is exact (`2*pi * raw / 65536`, clockwise from `+x`); the interval
/// boundaries below are the exact integer transitions of that evidenced
/// mapping, so no runtime `atan2`, velocity re-derivation or re-aiming is
/// introduced.
pub fn sprite_direction_for_turn(turn_raw: u16) -> u8 {
    let bucket: u8 = match turn_raw {
        0..=1033 => 12,
        1034..=3363 => 13,
        3364..=6700 => 14,
        6701..=12434 => 15,
        12435..=20333 => 0,
        20334..=26067 => 1,
        26068..=29404 => 2,
        29405..=31734 => 3,
        31735..=33801 => 4,
        33802..=36131 => 5,
        36132..=39468 => 6,
        39469..=45202 => 7,
        45203..=53101 => 8,
        53102..=58835 => 9,
        58836..=62172 => 10,
        62173..=64502 => 11,
        64503..=65535 => 12,
    };
    DirectionLut::Sixteen.table()[usize::from(bucket)]
}

impl MissileSheet {
    fn from_value(token: &str, value: &Value) -> Result<Self, ProjectileAssetError> {
        let obj = value
            .as_object()
            .ok_or(ManifestError::NotAnObject { subject: SUBJECT })?;
        let sheet = parse_grid_sheet(value)?;
        let fps = parse_source_fps(obj, token)?;
        // The generic parser stores the display f64; make sure it agrees with
        // our exact/source-preserving parse instead of silently disagreeing.
        match fps {
            ProjectileSourceFps::Exact(rate) => {
                let expected = f64::from(rate.numerator()) / f64::from(rate.denominator());
                if sheet.fps() != Some(expected) {
                    return Err(ManifestError::InvalidField {
                        subject: SUBJECT,
                        field: format!("{token}.fps"),
                        reason: format!(
                            "grid parser fps {:?} disagrees with exact source ratio {rate}",
                            sheet.fps()
                        ),
                    }
                    .into());
                }
            }
            ProjectileSourceFps::UnsupportedNonInteger { raw } => {
                if sheet.fps() != Some(raw) {
                    return Err(ManifestError::InvalidField {
                        subject: SUBJECT,
                        field: format!("{token}.fps"),
                        reason: format!(
                            "grid parser fps {:?} disagrees with preserved source value {raw}",
                            sheet.fps()
                        ),
                    }
                    .into());
                }
            }
        }
        let blend = parse_blend(obj, token)?;
        let loop_range = parse_loop(obj, token, sheet.frames_per_direction())?;
        let overlay = optional_string_field(obj, token, "overlay")?;
        let explosion = optional_string_field(obj, token, "explosion")?;
        let light = match obj.get("light") {
            None | Some(Value::Null) => None,
            Some(light_value) => Some(parse_light(light_value, token)?),
        };
        let classes = match obj.get("classes") {
            None | Some(Value::Null) => None,
            Some(classes_value) => Some(parse_classes(classes_value, token)?),
        };
        let events = match obj.get("events") {
            None | Some(Value::Null) => ProjectileEventPolicy::Absent,
            Some(Value::Object(map)) if map.is_empty() => ProjectileEventPolicy::ExplicitEmpty,
            Some(Value::Object(_)) => ProjectileEventPolicy::Declared(sheet.events().clone()),
            Some(_) => {
                return Err(ManifestError::InvalidField {
                    subject: SUBJECT,
                    field: format!("{token}.events"),
                    reason: "must be an object or null".to_string(),
                }
                .into());
            }
        };
        let mut unmodeled_fields = BTreeMap::new();
        for (key, field_value) in obj {
            if !KNOWN_SHEET_FIELDS.contains(&key.as_str()) {
                unmodeled_fields.insert(key.clone(), field_value.clone());
            }
        }
        Ok(Self {
            token: token.to_string(),
            sheet,
            fps,
            blend,
            loop_range,
            overlay,
            explosion,
            light,
            classes,
            events,
            unmodeled_fields,
        })
    }
}

const KNOWN_SHEET_FIELDS: &[&str] = &[
    "file",
    "directions",
    "framesPerDirection",
    "frameWidth",
    "frameHeight",
    "originX",
    "originY",
    "fps",
    "events",
    "shadow",
    "blend",
    "loopStart",
    "loopEnd",
    "overlay",
    "explosion",
    "light",
    "classes",
];

fn parse_source_fps(
    obj: &Map<String, Value>,
    token: &str,
) -> Result<ProjectileSourceFps, ProjectileAssetError> {
    let value = obj.get("fps").ok_or_else(|| ManifestError::MissingField {
        subject: SUBJECT,
        field: format!("{token}.fps"),
    })?;
    if let Some(integer) = value.as_u64() {
        let numerator = u32::try_from(integer).map_err(|_| ManifestError::InvalidField {
            subject: SUBJECT,
            field: format!("{token}.fps"),
            reason: "fps exceeds u32".to_string(),
        })?;
        return Ok(ProjectileSourceFps::Exact(
            ExactProjectileSourceFps::from_integer(numerator).map_err(|_| {
                ManifestError::InvalidField {
                    subject: SUBJECT,
                    field: format!("{token}.fps"),
                    reason: "fps must be positive".to_string(),
                }
            })?,
        ));
    }
    if value.as_i64().is_some() {
        return Err(ManifestError::InvalidField {
            subject: SUBJECT,
            field: format!("{token}.fps"),
            reason: "fps must be a positive integer".to_string(),
        }
        .into());
    }
    if let Some(raw) = value.as_f64()
        && raw.is_finite()
        && raw > 0.0
    {
        return Ok(ProjectileSourceFps::UnsupportedNonInteger { raw });
    }
    Err(ManifestError::InvalidField {
        subject: SUBJECT,
        field: format!("{token}.fps"),
        reason: "fps must be a positive number".to_string(),
    }
    .into())
}

fn parse_blend(
    obj: &Map<String, Value>,
    token: &str,
) -> Result<ProjectileBlend, ProjectileAssetError> {
    let value = obj
        .get("blend")
        .ok_or_else(|| ManifestError::MissingField {
            subject: SUBJECT,
            field: format!("{token}.blend"),
        })?;
    let raw = value.as_str().ok_or_else(|| ManifestError::InvalidField {
        subject: SUBJECT,
        field: format!("{token}.blend"),
        reason: "must be a string".to_string(),
    })?;
    Ok(match raw {
        "add" => ProjectileBlend::Add,
        "normal" => ProjectileBlend::Normal,
        other => ProjectileBlend::Other(other.to_string()),
    })
}

fn parse_loop(
    obj: &Map<String, Value>,
    token: &str,
    frames_per_direction: u32,
) -> Result<Option<ProjectileLoopRange>, ProjectileAssetError> {
    let start = obj.get("loopStart");
    let end = obj.get("loopEnd");
    match (start, end) {
        (None, None) | (Some(Value::Null), Some(Value::Null)) => Ok(None),
        (Some(start_value), Some(end_value)) => {
            let start = parse_u32_value(start_value, token, "loopStart")?;
            let end = parse_u32_value(end_value, token, "loopEnd")?;
            let range = ProjectileLoopRange::new(start, end, frames_per_direction).map_err(|_| {
                ManifestError::InvalidField {
                    subject: SUBJECT,
                    field: format!("{token}.loopStart/loopEnd"),
                    reason: format!(
                        "loop {start}..={end} must satisfy start <= end < framesPerDirection {frames_per_direction}"
                    ),
                }
            })?;
            Ok(Some(range))
        }
        _ => Err(ManifestError::InvalidField {
            subject: SUBJECT,
            field: format!("{token}.loopStart/loopEnd"),
            reason: "loopStart and loopEnd must both be declared or both absent".to_string(),
        }
        .into()),
    }
}

fn parse_u32_value(value: &Value, token: &str, field: &str) -> Result<u32, ProjectileAssetError> {
    let raw = value.as_u64().ok_or_else(|| ManifestError::InvalidField {
        subject: SUBJECT,
        field: format!("{token}.{field}"),
        reason: "must be a non-negative integer".to_string(),
    })?;
    u32::try_from(raw).map_err(|_| {
        ProjectileAssetError::Manifest(ManifestError::InvalidField {
            subject: SUBJECT,
            field: format!("{token}.{field}"),
            reason: "exceeds u32".to_string(),
        })
    })
}

fn optional_string_field(
    obj: &Map<String, Value>,
    token: &str,
    field: &str,
) -> Result<Option<String>, ProjectileAssetError> {
    match obj.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => Ok(Some(value.clone())),
        Some(_) => Err(ManifestError::InvalidField {
            subject: SUBJECT,
            field: format!("{token}.{field}"),
            reason: "must be a string or null".to_string(),
        }
        .into()),
    }
}

fn parse_classes(value: &Value, token: &str) -> Result<Vec<String>, ProjectileAssetError> {
    let array = value
        .as_array()
        .ok_or_else(|| ManifestError::InvalidField {
            subject: SUBJECT,
            field: format!("{token}.classes"),
            reason: "must be an array of class strings".to_string(),
        })?;
    let mut classes = Vec::with_capacity(array.len());
    for item in array {
        let class = item.as_str().ok_or_else(|| ManifestError::InvalidField {
            subject: SUBJECT,
            field: format!("{token}.classes"),
            reason: "class entries must be strings".to_string(),
        })?;
        classes.push(class.to_string());
    }
    Ok(classes)
}

fn parse_light(value: &Value, token: &str) -> Result<ProjectileLight, ProjectileAssetError> {
    let obj = value
        .as_object()
        .ok_or_else(|| ManifestError::InvalidField {
            subject: SUBJECT,
            field: format!("{token}.light"),
            reason: "must be an object".to_string(),
        })?;
    let radius_value = obj
        .get("radius")
        .ok_or_else(|| ManifestError::InvalidField {
            subject: SUBJECT,
            field: format!("{token}.light.radius"),
            reason: "missing".to_string(),
        })?;
    let radius = parse_u32_value(radius_value, token, "light.radius")?;
    let color_value = obj
        .get("color")
        .ok_or_else(|| ManifestError::InvalidField {
            subject: SUBJECT,
            field: format!("{token}.light.color"),
            reason: "missing".to_string(),
        })?;
    let color = parse_u32_value(color_value, token, "light.color")?;
    let flicker = match obj.get("flicker") {
        None | Some(Value::Null) => None,
        Some(value) => Some(parse_u32_value(value, token, "light.flicker")?),
    };
    let mut unmodeled_fields = BTreeMap::new();
    for (key, field_value) in obj {
        if !matches!(key.as_str(), "radius" | "color" | "flicker") {
            unmodeled_fields.insert(key.clone(), field_value.clone());
        }
    }
    Ok(ProjectileLight {
        radius,
        color,
        flicker,
        unmodeled_fields,
    })
}

const fn gcd_u32(mut left: u32, mut right: u32) -> u32 {
    while right != 0 {
        let remainder = left % right;
        left = right;
        right = remainder;
    }
    left
}

/// Typed missile metadata, timing and frame resolution failure. Every failure
/// is explicit; there is no fallback frame, asset or guessed value.
#[derive(Debug)]
pub enum ProjectileAssetError {
    Asset(ClassicAssetError),
    Manifest(ManifestError),
    Geometry(GeometryError),
    Path(AssetPathError),
    UnsupportedProfileToken {
        token: String,
    },
    InvalidSourceFps {
        numerator: u32,
        denominator: u32,
    },
    UnsupportedSourceFps {
        token: String,
        raw: f64,
    },
    InvalidLoopRange {
        start: u32,
        end: u32,
        frames_per_direction: u32,
    },
    InvalidEvents {
        reason: String,
    },
    UnsupportedLoopPlayback {
        frames_per_direction: u32,
        loop_range: Option<ProjectileLoopRange>,
    },
    UnsupportedEventPlayback {
        event_count: usize,
        frames_per_direction: u32,
    },
    UnsupportedDirections {
        profile: ClassicProjectileProfile,
        directions: u32,
    },
    ProfileAssetMismatch {
        profile: ClassicProjectileProfile,
        expected_token: &'static str,
        expected_path: &'static str,
        actual_token: String,
        actual_path: String,
    },
    UnsupportedProjectilePlayback {
        profile: ClassicProjectileProfile,
        reason: String,
    },
    FrameProfileMismatch {
        expected: ClassicProjectileProfile,
        actual: ClassicProjectileProfile,
    },
    EmptyGridFrame {
        direction: u32,
        frame: u32,
    },
    CropOutOfBounds {
        rect: URect,
        page_size: PixelSize,
    },
    ClockOutOfRange {
        units: u64,
        max: u64,
    },
    ArithmeticOverflow,
}

impl fmt::Display for ProjectileAssetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Asset(error) => write!(f, "classic asset failure: {error}"),
            Self::Manifest(error) => write!(f, "missile manifest failure: {error}"),
            Self::Geometry(error) => write!(f, "missile geometry failure: {error}"),
            Self::Path(error) => write!(f, "missile asset path failure: {error}"),
            Self::UnsupportedProfileToken { token } => {
                write!(f, "unsupported projectile profile asset token {token:?}")
            }
            Self::InvalidSourceFps {
                numerator,
                denominator,
            } => write!(f, "invalid source fps rational {numerator}/{denominator}"),
            Self::UnsupportedSourceFps { token, raw } => write!(
                f,
                "missile {token} fps {raw} is a non-integer source value that cannot be preserved as an exact rational without guessing"
            ),
            Self::InvalidLoopRange {
                start,
                end,
                frames_per_direction,
            } => write!(
                f,
                "invalid missile loop {start}..={end} for framesPerDirection {frames_per_direction}"
            ),
            Self::InvalidEvents { reason } => write!(f, "invalid missile events: {reason}"),
            Self::UnsupportedLoopPlayback {
                frames_per_direction,
                loop_range,
            } => write!(
                f,
                "bounded full-range loop playback does not support loop {loop_range:?} for framesPerDirection {frames_per_direction}"
            ),
            Self::UnsupportedEventPlayback {
                event_count,
                frames_per_direction,
            } => write!(
                f,
                "bounded asset playback does not support {event_count} declared events (framesPerDirection {frames_per_direction})"
            ),
            Self::UnsupportedDirections {
                profile,
                directions,
            } => write!(
                f,
                "projectile profile {profile:?} requires 16 directions, manifest declares {directions}"
            ),
            Self::ProfileAssetMismatch {
                profile,
                expected_token,
                expected_path,
                actual_token,
                actual_path,
            } => write!(
                f,
                "projectile profile {profile:?} expects {expected_token}/{expected_path}, found {actual_token}/{actual_path}"
            ),
            Self::UnsupportedProjectilePlayback { profile, reason } => {
                write!(
                    f,
                    "projectile profile {profile:?} playback unsupported: {reason}"
                )
            }
            Self::FrameProfileMismatch { expected, actual } => write!(
                f,
                "resolved projectile frame profile {actual:?} does not match loaded profile {expected:?}"
            ),
            Self::EmptyGridFrame { direction, frame } => write!(
                f,
                "missile grid frame direction {direction} frame {frame} is unexpectedly empty"
            ),
            Self::CropOutOfBounds { rect, page_size } => write!(
                f,
                "missile crop {}x{}+{},{} leaves page {}x{}",
                rect.width, rect.height, rect.x, rect.y, page_size.width, page_size.height
            ),
            Self::ClockOutOfRange { units, max } => {
                write!(f, "projectile elapsed clock {units} exceeds bound {max}")
            }
            Self::ArithmeticOverflow => write!(f, "checked projectile arithmetic overflowed"),
        }
    }
}

impl std::error::Error for ProjectileAssetError {}

impl From<ClassicAssetError> for ProjectileAssetError {
    fn from(error: ClassicAssetError) -> Self {
        Self::Asset(error)
    }
}

impl From<ManifestError> for ProjectileAssetError {
    fn from(error: ManifestError) -> Self {
        Self::Manifest(error)
    }
}

impl From<GeometryError> for ProjectileAssetError {
    fn from(error: GeometryError) -> Self {
        Self::Geometry(error)
    }
}

impl From<AssetPathError> for ProjectileAssetError {
    fn from(error: AssetPathError) -> Self {
        Self::Path(error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture_sheet(token: &str, extra: Value) -> Value {
        let mut base = json!({
            "file": format!("sprites/missiles/{token}.png"),
            "directions": 16,
            "framesPerDirection": 5,
            "frameWidth": 116,
            "frameHeight": 66,
            "originX": 58,
            "originY": 76,
            "fps": 25,
            "blend": "add",
            "loopStart": 0,
            "loopEnd": 4
        });
        if let (Some(base_obj), Value::Object(extra_obj)) = (base.as_object_mut(), extra) {
            for (key, value) in extra_obj {
                base_obj.insert(key, value);
            }
        }
        base
    }

    fn fixture_manifest(profile: ClassicProjectileProfile, extra: Value) -> MissileManifest {
        let mut root = Map::new();
        root.insert(
            profile.asset_token().to_string(),
            fixture_sheet(profile.asset_token(), extra),
        );
        MissileManifest::from_value(&Value::Object(root)).unwrap()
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
        out
    }

    fn memory_pack_with_manifest(
        manifest: &Value,
        png_path: &str,
        png_bytes: &[u8],
    ) -> crate::source::MemoryClassicPack {
        let manifest_bytes = serde_json::to_vec(manifest).unwrap();
        let provenance = serde_json::to_vec(&json!({
            "probe": "Matching player-owned CLASSIC-install bounded test fixture",
            "build_pin": {"build": "test-build"},
            "run_status": {"exitCode": 0, "error": null},
            "checks": {
                "all_selected_manifests_present_and_valid_json": true,
                "all_selected_pinned_manifest_names_match": true
            },
            "parts": [{
                "part": "Projectile fixture",
                "manifests": [{
                    "path": "missiles.json",
                    "bytes": manifest_bytes.len(),
                    "sha256": crate::to_hex(&crate::sha256_bytes(&manifest_bytes))
                }],
                "media": [{"path": "sprites/missiles", "files": 1}]
            }]
        }))
        .unwrap();
        let mut pack = crate::MemoryClassicPack::from_provenance_bytes(&provenance).unwrap();
        let manifest_rel = AssetRelPath::parse("missiles.json").unwrap();
        pack.require_manifest(&manifest_rel).unwrap();
        let png_rel = AssetRelPath::parse(png_path).unwrap();
        pack.require_retained_file(&png_rel).unwrap();
        pack.stage_file(&manifest_rel, &manifest_bytes).unwrap();
        pack.stage_file(&png_rel, png_bytes).unwrap();
        pack.seal().unwrap();
        pack
    }

    #[test]
    fn profile_mapping_is_narrow_and_token_strict() {
        assert_eq!(ClassicProjectileProfile::FireBolt.asset_token(), "firebolt");
        assert_eq!(
            ClassicProjectileProfile::IceBolt.asset_path(),
            "sprites/missiles/icebolt.png"
        );
        for profile in ClassicProjectileProfile::ALL {
            assert_eq!(
                ClassicProjectileProfile::from_asset_token(profile.asset_token()).unwrap(),
                profile
            );
        }
        for bad in ["fire", "FireBolt", "fireBolt", "ice_bolt", "", "charged"] {
            assert!(matches!(
                ClassicProjectileProfile::from_asset_token(bad),
                Err(ProjectileAssetError::UnsupportedProfileToken { .. })
            ));
        }
    }

    #[test]
    fn parses_all_actual_missile_fields_and_preserves_unmodeled_values() {
        let value = fixture_manifest(
            ClassicProjectileProfile::ChargedBolt,
            json!({
                "framesPerDirection": 10,
                "frameWidth": 85,
                "frameHeight": 78,
                "originX": 41,
                "originY": 42,
                "loopStart": 2,
                "loopEnd": 8,
                "overlay": "lightning",
                "explosion": "teethexplode",
                "light": {"radius": 3, "color": 16777215, "flicker": 4, "unexpected": "kept"},
                "classes": ["sorceress"],
                "futureField": {"a": 1}
            }),
        );
        let sheet = value.sheet("chargedbolt").unwrap();
        assert_eq!(sheet.directions(), 16);
        assert_eq!(sheet.frames_per_direction(), 10);
        assert_eq!(sheet.frame_box().width, 85);
        assert_eq!(sheet.frame_box().height, 78);
        assert_eq!(sheet.frame_box().origin(), (41, 42));
        assert_eq!(
            sheet.fps(),
            ProjectileSourceFps::Exact(ExactProjectileSourceFps::new(25, 1).unwrap())
        );
        assert_eq!(*sheet.blend(), ProjectileBlend::Add);
        assert_eq!(
            sheet.loop_range(),
            Some(ProjectileLoopRange { start: 2, end: 8 })
        );
        assert_eq!(sheet.overlay(), Some("lightning"));
        assert_eq!(sheet.explosion(), Some("teethexplode"));
        let light = sheet.light().unwrap();
        assert_eq!(light.radius, 3);
        assert_eq!(light.color, 16_777_215);
        assert_eq!(light.flicker, Some(4));
        assert!(light.unmodeled_fields.contains_key("unexpected"));
        assert_eq!(sheet.classes(), Some(&["sorceress".to_string()][..]));
        assert!(sheet.unmodeled_fields().contains_key("futureField"));

        // Timing preserves Charged Bolt's 2..8 loop explicitly; it is never
        // normalized to 0..9.
        let timing = sheet.asset_timing().unwrap();
        assert_eq!(timing.directions, 16);
        assert_eq!(timing.frames_per_direction, 10);
        assert_eq!(timing.frame_box.origin(), (41, 42));
        assert_eq!(timing.fps.numerator(), 25);
        assert_eq!(timing.fps.denominator(), 1);
        assert_eq!(
            timing.loop_range,
            Some(ProjectileLoopRange { start: 2, end: 8 })
        );
        assert_eq!(timing.events, ProjectileEventPolicy::Absent);
        assert!(matches!(
            timing.bounded_full_range_loop_frame(0),
            Err(ProjectileAssetError::UnsupportedLoopPlayback {
                loop_range: Some(ProjectileLoopRange { start: 2, end: 8 }),
                ..
            })
        ));
    }

    #[test]
    fn non_integer_fps_and_events_and_bad_loops_are_typed_explicit_failures() {
        let non_integer =
            fixture_manifest(ClassicProjectileProfile::FireBolt, json!({"fps": 12.5}));
        let sheet = non_integer.sheet("firebolt").unwrap();
        assert_eq!(
            sheet.fps(),
            ProjectileSourceFps::UnsupportedNonInteger { raw: 12.5 }
        );
        assert!(matches!(
            sheet.asset_timing(),
            Err(ProjectileAssetError::UnsupportedSourceFps { raw, .. }) if raw == 12.5
        ));
        // A float that displays as 25 still has no exact integer JSON token
        // and is preserved explicitly rather than guessed.
        let float_25 = fixture_manifest(ClassicProjectileProfile::FireBolt, json!({"fps": 25.0}));
        assert!(matches!(
            float_25.sheet("firebolt").unwrap().fps(),
            ProjectileSourceFps::UnsupportedNonInteger { .. }
        ));

        let events = fixture_manifest(
            ClassicProjectileProfile::FireBolt,
            json!({"events": {"4": 1}}),
        );
        let events_sheet = events.sheet("firebolt").unwrap();
        assert_eq!(events_sheet.events().event_count(), 1);
        assert!(matches!(
            events_sheet
                .asset_timing()
                .unwrap()
                .bounded_full_range_loop_frame(0),
            Err(ProjectileAssetError::UnsupportedEventPlayback { event_count: 1, .. })
        ));
        let empty_events =
            fixture_manifest(ClassicProjectileProfile::FireBolt, json!({"events": {}}));
        assert_eq!(
            *empty_events.sheet("firebolt").unwrap().events(),
            ProjectileEventPolicy::ExplicitEmpty
        );

        let bad_loop_sheets = [
            {
                let mut value = fixture_sheet("firebolt", json!({}));
                value.as_object_mut().unwrap().remove("loopEnd");
                value
            },
            {
                let mut value = fixture_sheet("firebolt", json!({}));
                value.as_object_mut().unwrap().remove("loopStart");
                value
            },
            fixture_sheet("firebolt", json!({"loopStart": 3, "loopEnd": 2})),
            fixture_sheet("firebolt", json!({"loopStart": 0, "loopEnd": 5})),
        ];
        for bad_sheet in bad_loop_sheets {
            let mut root = Map::new();
            root.insert("firebolt".to_string(), bad_sheet);
            let err = MissileManifest::from_value(&Value::Object(root)).unwrap_err();
            assert!(matches!(err, ProjectileAssetError::Manifest(_)));
        }

        let normal = fixture_manifest(
            ClassicProjectileProfile::FireBolt,
            json!({"blend": "normal"}),
        );
        assert_eq!(
            *normal.sheet("firebolt").unwrap().blend(),
            ProjectileBlend::Normal
        );
        let other = fixture_manifest(
            ClassicProjectileProfile::FireBolt,
            json!({"blend": "multiply"}),
        );
        assert_eq!(
            *other.sheet("firebolt").unwrap().blend(),
            ProjectileBlend::Other("multiply".to_string())
        );
    }

    #[test]
    fn exact_source_fps_is_reduced_and_rejects_zero() {
        assert_eq!(
            ExactProjectileSourceFps::new(50, 2).unwrap(),
            ExactProjectileSourceFps::new(25, 1).unwrap()
        );
        assert_eq!(
            ExactProjectileSourceFps::from_integer(25)
                .unwrap()
                .numerator(),
            25
        );
        assert_eq!(
            ExactProjectileSourceFps::from_integer(25)
                .unwrap()
                .denominator(),
            1
        );
        assert!(matches!(
            ExactProjectileSourceFps::new(0, 1),
            Err(ProjectileAssetError::InvalidSourceFps { .. })
        ));
        assert!(matches!(
            ExactProjectileSourceFps::new(1, 0),
            Err(ProjectileAssetError::InvalidSourceFps { .. })
        ));
    }

    #[test]
    fn turn_to_sprite_direction_matches_evidenced_sixteen_lut_for_every_turn() {
        use std::f64::consts::TAU;
        let lut = DirectionLut::Sixteen;
        for raw in 0u32..=65535 {
            let turn = raw as u16;
            let theta = f64::from(raw) * TAU / 65536.0;
            let expected = lut.facing_direction(theta.cos(), theta.sin());
            assert_eq!(
                sprite_direction_for_turn(turn),
                expected,
                "turn {raw} expected sprite direction {expected}"
            );
        }
        // Explicit exact boundary transitions from the derived interval table.
        assert_eq!(sprite_direction_for_turn(0), 7);
        assert_eq!(sprite_direction_for_turn(1033), 7);
        assert_eq!(sprite_direction_for_turn(1034), 14);
        assert_eq!(sprite_direction_for_turn(8192), 15); // down-right
        assert_eq!(sprite_direction_for_turn(16384), 4); // down
        assert_eq!(sprite_direction_for_turn(32768), 5); // left
        assert_eq!(sprite_direction_for_turn(49152), 6); // up
        assert_eq!(sprite_direction_for_turn(65535), 7);
        assert_eq!(lut.order_index(7), Some(12));
    }

    #[test]
    fn bounded_asset_playback_frame_matches_checked_absolute_clock_policy() {
        // Fire Bolt fixture: 5 frames, 25 fps, full loop 0..4.
        let manifest = fixture_manifest(ClassicProjectileProfile::FireBolt, json!({}));
        let sheet = manifest.sheet("firebolt").unwrap();
        let timing = sheet.asset_timing().unwrap();
        // 25 fps at 30,000 units/s => 1200 units/frame; 5 frames => 6000.
        let cases = [
            (0u64, 0u32),
            (1, 0),
            (1199, 0),
            (1200, 1),
            (2399, 1),
            (2400, 2),
            (4799, 3),
            (4800, 4),
            (5999, 4),
            (6000, 0),
            (6001, 0),
            (7199, 0),
            (7200, 1),
            (12_000, 0),
            (12_001, 0),
            (6_000_000, 0),
            (6_000_001, 0),
            (6_001_200, 1),
            (MAX_PROJECTILE_CLOCK_UNITS, {
                // floor((2^53 - 1) * 25 / 30000) % 5 computed exactly.
                const NUMERATOR: u128 = (MAX_PROJECTILE_CLOCK_UNITS as u128) * 25;
                (NUMERATOR / 30_000 % 5) as u32
            }),
        ];
        for (elapsed, expected) in cases {
            assert_eq!(
                timing.bounded_full_range_loop_frame(elapsed).unwrap(),
                expected,
                "elapsed {elapsed}"
            );
        }
        assert!(matches!(
            timing.bounded_full_range_loop_frame(MAX_PROJECTILE_CLOCK_UNITS + 1),
            Err(ProjectileAssetError::ClockOutOfRange { .. })
        ));
        // Exact rational rate (25/2 fps => 2400 units/frame) uses exact
        // integer arithmetic without float rounding.
        let rational_timing = ClassicProjectileAssetTiming {
            fps: ExactProjectileSourceFps::new(25, 2).unwrap(),
            ..timing.clone()
        };
        assert_eq!(
            rational_timing.bounded_full_range_loop_frame(2399).unwrap(),
            0
        );
        assert_eq!(
            rational_timing.bounded_full_range_loop_frame(2400).unwrap(),
            1
        );
        assert_eq!(
            rational_timing
                .bounded_full_range_loop_frame(12_000)
                .unwrap(),
            0
        );
    }

    #[test]
    fn origin_above_frame_height_is_preserved_and_geometry_is_row_major() {
        let manifest = fixture_manifest(ClassicProjectileProfile::FireBolt, json!({}));
        let sheet = manifest.sheet("firebolt").unwrap();
        assert_eq!(sheet.frame_box().origin(), (58, 76));
        assert!(sheet.frame_box().origin_y > sheet.frame_box().height as i32);
        let anchor = sheet.frame_box().anchor();
        assert_eq!(anchor.0, 58.0 / 116.0);
        assert_eq!(anchor.1, 76.0 / 66.0);
        let source = sheet.frame_source(15, 4).unwrap();
        assert_eq!(source.source, URect::new(4 * 116, 15 * 66, 116, 66));
        assert_eq!(source.trim, URect::new(0, 0, 116, 66));
        assert_eq!(source.anchor(), anchor);
        assert!(
            sheet
                .frame_source(0, 5)
                .unwrap_err()
                .to_string()
                .contains("out of bounds")
        );
    }

    #[test]
    fn crop_preserves_exact_rgba_bytes_without_premultiply_or_tints() {
        // 3x2 page with distinct row-major RGBA pixels.
        let pixels: Vec<u8> = (0u8..24).collect();
        let image = RgbaImage::from_rgba8(3, 2, pixels.clone());
        let crop = crop_rgba8_rect(&image, URect::new(1, 0, 2, 2)).unwrap();
        assert_eq!(
            crop,
            vec![4, 5, 6, 7, 8, 9, 10, 11, 16, 17, 18, 19, 20, 21, 22, 23]
        );
        assert!(matches!(
            crop_rgba8_rect(&image, URect::new(2, 0, 2, 1)),
            Err(ProjectileAssetError::CropOutOfBounds { .. })
        ));
        assert!(matches!(
            crop_rgba8_rect(&image, URect::new(0, 0, 0, 1)),
            Err(ProjectileAssetError::CropOutOfBounds { .. })
        ));
    }

    #[test]
    fn memory_pack_loader_uses_verified_manifest_and_decodes_exact_frame() {
        // Synthetic tiny 16-direction x 2-frame RGBA page (4x32) with firebolt
        // path so the curated layout check is exercised without real media.
        let width = 4u32;
        let height = 32u32;
        let mut pixels = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            for x in 0..width {
                pixels.extend_from_slice(&[x as u8, y as u8, (x + y) as u8, 255]);
            }
        }
        let png_bytes = encode_rgba(width, height, &pixels);
        let mut root = Map::new();
        root.insert(
            "firebolt".to_string(),
            fixture_sheet(
                "firebolt",
                json!({
                    "framesPerDirection": 2,
                    "frameWidth": 2,
                    "frameHeight": 2,
                    "originX": 1,
                    "originY": 3,
                    "loopStart": 0,
                    "loopEnd": 1
                }),
            ),
        );
        let manifest_value = Value::Object(root);
        let pack =
            memory_pack_with_manifest(&manifest_value, "sprites/missiles/firebolt.png", &png_bytes);
        let loaded = load_classic_projectile_asset(
            &pack,
            ClassicProjectileProfile::FireBolt,
            4 * 1024 * 1024,
            PngDecodeLimits::default(),
        )
        .unwrap();
        assert_eq!(loaded.page_size(), PixelSize::new(4, 32));
        let frame = loaded.resolve_playback_frame(16384, 1200).unwrap();
        assert_eq!(frame.direction, 4); // down
        assert_eq!(frame.frame, 1);
        assert_eq!(frame.source.source, URect::new(2, 8, 2, 2));
        assert_eq!(frame.anchor(), (0.5, 1.5));
        let crop = loaded.crop_frame_rgba8(&frame).unwrap();
        let expected = crop_rgba8_rect(&loaded.decoded_page.image, URect::new(2, 8, 2, 2)).unwrap();
        assert_eq!(crop, expected);
        // Frame 1 at down row 4: y=8,9 and x=2,3 -> exact source bytes.
        assert_eq!(
            crop,
            vec![2, 8, 10, 255, 3, 8, 11, 255, 2, 9, 11, 255, 3, 9, 12, 255]
        );
    }

    #[test]
    fn charged_bolt_playback_is_explicitly_unsupported_for_all_inputs() {
        let manifest = fixture_manifest(
            ClassicProjectileProfile::ChargedBolt,
            json!({
                "framesPerDirection": 10,
                "frameWidth": 85,
                "frameHeight": 78,
                "originX": 41,
                "originY": 42,
                "loopStart": 2,
                "loopEnd": 8,
                "overlay": "lightning",
                "light": {"radius": 3, "color": 16777215, "flicker": 4}
            }),
        );
        let sheet = manifest.sheet("chargedbolt").unwrap();
        for turn in [0u16, 16384, 65535] {
            for elapsed in [0u64, 1200, 120_000] {
                match sheet.resolve_playback_frame(
                    ClassicProjectileProfile::ChargedBolt,
                    turn,
                    elapsed,
                ) {
                    Err(ProjectileAssetError::UnsupportedProjectilePlayback {
                        profile, ..
                    }) => {
                        assert_eq!(profile, ClassicProjectileProfile::ChargedBolt);
                    }
                    other => panic!("expected typed unsupported, got {other:?}"),
                }
            }
        }
        // Direct geometry stays available and exact (85x78 cell row-major).
        let source = sheet.frame_source(15, 9).unwrap();
        assert_eq!(source.source, URect::new(9 * 85, 15 * 78, 85, 78));
    }

    #[test]
    fn real_snapshot_projectile_opt_in() {
        let Ok(root) = std::env::var("D2S_CLASSIC_ASSETS_ROOT") else {
            eprintln!(
                "skipped real_snapshot_projectile_opt_in: D2S_CLASSIC_ASSETS_ROOT is not set"
            );
            return;
        };
        let root = std::path::PathBuf::from(root);
        let provenance = match std::env::var("D2S_CLASSIC_ASSETS_PROVENANCE") {
            Ok(path) => std::path::PathBuf::from(path),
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
        let pack = crate::LocalClassicPack::open(&root, &provenance)
            .expect("open provenance-verified local classic pack");
        let manifest_rel = AssetRelPath::parse(MISSILES_MANIFEST_PATH).unwrap();
        let manifest_bytes = pack
            .read_verified_manifest(&manifest_rel, crate::SLICE_MAX_FILE_BYTES)
            .expect("verified missiles.json manifest");
        assert_eq!(manifest_bytes.len(), 99_914);
        assert_eq!(
            crate::to_hex(&crate::sha256_bytes(&manifest_bytes)),
            "b35b176e831f3a2068b9fdfa7cbe933f65897adf303e69ee877aedc09bfddce4"
        );
        let manifest = MissileManifest::from_json_bytes(&manifest_bytes).unwrap();
        assert_eq!(manifest.sheets().len(), 306);
        // Non-integer fps entries are preserved explicitly and never guessed.
        assert!(matches!(
            manifest.sheet("shout").unwrap().fps(),
            ProjectileSourceFps::UnsupportedNonInteger { raw } if raw == 12.5
        ));

        let expected = [
            (
                ClassicProjectileProfile::FireBolt,
                5u32,
                116u32,
                66u32,
                (58, 76),
                580u32,
                1056u32,
                52_302usize,
                "7a4278903fefe528452454986b3c4479d6f923159b3fcd6037bf1fa31b57d449",
                "d8c02aa43279ffb087ec40089a72aff1043ab11fa75528b97f2039068f07f16b",
                "9e650171bdcc12ca976c1cb134a7b2449bfcbc5e4105b7fa60555e4a2e3666d8",
                Some("fireexplode"),
                Some((7u32, 16_757_312u32, None)),
            ),
            (
                ClassicProjectileProfile::IceBolt,
                6,
                92,
                55,
                (46, 71),
                552,
                880,
                19_886,
                "12327143b716fd8643a3188272b79425335f34c262e65bcd82a97ee69c2b19a1",
                "8dc00f0de1346f4bef5ef08a5b15627c0325506c7ddfb223ac4d37713b131491",
                "843a42a1a0eeeac7e2fac836bebe06abdc263ffd601936b92ce2504788950dc9",
                Some("iceexplode"),
                Some((7u32, 5_329_407u32, None)),
            ),
            (
                ClassicProjectileProfile::ChargedBolt,
                10,
                85,
                78,
                (41, 42),
                850,
                1248,
                105_765,
                "e3d33cb3c847a2f7a556d8c14b38fbc0dd2002e80394b26dfb8f5c49a3401eab",
                "93ec4738f0c14728ae47dfc2052d2aa019b67a3f669225186e3fb5d2a7667ea5",
                "57362646063a5607c6e136b7c61302577283d5d97c495527698069fb0dda4216",
                None,
                Some((3u32, 16_777_215u32, Some(4u32))),
            ),
        ];

        for (
            profile,
            frames,
            frame_width,
            frame_height,
            origin,
            page_width,
            page_height,
            png_len,
            png_sha,
            rgba_sha,
            frames_sha,
            explosion,
            light,
        ) in expected
        {
            let loaded = load_classic_projectile_asset(
                &pack,
                profile,
                crate::SLICE_MAX_FILE_BYTES,
                PngDecodeLimits::default(),
            )
            .unwrap_or_else(|error| panic!("load {profile:?}: {error}"));
            let sheet = &loaded.sheet;
            assert_eq!(sheet.token(), profile.asset_token());
            assert_eq!(sheet.file().as_str(), profile.asset_path());
            assert_eq!(sheet.directions(), 16);
            assert_eq!(sheet.frames_per_direction(), frames);
            assert_eq!(sheet.frame_box().width, frame_width);
            assert_eq!(sheet.frame_box().height, frame_height);
            assert_eq!(sheet.frame_box().origin(), origin);
            assert_eq!(*sheet.blend(), ProjectileBlend::Add);
            assert_eq!(
                sheet.loop_range(),
                if profile == ClassicProjectileProfile::ChargedBolt {
                    Some(ProjectileLoopRange { start: 2, end: 8 })
                } else {
                    Some(ProjectileLoopRange {
                        start: 0,
                        end: frames - 1,
                    })
                }
            );
            assert_eq!(*sheet.events(), ProjectileEventPolicy::Absent);
            assert_eq!(sheet.explosion(), explosion);
            assert_eq!(
                sheet.overlay(),
                (profile == ClassicProjectileProfile::ChargedBolt).then_some("lightning")
            );
            let actual_light = sheet.light().unwrap();
            let (expected_radius, expected_color, expected_flicker) = light.unwrap();
            assert_eq!(actual_light.radius, expected_radius);
            assert_eq!(actual_light.color, expected_color);
            assert_eq!(actual_light.flicker, expected_flicker);
            assert!(actual_light.unmodeled_fields.is_empty());
            assert!(sheet.unmodeled_fields().is_empty());
            assert_eq!(
                sheet.fps(),
                ProjectileSourceFps::Exact(ExactProjectileSourceFps::from_integer(25).unwrap())
            );

            // Raw PNG bytes from the retained, provenance-guarded media read.
            let png_rel = AssetRelPath::parse(profile.asset_path()).unwrap();
            let png_bytes = pack
                .read_retained_file(&png_rel, crate::SLICE_MAX_FILE_BYTES)
                .expect("retained missile PNG");
            assert_eq!(png_bytes.len(), png_len);
            assert_eq!(crate::to_hex(&crate::sha256_bytes(&png_bytes)), png_sha);
            assert_eq!(loaded.page_size(), PixelSize::new(page_width, page_height));
            assert_eq!(
                loaded.decoded_page.encoding,
                crate::PngInputEncoding::Indexed {
                    bit_depth: 8,
                    has_trns: true
                }
            );

            // Real page pixel map is fixed; every pixel is binary alpha with
            // zero RGB under transparent pixels (which also documents the
            // exact straight-vs-premultiplied equivalence for these pages).
            let page_sha = crate::to_hex(&crate::sha256_bytes(loaded.decoded_page.image.pixels()));
            assert_eq!(page_sha, rgba_sha);
            for pixel in loaded.decoded_page.image.pixels().as_chunks::<4>().0 {
                assert!(pixel[3] == 0 || pixel[3] == 255);
                if pixel[3] == 0 {
                    assert_eq!(&pixel[..3], &[0, 0, 0]);
                }
            }

            // Every direction row and every frame column is decoded and
            // cropped exactly; no clamped origin and no cosmetic pixels.
            let mut all_frames = Vec::new();
            let mut unique_frames = std::collections::BTreeSet::new();
            for direction in 0..16u32 {
                for frame_index in 0..frames {
                    let source = loaded.frame_source(direction, frame_index).unwrap();
                    assert_eq!(source.source.x, frame_index * frame_width);
                    assert_eq!(source.source.y, direction * frame_height);
                    assert_eq!(source.source.width, frame_width);
                    assert_eq!(source.source.height, frame_height);
                    assert_eq!(source.trim, URect::new(0, 0, frame_width, frame_height));
                    let rect = source.source;
                    let start_x = (rect.x * 4) as usize;
                    let row_bytes = (frame_width * 4) as usize;
                    let stride_bytes = (page_width * 4) as usize;
                    let mut manual = Vec::with_capacity((frame_width * frame_height * 4) as usize);
                    for row in 0..frame_height {
                        let row_start = (rect.y + row) as usize * stride_bytes + start_x;
                        manual.extend_from_slice(
                            &loaded.decoded_page.image.pixels()[row_start..row_start + row_bytes],
                        );
                    }
                    let actual = crop_rgba8_rect(&loaded.decoded_page.image, rect).unwrap();
                    assert_eq!(actual, manual);
                    let opaque = actual
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .filter(|pixel| pixel[3] == 255)
                        .count();
                    let total_pixels = (frame_width * frame_height) as usize;
                    assert!(opaque > 0 && opaque < total_pixels);
                    unique_frames.insert(crate::sha256_bytes(&actual));
                    all_frames.extend_from_slice(&actual);
                }
            }
            assert_eq!(unique_frames.len(), (16 * frames) as usize);
            assert_eq!(crate::to_hex(&crate::sha256_bytes(&all_frames)), frames_sha);

            // Bounded playback/frame selection details.
            let timing = &loaded.timing;
            assert_eq!(timing.fps.numerator(), 25);
            assert_eq!(timing.fps.denominator(), 1);
            match profile {
                ClassicProjectileProfile::FireBolt | ClassicProjectileProfile::IceBolt => {
                    let period = frames * 1200;
                    for expected_turn in [(0u16, 7u8), (16384, 4), (32768, 5), (49152, 6)] {
                        let at_epoch = loaded.resolve_playback_frame(expected_turn.0, 0).unwrap();
                        assert_eq!(at_epoch.direction, expected_turn.1);
                        assert_eq!(at_epoch.frame, 0);
                        assert_eq!(
                            loaded
                                .resolve_playback_frame(expected_turn.0, 1199)
                                .unwrap()
                                .frame,
                            0
                        );
                        assert_eq!(
                            loaded
                                .resolve_playback_frame(expected_turn.0, 1200)
                                .unwrap()
                                .frame,
                            1
                        );
                        assert_eq!(
                            loaded
                                .resolve_playback_frame(expected_turn.0, u64::from(period))
                                .unwrap()
                                .frame,
                            0
                        );
                        assert_eq!(
                            loaded
                                .resolve_playback_frame(expected_turn.0, u64::from(period) + 1200)
                                .unwrap()
                                .frame,
                            1
                        );
                    }
                }
                ClassicProjectileProfile::ChargedBolt => {
                    assert!(matches!(
                        loaded.resolve_playback_frame(16384, 0),
                        Err(ProjectileAssetError::UnsupportedProjectilePlayback { .. })
                    ));
                }
            }
        }
        // Charged Bolt overlay is explicitly present and preserved.
        let charged = manifest.sheet("chargedbolt").unwrap();
        assert_eq!(charged.overlay(), Some("lightning"));
        assert_eq!(charged.explosion(), None);
        let fire = manifest.sheet("firebolt").unwrap();
        assert_eq!(fire.overlay(), None);
        let ice = manifest.sheet("icebolt").unwrap();
        assert_eq!(ice.overlay(), None);
    }
}
