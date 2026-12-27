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
//! # Primary-body playback policy (source-derived, bounded)
//!
//! Read-only archived source evidence (pinned build `20261224.1`, commit
//! `b9cdbd537`; `/Users/smurf/games/d2-survivors-web` is read-only) gives an
//! exact primary-body frame rule for all three curated opening projectiles.
//! The deminified `work/deminified/web/assets/itemArt-B-9yAROa.js` has SHA-256
//! `73f5066c1c6ae8f3bc6220ba4dbc74ca852be34fee670537f319a146cc27941d` (raw
//! extracted `42243854bb66193c53b4f4e10a9b9ce7376c95c2e26f4b6edc7c43caff1507b4`):
//! `fn464` (lines 9659-9668) computes an integer frame index from the sprite
//! `age` and manifest `fps`:
//!
//! ```text
//! raw = max(0, floor(age * fps))
//! if loop && raw >= loop[0]:
//!     raw = loop[0] + (raw - loop[0] + phase) % (loop[1] - loop[0] + 1)
//! else:
//!     raw = min(raw, framesPerDirection - 1)
//! ```
//!
//! `fn560` (lines 14354-14386) increments `age += dt` before selecting the
//! texture through `fn464(anim, direction, age)` with the default `phase = 0`
//! for world projectiles; `fn460`/`fn461` (lines 9595/9621) preserve the
//! manifest `loop: [loopStart, loopEnd]`. No JavaScript is executed, imported
//! or emulated here; this is typed Rust from the read-only source evidence
//! and the pinned snapshot manifest (SHA-256
//! `b35b176e831f3a2068b9fdfa7cbe933f65897adf303e69ee877aedc09bfddce4`).
//!
//! The closed profile geometry/loop layout and policy are validated exactly
//! (profile token, asset path, 16 directions, frame count, frame box + origin,
//! loop range and no declared events); the exact positive reduced source fps
//! rational is preserved and applied without a float round-trip (non-integer
//! JSON `fps` remains typed-unsupported):
//!
//! * Fire Bolt: 5 frames, `116x66` frame box, origin `(58, 76)`, loop `0..=4`
//!   => [`ProjectilePrimaryPlaybackPolicy::FullRange`].
//! * Ice Bolt: 6 frames, `92x55` frame box, origin `(46, 71)`, loop `0..=5`
//!   => [`ProjectilePrimaryPlaybackPolicy::FullRange`].
//! * Charged Bolt: 10 frames, `85x78` frame box, origin `(41, 42)`, loop
//!   `2..=8` => [`ProjectilePrimaryPlaybackPolicy::IntroThenLoop`] with
//!   `intro_end = 1`, `loop_start = 2`, `loop_end = 8`. Frames `0, 1` play
//!   once, then `2..=8` repeats inclusively; **frame 9 is never selected**
//!   even though its grid cell/geometry remains part of the retained sheet.
//!
//! With `frame_index` computed by exact checked integer arithmetic over the
//! authoritative integer clock domain of 30,000 units per second
//! (`frame_index = floor(elapsed_units * fps_numerator / (30000 * fps_denominator))`,
//! kept in `u128`), [`ClassicProjectileAssetTiming::primary_frame_index`]
//! selects:
//!
//! ```text
//! FullRange:       frame = frame_index % framesPerDirection
//! IntroThenLoop:   if frame_index < loop_start { frame = frame_index }
//!                  else { frame = loop_start
//!                         + (frame_index - loop_start) % (loop_end - loop_start + 1) }
//! ```
//!
//! `frame_index` is never negative, never cast/wrapped and the result stays
//! within `0..framesPerDirection`. For the real 25/1 source fps this is
//! 1,200 clock units per frame (for example 1000 -> frame 0, 2000 -> frame 1
//! for Charged Bolt; see tests for all boundaries). No wall clock, renderer
//! frame time, `Time` resource, interpolation `delta` or simulation residual
//! is read here: the caller must supply the authoritative absolute projectile
//! elapsed clock, and elapsed zero is an explicit input (never an implicit
//! fallback frame when no clock exists). Identical accepted elapsed values
//! always produce the identical frame index (pause/resume or keyframe never
//! resets phase); a large keyframe age selects the phase-correct frame.
//! Canonical elapsed/lifetime and positive-remaining validation stays in the
//! presentation protocol/host; this module consumes only the accepted
//! absolute elapsed units and invents no whole-tick lifetime rule.
//!
//! This is an evidence-bounded asset-playback rule for the three actual source
//! records only. It is not a legacy replay-parity claim and it does not
//! extrapolate other missile kinds, secondary effects or non-integer source
//! fps values (non-integer JSON `fps` remains explicitly unsupported).
//!
//! # Legacy full-range policy retained
//!
//! [`ClassicProjectileAssetTiming::bounded_full_range_loop_frame`] and
//! [`MissileSheet::resolve_playback_frame`] keep their previously reviewed
//! full-range-only semantics: Fire/Ice full-range loops resolve there and
//! Charged Bolt remains a typed
//! [`ProjectileAssetError::UnsupportedProjectilePlayback`] on that legacy
//! path. The source-supported Charged Bolt primary-body path is exposed only
//! through the explicit [`ProjectilePrimaryPlaybackPolicy`],
//! [`ClassicProjectileAssetTiming::primary_playback_policy`],
//! [`ClassicProjectileAssetTiming::primary_frame_index`],
//! [`MissileSheet::resolve_primary_frame`] and
//! [`LoadedClassicProjectile::resolve_primary_frame`] APIs; it never weakens
//! the full-range guards.
//!
//! # Explicitly not modeled / deferred
//!
//! Primary-body frame selection is not whole-effect support. The source's
//! secondary `explosion` and `overlay` effects spawned on hit (`_se` lines
//! 15063-15070 via `fn580`), their animation, and the `light` metadata
//! (including Charged Bolt's `flicker`) are preserved verbatim but not
//! rendered or scheduled here. `blend`, additive/premultiplied upload,
//! source color space and GPU/material compositing are also outside this
//! crate's frame/geometry scope; no GPU material, shader or live-scene claim
//! is made, and the original PNG pixels remain the unmodified source data
//! (no premultiply, tint, color conversion or palette rewrite here).
//!
//! # Orientation and geometry
//!
//! Projectile sprite direction is derived from the exact previous
//! authoritative `Turn` raw position (`0..=65535`, `0 = +x` clockwise in
//! screen right/down coordinates) through the evidenced `DirectionLut::Sixteen`
//! table. The mapping from turn position to the 16 angular buckets is a
//! deterministic integer interval table; no runtime `atan2`, no velocity
//! re-derivation and no snapping/re-aiming is performed here.
//!
//! Frame indexing is `row = direction`, `column = frame` over the actual
//! [`GridSheet`] frame box; `originY` values greater than the frame height
//! (Fire `76 > 66`, Ice `71 > 55`) are preserved exactly and never clamped.
//! [`ProjectileFramePlacement`] is a pure image-down logical-pixel helper
//! (`+x` right, `+y` down): it never silently converts to a Y-up renderer
//! space. [`LoadedClassicProjectile::crop_frame_rgba8`] copies exact original
//! RGBA8 bytes; [`LoadedClassicProjectile::page_rgba8_sha256`] and
//! [`LoadedClassicProjectile::frame_rgba8_sha256`] expose digests of those
//! existing buffers without storing duplicate image bytes.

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

    /// Exact closed source layout and primary-body policy evidence for this
    /// profile from the pinned archived snapshot (build `20261224.1`, commit
    /// `b9cdbd537`).
    ///
    /// Fire Bolt: 16 directions, 5 frames, `116x66` frame box, origin
    /// `(58, 76)`, loop `0..=4` -> [`ProjectilePrimaryPlaybackPolicy::FullRange`].
    /// Ice Bolt: 16 directions, 6 frames, `92x55` frame box, origin
    /// `(46, 71)`, loop `0..=5` -> [`ProjectilePrimaryPlaybackPolicy::FullRange`].
    /// Charged Bolt: 16 directions, 10 frames, `85x78` frame box, origin
    /// `(41, 42)`, loop `2..=8` -> [`ProjectilePrimaryPlaybackPolicy::IntroThenLoop`]
    /// with intro frames `0, 1` then loop `2..=8` (frame 9 never selected).
    pub const fn primary_source_layout(self) -> ProjectilePrimarySourceLayout {
        match self {
            Self::FireBolt => ProjectilePrimarySourceLayout {
                directions: PROJECTILE_SOURCE_DIRECTIONS,
                frames_per_direction: 5,
                frame_box: FrameBox {
                    width: 116,
                    height: 66,
                    origin_x: 58,
                    origin_y: 76,
                },
                loop_range: ProjectileLoopRange { start: 0, end: 4 },
                policy: ProjectilePrimaryPlaybackPolicy::FullRange,
            },
            Self::IceBolt => ProjectilePrimarySourceLayout {
                directions: PROJECTILE_SOURCE_DIRECTIONS,
                frames_per_direction: 6,
                frame_box: FrameBox {
                    width: 92,
                    height: 55,
                    origin_x: 46,
                    origin_y: 71,
                },
                loop_range: ProjectileLoopRange { start: 0, end: 5 },
                policy: ProjectilePrimaryPlaybackPolicy::FullRange,
            },
            Self::ChargedBolt => ProjectilePrimarySourceLayout {
                directions: PROJECTILE_SOURCE_DIRECTIONS,
                frames_per_direction: 10,
                frame_box: FrameBox {
                    width: 85,
                    height: 78,
                    origin_x: 41,
                    origin_y: 42,
                },
                loop_range: ProjectileLoopRange { start: 2, end: 8 },
                policy: ProjectilePrimaryPlaybackPolicy::IntroThenLoop {
                    intro_end: 1,
                    loop_start: 2,
                    loop_end: 8,
                },
            },
        }
    }
}

/// Typed primary-body playback policy derived from archived source `fn464`
/// for the three closed opening projectile profiles.
///
/// This is an evidence-bounded asset-playback policy, not a full animation or
/// effect schedule claim. `phase` is always `0` for world projectiles in the
/// archived source (`fn560` calls `fn464` without a phase argument), so no
/// random or per-entity phase is represented here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProjectilePrimaryPlaybackPolicy {
    /// `loopStart = 0`, `loopEnd = framesPerDirection - 1`: all source frames
    /// `0..=framesPerDirection-1` loop (Fire Bolt `0..=4`, Ice Bolt `0..=5`).
    FullRange,
    /// Frames `0..=intro_end` play once in order, then the inclusive loop
    /// `loop_start..=loop_end` repeats. Charged Bolt is
    /// `IntroThenLoop { intro_end: 1, loop_start: 2, loop_end: 8 }` with 10
    /// frames, so frame 9 is never selected.
    IntroThenLoop {
        intro_end: u32,
        loop_start: u32,
        loop_end: u32,
    },
}

/// Exact closed source layout for one curated opening projectile profile,
/// preserved from the pinned `missiles.json` (manifest SHA-256
/// `b35b176e831f3a2068b9fdfa7cbe933f65897adf303e69ee877aedc09bfddce4`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ProjectilePrimarySourceLayout {
    pub directions: u32,
    pub frames_per_direction: u32,
    pub frame_box: FrameBox,
    pub loop_range: ProjectileLoopRange,
    pub policy: ProjectilePrimaryPlaybackPolicy,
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

    /// Resolve one legacy bounded full-range playback frame using the exact
    /// authoritative turn raw position.
    ///
    /// This previously reviewed API keeps its earlier semantics: only
    /// Fire Bolt and Ice Bolt full-range loops resolve; Charged Bolt stays a
    /// typed [`ProjectileAssetError::UnsupportedProjectilePlayback`] on this
    /// path. Use [`Self::resolve_primary_frame`] for the source-derived
    /// Charged Bolt primary-body policy.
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
        self.ensure_profile_identity(profile)?;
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
                    reason: "Charged Bolt loop 2..8 with overlay/light metadata is not normalized on the legacy full-range API; use resolve_primary_frame for the source-derived primary policy"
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

    /// Validate the exact closed source layout for `profile` and return its
    /// typed primary-body playback policy.
    ///
    /// Fire Bolt / Ice Bolt require the actual full-range loops
    /// (`0..=4` / `0..=5`) and resolve to
    /// [`ProjectilePrimaryPlaybackPolicy::FullRange`]. Charged Bolt requires
    /// its actual `2..=8` loop over 10 frames and resolves to
    /// [`ProjectilePrimaryPlaybackPolicy::IntroThenLoop`] (frames `0, 1` once
    /// then `2..=8` inclusive; frame 9 never selected). Any token/path,
    /// direction, frame count, frame box/origin, loop range or event mismatch
    /// fails explicitly rather than applying a generic or guessed layout.
    pub fn primary_playback_policy(
        &self,
        profile: ClassicProjectileProfile,
    ) -> Result<ProjectilePrimaryPlaybackPolicy, ProjectileAssetError> {
        let timing = self.asset_timing()?;
        self.ensure_profile_identity(profile)?;
        timing.primary_playback_policy(profile)
    }

    /// Resolve one source-derived primary-body frame from the exact
    /// authoritative turn raw position and absolute elapsed clock.
    ///
    /// This supports all three closed profiles, including Charged Bolt's
    /// source `IntroThenLoop` primary rule, while returning the same
    /// validated grid [`SourceRef`] geometry as the legacy resolver. It does
    /// not add secondary effect, blend or color-space support.
    pub fn resolve_primary_frame(
        &self,
        profile: ClassicProjectileProfile,
        turn_raw: u16,
        elapsed_units: u64,
    ) -> Result<ClassicProjectileFrame, ProjectileAssetError> {
        let timing = self.asset_timing()?;
        self.resolve_primary_frame_with_timing(profile, &timing, turn_raw, elapsed_units)
    }

    fn resolve_primary_frame_with_timing(
        &self,
        profile: ClassicProjectileProfile,
        timing: &ClassicProjectileAssetTiming,
        turn_raw: u16,
        elapsed_units: u64,
    ) -> Result<ClassicProjectileFrame, ProjectileAssetError> {
        timing.validate()?;
        self.ensure_profile_identity(profile)?;
        let policy = timing.primary_playback_policy(profile)?;
        let frame = timing.primary_frame_index(policy, elapsed_units)?;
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

    fn ensure_profile_identity(
        &self,
        profile: ClassicProjectileProfile,
    ) -> Result<(), ProjectileAssetError> {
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
        Ok(())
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
        let frame_index = self.source_frame_index(elapsed_units)?;
        let frame = frame_index
            .checked_rem(u128::from(self.frames_per_direction))
            .ok_or(ProjectileAssetError::ArithmeticOverflow)?;
        u32::try_from(frame).map_err(|_| ProjectileAssetError::ArithmeticOverflow)
    }

    /// Validate the exact closed source layout for `profile` and return its
    /// typed source-derived primary-body playback policy.
    ///
    /// This is the evidence-bounded policy from archived `fn464` for the
    /// pinned snapshot records; it is not a generic layout normalizer. The
    /// asset path, direction count, frame count, full frame box + origin,
    /// loop range and event policy must all match the closed profile. Exact
    /// positive reduced `fps` is preserved and used as a rational without a
    /// float round-trip (non-integer manifest fps is rejected earlier by
    /// [`MissileSheet::asset_timing`]).
    pub fn primary_playback_policy(
        &self,
        profile: ClassicProjectileProfile,
    ) -> Result<ProjectilePrimaryPlaybackPolicy, ProjectileAssetError> {
        self.validate()?;
        let expected = profile.primary_source_layout();
        if self.asset_path.as_str() != profile.asset_path() {
            return Err(ProjectileAssetError::PrimaryProfileLayoutMismatch {
                profile,
                field: "assetPath",
                expected: profile.asset_path().to_string(),
                actual: self.asset_path.as_str().to_string(),
            });
        }
        if self.directions != expected.directions {
            return Err(ProjectileAssetError::UnsupportedDirections {
                profile,
                directions: self.directions,
            });
        }
        if self.frames_per_direction != expected.frames_per_direction {
            return Err(ProjectileAssetError::PrimaryProfileLayoutMismatch {
                profile,
                field: "framesPerDirection",
                expected: expected.frames_per_direction.to_string(),
                actual: self.frames_per_direction.to_string(),
            });
        }
        if self.frame_box != expected.frame_box {
            return Err(ProjectileAssetError::PrimaryProfileLayoutMismatch {
                profile,
                field: "frameBox",
                expected: format_frame_box(expected.frame_box),
                actual: format_frame_box(self.frame_box),
            });
        }
        if self.loop_range != Some(expected.loop_range) {
            return Err(ProjectileAssetError::PrimaryProfileLayoutMismatch {
                profile,
                field: "loopRange",
                expected: format_loop_range(Some(expected.loop_range)),
                actual: format_loop_range(self.loop_range),
            });
        }
        let event_count = self.events.event_count();
        if event_count != 0 {
            return Err(ProjectileAssetError::UnsupportedEventPlayback {
                event_count,
                frames_per_direction: self.frames_per_direction,
            });
        }
        self.validate_primary_policy(expected.policy)?;
        Ok(expected.policy)
    }

    /// Compute the exact source-derived primary-body frame index for `policy`
    /// from the absolute authoritative elapsed clock (`30_000` units/second).
    ///
    /// The policy must match this timing's validated loop/frame metadata; a
    /// mismatched or malformed policy is a typed error rather than a generic
    /// override. The source `frame_index` is computed in `u128` and is never
    /// negative or wrapped; `FullRange` selects `frame_index %
    /// framesPerDirection`, and `IntroThenLoop` selects the intro frame while
    /// `frame_index < loop_start`, otherwise `loop_start + ((frame_index -
    /// loop_start) % (loop_end - loop_start + 1))` (inclusive loop). Result
    /// values are always bounded to `0..framesPerDirection`.
    pub fn primary_frame_index(
        &self,
        policy: ProjectilePrimaryPlaybackPolicy,
        elapsed_units: u64,
    ) -> Result<u32, ProjectileAssetError> {
        self.validate()?;
        if elapsed_units > MAX_PROJECTILE_CLOCK_UNITS {
            return Err(ProjectileAssetError::ClockOutOfRange {
                units: elapsed_units,
                max: MAX_PROJECTILE_CLOCK_UNITS,
            });
        }
        let event_count = self.events.event_count();
        if event_count != 0 {
            return Err(ProjectileAssetError::UnsupportedEventPlayback {
                event_count,
                frames_per_direction: self.frames_per_direction,
            });
        }
        self.validate_primary_policy(policy)?;
        let frame_index = self.source_frame_index(elapsed_units)?;
        match policy {
            ProjectilePrimaryPlaybackPolicy::FullRange => {
                let frame = frame_index
                    .checked_rem(u128::from(self.frames_per_direction))
                    .ok_or(ProjectileAssetError::ArithmeticOverflow)?;
                u32::try_from(frame).map_err(|_| ProjectileAssetError::ArithmeticOverflow)
            }
            ProjectilePrimaryPlaybackPolicy::IntroThenLoop {
                loop_start,
                loop_end,
                ..
            } => {
                let loop_start = u128::from(loop_start);
                if frame_index < loop_start {
                    u32::try_from(frame_index).map_err(|_| ProjectileAssetError::ArithmeticOverflow)
                } else {
                    let span = u128::from(loop_end)
                        .checked_sub(loop_start)
                        .and_then(|span| span.checked_add(1))
                        .ok_or(ProjectileAssetError::ArithmeticOverflow)?;
                    let offset = frame_index
                        .checked_sub(loop_start)
                        .and_then(|relative| relative.checked_rem(span))
                        .ok_or(ProjectileAssetError::ArithmeticOverflow)?;
                    let frame = loop_start
                        .checked_add(offset)
                        .ok_or(ProjectileAssetError::ArithmeticOverflow)?;
                    u32::try_from(frame).map_err(|_| ProjectileAssetError::ArithmeticOverflow)
                }
            }
        }
    }

    fn validate_primary_policy(
        &self,
        policy: ProjectilePrimaryPlaybackPolicy,
    ) -> Result<(), ProjectileAssetError> {
        let invalid = |reason: &'static str| -> Result<(), ProjectileAssetError> {
            Err(ProjectileAssetError::InvalidPrimaryPlaybackPolicy {
                policy,
                frames_per_direction: self.frames_per_direction,
                reason,
            })
        };
        match policy {
            ProjectilePrimaryPlaybackPolicy::FullRange => {
                let is_full_range = self
                    .loop_range
                    .is_some_and(|range| range.is_full_range(self.frames_per_direction));
                if !is_full_range {
                    return invalid("FullRange requires loopRange 0..=framesPerDirection-1");
                }
            }
            ProjectilePrimaryPlaybackPolicy::IntroThenLoop {
                intro_end,
                loop_start,
                loop_end,
            } => {
                if intro_end.checked_add(1) != Some(loop_start) {
                    return invalid("IntroThenLoop requires loop_start == intro_end + 1");
                }
                if loop_start > loop_end {
                    return invalid("IntroThenLoop requires loop_start <= loop_end");
                }
                if loop_end >= self.frames_per_direction {
                    return invalid("IntroThenLoop loop_end must be < framesPerDirection");
                }
                let expected_range = ProjectileLoopRange {
                    start: loop_start,
                    end: loop_end,
                };
                if self.loop_range != Some(expected_range) {
                    return invalid(
                        "IntroThenLoop policy loop range must equal the timing loopRange",
                    );
                }
            }
        }
        Ok(())
    }

    fn source_frame_index(&self, elapsed_units: u64) -> Result<u128, ProjectileAssetError> {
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
        numerator
            .checked_div(denominator)
            .ok_or(ProjectileAssetError::ArithmeticOverflow)
    }
}

fn format_frame_box(frame_box: FrameBox) -> String {
    format!(
        "{}x{}+{}, {}",
        frame_box.width, frame_box.height, frame_box.origin_x, frame_box.origin_y
    )
}

fn format_loop_range(loop_range: Option<ProjectileLoopRange>) -> String {
    match loop_range {
        Some(range) => format!("{}..={}", range.start, range.end),
        None => "none".to_string(),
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

    /// Full untrimmed source frame box (dimensions and origin anchor).
    pub fn frame_box(&self) -> FrameBox {
        self.source.frame_box
    }

    /// Pure image-down logical placement of this resolved frame anchored at
    /// `anchor` (one logical pixel per source pixel). See
    /// [`ProjectileFramePlacement`]; no Y-up renderer conversion is performed.
    pub fn placement_at(
        &self,
        anchor: (f32, f32),
    ) -> Result<ProjectileFramePlacement, ProjectileAssetError> {
        ProjectileFramePlacement::from_frame_box(self.source.frame_box, anchor)
    }
}

/// Pure logical placement of one source frame box anchored at a projectile
/// world point.
///
/// Coordinates are explicitly the source Classic logical **image-down**
/// space: `+x` right, `+y` down, one unit per source pixel. The frame box
/// origin `(origin_x, origin_y)` coincides with the projectile anchor/world
/// point, so the full frame box's image-down corners are:
///
/// * upper-left `(anchor_x - origin_x, anchor_y - origin_y)`
/// * lower-right `(anchor_x - origin_x + width, anchor_y - origin_y + height)`
/// * center `anchor + (width/2 - origin_x, height/2 - origin_y)`
///
/// Evidence: archived `fn593` (line 15081) creates the sprite with anchor
/// `(originX/frameWidth, originY/frameHeight)` and `fn554` (line 14214) sets
/// the projectile sprite position to the authoritative projectile `(x, y)`;
/// the same point is used by source collision (`_se`). Origins are preserved
/// exactly, including `origin_y > frame_height` (Fire `76 > 66`, Ice
/// `71 > 55`); nothing is clamped, normalized or wrapped. No conversion to a
/// Y-up renderer space is performed here; a renderer using Y-up must apply
/// its own declared inversion instead of treating these image-down values as
/// Y-up.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProjectileFramePlacement {
    /// Authoritative projectile anchor point in image-down logical pixels.
    pub anchor: (f32, f32),
    /// Full frame-box center relative to the anchor in image-down pixels
    /// (`width/2 - origin_x`, `height/2 - origin_y`).
    pub center_offset: (f32, f32),
    /// Full frame-box center in image-down logical pixels.
    pub center: (f32, f32),
    /// Full frame-box upper-left corner in image-down logical pixels.
    pub top_left: (f32, f32),
    /// Full frame-box lower-right corner in image-down logical pixels.
    pub bottom_right: (f32, f32),
    /// Full frame-box pixel dimensions (`width x height`).
    pub size: PixelSize,
}

impl ProjectileFramePlacement {
    /// Compute image-down logical placement for `frame_box` at `anchor`.
    ///
    /// Arithmetic is performed in `f64` from exact integer metadata and then
    /// converted to `f32`; a non-finite anchor or unrepresentable result
    /// fails explicitly.
    pub fn from_frame_box(
        frame_box: FrameBox,
        anchor: (f32, f32),
    ) -> Result<Self, ProjectileAssetError> {
        if !anchor.0.is_finite() || !anchor.1.is_finite() {
            return Err(ProjectileAssetError::NonFinitePlacement { subject: "anchor" });
        }
        frame_box.validate()?;
        let anchor_x = f64::from(anchor.0);
        let anchor_y = f64::from(anchor.1);
        let center_offset_x = f64::from(frame_box.width) / 2.0 - f64::from(frame_box.origin_x);
        let center_offset_y = f64::from(frame_box.height) / 2.0 - f64::from(frame_box.origin_y);
        let center_x = anchor_x + center_offset_x;
        let center_y = anchor_y + center_offset_y;
        let top_left_x = anchor_x - f64::from(frame_box.origin_x);
        let top_left_y = anchor_y - f64::from(frame_box.origin_y);
        let bottom_right_x = top_left_x + f64::from(frame_box.width);
        let bottom_right_y = top_left_y + f64::from(frame_box.height);
        let center_offset = (
            finite_f32(center_offset_x, "center offset x")?,
            finite_f32(center_offset_y, "center offset y")?,
        );
        let center = (
            finite_f32(center_x, "center x")?,
            finite_f32(center_y, "center y")?,
        );
        let top_left = (
            finite_f32(top_left_x, "top-left x")?,
            finite_f32(top_left_y, "top-left y")?,
        );
        let bottom_right = (
            finite_f32(bottom_right_x, "bottom-right x")?,
            finite_f32(bottom_right_y, "bottom-right y")?,
        );
        Ok(Self {
            anchor,
            center_offset,
            center,
            top_left,
            bottom_right,
            size: PixelSize::new(frame_box.width, frame_box.height),
        })
    }
}

fn finite_f32(value: f64, subject: &'static str) -> Result<f32, ProjectileAssetError> {
    let converted = value as f32;
    if converted.is_finite() {
        Ok(converted)
    } else {
        Err(ProjectileAssetError::NonFinitePlacement { subject })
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

    /// Resolve legacy full-range playback frame from the exact authoritative
    /// turn and elapsed clock (Fire/Ice only; Charged remains typed
    /// unsupported on this legacy path).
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

    /// Validate the exact closed source layout and return this loaded
    /// profile's source-derived primary-body playback policy.
    pub fn primary_playback_policy(
        &self,
    ) -> Result<ProjectilePrimaryPlaybackPolicy, ProjectileAssetError> {
        self.sheet.primary_playback_policy(self.profile)
    }

    /// Resolve one source-derived primary-body frame from exact authoritative
    /// turn + absolute elapsed clock (all three closed profiles, including
    /// Charged Bolt's `IntroThenLoop` primary rule).
    pub fn resolve_primary_frame(
        &self,
        turn_raw: u16,
        elapsed_units: u64,
    ) -> Result<ClassicProjectileFrame, ProjectileAssetError> {
        self.sheet.resolve_primary_frame_with_timing(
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

    /// SHA-256 digest of the decoded RGBA8 page pixels.
    ///
    /// Computed from the existing decoded buffer; no duplicate image bytes
    /// are stored. Useful for future headless/material checks without copying
    /// media into tests or the repository.
    pub fn page_rgba8_sha256(&self) -> [u8; 32] {
        crate::sha256_bytes(self.decoded_page.image.pixels())
    }

    /// SHA-256 digest of one resolved frame's exact RGBA8 crop bytes (the same
    /// bytes returned by [`Self::crop_frame_rgba8`]).
    pub fn frame_rgba8_sha256(
        &self,
        frame: &ClassicProjectileFrame,
    ) -> Result<[u8; 32], ProjectileAssetError> {
        let crop = self.crop_frame_rgba8(frame)?;
        Ok(crate::sha256_bytes(&crop))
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
    PrimaryProfileLayoutMismatch {
        profile: ClassicProjectileProfile,
        field: &'static str,
        expected: String,
        actual: String,
    },
    InvalidPrimaryPlaybackPolicy {
        policy: ProjectilePrimaryPlaybackPolicy,
        frames_per_direction: u32,
        reason: &'static str,
    },
    NonFinitePlacement {
        subject: &'static str,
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
            Self::PrimaryProfileLayoutMismatch {
                profile,
                field,
                expected,
                actual,
            } => write!(
                f,
                "projectile profile {profile:?} primary source layout mismatch for {field}: expected {expected}, found {actual}"
            ),
            Self::InvalidPrimaryPlaybackPolicy {
                policy,
                frames_per_direction,
                reason,
            } => write!(
                f,
                "invalid primary playback policy {policy:?} for framesPerDirection {frames_per_direction}: {reason}"
            ),
            Self::NonFinitePlacement { subject } => {
                write!(f, "projectile placement {subject} must be finite")
            }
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

    fn exact_profile_sheet(profile: ClassicProjectileProfile) -> Value {
        match profile {
            ClassicProjectileProfile::FireBolt => json!({
                "file": "sprites/missiles/firebolt.png",
                "directions": 16,
                "framesPerDirection": 5,
                "frameWidth": 116,
                "frameHeight": 66,
                "originX": 58,
                "originY": 76,
                "fps": 25,
                "blend": "add",
                "loopStart": 0,
                "loopEnd": 4,
                "explosion": "fireexplode",
                "light": {"radius": 7, "color": 16_757_312}
            }),
            ClassicProjectileProfile::IceBolt => json!({
                "file": "sprites/missiles/icebolt.png",
                "directions": 16,
                "framesPerDirection": 6,
                "frameWidth": 92,
                "frameHeight": 55,
                "originX": 46,
                "originY": 71,
                "fps": 25,
                "blend": "add",
                "loopStart": 0,
                "loopEnd": 5,
                "explosion": "iceexplode",
                "light": {"radius": 7, "color": 5_329_407}
            }),
            ClassicProjectileProfile::ChargedBolt => json!({
                "file": "sprites/missiles/chargedbolt.png",
                "directions": 16,
                "framesPerDirection": 10,
                "frameWidth": 85,
                "frameHeight": 78,
                "originX": 41,
                "originY": 42,
                "fps": 25,
                "blend": "add",
                "loopStart": 2,
                "loopEnd": 8,
                "overlay": "lightning",
                "light": {"radius": 3, "color": 16_777_215, "flicker": 4}
            }),
        }
    }

    fn exact_profile_sheet_mutated(
        profile: ClassicProjectileProfile,
        mutate: impl FnOnce(&mut Map<String, Value>),
    ) -> Value {
        let mut value = exact_profile_sheet(profile);
        mutate(value.as_object_mut().unwrap());
        value
    }

    fn manifest_from_single(
        token: &str,
        sheet: Value,
    ) -> Result<MissileManifest, ProjectileAssetError> {
        let mut root = Map::new();
        root.insert(token.to_string(), sheet);
        MissileManifest::from_value(&Value::Object(root))
    }

    fn exact_profile_manifest(profile: ClassicProjectileProfile) -> MissileManifest {
        manifest_from_single(profile.asset_token(), exact_profile_sheet(profile)).unwrap()
    }

    fn reference_frame_index(elapsed_units: u64, numerator: u32, denominator: u32) -> u128 {
        u128::from(elapsed_units) * u128::from(numerator)
            / (u128::from(PROJECTILE_CLOCK_UNITS_PER_SECOND) * u128::from(denominator))
    }

    fn reference_full_range_frame(
        elapsed_units: u64,
        numerator: u32,
        denominator: u32,
        frames: u32,
    ) -> u32 {
        u32::try_from(
            reference_frame_index(elapsed_units, numerator, denominator) % u128::from(frames),
        )
        .unwrap()
    }

    fn reference_intro_then_loop_frame(
        elapsed_units: u64,
        numerator: u32,
        denominator: u32,
        loop_start: u32,
        loop_end: u32,
    ) -> u32 {
        let frame_index = reference_frame_index(elapsed_units, numerator, denominator);
        let loop_start = u128::from(loop_start);
        if frame_index < loop_start {
            u32::try_from(frame_index).unwrap()
        } else {
            let span = u128::from(loop_end) - loop_start + 1;
            u32::try_from(loop_start + (frame_index - loop_start) % span).unwrap()
        }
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
        // The legacy API above is preserved; the new source-derived primary
        // API resolves Charged Bolt separately (see the primary policy tests).
    }

    #[test]
    fn primary_policy_maps_exact_source_layouts_for_three_profiles() {
        let fire = exact_profile_manifest(ClassicProjectileProfile::FireBolt);
        let fire_sheet = fire.sheet("firebolt").unwrap();
        assert_eq!(
            fire_sheet
                .primary_playback_policy(ClassicProjectileProfile::FireBolt)
                .unwrap(),
            ProjectilePrimaryPlaybackPolicy::FullRange
        );
        let ice = exact_profile_manifest(ClassicProjectileProfile::IceBolt);
        let ice_sheet = ice.sheet("icebolt").unwrap();
        assert_eq!(
            ice_sheet
                .primary_playback_policy(ClassicProjectileProfile::IceBolt)
                .unwrap(),
            ProjectilePrimaryPlaybackPolicy::FullRange
        );
        let charged = exact_profile_manifest(ClassicProjectileProfile::ChargedBolt);
        let charged_sheet = charged.sheet("chargedbolt").unwrap();
        assert_eq!(
            charged_sheet
                .primary_playback_policy(ClassicProjectileProfile::ChargedBolt)
                .unwrap(),
            ProjectilePrimaryPlaybackPolicy::IntroThenLoop {
                intro_end: 1,
                loop_start: 2,
                loop_end: 8,
            }
        );

        for profile in ClassicProjectileProfile::ALL {
            let layout = profile.primary_source_layout();
            assert_eq!(layout.directions, 16);
            let manifest = exact_profile_manifest(profile);
            let sheet = manifest.sheet(profile.asset_token()).unwrap();
            let timing = sheet.asset_timing().unwrap();
            assert_eq!(layout.frames_per_direction, sheet.frames_per_direction());
            assert_eq!(layout.frame_box, sheet.frame_box());
            assert_eq!(layout.loop_range, sheet.loop_range().unwrap());
            assert_eq!(
                layout.policy,
                sheet.primary_playback_policy(profile).unwrap()
            );
            assert_eq!(
                layout.policy,
                timing.primary_playback_policy(profile).unwrap()
            );
            // Actual source metadata/effects remain preserved unchanged.
            assert_eq!(timing.fps.numerator(), 25);
            assert_eq!(timing.fps.denominator(), 1);
            assert_eq!(*sheet.blend(), ProjectileBlend::Add);
            assert_eq!(*sheet.events(), ProjectileEventPolicy::Absent);
            if profile == ClassicProjectileProfile::ChargedBolt {
                assert_eq!(sheet.overlay(), Some("lightning"));
                assert_eq!(sheet.light().unwrap().flicker, Some(4));
                assert_eq!(layout.frame_box.origin(), (41, 42));
            } else {
                assert_eq!(sheet.overlay(), None);
                assert!(sheet.light().is_some());
                assert!(layout.frame_box.origin_y > layout.frame_box.height as i32);
            }
            match profile {
                ClassicProjectileProfile::FireBolt => {
                    assert_eq!(layout.frames_per_direction, 5);
                    assert_eq!((layout.frame_box.width, layout.frame_box.height), (116, 66));
                    assert_eq!(layout.frame_box.origin(), (58, 76));
                    assert_eq!(layout.loop_range, ProjectileLoopRange { start: 0, end: 4 });
                }
                ClassicProjectileProfile::IceBolt => {
                    assert_eq!(layout.frames_per_direction, 6);
                    assert_eq!((layout.frame_box.width, layout.frame_box.height), (92, 55));
                    assert_eq!(layout.frame_box.origin(), (46, 71));
                    assert_eq!(layout.loop_range, ProjectileLoopRange { start: 0, end: 5 });
                }
                ClassicProjectileProfile::ChargedBolt => {
                    assert_eq!(layout.frames_per_direction, 10);
                    assert_eq!((layout.frame_box.width, layout.frame_box.height), (85, 78));
                    assert_eq!(layout.frame_box.origin(), (41, 42));
                    assert_eq!(layout.loop_range, ProjectileLoopRange { start: 2, end: 8 });
                }
            }
        }
    }

    #[test]
    fn primary_frame_boundaries_match_archived_source_rule() {
        let fire_manifest = exact_profile_manifest(ClassicProjectileProfile::FireBolt);
        let fire_sheet = fire_manifest.sheet("firebolt").unwrap();
        let fire_timing = fire_sheet.asset_timing().unwrap();
        let fire_cases = [
            (0u64, 0u32),
            (1000, 0),
            (1199, 0),
            (1200, 1),
            (2399, 1),
            (2400, 2),
            (3599, 2),
            (3600, 3),
            (4799, 3),
            (4800, 4),
            (5999, 4),
            (6000, 0),
            (6001, 0),
            (7199, 0),
            (7200, 1),
            (12_000, 0),
            (12_001, 0),
        ];
        for (elapsed, expected) in fire_cases {
            let resolved = fire_sheet
                .resolve_primary_frame(ClassicProjectileProfile::FireBolt, 16384, elapsed)
                .unwrap();
            assert_eq!(resolved.profile, ClassicProjectileProfile::FireBolt);
            assert_eq!(resolved.turn_raw, 16384);
            assert_eq!(resolved.elapsed_units, elapsed);
            assert_eq!(resolved.direction, 4);
            assert_eq!(resolved.frame, expected, "Fire elapsed {elapsed}");
            assert_eq!(
                resolved.source.source,
                URect::new(expected * 116, 4 * 66, 116, 66)
            );
            assert_eq!(resolved.frame_box(), fire_timing.frame_box);
        }

        let ice_manifest = exact_profile_manifest(ClassicProjectileProfile::IceBolt);
        let ice_sheet = ice_manifest.sheet("icebolt").unwrap();
        let ice_cases = [
            (0u64, 0u32),
            (1000, 0),
            (1199, 0),
            (1200, 1),
            (2399, 1),
            (2400, 2),
            (3599, 2),
            (3600, 3),
            (4799, 3),
            (4800, 4),
            (5999, 4),
            (6000, 5),
            (7199, 5),
            (7200, 0),
            (7201, 0),
            (8400, 1),
            (14_400, 0),
        ];
        for (elapsed, expected) in ice_cases {
            let resolved = ice_sheet
                .resolve_primary_frame(ClassicProjectileProfile::IceBolt, 16384, elapsed)
                .unwrap();
            assert_eq!(resolved.direction, 4);
            assert_eq!(resolved.frame, expected, "Ice elapsed {elapsed}");
            assert_eq!(
                resolved.source.source,
                URect::new(expected * 92, 4 * 55, 92, 55)
            );
            assert_eq!(resolved.frame_box().origin(), (46, 71));
        }

        let charged_manifest = exact_profile_manifest(ClassicProjectileProfile::ChargedBolt);
        let charged_sheet = charged_manifest.sheet("chargedbolt").unwrap();
        let charged_cases = [
            (0u64, 0u32),
            (1000, 0),
            (1199, 0),
            (1200, 1),
            (2000, 1),
            (2399, 1),
            (2400, 2),
            (3599, 2),
            (3600, 3),
            (4799, 3),
            (4800, 4),
            (5999, 4),
            (6000, 5),
            (7199, 5),
            (7200, 6),
            (8399, 6),
            (8400, 7),
            (9599, 7),
            (9600, 8),
            (10799, 8),
            (10800, 2),
            (12000, 3),
            (60000, 8),
        ];
        for (elapsed, expected) in charged_cases {
            let resolved = charged_sheet
                .resolve_primary_frame(ClassicProjectileProfile::ChargedBolt, 16384, elapsed)
                .unwrap();
            assert_eq!(resolved.direction, 4);
            assert_eq!(resolved.frame, expected, "Charged elapsed {elapsed}");
            assert_ne!(resolved.frame, 9);
            assert_eq!(
                resolved.source.source,
                URect::new(expected * 85, 4 * 78, 85, 78)
            );
            assert_eq!(resolved.frame_box().origin(), (41, 42));
        }

        // Spawn ticks, keyframe/resume phase and pause identity: the absolute
        // elapsed input drives the frame, never a render-frame counter or a
        // reset on resume.
        for profile in ClassicProjectileProfile::ALL {
            let manifest = exact_profile_manifest(profile);
            let sheet = manifest.sheet(profile.asset_token()).unwrap();
            let spawn = sheet.resolve_primary_frame(profile, 16384, 1000).unwrap();
            assert_eq!(spawn.frame, 0, "{profile:?} spawn tick 1000");
            let second = sheet.resolve_primary_frame(profile, 16384, 2000).unwrap();
            assert_eq!(second.frame, 1, "{profile:?} tick 2000");
            let paused_a = sheet.resolve_primary_frame(profile, 16384, 5000).unwrap();
            let paused_b = sheet.resolve_primary_frame(profile, 16384, 5000).unwrap();
            assert_eq!(paused_a, paused_b);
            assert_eq!(paused_a.frame, 4, "{profile:?} aged keyframe 5000");
            let resumed_first = sheet.resolve_primary_frame(profile, 16384, 5000).unwrap();
            assert_eq!(resumed_first, paused_a);
            let next = sheet.resolve_primary_frame(profile, 16384, 6000).unwrap();
            let expected_next = match profile {
                ClassicProjectileProfile::FireBolt => 0,
                ClassicProjectileProfile::IceBolt => 5,
                ClassicProjectileProfile::ChargedBolt => 5,
            };
            assert_eq!(next.frame, expected_next, "{profile:?} next frame");
        }

        // Exhaustive exact-index sweep across all frame/loop boundaries.
        let sweep_timing = |profile: ClassicProjectileProfile| {
            let manifest = exact_profile_manifest(profile);
            let timing = manifest
                .sheet(profile.asset_token())
                .unwrap()
                .asset_timing()
                .unwrap();
            let policy = timing.primary_playback_policy(profile).unwrap();
            (timing, policy)
        };
        let (fire_timing, fire_policy) = sweep_timing(ClassicProjectileProfile::FireBolt);
        for elapsed in 0u64..=12_000 {
            let actual = fire_timing
                .primary_frame_index(fire_policy, elapsed)
                .unwrap();
            assert_eq!(
                actual,
                reference_full_range_frame(elapsed, 25, 1, 5),
                "Fire sweep {elapsed}"
            );
            assert!(actual < 5);
        }
        let (ice_timing, ice_policy) = sweep_timing(ClassicProjectileProfile::IceBolt);
        for elapsed in 0u64..=14_400 {
            let actual = ice_timing.primary_frame_index(ice_policy, elapsed).unwrap();
            assert_eq!(
                actual,
                reference_full_range_frame(elapsed, 25, 1, 6),
                "Ice sweep {elapsed}"
            );
            assert!(actual < 6);
        }
        let (charged_timing, charged_policy) = sweep_timing(ClassicProjectileProfile::ChargedBolt);
        for elapsed in 0u64..=20_000 {
            let actual = charged_timing
                .primary_frame_index(charged_policy, elapsed)
                .unwrap();
            assert_eq!(
                actual,
                reference_intro_then_loop_frame(elapsed, 25, 1, 2, 8),
                "Charged sweep {elapsed}"
            );
            assert!(actual <= 8, "frame 9 must never be selected at {elapsed}");
        }

        // MAX_SAFE elapsed bound: checked u128 arithmetic, no truncation or
        // overflow; one past the bound is a typed clock error.
        let max = MAX_PROJECTILE_CLOCK_UNITS;
        let max_cases = [
            (
                ClassicProjectileProfile::FireBolt,
                reference_full_range_frame(max, 25, 1, 5),
            ),
            (
                ClassicProjectileProfile::IceBolt,
                reference_full_range_frame(max, 25, 1, 6),
            ),
            (
                ClassicProjectileProfile::ChargedBolt,
                reference_intro_then_loop_frame(max, 25, 1, 2, 8),
            ),
        ];
        for (profile, expected_max) in max_cases {
            let manifest = exact_profile_manifest(profile);
            let sheet = manifest.sheet(profile.asset_token()).unwrap();
            let timing = sheet.asset_timing().unwrap();
            let policy = timing.primary_playback_policy(profile).unwrap();
            assert_eq!(
                timing.primary_frame_index(policy, max).unwrap(),
                expected_max
            );
            let expected_prev = match profile {
                ClassicProjectileProfile::FireBolt => reference_full_range_frame(max - 1, 25, 1, 5),
                ClassicProjectileProfile::IceBolt => reference_full_range_frame(max - 1, 25, 1, 6),
                ClassicProjectileProfile::ChargedBolt => {
                    reference_intro_then_loop_frame(max - 1, 25, 1, 2, 8)
                }
            };
            assert_eq!(
                sheet
                    .resolve_primary_frame(profile, 0, max - 1)
                    .unwrap()
                    .frame,
                expected_prev
            );
            for over in [max + 1, u64::MAX] {
                assert!(matches!(
                    timing.primary_frame_index(policy, over),
                    Err(ProjectileAssetError::ClockOutOfRange { units, max: bound })
                        if units == over && bound == max
                ));
            }
        }
    }

    #[test]
    fn primary_policy_handles_exact_rational_fps_without_drift() {
        let fire_manifest = exact_profile_manifest(ClassicProjectileProfile::FireBolt);
        let fire_timing = fire_manifest
            .sheet("firebolt")
            .unwrap()
            .asset_timing()
            .unwrap();
        for (fps, units_per_frame, frames) in [
            (ExactProjectileSourceFps::new(24, 1).unwrap(), 1250u64, 5u32),
            (ExactProjectileSourceFps::new(25, 1).unwrap(), 1200, 5),
            (ExactProjectileSourceFps::new(25, 2).unwrap(), 2400, 5),
            (ExactProjectileSourceFps::new(80, 1).unwrap(), 375, 5),
        ] {
            let timing = ClassicProjectileAssetTiming {
                fps,
                ..fire_timing.clone()
            };
            assert_eq!(
                timing
                    .primary_frame_index(
                        ProjectilePrimaryPlaybackPolicy::FullRange,
                        units_per_frame - 1
                    )
                    .unwrap(),
                0
            );
            assert_eq!(
                timing
                    .primary_frame_index(
                        ProjectilePrimaryPlaybackPolicy::FullRange,
                        units_per_frame
                    )
                    .unwrap(),
                1
            );
            assert_eq!(
                timing
                    .primary_frame_index(
                        ProjectilePrimaryPlaybackPolicy::FullRange,
                        2 * units_per_frame
                    )
                    .unwrap(),
                2
            );
            assert_eq!(
                timing
                    .primary_frame_index(
                        ProjectilePrimaryPlaybackPolicy::FullRange,
                        u64::from(frames) * units_per_frame,
                    )
                    .unwrap(),
                0
            );
        }
        let charged_timing = exact_profile_manifest(ClassicProjectileProfile::ChargedBolt)
            .sheet("chargedbolt")
            .unwrap()
            .asset_timing()
            .unwrap();
        let charged_24fps = ClassicProjectileAssetTiming {
            fps: ExactProjectileSourceFps::new(24, 1).unwrap(),
            ..charged_timing
        };
        let policy = ProjectilePrimaryPlaybackPolicy::IntroThenLoop {
            intro_end: 1,
            loop_start: 2,
            loop_end: 8,
        };
        assert_eq!(charged_24fps.primary_frame_index(policy, 2499).unwrap(), 1);
        assert_eq!(charged_24fps.primary_frame_index(policy, 2500).unwrap(), 2);
        assert_eq!(
            charged_24fps
                .primary_frame_index(policy, 2500 + 7 * 1250)
                .unwrap(),
            2
        );
        assert_eq!(
            charged_24fps
                .primary_frame_index(policy, 2500 + 7 * 1250 + 1250)
                .unwrap(),
            3
        );
        // Valid exact 80/1 fps at the maximum clock bound remains checked
        // u128 arithmetic with no float/truncation drift.
        let fire_80fps = ClassicProjectileAssetTiming {
            fps: ExactProjectileSourceFps::new(80, 1).unwrap(),
            ..fire_manifest
                .sheet("firebolt")
                .unwrap()
                .asset_timing()
                .unwrap()
        };
        assert_eq!(
            fire_80fps
                .primary_frame_index(
                    ProjectilePrimaryPlaybackPolicy::FullRange,
                    MAX_PROJECTILE_CLOCK_UNITS
                )
                .unwrap(),
            reference_full_range_frame(MAX_PROJECTILE_CLOCK_UNITS, 80, 1, 5)
        );

        // Non-integer manifest fps stays explicitly typed-unsupported on all
        // primary lookup entry points.
        let non_integer =
            fixture_manifest(ClassicProjectileProfile::FireBolt, json!({"fps": 12.5}));
        let sheet = non_integer.sheet("firebolt").unwrap();
        assert!(matches!(
            sheet.asset_timing(),
            Err(ProjectileAssetError::UnsupportedSourceFps { raw, .. }) if raw == 12.5
        ));
        assert!(matches!(
            sheet.primary_playback_policy(ClassicProjectileProfile::FireBolt),
            Err(ProjectileAssetError::UnsupportedSourceFps { raw, .. }) if raw == 12.5
        ));
        assert!(matches!(
            sheet.resolve_primary_frame(ClassicProjectileProfile::FireBolt, 0, 1000),
            Err(ProjectileAssetError::UnsupportedSourceFps { raw, .. }) if raw == 12.5
        ));
    }

    #[test]
    fn primary_policy_rejects_hostile_metadata_typed() {
        // Non-positive / overflow / zero frame geometry manifest fields fail
        // at the existing strict parser, never defaulted.
        for hostile in [
            exact_profile_sheet_mutated(ClassicProjectileProfile::FireBolt, |obj| {
                obj.insert("fps".to_string(), json!(0));
            }),
            exact_profile_sheet_mutated(ClassicProjectileProfile::ChargedBolt, |obj| {
                obj.insert("loopStart".to_string(), json!(5000));
                obj.insert("loopEnd".to_string(), json!(8));
            }),
            exact_profile_sheet_mutated(ClassicProjectileProfile::FireBolt, |obj| {
                obj.insert("fps".to_string(), json!(-25));
            }),
            exact_profile_sheet_mutated(ClassicProjectileProfile::FireBolt, |obj| {
                obj.insert("loopEnd".to_string(), json!(4_294_967_296u64));
            }),
            exact_profile_sheet_mutated(ClassicProjectileProfile::FireBolt, |obj| {
                obj.insert("loopEnd".to_string(), json!(5));
            }),
            exact_profile_sheet_mutated(ClassicProjectileProfile::ChargedBolt, |obj| {
                obj.insert("loopStart".to_string(), json!(10));
            }),
            exact_profile_sheet_mutated(ClassicProjectileProfile::FireBolt, |obj| {
                obj.insert("framesPerDirection".to_string(), json!(0));
            }),
            exact_profile_sheet_mutated(ClassicProjectileProfile::FireBolt, |obj| {
                obj.insert("directions".to_string(), json!(0));
            }),
            exact_profile_sheet_mutated(ClassicProjectileProfile::FireBolt, |obj| {
                obj.insert("frameWidth".to_string(), json!(0));
            }),
            exact_profile_sheet_mutated(ClassicProjectileProfile::FireBolt, |obj| {
                obj.insert("frameHeight".to_string(), json!(0));
            }),
        ] {
            let token = "firebolt";
            assert!(matches!(
                manifest_from_single(token, hostile),
                Err(ProjectileAssetError::Manifest(_))
            ));
        }
        // Bad token is strict and typed.
        assert!(matches!(
            ClassicProjectileProfile::from_asset_token("fire"),
            Err(ProjectileAssetError::UnsupportedProfileToken { .. })
        ));
        assert!(matches!(
            ClassicProjectileProfile::from_asset_token("FireBolt"),
            Err(ProjectileAssetError::UnsupportedProfileToken { .. })
        ));
        assert!(matches!(
            ClassicProjectileProfile::from_asset_token("116"),
            Err(ProjectileAssetError::UnsupportedProfileToken { .. })
        ));

        // Token/path and profile identity mismatches are typed, never aliased.
        let wrong_path = manifest_from_single(
            "firebolt",
            exact_profile_sheet_mutated(ClassicProjectileProfile::FireBolt, |obj| {
                obj.insert("file".to_string(), json!("sprites/missiles/icebolt.png"));
            }),
        )
        .unwrap();
        let wrong_path_sheet = wrong_path.sheet("firebolt").unwrap();
        assert!(matches!(
            wrong_path_sheet.resolve_primary_frame(ClassicProjectileProfile::FireBolt, 0, 0),
            Err(ProjectileAssetError::ProfileAssetMismatch { .. })
        ));
        let fire_manifest = exact_profile_manifest(ClassicProjectileProfile::FireBolt);
        let fire_sheet = fire_manifest.sheet("firebolt").unwrap();
        assert!(matches!(
            fire_sheet.resolve_primary_frame(ClassicProjectileProfile::IceBolt, 0, 0),
            Err(ProjectileAssetError::ProfileAssetMismatch { .. })
        ));
        assert!(matches!(
            fire_sheet.primary_playback_policy(ClassicProjectileProfile::IceBolt),
            Err(ProjectileAssetError::ProfileAssetMismatch { .. })
        ));
        let fire_timing = fire_sheet.asset_timing().unwrap();
        assert!(matches!(
            fire_timing.primary_playback_policy(ClassicProjectileProfile::IceBolt),
            Err(ProjectileAssetError::PrimaryProfileLayoutMismatch {
                field: "assetPath",
                ..
            })
        ));

        // Wrong source layout (dims, clamped/wrong origin, frame count,
        // directions, loop range, declared events) is rejected explicitly
        // rather than accepting generic metadata.
        let wrong_dims = manifest_from_single(
            "firebolt",
            exact_profile_sheet_mutated(ClassicProjectileProfile::FireBolt, |obj| {
                obj.insert("frameWidth".to_string(), json!(92));
                obj.insert("frameHeight".to_string(), json!(55));
            }),
        )
        .unwrap();
        let wrong_dims_sheet = wrong_dims.sheet("firebolt").unwrap();
        assert!(matches!(
            wrong_dims_sheet.primary_playback_policy(ClassicProjectileProfile::FireBolt),
            Err(ProjectileAssetError::PrimaryProfileLayoutMismatch {
                field: "frameBox",
                ..
            })
        ));
        for (field, value) in [("originX", 57), ("originY", 66)] {
            let wrong_origin = manifest_from_single(
                "firebolt",
                exact_profile_sheet_mutated(ClassicProjectileProfile::FireBolt, |obj| {
                    obj.insert(field.to_string(), json!(value));
                }),
            )
            .unwrap();
            assert!(matches!(
                wrong_origin
                    .sheet("firebolt")
                    .unwrap()
                    .resolve_primary_frame(ClassicProjectileProfile::FireBolt, 0, 0),
                Err(ProjectileAssetError::PrimaryProfileLayoutMismatch {
                    field: "frameBox",
                    ..
                })
            ));
        }
        let wrong_frames = manifest_from_single(
            "firebolt",
            exact_profile_sheet_mutated(ClassicProjectileProfile::FireBolt, |obj| {
                obj.insert("framesPerDirection".to_string(), json!(6));
            }),
        )
        .unwrap();
        assert!(matches!(
            wrong_frames
                .sheet("firebolt")
                .unwrap()
                .primary_playback_policy(ClassicProjectileProfile::FireBolt),
            Err(ProjectileAssetError::PrimaryProfileLayoutMismatch {
                field: "framesPerDirection",
                ..
            })
        ));
        let wrong_directions = manifest_from_single(
            "firebolt",
            exact_profile_sheet_mutated(ClassicProjectileProfile::FireBolt, |obj| {
                obj.insert("directions".to_string(), json!(8));
            }),
        )
        .unwrap();
        assert!(matches!(
            wrong_directions
                .sheet("firebolt")
                .unwrap()
                .primary_playback_policy(ClassicProjectileProfile::FireBolt),
            Err(ProjectileAssetError::UnsupportedDirections { directions: 8, .. })
        ));
        for hostile_loop in [
            exact_profile_sheet_mutated(ClassicProjectileProfile::ChargedBolt, |obj| {
                obj.insert("loopStart".to_string(), json!(0));
                obj.insert("loopEnd".to_string(), json!(9));
            }),
            exact_profile_sheet_mutated(ClassicProjectileProfile::ChargedBolt, |obj| {
                obj.insert("loopStart".to_string(), json!(5));
                obj.insert("loopEnd".to_string(), json!(8));
            }),
            exact_profile_sheet_mutated(ClassicProjectileProfile::FireBolt, |obj| {
                obj.insert("loopStart".to_string(), json!(2));
                obj.insert("loopEnd".to_string(), json!(4));
            }),
            exact_profile_sheet_mutated(ClassicProjectileProfile::FireBolt, |obj| {
                obj.remove("loopStart");
                obj.remove("loopEnd");
            }),
        ] {
            let token = if hostile_loop
                .get("file")
                .and_then(Value::as_str)
                .is_some_and(|path| path.ends_with("chargedbolt.png"))
            {
                "chargedbolt"
            } else {
                "firebolt"
            };
            let profile = if token == "chargedbolt" {
                ClassicProjectileProfile::ChargedBolt
            } else {
                ClassicProjectileProfile::FireBolt
            };
            let manifest = manifest_from_single(token, hostile_loop).unwrap();
            assert!(matches!(
                manifest
                    .sheet(token)
                    .unwrap()
                    .primary_playback_policy(profile),
                Err(ProjectileAssetError::PrimaryProfileLayoutMismatch {
                    field: "loopRange",
                    ..
                })
            ));
        }
        let events = manifest_from_single(
            "chargedbolt",
            exact_profile_sheet_mutated(ClassicProjectileProfile::ChargedBolt, |obj| {
                obj.insert("events".to_string(), json!({"2": 1}));
            }),
        )
        .unwrap();
        assert!(matches!(
            events
                .sheet("chargedbolt")
                .unwrap()
                .primary_playback_policy(ClassicProjectileProfile::ChargedBolt),
            Err(ProjectileAssetError::UnsupportedEventPlayback { event_count: 1, .. })
        ));

        // A caller-constructed policy is validated against the timing
        // metadata; malformed or cross-profile policies fail typed.
        let charged_manifest = exact_profile_manifest(ClassicProjectileProfile::ChargedBolt);
        let charged_timing = charged_manifest
            .sheet("chargedbolt")
            .unwrap()
            .asset_timing()
            .unwrap();
        let malformed = [
            ProjectilePrimaryPlaybackPolicy::IntroThenLoop {
                intro_end: 2,
                loop_start: 2,
                loop_end: 8,
            },
            ProjectilePrimaryPlaybackPolicy::IntroThenLoop {
                intro_end: 1,
                loop_start: 2,
                loop_end: 9,
            },
            ProjectilePrimaryPlaybackPolicy::IntroThenLoop {
                intro_end: 0,
                loop_start: 1,
                loop_end: 8,
            },
        ];
        for policy in malformed {
            assert!(matches!(
                charged_timing.primary_frame_index(policy, 2400),
                Err(ProjectileAssetError::InvalidPrimaryPlaybackPolicy {
                    frames_per_direction: 10,
                    ..
                })
            ));
        }
        assert!(matches!(
            charged_timing.primary_frame_index(ProjectilePrimaryPlaybackPolicy::FullRange, 0),
            Err(ProjectileAssetError::InvalidPrimaryPlaybackPolicy {
                frames_per_direction: 10,
                ..
            })
        ));
        assert!(matches!(
            fire_timing.primary_frame_index(
                ProjectilePrimaryPlaybackPolicy::IntroThenLoop {
                    intro_end: 1,
                    loop_start: 2,
                    loop_end: 8,
                },
                0,
            ),
            Err(ProjectileAssetError::InvalidPrimaryPlaybackPolicy {
                frames_per_direction: 5,
                ..
            })
        ));

        // Raw grid/page mismatch against the exact source layout is a typed
        // dimension failure from the existing decoder/validator.
        let fire_manifest_value = Value::Object({
            let mut root = Map::new();
            root.insert(
                "firebolt".to_string(),
                exact_profile_sheet(ClassicProjectileProfile::FireBolt),
            );
            root
        });
        let tiny_page = encode_rgba(4, 32, &[0u8; 4 * 32 * 4]);
        let pack = memory_pack_with_manifest(
            &fire_manifest_value,
            "sprites/missiles/firebolt.png",
            &tiny_page,
        );
        match load_classic_projectile_asset(
            &pack,
            ClassicProjectileProfile::FireBolt,
            4 * 1024 * 1024,
            PngDecodeLimits::default(),
        ) {
            Err(ProjectileAssetError::Asset(ClassicAssetError::DimsMismatch {
                expected,
                actual,
                ..
            })) => {
                assert_eq!(expected, PixelSize::new(580, 1056));
                assert_eq!(actual, PixelSize::new(4, 32));
            }
            other => panic!("expected typed page dimension mismatch, got {other:?}"),
        }
        let wrong_fpd_manifest = Value::Object({
            let mut root = Map::new();
            root.insert(
                "firebolt".to_string(),
                exact_profile_sheet_mutated(ClassicProjectileProfile::FireBolt, |obj| {
                    obj.insert("framesPerDirection".to_string(), json!(6));
                }),
            );
            root
        });
        let pack = memory_pack_with_manifest(
            &wrong_fpd_manifest,
            "sprites/missiles/firebolt.png",
            &tiny_page,
        );
        assert!(matches!(
            load_classic_projectile_asset(
                &pack,
                ClassicProjectileProfile::FireBolt,
                4 * 1024 * 1024,
                PngDecodeLimits::default(),
            ),
            Err(ProjectileAssetError::Asset(ClassicAssetError::DimsMismatch {
                expected,
                actual,
                ..
            })) if expected == PixelSize::new(696, 1056) && actual == PixelSize::new(4, 32)
        ));
    }

    #[test]
    fn primary_geometry_and_placement_match_source_frame_boxes() {
        let expected = [
            (
                ClassicProjectileProfile::FireBolt,
                116u32,
                66u32,
                (58i32, 76i32),
                (0.0f32, -43.0f32),
                (195.0f32, -43.0f32),
                (137.0f32, -76.0f32),
                (253.0f32, -10.0f32),
            ),
            (
                ClassicProjectileProfile::IceBolt,
                92u32,
                55u32,
                (46i32, 71i32),
                (0.0f32, -43.5f32),
                (195.0f32, -43.5f32),
                (149.0f32, -71.0f32),
                (241.0f32, -16.0f32),
            ),
            (
                ClassicProjectileProfile::ChargedBolt,
                85u32,
                78u32,
                (41i32, 42i32),
                (1.5f32, -3.0f32),
                (196.5f32, -3.0f32),
                (154.0f32, -42.0f32),
                (239.0f32, 36.0f32),
            ),
        ];
        for (profile, width, height, origin, center_offset, center, top_left, bottom_right) in
            expected
        {
            let layout = profile.primary_source_layout();
            let expected_box = FrameBox {
                width,
                height,
                origin_x: origin.0,
                origin_y: origin.1,
            };
            assert_eq!(layout.frame_box, expected_box);
            let manifest = exact_profile_manifest(profile);
            let sheet = manifest.sheet(profile.asset_token()).unwrap();
            assert_eq!(sheet.frame_box(), expected_box);
            if matches!(
                profile,
                ClassicProjectileProfile::FireBolt | ClassicProjectileProfile::IceBolt
            ) {
                assert!(origin.1 > height as i32);
            }
            let placement =
                ProjectileFramePlacement::from_frame_box(expected_box, (195.0, 0.0)).unwrap();
            assert_eq!(placement.anchor, (195.0, 0.0));
            assert_eq!(placement.size, PixelSize::new(width, height));
            assert_eq!(placement.center_offset, center_offset);
            assert_eq!(placement.center, center);
            assert_eq!(placement.top_left, top_left);
            assert_eq!(placement.bottom_right, bottom_right);

            let resolved = sheet.resolve_primary_frame(profile, 0, 0).unwrap();
            assert_eq!(resolved.frame, 0);
            assert_eq!(resolved.direction, sprite_direction_for_turn(0));
            assert_eq!(resolved.frame_box(), expected_box);
            assert_eq!(resolved.placement_at((195.0, 0.0)).unwrap(), placement);
            assert_eq!(
                resolved.source.source,
                URect::new(0, u32::from(resolved.direction) * height, width, height)
            );
        }
        // Manual synthetic rectangle with originY beyond frame height: no
        // clamping or normalizing, and no implicit Y-up conversion.
        let synthetic = FrameBox {
            width: 10,
            height: 8,
            origin_x: 3,
            origin_y: 12,
        };
        let placement = ProjectileFramePlacement::from_frame_box(synthetic, (7.0, -2.0)).unwrap();
        assert_eq!(placement.center_offset, (2.0, -8.0));
        assert_eq!(placement.center, (9.0, -10.0));
        assert_eq!(placement.top_left, (4.0, -14.0));
        assert_eq!(placement.bottom_right, (14.0, -6.0));
        for anchor in [
            (f32::NAN, 0.0),
            (0.0, f32::INFINITY),
            (f32::NEG_INFINITY, 1.0),
        ] {
            assert!(matches!(
                ProjectileFramePlacement::from_frame_box(synthetic, anchor),
                Err(ProjectileAssetError::NonFinitePlacement { .. })
            ));
        }
        // All directions/frames use the actual row-major grid and frame box;
        // out-of-range requests reject typed; Charged's unused frame 9 still
        // has its genuine source geometry.
        for profile in ClassicProjectileProfile::ALL {
            let layout = profile.primary_source_layout();
            let manifest = exact_profile_manifest(profile);
            let sheet = manifest.sheet(profile.asset_token()).unwrap();
            for direction in 0..16u32 {
                for frame in 0..layout.frames_per_direction {
                    let source = sheet.frame_source(direction, frame).unwrap();
                    assert_eq!(
                        source.source,
                        URect::new(
                            frame * layout.frame_box.width,
                            direction * layout.frame_box.height,
                            layout.frame_box.width,
                            layout.frame_box.height
                        )
                    );
                    assert_eq!(source.frame_box, layout.frame_box);
                    assert_eq!(
                        source.trim,
                        URect::new(0, 0, layout.frame_box.width, layout.frame_box.height)
                    );
                }
            }
            assert!(matches!(
                sheet.frame_source(16, 0),
                Err(ProjectileAssetError::Geometry(_))
            ));
            assert!(matches!(
                sheet.frame_source(0, layout.frames_per_direction),
                Err(ProjectileAssetError::Geometry(_))
            ));
        }
        let charged = exact_profile_manifest(ClassicProjectileProfile::ChargedBolt);
        let charged_sheet = charged.sheet("chargedbolt").unwrap();
        let unused_frame = charged_sheet.frame_source(15, 9).unwrap();
        assert_eq!(unused_frame.source, URect::new(9 * 85, 15 * 78, 85, 78));
        assert!(matches!(
            charged_sheet.resolve_primary_frame(ClassicProjectileProfile::ChargedBolt, 0, u64::MAX),
            Err(ProjectileAssetError::ClockOutOfRange { .. })
        ));
        // Primary direction resolution reuses the exact validated turn LUT;
        // no re-normalization, atan2 or new quantization is introduced.
        use std::f64::consts::TAU;
        for turn in [
            0u16, 1033, 1034, 3363, 3364, 6700, 6701, 12434, 12435, 20333, 20334, 26067, 26068,
            29404, 29405, 31734, 31735, 33801, 33802, 36131, 36132, 39468, 39469, 45202, 45203,
            53101, 53102, 58835, 58836, 62172, 62173, 64502, 64503, 65535,
        ] {
            let resolved = charged_sheet
                .resolve_primary_frame(ClassicProjectileProfile::ChargedBolt, turn, 2400)
                .unwrap();
            assert_eq!(resolved.frame, 2);
            let expected_direction = sprite_direction_for_turn(turn);
            assert_eq!(resolved.direction, expected_direction);
            assert_eq!(
                resolved.source.source,
                URect::new(2 * 85, u32::from(expected_direction) * 78, 85, 78)
            );
            let theta = f64::from(u32::from(turn)) * TAU / 65536.0;
            assert_eq!(
                expected_direction,
                DirectionLut::Sixteen.facing_direction(theta.cos(), theta.sin())
            );
        }
    }

    #[test]
    fn loaded_primary_resolution_uses_existing_crop_and_exposes_hashes() {
        let page_width = 580u32;
        let page_height = 1056u32;
        let mut pixels = Vec::with_capacity((page_width * page_height * 4) as usize);
        for y in 0..page_height {
            for x in 0..page_width {
                pixels.extend_from_slice(&[
                    (x % 251) as u8,
                    (y % 241) as u8,
                    ((x + y) % 239) as u8,
                    if (x + y) % 3 == 0 { 255 } else { 0 },
                ]);
            }
        }
        let image = RgbaImage::from_rgba8(page_width, page_height, pixels);
        let manifest = exact_profile_manifest(ClassicProjectileProfile::FireBolt);
        let sheet = manifest.sheet("firebolt").unwrap().clone();
        let timing = sheet.asset_timing().unwrap();
        let loaded = LoadedClassicProjectile {
            profile: ClassicProjectileProfile::FireBolt,
            sheet,
            timing,
            decoded_page: DecodedPng {
                image,
                encoding: crate::PngInputEncoding::Rgba8,
            },
        };
        let frame = loaded
            .resolve_primary_frame(16384, 1200)
            .expect("Fire Bolt frame 1");
        assert_eq!(frame.direction, 4);
        assert_eq!(frame.frame, 1);
        assert_eq!(
            frame.frame_box(),
            FrameBox {
                width: 116,
                height: 66,
                origin_x: 58,
                origin_y: 76
            }
        );
        assert_eq!(frame.source.source, URect::new(116, 4 * 66, 116, 66));
        let crop = loaded.crop_frame_rgba8(&frame).unwrap();
        assert_eq!(crop.len(), 116 * 66 * 4);
        assert_eq!(
            crop,
            crop_rgba8_rect(&loaded.decoded_page.image, frame.source.source).unwrap()
        );
        let page_pixels = loaded.decoded_page.image.pixels();
        let stride = page_width as usize * 4;
        let start_x = 116usize * 4;
        let mut manual = Vec::with_capacity(116 * 66 * 4);
        for row in 0..66usize {
            let row_start = (4 * 66 + row) * stride + start_x;
            manual.extend_from_slice(&page_pixels[row_start..row_start + 116 * 4]);
        }
        assert_eq!(crop, manual);
        assert_eq!(loaded.page_rgba8_sha256(), crate::sha256_bytes(page_pixels));
        assert_eq!(
            loaded.frame_rgba8_sha256(&frame).unwrap(),
            crate::sha256_bytes(&crop)
        );
        let mut wrong_profile = frame;
        wrong_profile.profile = ClassicProjectileProfile::IceBolt;
        assert!(matches!(
            loaded.crop_frame_rgba8(&wrong_profile),
            Err(ProjectileAssetError::FrameProfileMismatch {
                expected: ClassicProjectileProfile::FireBolt,
                actual: ClassicProjectileProfile::IceBolt,
            })
        ));
        assert!(matches!(
            loaded.frame_rgba8_sha256(&wrong_profile),
            Err(ProjectileAssetError::FrameProfileMismatch { .. })
        ));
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
            let page_sha = crate::to_hex(&loaded.page_rgba8_sha256());
            assert_eq!(page_sha, rgba_sha);
            assert_eq!(
                loaded.page_rgba8_sha256(),
                crate::sha256_bytes(loaded.decoded_page.image.pixels())
            );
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
            let layout = profile.primary_source_layout();
            assert_eq!(layout.frames_per_direction, frames);
            assert_eq!(layout.frame_box, sheet.frame_box());
            assert_eq!(layout.frame_box.origin(), origin);
            assert_eq!(layout.loop_range, sheet.loop_range().unwrap());
            assert_eq!(layout.policy, loaded.primary_playback_policy().unwrap());
            assert_eq!(
                layout.policy,
                sheet.primary_playback_policy(profile).unwrap()
            );
            assert_eq!(
                layout.policy,
                timing.primary_playback_policy(profile).unwrap()
            );
            let resolved_mid = loaded
                .resolve_primary_frame(16384, 1200)
                .expect("real primary frame");
            assert_eq!(resolved_mid.direction, 4);
            assert_eq!(resolved_mid.frame, 1);
            assert_eq!(
                resolved_mid.source.source,
                URect::new(frame_width, 4 * frame_height, frame_width, frame_height)
            );
            assert_eq!(resolved_mid.frame_box(), sheet.frame_box());
            let mid_crop = loaded.crop_frame_rgba8(&resolved_mid).unwrap();
            assert_eq!(
                loaded.frame_rgba8_sha256(&resolved_mid).unwrap(),
                crate::sha256_bytes(&mid_crop)
            );
            assert!(
                mid_crop
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .all(|pixel| pixel[3] == 0 || pixel[3] == 255)
            );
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
                    // Primary path explicit Fire/Ice boundaries and all
                    // frame start/end/loop reset values.
                    for frame_index in 0..frames {
                        let start = u64::from(frame_index) * 1200;
                        for (elapsed, expected) in [
                            (1000, 0u32),
                            (1199, 0),
                            (1200, 1),
                            (2399, 1),
                            (2400, 2),
                            (start, frame_index),
                            (start + 1199, frame_index),
                        ] {
                            let resolved = loaded.resolve_primary_frame(16384, elapsed).unwrap();
                            assert_eq!(resolved.frame, expected, "{profile:?} elapsed {elapsed}");
                            assert_eq!(resolved.direction, 4);
                            assert_eq!(
                                resolved.source.source,
                                URect::new(
                                    expected * frame_width,
                                    4 * frame_height,
                                    frame_width,
                                    frame_height
                                )
                            );
                        }
                    }
                    for (elapsed, expected) in [
                        (u64::from(period), 0u32),
                        (u64::from(period) + 1199, 0),
                        (u64::from(period) + 1200, 1),
                        (2 * u64::from(period), 0),
                        (2 * u64::from(period) + 1200, 1),
                    ] {
                        assert_eq!(
                            loaded.resolve_primary_frame(16384, elapsed).unwrap().frame,
                            expected,
                            "{profile:?} loop reset elapsed {elapsed}"
                        );
                    }
                }
                ClassicProjectileProfile::ChargedBolt => {
                    // Legacy API keeps its reviewed restriction.
                    assert!(matches!(
                        loaded.resolve_playback_frame(16384, 0),
                        Err(ProjectileAssetError::UnsupportedProjectilePlayback { .. })
                    ));
                    for (elapsed, expected) in [
                        (1000u64, 0u32),
                        (2000, 1),
                        (2399, 1),
                        (2400, 2),
                        (3599, 2),
                        (3600, 3),
                        (10799, 8),
                        (10800, 2),
                        (12000, 3),
                        (60000, 8),
                    ] {
                        let resolved = loaded.resolve_primary_frame(16384, elapsed).unwrap();
                        assert_eq!(resolved.frame, expected, "Charged elapsed {elapsed}");
                        assert_ne!(resolved.frame, 9);
                        assert_eq!(resolved.direction, 4);
                        assert_eq!(
                            resolved.source.source,
                            URect::new(
                                expected * frame_width,
                                4 * frame_height,
                                frame_width,
                                frame_height
                            )
                        );
                        assert_eq!(resolved.frame_box().origin(), (41, 42));
                        let crop = loaded.crop_frame_rgba8(&resolved).unwrap();
                        assert_eq!(
                            crop,
                            crop_rgba8_rect(&loaded.decoded_page.image, resolved.source.source)
                                .unwrap()
                        );
                    }
                    for elapsed in 0u64..=20_000 {
                        let frame = loaded.resolve_primary_frame(16384, elapsed).unwrap().frame;
                        assert!(frame <= 8, "frame 9 selected at elapsed {elapsed}");
                    }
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
