//! Renderer-local Classic visual mapping, bounded frame cache and resolved
//! frame data types.
//!
//! This module is independent of the filesystem and Bevy: it compiles for
//! native and `wasm32`, carries no simulation state and never treats a Bevy
//! handle or entity id as a game identity.
//!
//! # Versioned bounded visual map (probe version 1)
//!
//! The client-api projection supplies an opaque numeric `visual` id and
//! `variant`. For this bounded Classic probe only the following explicit
//! mapping exists ([`CLASSIC_PROBE_VISUAL_MAP_VERSION`] = 1):
//!
//! | visual | variant | asset profile |
//! |---|---|---|
//! | `1` | `0` | Sorceress empty default loadout (`class sorceress`, evidenced `GearClassProfile::sorceress_evidenced`, empty `GearEquipment`, mode `NU`), composed through the validated gear functions |
//! | `2` | `0` | Fallen1 monster look (`fallen1` `NU` packed sheet from `sprites/monsters/fallen1.json`) |
//!
//! Any other visual/variant is a typed [`ClassicSceneError::UnsupportedVisual`];
//! an unknown asset referenced by a mapped profile is a typed
//! `MissingRequiredContent`/`UnsupportedAsset`. There is no silent colored
//! rectangle fallback.
//!
//! # Bounded live pose/frame resolution
//!
//! The static probe map above stays version 1 and unchanged. Alongside it the
//! renderer exposes an explicit closed live pose map
//! ([`CLASSIC_LIVE_POSE_MAP_VERSION`]) for bounded local presentation:
//!
//! * empty Sorceress STF `NU` (neutral stand) and `RN` (run), and
//! * Fallen1 packed look `NU`, `A1` and `A2`.
//!
//! These mode codes are *asset/timing mode identifiers*, not gameplay state:
//! `NU` describes the loaded image/timing record, not a world-space movement
//! rule. The closed [`ClassicHeroMode`]/[`ClassicFallen1Mode`] enums reject
//! unknown pose strings with a typed [`ClassicSceneError::UnsupportedLivePose`];
//! mode-specific metadata/frame failures are typed and never fall back to `NU`.
//! [`ClassicLiveClipClock`] and [`classic_live_clip_frame_index`] are pure
//! presentation-only frame-selection math over source fps; they never read a
//! clock, RNG or simulation state. Source-timed attack presentation never
//! uses that display-only `f64` clock: [`ClassicLiveAnimationMetadata`]
//! preserves the exact reduced rational source fps provenance from the
//! verified manifest for authoritative frame/rate validation.
//!
//! Explicitly unsupported live poses (typed failure, never a fabricated stand
//! or `NU` fallback): Sorceress `SC`/attack/death/cast/idle-world modes, other
//! classes/weapons/loadouts, Fallen1 `WL`/`S1`/`S2`/`GH`/`DT`/`DD` and any
//! other look/mode. This bounded live API makes no whole-class animation
//! catalog or gameplay-mode claim; a later controller/advisor adapter must
//! select one of these closed profiles from authenticated actor presentation
//! state and pass only host presentation elapsed seconds to the clock.
//!
//! # Cache bound
//!
//! Resolved frames are cached lazily by [`ClassicFrameKey`] (static probe) or
//! [`ClassicLiveFrameKey`] (live profile + mode + direction + frame) in one
//! deterministic bounded LRU ([`MAX_CACHED_FRAMES`]). Decoded atlas pages are
//! cached by asset path in a separate bounded LRU (`MAX_CACHED_PAGES`). Nothing
//! eagerly loads a whole media tree or creates one full-atlas asset per frame;
//! the native loader owns those caches in `pack.rs`.

use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

use d2s_classic_assets::FrameEvents;
use d2s_classic_assets::geometry::{FrameBox, URect};
use d2s_classic_assets::manifest::ExactSourceFps;
use d2s_classic_assets::path::AssetRelPath;
use d2s_classic_assets::{
    AssetPathError, ClassicAssetError, GearBounds, GearMetadataError, GeometryError, ManifestError,
    TerrainError,
};

use super::placement::{LogicalPoint, PlacementError};

/// Version of the bounded visual/variant -> classic asset profile map.
pub const CLASSIC_PROBE_VISUAL_MAP_VERSION: u32 = 1;
/// Version of the separate bounded live pose map (never alters probe map v1).
pub const CLASSIC_LIVE_POSE_MAP_VERSION: u32 = 1;
/// Maximum accepted live animation frame rate (matches the gear metadata
/// schema bound; source timing values above it fail typed).
pub const MAX_LIVE_ANIMATION_FPS: f64 = 1000.0;
/// Probe visual id mapped to the empty-default Sorceress gear composition.
pub const CLASSIC_PROBE_VISUAL_SORCERESS: u32 = 1;
/// Probe visual id mapped to the Fallen1 packed monster look.
pub const CLASSIC_PROBE_VISUAL_FALLEN1: u32 = 2;
/// The single variant value accepted by probe map version 1.
pub const CLASSIC_PROBE_VARIANT: u16 = 0;
/// Classic sprite direction used for the downward-facing calibration frame
/// (`DirectionLut::Eight`/`Sixteen` both map down to direction 4).
pub const CLASSIC_PROBE_DOWN_DIRECTION: u8 = 4;
/// Calibration frame index (first idle frame).
pub const CLASSIC_PROBE_FRAME: u32 = 0;
/// Root calibration actor foot point for the Sorceress (logical right/down).
pub const CLASSIC_PROBE_SORCERESS_FOOT: LogicalPoint = LogicalPoint::new(0.0, 0.0);
/// Calibration foot point for the Fallen1 probe actor (right/down, below the
/// root actor so deterministic foreground depth ordering is exercised).
pub const CLASSIC_PROBE_FALLEN1_FOOT: LogicalPoint = LogicalPoint::new(140.0, 40.0);
/// Bounded per-frame resolved cache capacity.
pub const MAX_CACHED_FRAMES: usize = 16;
/// Bounded decoded-page cache capacity.
pub const MAX_CACHED_PAGES: usize = 4;
/// Bounded probe floor grid half extent in logical tile cells: `tx`, `ty`
/// both iterate `-8..=8` (289 cells; covers the corners of the 800x600
/// logical viewport around the origin).
pub const PROBE_FLOOR_GRID_RADIUS: i32 = 8;
/// Asset id key for the Fallen1 packed sheet manifest file.
pub const FALLEN1_MANIFEST_PATH: &str = "sprites/monsters/fallen1.json";
/// Asset id key for the Sorceress class gear manifest file.
pub const SORCERESS_GEAR_MANIFEST_PATH: &str = "gear/sorceress.json";
/// Asset id key for the top-level gear metadata manifest.
pub const GEAR_METADATA_PATH: &str = "gear.json";
/// Asset id key for the terrain tile manifest.
pub const TERRAIN_MANIFEST_PATH: &str = "tiles.json";
/// Probe terrain area id (Blood Moor).
pub const PROBE_TERRAIN_AREA: &str = "blood-moor";

/// Typed renderer-local failure. Failures are visible and never replaced by a
/// stand-in sprite, color card, guessed tile or synthetic asset.
#[derive(Debug)]
pub enum ClassicSceneError {
    Asset(ClassicAssetError),
    Terrain(TerrainError),
    Geometry(GeometryError),
    Placement(PlacementError),
    MissingRequiredContent {
        subject: String,
    },
    UnsupportedVisual {
        visual: u32,
        variant: u16,
        map_version: u32,
    },
    UnsupportedAsset {
        subject: String,
        reason: String,
    },
    EmptyFrame {
        subject: String,
        direction: u32,
        frame: u32,
    },
    InvalidPreparedScene {
        reason: String,
    },
    InvalidCapturePath {
        reason: String,
    },
    UnsupportedLivePose {
        subject: String,
        requested: String,
    },
    InvalidLiveAnimation {
        subject: String,
        reason: String,
    },
    InvalidLiveClockInput {
        reason: String,
    },
    /// Classic primary-projectile preparation/render failure.
    Projectile(super::live_scene::live_projectiles::ClassicLiveProjectileError),
}

impl std::fmt::Display for ClassicSceneError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Asset(error) => write!(f, "classic asset failure: {error}"),
            Self::Terrain(error) => write!(f, "classic terrain failure: {error}"),
            Self::Geometry(error) => write!(f, "classic frame geometry failure: {error}"),
            Self::Placement(error) => write!(f, "classic placement failure: {error}"),
            Self::MissingRequiredContent { subject } => {
                write!(f, "required classic content is missing: {subject}")
            }
            Self::UnsupportedVisual {
                visual,
                variant,
                map_version,
            } => write!(
                f,
                "visual {visual} variant {variant} is not in probe visual map version {map_version}"
            ),
            Self::UnsupportedAsset { subject, reason } => {
                write!(f, "classic asset {subject} is unsupported: {reason}")
            }
            Self::EmptyFrame {
                subject,
                direction,
                frame,
            } => write!(
                f,
                "{subject} direction {direction} frame {frame} is an explicit empty frame"
            ),
            Self::InvalidPreparedScene { reason } => {
                write!(f, "prepared classic scene is invalid: {reason}")
            }
            Self::InvalidCapturePath { reason } => {
                write!(f, "classic capture path is invalid: {reason}")
            }
            Self::UnsupportedLivePose { subject, requested } => {
                write!(
                    f,
                    "live classic pose {requested:?} is unsupported for {subject}"
                )
            }
            Self::InvalidLiveAnimation { subject, reason } => {
                write!(f, "invalid live classic animation for {subject}: {reason}")
            }
            Self::InvalidLiveClockInput { reason } => {
                write!(f, "invalid live classic clip clock input: {reason}")
            }
            Self::Projectile(error) => write!(f, "classic projectile failure: {error}"),
        }
    }
}

impl std::error::Error for ClassicSceneError {}

impl From<ClassicAssetError> for ClassicSceneError {
    fn from(error: ClassicAssetError) -> Self {
        Self::Asset(error)
    }
}

impl From<ManifestError> for ClassicSceneError {
    fn from(error: ManifestError) -> Self {
        Self::Asset(ClassicAssetError::Manifest(error))
    }
}

impl From<AssetPathError> for ClassicSceneError {
    fn from(error: AssetPathError) -> Self {
        Self::Asset(ClassicAssetError::Path(error))
    }
}

impl From<GearMetadataError> for ClassicSceneError {
    fn from(error: GearMetadataError) -> Self {
        Self::Asset(ClassicAssetError::GearMetadata(error))
    }
}

impl From<TerrainError> for ClassicSceneError {
    fn from(error: TerrainError) -> Self {
        Self::Terrain(error)
    }
}

impl From<GeometryError> for ClassicSceneError {
    fn from(error: GeometryError) -> Self {
        Self::Geometry(error)
    }
}

impl From<PlacementError> for ClassicSceneError {
    fn from(error: PlacementError) -> Self {
        Self::Placement(error)
    }
}

impl From<super::live_scene::live_projectiles::ClassicLiveProjectileError> for ClassicSceneError {
    fn from(error: super::live_scene::live_projectiles::ClassicLiveProjectileError) -> Self {
        Self::Projectile(error)
    }
}

/// Bounded, evidenced classic asset profile resolved from a probe visual id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ClassicVisualProfile {
    /// Empty-default Sorceress loadout composed from validated gear layers.
    SorceressEmptyIdle,
    /// Fallen1 idle packed sheet.
    Fallen1Idle,
}

impl ClassicVisualProfile {
    /// Resolve a probe visual/variant pair with the versioned bounded map.
    pub fn resolve_probe_visual(visual: u32, variant: u16) -> Result<Self, ClassicSceneError> {
        if variant != CLASSIC_PROBE_VARIANT {
            return Err(ClassicSceneError::UnsupportedVisual {
                visual,
                variant,
                map_version: CLASSIC_PROBE_VISUAL_MAP_VERSION,
            });
        }
        match visual {
            CLASSIC_PROBE_VISUAL_SORCERESS => Ok(Self::SorceressEmptyIdle),
            CLASSIC_PROBE_VISUAL_FALLEN1 => Ok(Self::Fallen1Idle),
            _ => Err(ClassicSceneError::UnsupportedVisual {
                visual,
                variant,
                map_version: CLASSIC_PROBE_VISUAL_MAP_VERSION,
            }),
        }
    }

    pub const fn profile_name(self) -> &'static str {
        match self {
            Self::SorceressEmptyIdle => "sorceress-stf-nu-empty-idle",
            Self::Fallen1Idle => "fallen1-nu-idle",
        }
    }

    /// Number of sheet directions declared by the evidenced animation.
    pub const fn directions(self) -> u32 {
        match self {
            Self::SorceressEmptyIdle => 16,
            Self::Fallen1Idle => 8,
        }
    }
}

/// Closed Sorceress empty-loadout STF modes supported by the bounded live
/// pose map. `Neutral` is source mode `NU` (12.5 fps) and `Run` is `RN`
/// (25 fps); these are presentation asset/timing modes, not world-space
/// movement or combat rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ClassicHeroMode {
    Neutral,
    Run,
}

impl ClassicHeroMode {
    pub const ALL: [Self; 2] = [Self::Neutral, Self::Run];

    /// Source mode code exactly as declared in the gear manifest.
    pub const fn mode_code(self) -> &'static str {
        match self {
            Self::Neutral => "NU",
            Self::Run => "RN",
        }
    }

    /// Strict mode-code parse. No trimming, case folding or defaulting to `NU`.
    pub fn from_mode_code(code: &str) -> Result<Self, ClassicSceneError> {
        match code {
            "NU" => Ok(Self::Neutral),
            "RN" => Ok(Self::Run),
            other => Err(ClassicSceneError::UnsupportedLivePose {
                subject: "sorceress empty STF hero".to_string(),
                requested: other.to_string(),
            }),
        }
    }
}

/// Closed Fallen1 packed-look modes supported by the bounded live pose map.
/// `Nu`/`A1`/`A2` are source image/timing descriptions, not gameplay rules;
/// missing or corrupt mode metadata fails typed and never falls back to `NU`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ClassicFallen1Mode {
    Nu,
    Attack1,
    Attack2,
}

impl ClassicFallen1Mode {
    pub const ALL: [Self; 3] = [Self::Nu, Self::Attack1, Self::Attack2];

    /// Source mode code exactly as declared in `fallen1.json`/`timings.json`.
    pub const fn mode_code(self) -> &'static str {
        match self {
            Self::Nu => "NU",
            Self::Attack1 => "A1",
            Self::Attack2 => "A2",
        }
    }

    /// Strict mode-code parse. No trimming, case folding or defaulting to `NU`.
    pub fn from_mode_code(code: &str) -> Result<Self, ClassicSceneError> {
        match code {
            "NU" => Ok(Self::Nu),
            "A1" => Ok(Self::Attack1),
            "A2" => Ok(Self::Attack2),
            other => Err(ClassicSceneError::UnsupportedLivePose {
                subject: "fallen1".to_string(),
                requested: other.to_string(),
            }),
        }
    }
}

/// Explicit closed live visual profile. Mode/profile identity is part of the
/// frame cache key, so `NU`/`RN` or `NU`/`A1` frames can never alias.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ClassicLiveProfile {
    SorceressEmpty { mode: ClassicHeroMode },
    Fallen1 { mode: ClassicFallen1Mode },
}

impl ClassicLiveProfile {
    pub const fn sorceress_empty(mode: ClassicHeroMode) -> Self {
        Self::SorceressEmpty { mode }
    }

    pub const fn fallen1(mode: ClassicFallen1Mode) -> Self {
        Self::Fallen1 { mode }
    }

    pub const fn mode_code(self) -> &'static str {
        match self {
            Self::SorceressEmpty { mode } => mode.mode_code(),
            Self::Fallen1 { mode } => mode.mode_code(),
        }
    }

    /// Evidenced source animation key for this profile. Sorceress entries are
    /// the gear manifest keys (`STF-NU`/`STF-RN`); Fallen1 entries are the
    /// look-token plus mode pair (`fallen1-NU`/`A1`/`A2`).
    pub const fn animation_key(self) -> &'static str {
        match self {
            Self::SorceressEmpty { mode } => match mode {
                ClassicHeroMode::Neutral => "STF-NU",
                ClassicHeroMode::Run => "STF-RN",
            },
            Self::Fallen1 { mode } => match mode {
                ClassicFallen1Mode::Nu => "fallen1-NU",
                ClassicFallen1Mode::Attack1 => "fallen1-A1",
                ClassicFallen1Mode::Attack2 => "fallen1-A2",
            },
        }
    }

    pub const fn profile_name(self) -> &'static str {
        match self {
            Self::SorceressEmpty { mode } => match mode {
                ClassicHeroMode::Neutral => "sorceress-stf-nu-empty-live",
                ClassicHeroMode::Run => "sorceress-stf-rn-empty-live",
            },
            Self::Fallen1 { mode } => match mode {
                ClassicFallen1Mode::Nu => "fallen1-nu-live",
                ClassicFallen1Mode::Attack1 => "fallen1-a1-live",
                ClassicFallen1Mode::Attack2 => "fallen1-a2-live",
            },
        }
    }

    pub const fn hero_mode(self) -> Option<ClassicHeroMode> {
        match self {
            Self::SorceressEmpty { mode } => Some(mode),
            Self::Fallen1 { .. } => None,
        }
    }

    pub const fn fallen1_mode(self) -> Option<ClassicFallen1Mode> {
        match self {
            Self::SorceressEmpty { .. } => None,
            Self::Fallen1 { mode } => Some(mode),
        }
    }
}

/// Key of one lazily resolved live classic frame. The full closed profile
/// (class + mode) is part of the key; direction/frame stay separate from
/// placement coordinates and frames are cached per key, never per atlas.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ClassicLiveFrameKey {
    pub profile: ClassicLiveProfile,
    pub direction: u8,
    pub frame: u32,
}

impl ClassicLiveFrameKey {
    pub const fn new(profile: ClassicLiveProfile, direction: u8, frame: u32) -> Self {
        Self {
            profile,
            direction,
            frame,
        }
    }
}

/// Bounded source metadata for one accepted live animation. `fps`, frame
/// count, direction count and optional event map come from the verified source
/// manifest/timing record; no values are invented here.
#[derive(Debug, Clone, PartialEq)]
pub struct ClassicLiveAnimationMetadata {
    pub profile: ClassicLiveProfile,
    pub animation_key: String,
    pub mode_code: &'static str,
    pub directions: u32,
    pub frames_per_direction: u32,
    /// Display-only source fps retained for existing clip/display math. Never
    /// authoritative for source-timed attack frame selection; use
    /// [`Self::fps_exact`] there.
    pub fps: f64,
    /// Exact reduced rational source fps provenance from a verified source
    /// manifest (`timings.json`). `None` means the value was built from a
    /// display-only float and cannot authoritatively time attack frames.
    pub fps_exact: Option<ExactSourceFps>,
    pub events: FrameEvents,
}

impl ClassicLiveAnimationMetadata {
    /// Validate and construct live animation metadata from source values.
    pub fn new(
        profile: ClassicLiveProfile,
        animation_key: String,
        directions: u32,
        frames_per_direction: u32,
        fps: f64,
        events: FrameEvents,
    ) -> Result<Self, ClassicSceneError> {
        let metadata = Self {
            profile,
            animation_key,
            mode_code: profile.mode_code(),
            directions,
            frames_per_direction,
            fps,
            fps_exact: None,
            events,
        };
        metadata.validate()?;
        Ok(metadata)
    }

    /// Attach verified exact rational source fps provenance and re-validate.
    /// Source-timed attack rendering requires this exact rational; the
    /// display-only `f64` is never promoted or rounded into it.
    pub fn with_exact_source_fps(
        mut self,
        fps_exact: ExactSourceFps,
    ) -> Result<Self, ClassicSceneError> {
        self.fps_exact = Some(fps_exact);
        self.validate()?;
        Ok(self)
    }

    /// Validate identity, geometry, fps and grounded event facts.
    pub fn validate(&self) -> Result<(), ClassicSceneError> {
        if self.animation_key != self.profile.animation_key() {
            return Err(ClassicSceneError::InvalidLiveAnimation {
                subject: self.profile.profile_name().to_string(),
                reason: format!(
                    "animation key {:?} does not match profile key {:?}",
                    self.animation_key,
                    self.profile.animation_key()
                ),
            });
        }
        if self.mode_code != self.profile.mode_code() {
            return Err(ClassicSceneError::InvalidLiveAnimation {
                subject: self.profile.profile_name().to_string(),
                reason: format!(
                    "mode code {:?} does not match profile mode {:?}",
                    self.mode_code,
                    self.profile.mode_code()
                ),
            });
        }
        if self.directions == 0 || self.frames_per_direction == 0 {
            return Err(ClassicSceneError::InvalidLiveAnimation {
                subject: self.profile.profile_name().to_string(),
                reason: format!(
                    "directions {} and framesPerDirection {} must both be positive",
                    self.directions, self.frames_per_direction
                ),
            });
        }
        validate_classic_live_fps(self.fps).map_err(|error| {
            ClassicSceneError::InvalidLiveAnimation {
                subject: self.profile.profile_name().to_string(),
                reason: error.to_string(),
            }
        })?;
        if let Some(exact) = self.fps_exact {
            if !exact.is_valid()
                || u32::try_from(exact.numerator()).is_err()
                || u32::try_from(exact.denominator()).is_err()
            {
                return Err(ClassicSceneError::InvalidLiveAnimation {
                    subject: self.profile.profile_name().to_string(),
                    reason: format!(
                        "exact source fps rational {}/{} is invalid or outside bounded u32 components",
                        exact.numerator(),
                        exact.denominator()
                    ),
                });
            }
            let display = exact.to_f64();
            if !display.is_finite() || display <= 0.0 {
                return Err(ClassicSceneError::InvalidLiveAnimation {
                    subject: self.profile.profile_name().to_string(),
                    reason: "exact source fps rational has no finite positive display value"
                        .to_string(),
                });
            }
        }
        if self.events.len() > self.frames_per_direction as usize {
            return Err(ClassicSceneError::InvalidLiveAnimation {
                subject: self.profile.profile_name().to_string(),
                reason: format!(
                    "event count {} exceeds framesPerDirection {}",
                    self.events.len(),
                    self.frames_per_direction
                ),
            });
        }
        for (&frame, &value) in &self.events {
            if frame >= self.frames_per_direction {
                return Err(ClassicSceneError::InvalidLiveAnimation {
                    subject: self.profile.profile_name().to_string(),
                    reason: format!(
                        "event frame {frame} out of bounds for framesPerDirection {}",
                        self.frames_per_direction
                    ),
                });
            }
            if value == 0 {
                return Err(ClassicSceneError::InvalidLiveAnimation {
                    subject: self.profile.profile_name().to_string(),
                    reason: format!("event frame {frame} has zero value"),
                });
            }
        }
        Ok(())
    }

    pub fn profile(&self) -> ClassicLiveProfile {
        self.profile
    }

    pub fn animation_key(&self) -> &str {
        &self.animation_key
    }

    pub fn mode_code(&self) -> &'static str {
        self.mode_code
    }

    pub fn directions(&self) -> u32 {
        self.directions
    }

    pub fn frames_per_direction(&self) -> u32 {
        self.frames_per_direction
    }

    /// Validated source playback rate (finite, positive and bounded).
    pub fn frame_rate(&self) -> f64 {
        self.fps
    }

    /// Exact reduced rational source fps provenance, when preserved from the
    /// verified source manifest.
    pub fn exact_frame_rate(&self) -> Option<ExactSourceFps> {
        self.fps_exact
    }

    /// Grounded event frames parsed from the source manifest/timing record.
    pub fn events(&self) -> &FrameEvents {
        &self.events
    }

    /// Grounded expected event value at a frame (only when metadata declares
    /// one; out-of-range frames return `None`).
    pub fn expected_event(&self, frame: u32) -> Option<u16> {
        if frame >= self.frames_per_direction {
            return None;
        }
        self.events.get(&frame).copied()
    }

    pub fn clock(&self) -> Result<ClassicLiveClipClock, ClassicSceneError> {
        ClassicLiveClipClock::new(self)
    }
}

/// One lazily resolved live frame with mode/profile-tagged identity, visible
/// center placement metadata and validated source animation metadata.
#[derive(Debug, Clone, PartialEq)]
pub struct ClassicLiveResolvedFrame {
    pub key: ClassicLiveFrameKey,
    pub profile: ClassicLiveProfile,
    /// Visible width in pixels (trim size for packed frames).
    pub width: u32,
    /// Visible height in pixels (trim size for packed frames).
    pub height: u32,
    /// Visible center relative to the actor foot point in logical right/down px.
    pub center_offset: LogicalPoint,
    /// Validated positive finite source playback fps (metadata only).
    pub fps: f64,
    /// Validated COF/gear order index for the frame's sprite direction.
    pub direction_order_index: u8,
    pub surface: ClassicResolvedSurface,
    pub diagnostics: ClassicFrameDiagnostics,
    pub animation: ClassicLiveAnimationMetadata,
}

impl ClassicLiveResolvedFrame {
    pub fn page_region(&self) -> Option<(&Arc<ClassicPageImage>, URect)> {
        match &self.surface {
            ClassicResolvedSurface::PageRegion { page, source } => Some((page, *source)),
            ClassicResolvedSurface::TightImage { .. } => None,
        }
    }

    pub fn events(&self) -> &FrameEvents {
        &self.animation.events
    }

    pub fn expected_event(&self, frame: u32) -> Option<u16> {
        self.animation.expected_event(frame)
    }

    pub fn frame_rate(&self) -> f64 {
        self.fps
    }
}

/// Validate a source playback frame rate for live presentation clocks: finite,
/// positive and within [`MAX_LIVE_ANIMATION_FPS`].
pub fn validate_classic_live_fps(fps: f64) -> Result<f64, ClassicSceneError> {
    if !fps.is_finite() || fps <= 0.0 || fps > MAX_LIVE_ANIMATION_FPS {
        return Err(ClassicSceneError::InvalidLiveAnimation {
            subject: "fps".to_string(),
            reason: format!("fps must be finite and in (0, {MAX_LIVE_ANIMATION_FPS}], got {fps}"),
        });
    }
    Ok(fps)
}

fn live_clock_validate(
    fps: f64,
    frames_per_direction: u32,
    elapsed_seconds: f64,
) -> Result<(f64, f64), ClassicSceneError> {
    let fps = validate_classic_live_fps(fps)?;
    if frames_per_direction == 0 {
        return Err(ClassicSceneError::InvalidLiveAnimation {
            subject: "clip clock".to_string(),
            reason: "framesPerDirection must be positive".to_string(),
        });
    }
    if !elapsed_seconds.is_finite() || elapsed_seconds < 0.0 {
        return Err(ClassicSceneError::InvalidLiveClockInput {
            reason: format!(
                "elapsed seconds must be finite and non-negative, got {elapsed_seconds}"
            ),
        });
    }
    let cycle_seconds = (frames_per_direction as f64) / fps;
    if !cycle_seconds.is_finite() || cycle_seconds <= 0.0 {
        return Err(ClassicSceneError::InvalidLiveClockInput {
            reason: "one animation cycle duration is not finite/positive".to_string(),
        });
    }
    Ok((fps, cycle_seconds))
}

fn live_clock_advance_playhead(
    playhead_frames: f64,
    fps: f64,
    frames_per_direction: u32,
    elapsed_seconds: f64,
) -> Result<(f64, u32), ClassicSceneError> {
    let (fps, cycle_seconds) = live_clock_validate(fps, frames_per_direction, elapsed_seconds)?;
    if !playhead_frames.is_finite() || playhead_frames < 0.0 {
        return Err(ClassicSceneError::InvalidLiveClockInput {
            reason: format!("playhead must be finite and non-negative, got {playhead_frames}"),
        });
    }
    let phase_seconds = elapsed_seconds.rem_euclid(cycle_seconds);
    let delta_frames = phase_seconds * fps;
    if !phase_seconds.is_finite() || !delta_frames.is_finite() {
        return Err(ClassicSceneError::InvalidLiveClockInput {
            reason: "elapsed time phase is not finite".to_string(),
        });
    }
    let frames_f64 = frames_per_direction as f64;
    let next = (playhead_frames + delta_frames).rem_euclid(frames_f64);
    if !next.is_finite() {
        return Err(ClassicSceneError::InvalidLiveClockInput {
            reason: "playhead frame position is not finite".to_string(),
        });
    }
    let clamped = if !(0.0..frames_f64).contains(&next) {
        0.0
    } else {
        next
    };
    let frame = clamped.floor();
    if !frame.is_finite() || frame < 0.0 || frame >= frames_f64 {
        return Err(ClassicSceneError::InvalidLiveClockInput {
            reason: "floored frame index left the bounded frame range".to_string(),
        });
    }
    Ok((clamped, frame as u32))
}

/// Pure presentation-only clip frame choice from source fps, frame count and
/// non-negative finite elapsed seconds starting at playhead frame 0. Fractional
/// frames are floored (never rounded to a coarse tick) and wrapped modulo the
/// frame count; invalid fps, zero frame count or negative/non-finite elapsed
/// seconds return a typed error instead of dividing by zero or producing NaN.
pub fn classic_live_clip_frame_index(
    fps: f64,
    frames_per_direction: u32,
    elapsed_seconds: f64,
) -> Result<u32, ClassicSceneError> {
    let (_, frame) = live_clock_advance_playhead(0.0, fps, frames_per_direction, elapsed_seconds)?;
    Ok(frame)
}

/// Presentation-only forward clip clock over validated source metadata.
///
/// It never reads a wall clock, RNG, or authoritative world state: callers
/// (for example a future advisor/adapter over presentation frames) pass
/// non-negative finite elapsed seconds, such as a host presentation delta
/// clamped before this call, and receive a bounded displayed frame index.
/// Negative or non-finite durations fail typed instead of rewinding or
/// poisoning the playhead. Re-selecting the same metadata identity preserves
/// the playhead; changing profile/mode, animation key, fps or frame count
/// resets the playhead to frame 0 so a mode switch can never continue another
/// mode's sequence.
#[derive(Debug, Clone, PartialEq)]
pub struct ClassicLiveClipClock {
    profile: ClassicLiveProfile,
    animation_key: String,
    fps: f64,
    frames_per_direction: u32,
    playhead_frames: f64,
}

impl ClassicLiveClipClock {
    pub fn new(metadata: &ClassicLiveAnimationMetadata) -> Result<Self, ClassicSceneError> {
        metadata.validate()?;
        Ok(Self {
            profile: metadata.profile,
            animation_key: metadata.animation_key.clone(),
            fps: metadata.fps,
            frames_per_direction: metadata.frames_per_direction,
            playhead_frames: 0.0,
        })
    }

    /// Adopt metadata from the same or a new accepted live profile. Identity
    /// change resets playhead to 0; identical identity keeps it.
    pub fn select(
        &mut self,
        metadata: &ClassicLiveAnimationMetadata,
    ) -> Result<(), ClassicSceneError> {
        metadata.validate()?;
        let changed = self.profile != metadata.profile
            || self.animation_key != metadata.animation_key
            || self.fps.to_bits() != metadata.fps.to_bits()
            || self.frames_per_direction != metadata.frames_per_direction;
        self.profile = metadata.profile;
        self.animation_key = metadata.animation_key.clone();
        self.fps = metadata.fps;
        self.frames_per_direction = metadata.frames_per_direction;
        if changed {
            self.playhead_frames = 0.0;
        }
        Ok(())
    }

    pub fn profile(&self) -> ClassicLiveProfile {
        self.profile
    }

    pub fn animation_key(&self) -> &str {
        &self.animation_key
    }

    pub fn fps(&self) -> f64 {
        self.fps
    }

    pub fn frames_per_direction(&self) -> u32 {
        self.frames_per_direction
    }

    pub fn playhead_frames(&self) -> f64 {
        self.playhead_frames
    }

    pub fn reset(&mut self) {
        self.playhead_frames = 0.0;
    }

    /// Advance forward by non-negative finite elapsed seconds and return the
    /// displayed frame index modulo the source frame count.
    pub fn advance_by(&mut self, elapsed_seconds: f64) -> Result<u32, ClassicSceneError> {
        let (next, frame) = live_clock_advance_playhead(
            self.playhead_frames,
            self.fps,
            self.frames_per_direction,
            elapsed_seconds,
        )?;
        self.playhead_frames = next;
        Ok(frame)
    }

    /// Peek the displayed frame for elapsed seconds without advancing the
    /// stored playhead. Forward only; negative elapsed is a typed error.
    pub fn frame_at_elapsed(&self, elapsed_seconds: f64) -> Result<u32, ClassicSceneError> {
        let (_, frame) = live_clock_advance_playhead(
            self.playhead_frames,
            self.fps,
            self.frames_per_direction,
            elapsed_seconds,
        )?;
        Ok(frame)
    }
}

/// Key of one lazily resolved classic probe frame. Direction/frame are separate from
/// placement coordinates; frames are cached per key, never per atlas.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ClassicFrameKey {
    pub visual: u32,
    pub variant: u16,
    pub direction: u8,
    pub frame: u32,
}

impl ClassicFrameKey {
    pub const fn new(visual: u32, variant: u16, direction: u8, frame: u32) -> Self {
        Self {
            visual,
            variant,
            direction,
            frame,
        }
    }
}

/// Decoded RGBA8 page held once behind an `Arc`; shared by every packed frame
/// that references the page.
#[derive(Debug, Clone, PartialEq)]
pub struct ClassicPageImage {
    pub path: AssetRelPath,
    pub width: u32,
    pub height: u32,
    pub rgba8: Vec<u8>,
}

impl ClassicPageImage {
    /// Checked RGBAPixel lookup for tests/diagnostics.
    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let index = ((y as usize)
            .checked_mul(self.width as usize)?
            .checked_add(x as usize)?)
        .checked_mul(4)?;
        let bytes = self.rgba8.get(index..index + 4)?;
        Some([bytes[0], bytes[1], bytes[2], bytes[3]])
    }
}

/// Resolved pixel surface for a frame.
#[derive(Debug, Clone, PartialEq)]
pub enum ClassicResolvedSurface {
    /// Tight composed RGBA8 image (gear layers composed into bounds).
    TightImage {
        width: u32,
        height: u32,
        rgba8: Vec<u8>,
    },
    /// Region of a shared decoded atlas page (packed sheet frame / tile atlas).
    PageRegion {
        page: Arc<ClassicPageImage>,
        source: URect,
    },
}

/// White-box source geometry retained for diagnostics/tests; placement uses
/// only the derived `center_offset` and visible size.
#[derive(Debug, Clone, PartialEq)]
pub enum ClassicFrameDiagnostics {
    Gear {
        bounds: GearBounds,
        opaque_pixels: usize,
    },
    Packed {
        source_rect: URect,
        trim: URect,
        frame_box: FrameBox,
        page_size: (u32, u32),
    },
}

/// One lazily resolved classic frame with visible-center placement metadata.
#[derive(Debug, Clone, PartialEq)]
pub struct ClassicResolvedFrame {
    pub key: ClassicFrameKey,
    pub profile: ClassicVisualProfile,
    /// Visible width in pixels (trim size for packed frames).
    pub width: u32,
    /// Visible height in pixels (trim size for packed frames).
    pub height: u32,
    /// Visible center relative to the actor foot point in logical right/down px.
    pub center_offset: LogicalPoint,
    /// Evidenced playback fps from the manifest/timing record (metadata only;
    /// never drives simulation or authoritative tick timing).
    pub fps: Option<f64>,
    /// Validated COF/gear order index for the frame's sprite direction.
    pub direction_order_index: u8,
    pub surface: ClassicResolvedSurface,
    pub diagnostics: ClassicFrameDiagnostics,
}

impl ClassicResolvedFrame {
    pub fn page_region(&self) -> Option<(&Arc<ClassicPageImage>, URect)> {
        match &self.surface {
            ClassicResolvedSurface::PageRegion { page, source } => Some((page, *source)),
            ClassicResolvedSurface::TightImage { .. } => None,
        }
    }
}

/// Deterministic bounded LRU cache keyed by an ordered key type.
///
/// The cache never iterates a hash map: entries are stored in a `BTreeMap` and
/// the LRU order is an explicit `VecDeque`. This is presentation caching only.
#[derive(Debug, Clone)]
pub struct BoundedLruCache<K: Ord + Clone, V> {
    capacity: usize,
    entries: BTreeMap<K, V>,
    order: VecDeque<K>,
}

impl<K: Ord + Clone, V> BoundedLruCache<K, V> {
    /// Construct a cache with at least one entry capacity.
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            entries: BTreeMap::new(),
            order: VecDeque::new(),
        }
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn contains_key(&self, key: &K) -> bool {
        self.entries.contains_key(key)
    }

    pub fn peek(&self, key: &K) -> Option<&V> {
        self.entries.get(key)
    }

    /// Get and mark the entry most-recently-used.
    pub fn get(&mut self, key: &K) -> Option<&V> {
        if self.entries.contains_key(key) {
            self.touch(key);
            self.entries.get(key)
        } else {
            None
        }
    }

    /// Insert/replace an entry, evicting the least-recently-used entry when
    /// over capacity. Returns the evicted `(key, value)` if any.
    pub fn insert(&mut self, key: K, value: V) -> Option<(K, V)> {
        if let Some(existing) = self.entries.get_mut(&key) {
            *existing = value;
            self.touch(&key);
            return None;
        }
        let mut evicted = None;
        while self.entries.len() >= self.capacity {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some(value) = self.entries.remove(&oldest) {
                evicted = Some((oldest, value));
            }
        }
        self.entries.insert(key.clone(), value);
        self.order.push_back(key);
        evicted
    }

    fn touch(&mut self, key: &K) {
        if let Some(position) = self.order.iter().position(|entry| entry == key) {
            self.order.remove(position);
        }
        self.order.push_back(key.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_visual_map_is_versioned_bounded_and_explicit() {
        assert_eq!(CLASSIC_PROBE_VISUAL_MAP_VERSION, 1);
        assert_eq!(
            ClassicVisualProfile::resolve_probe_visual(1, 0).unwrap(),
            ClassicVisualProfile::SorceressEmptyIdle
        );
        assert_eq!(
            ClassicVisualProfile::resolve_probe_visual(2, 0).unwrap(),
            ClassicVisualProfile::Fallen1Idle
        );
        assert_eq!(ClassicVisualProfile::SorceressEmptyIdle.directions(), 16);
        assert_eq!(ClassicVisualProfile::Fallen1Idle.directions(), 8);
        for (visual, variant) in [(0, 0), (3, 0), (1, 1), (2, 7), (u32::MAX, 0)] {
            assert!(matches!(
                ClassicVisualProfile::resolve_probe_visual(visual, variant),
                Err(ClassicSceneError::UnsupportedVisual { .. })
            ));
        }
    }

    #[test]
    fn bounded_cache_evicts_lru_entries_deterministically() {
        let mut cache = BoundedLruCache::new(3);
        assert_eq!(cache.capacity(), 3);
        assert!(cache.is_empty());
        assert!(cache.insert(1, "a").is_none());
        assert!(cache.insert(2, "b").is_none());
        assert!(cache.insert(3, "c").is_none());
        assert_eq!(cache.len(), 3);
        // Touch 1 so 2 becomes least-recently-used.
        assert_eq!(cache.get(&1), Some(&"a"));
        let evicted = cache.insert(4, "d").unwrap();
        assert_eq!(evicted, (2, "b"));
        assert_eq!(cache.len(), 3);
        assert!(!cache.contains_key(&2));
        assert_eq!(cache.peek(&1), Some(&"a"));
        // Replacing an existing key updates in place without eviction.
        assert!(cache.insert(3, "C").is_none());
        assert_eq!(cache.peek(&3), Some(&"C"));
        assert_eq!(cache.len(), 3);
        // Deterministic key ordering is BTreeMap order, not hash order.
        assert_eq!(BoundedLruCache::<u32, &str>::new(0).capacity(), 1);
    }

    #[test]
    fn page_image_pixel_lookup_is_bounds_checked() {
        let page = ClassicPageImage {
            path: AssetRelPath::parse("tiles/blood-moor.png").unwrap(),
            width: 2,
            height: 2,
            rgba8: vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16],
        };
        assert_eq!(page.pixel(0, 0), Some([1, 2, 3, 4]));
        assert_eq!(page.pixel(1, 1), Some([13, 14, 15, 16]));
        assert_eq!(page.pixel(2, 0), None);
        assert_eq!(page.pixel(0, 2), None);
    }
}
