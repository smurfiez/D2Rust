//! Bounded real Classic primary-projectile presentation state.
//!
//! This module owns the cohesive projectile-only pieces of the bounded live
//! scene: caller-supplied skill appearance mapping, closed prepared-profile
//! metadata, canonical timed-projectile validation, anchored quad placement,
//! the source `Rgba8Unorm`/linear-sampler page image helper, the real
//! `ClassicProjectileMaterial` asset cache and the bounded live projectile
//! render bookkeeping.
//!
//! Scope is strictly the **primary projectile body** of the three closed
//! opening skills (`Fire Bolt`, `Charged Bolt`, `Ice Bolt`) using the real
//! retained pages requested by the live pack plan. Source secondary effects
//! (`explosion`, `overlay` including Charged Bolt's `lightning`, and world
//! `light` including Charged Bolt's `flicker`) are preserved as explicit
//! deferred metadata on the prepared profile and are never rendered or
//! scheduled here. No trajectory, hit/impact timing, interpolation, D2R
//! asset, colored square or fake fallback frame is produced.
//!
//! No numeric host appearance ID is hardcoded here: the application supplies
//! the closed visual/variant mapping ([`ClassicLiveProjectileAppearance`]).

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;
use std::sync::Arc;

use bevy::asset::{Handle, RenderAssetUsages};
use bevy::image::{Image, ImageSampler};
use bevy::mesh::Mesh;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension};
use bevy::sprite_render::MeshMaterial2d;

use d2s_classic_assets::ClassicAssetError;
use d2s_classic_assets::geometry::{FrameBox, PixelSize, SourceRef, URect};
use d2s_classic_assets::missiles::{
    ClassicProjectileAssetTiming, ClassicProjectileFrame, ClassicProjectileProfile,
    ExactProjectileSourceFps, MAX_PROJECTILE_CLOCK_UNITS, MissileSheet,
    PROJECTILE_SOURCE_DIRECTIONS, ProjectileAssetError, ProjectileBlend, ProjectileLight,
    ProjectileLoopRange, ProjectilePrimaryPlaybackPolicy,
};
use d2s_classic_assets::path::AssetRelPath;

use super::super::placement::{
    LogicalPoint, PlacementError, actor_depth_z, logical_to_bevy_translation, packed_frame_center,
    sprite_bevy_translation,
};
use super::super::projectile_material::{
    CLASSIC_PROJECTILE_SOURCE_TEXTURE_FORMAT, ClassicProjectileCompositingSpaceError,
    ClassicProjectileMaterial, ClassicProjectileMaterialInitError, ClassicProjectileQuadError,
    ClassicProjectileQuadGeometry, ClassicProjectileSourceImageError,
    classic_projectile_quad_geometry, classic_projectile_quad_mesh,
    validate_classic_projectile_compositing_space, validate_classic_projectile_source_image,
};
use super::super::visual::ClassicPageImage;
use super::{ClassicLiveActorVisual, ClassicLiveSceneProfile};
use crate::presentation::view::{PresentationEntityId, ProjectileSkillView, TimedProjectileView};

/// Hard cap on simultaneously rendered live projectile presentations.
pub const MAX_LIVE_PROJECTILES: usize = 64;
/// Hard cap on cached projectile frame meshes (keyed by profile/direction/frame).
pub const MAX_LIVE_PROJECTILE_FRAMES: usize = 64;
/// Hard cap on cached projectile source pages/material handles (one per closed
/// profile asset path, at most the three closed profiles).
pub const MAX_LIVE_PROJECTILE_PAGES: usize = 3;
/// Hard cap on retained recently-retired projectile presentation IDs per
/// renderer epoch (defense in depth; the bridge keeps the full per-epoch
/// retired slot history). Oldest records are evicted beyond this bound.
pub const MAX_LIVE_RETIRED_PROJECTILES: usize = 1024;

/// Exact pinned source frame rate (`25/1`) shared by the three closed
/// primary missile records. A manifest entry with any other fps is rejected.
pub const CLASSIC_PROJECTILE_PRIMARY_FPS_NUMERATOR: u32 = 25;
/// Exact pinned source frame rate denominator.
pub const CLASSIC_PROJECTILE_PRIMARY_FPS_DENOMINATOR: u32 = 1;

/// Typed failure for Classic primary-projectile preparation and rendering.
/// Every variant is visible and never replaced by a fallback frame, a neutral
/// pose, a colored square or a silent skip.
#[derive(Debug)]
pub enum ClassicLiveProjectileError {
    /// Prepared live scene has no validated metadata for this closed profile.
    MissingPreparedProfile { profile: ClassicProjectileProfile },
    /// Prepared profile metadata is invalid or names another entry.
    InvalidPreparedProfile {
        profile: ClassicProjectileProfile,
        reason: String,
    },
    /// The scene profile/plugin supplied no projectile appearance mapping.
    MissingAppearanceMapping { profile: ClassicProjectileProfile },
    /// Entity appearance disagrees with its timed projectile skill, or a
    /// projectile appearance is used without `TimedProjectile`.
    AppearanceMismatch {
        profile: Option<ClassicProjectileProfile>,
        reason: String,
    },
    /// Timed projectile view fails canonical protocol/client validation.
    InvalidCanonicalState { reason: String },
    /// Missile asset/timing/geometry/metadata error from the classic layer.
    Asset(ProjectileAssetError),
    /// Pack/source path/hash/retained read error.
    ClassicAsset(ClassicAssetError),
    /// Strict `missiles.json` duplicate-key/JSON parse rejection.
    ManifestStrictJson { reason: String },
    /// `missiles.json` lacks a closed token/path or has mismatched metadata.
    ManifestProfile {
        profile: ClassicProjectileProfile,
        reason: String,
    },
    /// Manifest declares unmodeled fields or non-pinned metadata.
    UnsupportedManifestMetadata {
        profile: ClassicProjectileProfile,
        reason: String,
    },
    /// Prepared source page does not satisfy the raw-sample material contract.
    SourceImage(ClassicProjectileSourceImageError),
    /// Camera compositing space does not satisfy the raw-source policy.
    CompositingSpace(ClassicProjectileCompositingSpaceError),
    /// Anchored quad geometry rejected the resolved source frame.
    Quad(ClassicProjectileQuadError),
    /// Placement helper rejected a non-finite anchor/center/depth.
    Placement(PlacementError),
    /// Windowed material registration failed; no fake render device exists.
    MaterialUnavailable { reason: String },
    /// Provider returned a frame/source/page disagreeing with the prepared
    /// profile and requested `(profile, direction, frame)`.
    ResolvedFrameMismatch {
        profile: ClassicProjectileProfile,
        reason: String,
    },
    /// Provider has no projectile capability (for example a stub provider).
    ProviderUnsupported { profile: ClassicProjectileProfile },
    /// More live `TimedProjectile` entities than the bounded scene accepts.
    TooManyLiveProjectiles { count: usize, max: usize },
    /// More distinct projectile page/material entries than the bounded cache.
    TooManyProjectilePages { count: usize, max: usize },
    /// A retired projectile presentation ID reappeared in the same epoch.
    ResurrectedPresentationId { id: PresentationEntityId },
    /// Projectile render state was accessed before the plugin initialized it.
    StateUnavailable,
}

impl fmt::Display for ClassicLiveProjectileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingPreparedProfile { profile } => write!(
                f,
                "no prepared Classic projectile profile metadata exists for {profile:?}"
            ),
            Self::InvalidPreparedProfile { profile, reason } => write!(
                f,
                "prepared Classic projectile profile {profile:?} is invalid: {reason}"
            ),
            Self::MissingAppearanceMapping { profile } => write!(
                f,
                "scene profile has no projectile appearance mapping for {profile:?}"
            ),
            Self::AppearanceMismatch { profile, reason } => match profile {
                Some(profile) => write!(
                    f,
                    "projectile appearance disagrees with timed skill {profile:?}: {reason}"
                ),
                None => write!(f, "projectile appearance mismatch: {reason}"),
            },
            Self::InvalidCanonicalState { reason } => {
                write!(f, "accepted timed projectile view is invalid: {reason}")
            }
            Self::Asset(error) => write!(f, "classic projectile asset failure: {error}"),
            Self::ClassicAsset(error) => write!(f, "classic projectile source failure: {error}"),
            Self::ManifestStrictJson { reason } => {
                write!(f, "strict missiles.json parse failed: {reason}")
            }
            Self::ManifestProfile { profile, reason } => {
                write!(f, "missiles.json profile {profile:?} is invalid: {reason}")
            }
            Self::UnsupportedManifestMetadata { profile, reason } => write!(
                f,
                "missiles.json profile {profile:?} carries unsupported metadata: {reason}"
            ),
            Self::SourceImage(error) => {
                write!(f, "projectile source page image is invalid: {error}")
            }
            Self::CompositingSpace(error) => {
                write!(f, "projectile compositing space is invalid: {error}")
            }
            Self::Quad(error) => write!(f, "projectile quad geometry is invalid: {error}"),
            Self::Placement(error) => write!(f, "projectile placement is invalid: {error}"),
            Self::MaterialUnavailable { reason } => {
                write!(f, "classic projectile material is unavailable: {reason}")
            }
            Self::ResolvedFrameMismatch { profile, reason } => write!(
                f,
                "resolved projectile frame for {profile:?} disagrees with the validated request: {reason}"
            ),
            Self::ProviderUnsupported { profile } => write!(
                f,
                "live frame provider has no source-backed projectile frame for {profile:?}"
            ),
            Self::TooManyLiveProjectiles { count, max } => write!(
                f,
                "live scene received {count} simultaneous projectiles, exceeding bound {max}"
            ),
            Self::TooManyProjectilePages { count, max } => write!(
                f,
                "projectile page cache holds {count} entries, exceeding bound {max}"
            ),
            Self::ResurrectedPresentationId { id } => write!(
                f,
                "retired projectile presentation id slot={} generation={:?} was resurrected in the same render epoch",
                id.slot, id.generation
            ),
            Self::StateUnavailable => {
                f.write_str("classic live projectile render state is unavailable")
            }
        }
    }
}

impl std::error::Error for ClassicLiveProjectileError {}

impl From<d2s_classic_assets::GeometryError> for ClassicLiveProjectileError {
    fn from(error: d2s_classic_assets::GeometryError) -> Self {
        Self::Asset(ProjectileAssetError::Geometry(error))
    }
}

impl From<ProjectileAssetError> for ClassicLiveProjectileError {
    fn from(error: ProjectileAssetError) -> Self {
        Self::Asset(error)
    }
}

impl From<ClassicAssetError> for ClassicLiveProjectileError {
    fn from(error: ClassicAssetError) -> Self {
        Self::ClassicAsset(error)
    }
}

impl From<PlacementError> for ClassicLiveProjectileError {
    fn from(error: PlacementError) -> Self {
        Self::Placement(error)
    }
}

impl From<ClassicProjectileQuadError> for ClassicLiveProjectileError {
    fn from(error: ClassicProjectileQuadError) -> Self {
        Self::Quad(error)
    }
}

impl From<ClassicProjectileSourceImageError> for ClassicLiveProjectileError {
    fn from(error: ClassicProjectileSourceImageError) -> Self {
        Self::SourceImage(error)
    }
}

impl From<ClassicProjectileCompositingSpaceError> for ClassicLiveProjectileError {
    fn from(error: ClassicProjectileCompositingSpaceError) -> Self {
        Self::CompositingSpace(error)
    }
}

/// Caller-supplied host appearance mapping for the three closed opening
/// projectile skills. No host numeric ID is hardcoded in `d2s-bevy`; the app
/// builds this from its own semantic visual constants.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ClassicLiveProjectileAppearance {
    /// Fire Bolt presented appearance.
    pub fire_bolt: ClassicLiveActorVisual,
    /// Charged Bolt presented appearance.
    pub charged_bolt: ClassicLiveActorVisual,
    /// Ice Bolt presented appearance.
    pub ice_bolt: ClassicLiveActorVisual,
}

impl ClassicLiveProjectileAppearance {
    /// Construct from three numeric semantic appearance pairs.
    pub const fn new(
        fire_bolt_visual: u32,
        fire_bolt_variant: u16,
        charged_bolt_visual: u32,
        charged_bolt_variant: u16,
        ice_bolt_visual: u32,
        ice_bolt_variant: u16,
    ) -> Self {
        Self {
            fire_bolt: ClassicLiveActorVisual::new(fire_bolt_visual, fire_bolt_variant),
            charged_bolt: ClassicLiveActorVisual::new(charged_bolt_visual, charged_bolt_variant),
            ice_bolt: ClassicLiveActorVisual::new(ice_bolt_visual, ice_bolt_variant),
        }
    }

    /// Expected host appearance for one closed profile.
    pub const fn appearance_for(self, profile: ClassicProjectileProfile) -> ClassicLiveActorVisual {
        match profile {
            ClassicProjectileProfile::FireBolt => self.fire_bolt,
            ClassicProjectileProfile::ChargedBolt => self.charged_bolt,
            ClassicProjectileProfile::IceBolt => self.ice_bolt,
        }
    }

    /// Resolve an accepted numeric appearance back to a closed projectile
    /// profile, or `None` when it is not one of the three mapped appearances.
    pub const fn resolve(self, visual: u32, variant: u16) -> Option<ClassicProjectileProfile> {
        if visual == self.fire_bolt.visual && variant == self.fire_bolt.variant {
            Some(ClassicProjectileProfile::FireBolt)
        } else if visual == self.charged_bolt.visual && variant == self.charged_bolt.variant {
            Some(ClassicProjectileProfile::ChargedBolt)
        } else if visual == self.ice_bolt.visual && variant == self.ice_bolt.variant {
            Some(ClassicProjectileProfile::IceBolt)
        } else {
            None
        }
    }

    /// Validate that all three projectile appearances are distinct from each
    /// other and from the bounded actor appearances.
    pub fn validate_against(
        &self,
        actor_profile: &ClassicLiveSceneProfile,
    ) -> Result<(), ClassicLiveProjectileError> {
        let entries = [
            (ClassicProjectileProfile::FireBolt, self.fire_bolt),
            (ClassicProjectileProfile::ChargedBolt, self.charged_bolt),
            (ClassicProjectileProfile::IceBolt, self.ice_bolt),
        ];
        for (index, (profile, appearance)) in entries.iter().enumerate() {
            if *appearance == actor_profile.hero || *appearance == actor_profile.fallen1 {
                return Err(ClassicLiveProjectileError::AppearanceMismatch {
                    profile: Some(*profile),
                    reason: "projectile appearance collides with a bounded actor appearance"
                        .to_string(),
                });
            }
            for (other_profile, other) in entries.iter().skip(index + 1) {
                if appearance == other {
                    return Err(ClassicLiveProjectileError::AppearanceMismatch {
                        profile: Some(*other_profile),
                        reason: format!(
                            "projectile appearances for {profile:?} and {other_profile:?} collide"
                        ),
                    });
                }
            }
        }
        Ok(())
    }
}

/// Deferred secondary source effects preserved verbatim but explicitly not
/// rendered by the primary-body-only support in this module.
#[derive(Debug, Clone, PartialEq)]
pub struct ClassicLiveProjectileDeferredEffects {
    /// Source `explosion` token (Fire Bolt / Ice Bolt), not rendered here.
    pub explosion: Option<String>,
    /// Source `overlay` token (Charged Bolt `lightning`), not rendered here.
    pub overlay: Option<String>,
    /// Source world light metadata (including Charged flicker), not rendered.
    pub light: Option<ProjectileLight>,
}

/// Identity of the one decoded source page image and its derived material
/// handle. Keyed by profile, exact retained path and both source digests, so
/// no two pages or profile aliases can ever share an entry.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ClassicProjectilePageKey {
    /// Closed projectile profile owning this page.
    pub profile: ClassicProjectileProfile,
    /// Exact retained source PNG path.
    pub asset_path: AssetRelPath,
    /// SHA-256 of the original compressed PNG bytes.
    pub png_sha256: [u8; 32],
    /// SHA-256 of the decoded RGBA8 page pixels.
    pub rgba8_sha256: [u8; 32],
    /// Decoded page width in pixels.
    pub width: u32,
    /// Decoded page height in pixels.
    pub height: u32,
}

/// Validated prepared metadata for one closed primary projectile profile.
#[derive(Debug, Clone, PartialEq)]
pub struct ClassicLiveProjectilePreparedProfile {
    /// Closed profile identity.
    pub profile: ClassicProjectileProfile,
    /// Exact `missiles.json` token.
    pub token: String,
    /// Validated exact source timing/layout metadata.
    pub timing: ClassicProjectileAssetTiming,
    /// Validated primary-body playback policy (`FullRange` or source
    /// `IntroThenLoop 2..=8` for Charged Bolt).
    pub policy: ProjectilePrimaryPlaybackPolicy,
    /// Source blend interpretation (validated `add` only).
    pub blend: ProjectileBlend,
    /// Exact expected decoded page identity.
    pub page_key: ClassicProjectilePageKey,
    /// Explicit source secondary effects deferred from primary-body rendering.
    pub deferred_effects: ClassicLiveProjectileDeferredEffects,
}

/// Pinned exact page size for one closed profile (`frame box * frames columns`
/// by `frame box * directions rows`).
pub fn expected_primary_page_size(
    profile: ClassicProjectileProfile,
) -> Result<PixelSize, ClassicLiveProjectileError> {
    let layout = profile.primary_source_layout();
    let width = layout
        .frame_box
        .width
        .checked_mul(layout.frames_per_direction)
        .ok_or(ClassicLiveProjectileError::InvalidPreparedProfile {
            profile,
            reason: "page width overflow".to_string(),
        })?;
    let height = layout
        .frame_box
        .height
        .checked_mul(layout.directions)
        .ok_or(ClassicLiveProjectileError::InvalidPreparedProfile {
            profile,
            reason: "page height overflow".to_string(),
        })?;
    Ok(PixelSize::new(width, height))
}

/// Pinned expected deferred effect metadata for each closed profile (from the
/// verified `missiles.json` snapshot record).
pub fn expected_primary_deferred_effects(
    profile: ClassicProjectileProfile,
) -> ClassicLiveProjectileDeferredEffects {
    let light = |radius: u32, color: u32, flicker: Option<u32>| {
        Some(ProjectileLight {
            radius,
            color,
            flicker,
            unmodeled_fields: BTreeMap::new(),
        })
    };
    match profile {
        ClassicProjectileProfile::FireBolt => ClassicLiveProjectileDeferredEffects {
            explosion: Some("fireexplode".to_string()),
            overlay: None,
            light: light(7, 16_757_312, None),
        },
        ClassicProjectileProfile::ChargedBolt => ClassicLiveProjectileDeferredEffects {
            explosion: None,
            overlay: Some("lightning".to_string()),
            light: light(3, 16_777_215, Some(4)),
        },
        ClassicProjectileProfile::IceBolt => ClassicLiveProjectileDeferredEffects {
            explosion: Some("iceexplode".to_string()),
            overlay: None,
            light: light(7, 5_329_407, None),
        },
    }
}

impl ClassicLiveProjectilePreparedProfile {
    /// Validate a parsed `missiles.json` sheet against the exact closed
    /// primary profile and bind it to the decoded page identity.
    ///
    /// This rejects wrong token/path aliases, wrong frame layout/origin/loop,
    /// non-`25/1` fps, non-additive blend, declared events, class-restricted
    /// alias entries, unknown sheet/light fields and any deviation from the
    /// pinned source deferred effect metadata. Nothing is normalized or
    /// guessed.
    pub fn from_sheet(
        profile: ClassicProjectileProfile,
        sheet: &MissileSheet,
        page_key: ClassicProjectilePageKey,
    ) -> Result<Self, ClassicLiveProjectileError> {
        if sheet.token() != profile.asset_token() {
            return Err(ClassicLiveProjectileError::ManifestProfile {
                profile,
                reason: format!(
                    "expected exact token {}, found {}",
                    profile.asset_token(),
                    sheet.token()
                ),
            });
        }
        if sheet.file().as_str() != profile.asset_path() {
            return Err(ClassicLiveProjectileError::ManifestProfile {
                profile,
                reason: format!(
                    "expected exact path {}, found {}",
                    profile.asset_path(),
                    sheet.file().as_str()
                ),
            });
        }
        if sheet.classes().is_some() {
            return Err(ClassicLiveProjectileError::UnsupportedManifestMetadata {
                profile,
                reason: "class-restricted alias entry is not a primary opening projectile"
                    .to_string(),
            });
        }
        if !sheet.unmodeled_fields().is_empty() {
            return Err(ClassicLiveProjectileError::UnsupportedManifestMetadata {
                profile,
                reason: format!(
                    "unknown manifest fields: {:?}",
                    sheet.unmodeled_fields().keys().collect::<Vec<_>>()
                ),
            });
        }
        if !sheet.blend().is_add() {
            return Err(ClassicLiveProjectileError::UnsupportedManifestMetadata {
                profile,
                reason: format!(
                    "source blend must be \"add\", found {:?}",
                    sheet.blend().as_str()
                ),
            });
        }
        let timing = sheet.asset_timing()?;
        if timing.directions != PROJECTILE_SOURCE_DIRECTIONS {
            return Err(ClassicLiveProjectileError::UnsupportedManifestMetadata {
                profile,
                reason: format!(
                    "expected {PROJECTILE_SOURCE_DIRECTIONS} directions, found {}",
                    timing.directions
                ),
            });
        }
        let expected_fps = ExactProjectileSourceFps::new(
            CLASSIC_PROJECTILE_PRIMARY_FPS_NUMERATOR,
            CLASSIC_PROJECTILE_PRIMARY_FPS_DENOMINATOR,
        )?;
        if timing.fps != expected_fps {
            return Err(ClassicLiveProjectileError::UnsupportedManifestMetadata {
                profile,
                reason: format!(
                    "expected exact source fps {expected_fps}, found {}",
                    timing.fps
                ),
            });
        }
        let layout = profile.primary_source_layout();
        let policy = timing.primary_playback_policy(profile)?;
        if policy != layout.policy {
            return Err(ClassicLiveProjectileError::InvalidPreparedProfile {
                profile,
                reason: format!(
                    "primary playback policy {policy:?} disagrees with pinned {:?}",
                    layout.policy
                ),
            });
        }
        if timing.frame_box != layout.frame_box
            || timing.frames_per_direction != layout.frames_per_direction
            || timing.loop_range != Some(layout.loop_range)
        {
            return Err(ClassicLiveProjectileError::InvalidPreparedProfile {
                profile,
                reason: "timing frame box/frame count/loop disagrees with the closed layout"
                    .to_string(),
            });
        }
        let deferred_effects = ClassicLiveProjectileDeferredEffects {
            explosion: sheet.explosion().map(str::to_string),
            overlay: sheet.overlay().map(str::to_string),
            light: sheet.light().cloned(),
        };
        if let Some(light) = &deferred_effects.light
            && !light.unmodeled_fields.is_empty()
        {
            return Err(ClassicLiveProjectileError::UnsupportedManifestMetadata {
                profile,
                reason: "unknown light metadata fields".to_string(),
            });
        }
        if deferred_effects != expected_primary_deferred_effects(profile) {
            return Err(ClassicLiveProjectileError::UnsupportedManifestMetadata {
                profile,
                reason: format!(
                    "deferred effect metadata disagrees with pinned source entry: {deferred_effects:?}"
                ),
            });
        }
        let expected_page = expected_primary_page_size(profile)?;
        if page_key.profile != profile
            || page_key.asset_path.as_str() != profile.asset_path()
            || page_key.width != expected_page.width
            || page_key.height != expected_page.height
            || page_key.width == 0
            || page_key.height == 0
        {
            return Err(ClassicLiveProjectileError::ManifestProfile {
                profile,
                reason: format!(
                    "page identity {:?} does not match exact profile path/size {}x{}",
                    page_key, expected_page.width, expected_page.height
                ),
            });
        }
        let prepared = Self {
            profile,
            token: profile.asset_token().to_string(),
            timing,
            policy,
            blend: sheet.blend().clone(),
            page_key,
            deferred_effects,
        };
        prepared.validate()?;
        Ok(prepared)
    }

    /// Revalidate every closed invariant of this prepared profile.
    pub fn validate(&self) -> Result<(), ClassicLiveProjectileError> {
        let profile = self.profile;
        let fail =
            |reason: String| ClassicLiveProjectileError::InvalidPreparedProfile { profile, reason };
        if self.token != profile.asset_token() {
            return Err(fail(format!(
                "token {} is not the closed token",
                self.token
            )));
        }
        if self.timing.asset_path.as_str() != profile.asset_path() {
            return Err(fail(format!(
                "timing path {} is not the closed path",
                self.timing.asset_path
            )));
        }
        if self.timing.directions != PROJECTILE_SOURCE_DIRECTIONS
            || self.timing.frames_per_direction == 0
        {
            return Err(fail("invalid direction/frame count".to_string()));
        }
        let expected_fps = ExactProjectileSourceFps::new(
            CLASSIC_PROJECTILE_PRIMARY_FPS_NUMERATOR,
            CLASSIC_PROJECTILE_PRIMARY_FPS_DENOMINATOR,
        )?;
        if self.timing.fps != expected_fps {
            return Err(fail(format!(
                "source fps {} is not exact {expected_fps}",
                self.timing.fps
            )));
        }
        if !self.blend.is_add() {
            return Err(fail(format!(
                "blend {:?} is not additive",
                self.blend.as_str()
            )));
        }
        let layout = profile.primary_source_layout();
        let policy = self.timing.primary_playback_policy(profile)?;
        if policy != self.policy || policy != layout.policy {
            return Err(fail(format!(
                "policy {policy:?} disagrees with prepared {:?}/pinned {:?}",
                self.policy, layout.policy
            )));
        }
        if self.timing.frame_box != layout.frame_box
            || self.timing.frames_per_direction != layout.frames_per_direction
            || self.timing.loop_range != Some(layout.loop_range)
        {
            return Err(fail(
                "frame box/frame count/loop disagrees with the closed layout".to_string(),
            ));
        }
        let expected_page = expected_primary_page_size(profile)?;
        if self.page_key.profile != profile
            || self.page_key.asset_path.as_str() != profile.asset_path()
            || self.page_key.width != expected_page.width
            || self.page_key.height != expected_page.height
        {
            return Err(fail(format!(
                "page key {:?} disagrees with profile path/size {}x{}",
                self.page_key, expected_page.width, expected_page.height
            )));
        }
        if self.deferred_effects != expected_primary_deferred_effects(profile) {
            return Err(fail(
                "deferred effect metadata disagrees with pinned source entry".to_string(),
            ));
        }
        // Validate every direction/frame source rectangle and anchored quad
        // geometry against the exact page size before any GPU asset exists.
        let page_size = PixelSize::new(self.page_key.width, self.page_key.height);
        for direction in 0..self.timing.directions {
            for frame in 0..self.timing.frames_per_direction {
                let source = expected_primary_source_ref(&self.timing, direction, frame)?;
                let _ = classic_projectile_quad_geometry(source, page_size)?;
                let _ = packed_frame_center(source.trim, source.frame_box)?;
            }
        }
        Ok(())
    }

    /// Resolve one authoritative elapsed clock value to the source-derived
    /// primary frame index for this profile.
    pub fn frame_index_for_elapsed(
        &self,
        elapsed_units: u64,
    ) -> Result<u32, ClassicLiveProjectileError> {
        self.validate()?;
        if elapsed_units > MAX_PROJECTILE_CLOCK_UNITS {
            return Err(ClassicLiveProjectileError::Asset(
                ProjectileAssetError::ClockOutOfRange {
                    units: elapsed_units,
                    max: MAX_PROJECTILE_CLOCK_UNITS,
                },
            ));
        }
        Ok(self
            .timing
            .primary_frame_index(self.policy, elapsed_units)?)
    }

    /// Resolve a validated classic projectile frame through the sheet-level
    /// primary API (used by resolver/provider and pure tests).
    pub fn resolve_source_frame(
        &self,
        sheet: &MissileSheet,
        direction: u8,
        frame: u32,
    ) -> Result<ClassicProjectileFrame, ClassicLiveProjectileError> {
        self.validate()?;
        if u32::from(direction) >= self.timing.directions {
            return Err(ClassicLiveProjectileError::ResolvedFrameMismatch {
                profile: self.profile,
                reason: format!("direction {direction} is out of range"),
            });
        }
        if frame >= self.timing.frames_per_direction {
            return Err(ClassicLiveProjectileError::ResolvedFrameMismatch {
                profile: self.profile,
                reason: format!("frame {frame} is out of range"),
            });
        }
        let source = sheet.frame_source(u32::from(direction), frame)?;
        Ok(ClassicProjectileFrame {
            profile: self.profile,
            turn_raw: 0,
            elapsed_units: 0,
            direction,
            frame,
            source,
        })
    }
}

/// Expected exact `SourceRef` for one `(direction, frame)` of the closed
/// primary grid sheet (`GridSheet::index_of` formula: full-cell source rect,
/// full-frame trim, page 0, frame box origin preserved).
pub fn expected_primary_source_ref(
    timing: &ClassicProjectileAssetTiming,
    direction: u32,
    frame: u32,
) -> Result<SourceRef, ClassicLiveProjectileError> {
    if direction >= timing.directions {
        return Err(ClassicLiveProjectileError::Asset(
            ProjectileAssetError::Geometry(
                d2s_classic_assets::GeometryError::DirectionOutOfBounds {
                    direction,
                    directions: timing.directions,
                },
            ),
        ));
    }
    if frame >= timing.frames_per_direction {
        return Err(ClassicLiveProjectileError::Asset(
            ProjectileAssetError::Geometry(d2s_classic_assets::GeometryError::FrameOutOfBounds {
                frame,
                frames_per_direction: timing.frames_per_direction,
            }),
        ));
    }
    let frame_box = timing.frame_box;
    frame_box.validate()?;
    let x = frame
        .checked_mul(frame_box.width)
        .ok_or(ClassicLiveProjectileError::Asset(
            ProjectileAssetError::Geometry(d2s_classic_assets::GeometryError::DimensionOverflow),
        ))?;
    let y = direction
        .checked_mul(frame_box.height)
        .ok_or(ClassicLiveProjectileError::Asset(
            ProjectileAssetError::Geometry(d2s_classic_assets::GeometryError::DimensionOverflow),
        ))?;
    let source = URect::new(x, y, frame_box.width, frame_box.height);
    if source.right().is_none() || source.bottom().is_none() {
        return Err(ClassicLiveProjectileError::Asset(
            ProjectileAssetError::Geometry(d2s_classic_assets::GeometryError::EdgeOverflow),
        ));
    }
    Ok(SourceRef {
        page: 0,
        source,
        trim: URect::new(0, 0, frame_box.width, frame_box.height),
        frame_box,
    })
}

/// Bounded cache of decoded source pages whose actual RGBA8 bytes have been
/// verified against the pinned prepared digest.
///
/// Entries hold a **strong** `Arc<ClassicPageImage>` clone for the exact
/// allocation that was hashed. Because `ClassicPageImage` is immutable
/// through shared references (plain fields, no interior mutability) and the
/// strong reference keeps the allocation alive, `Arc::ptr_eq` can only match
/// while those exact verified bytes still exist: the allocator can never
/// reuse the address for a different page. An allocation that misses this
/// cache (including a fresh `Arc` for the same page key) is always hashed
/// from its current bytes. Bounded to [`MAX_LIVE_PROJECTILE_PAGES`] entries.
///
/// Performance: the three real primary pages are ~1.9–4.2 MB decoded, so a
/// first miss hashes the page once (SHA-256) and later frames on the same
/// verified strong allocation skip hashing entirely. Straightforward SHA-256
/// per resolve also remains the single-shot behavior of
/// [`validate_resolved_projectile_frame`].
#[derive(Debug, Clone, Default)]
pub struct ClassicProjectilePageVerifier {
    entries: Vec<VerifiedProjectilePage>,
}

#[derive(Debug, Clone)]
struct VerifiedProjectilePage {
    page: Arc<ClassicPageImage>,
    rgba8_sha256: [u8; 32],
}

impl ClassicProjectilePageVerifier {
    /// Empty verifier; every first page allocation is hashed once.
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of currently retained verified page allocations.
    pub fn verified_len(&self) -> usize {
        self.entries.len()
    }

    /// Drop every retained strong page reference.
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Retain only entries whose verified page digest is in `keep`, releasing
    /// strong references to pages no longer referenced by active projectiles.
    pub fn retain_page_digests(&mut self, keep: &BTreeSet<[u8; 32]>) {
        self.entries
            .retain(|entry| keep.contains(&entry.rgba8_sha256));
    }

    /// Whether this exact strong page allocation is currently retained as
    /// verified for `expected_rgba8_sha256`.
    pub fn contains_verified(
        &self,
        page: &Arc<ClassicPageImage>,
        expected_rgba8_sha256: [u8; 32],
    ) -> bool {
        self.entries.iter().any(|entry| {
            Arc::ptr_eq(&entry.page, page) && entry.rgba8_sha256 == expected_rgba8_sha256
        })
    }

    /// Verify the actual decoded RGBA8 page bytes against the pinned expected
    /// digest. Returns the existing typed
    /// [`ClassicLiveProjectileError::ResolvedFrameMismatch`] on disagreement
    /// (and never caches an unverified page).
    ///
    /// A previously verified allocation is accepted only on exact strong
    /// pointer identity (`Arc::ptr_eq`) *and* matching expected digest.
    pub fn verify_decoded_page_digest(
        &mut self,
        profile: ClassicProjectileProfile,
        page: &Arc<ClassicPageImage>,
        expected_rgba8_sha256: [u8; 32],
    ) -> Result<(), ClassicLiveProjectileError> {
        if let Some(entry) = self
            .entries
            .iter()
            .find(|entry| Arc::ptr_eq(&entry.page, page))
        {
            if entry.rgba8_sha256 == expected_rgba8_sha256 {
                return Ok(());
            }
            return Err(ClassicLiveProjectileError::ResolvedFrameMismatch {
                profile,
                reason: format!(
                    "resolved page RGBA8 digest {} disagrees with prepared digest {}",
                    d2s_classic_assets::to_hex(&entry.rgba8_sha256),
                    d2s_classic_assets::to_hex(&expected_rgba8_sha256)
                ),
            });
        }
        let expected_bytes = u64::from(page.width)
            .checked_mul(u64::from(page.height))
            .and_then(|pixels| pixels.checked_mul(4))
            .ok_or_else(|| ClassicLiveProjectileError::ResolvedFrameMismatch {
                profile,
                reason: "resolved page byte length overflow".to_string(),
            })?;
        if u64::try_from(page.rgba8.len()).ok() != Some(expected_bytes) {
            return Err(ClassicLiveProjectileError::ResolvedFrameMismatch {
                profile,
                reason: format!(
                    "resolved page buffer is {} bytes, expected {expected_bytes}",
                    page.rgba8.len()
                ),
            });
        }
        let actual = d2s_classic_assets::sha256_bytes(&page.rgba8);
        if actual != expected_rgba8_sha256 {
            return Err(ClassicLiveProjectileError::ResolvedFrameMismatch {
                profile,
                reason: format!(
                    "resolved page RGBA8 digest {} disagrees with prepared digest {}",
                    d2s_classic_assets::to_hex(&actual),
                    d2s_classic_assets::to_hex(&expected_rgba8_sha256)
                ),
            });
        }
        if self.entries.len() >= MAX_LIVE_PROJECTILE_PAGES {
            self.entries.remove(0);
        }
        self.entries.push(VerifiedProjectilePage {
            page: page.clone(),
            rgba8_sha256: actual,
        });
        Ok(())
    }
}

/// One validated resolved projectile frame from the provider, carrying the
/// shared decoded page once behind an `Arc` and its derived center offset
/// relative to the projectile anchor (`packed_frame_center`).
#[derive(Debug, Clone, PartialEq)]
pub struct ClassicLiveProjectileResolvedFrame {
    /// Closed profile identity.
    pub profile: ClassicProjectileProfile,
    /// Exact source sprite direction (16-way row).
    pub direction: u8,
    /// Exact source primary frame index.
    pub frame: u32,
    /// Bounds-checked full-frame `SourceRef`.
    pub source: SourceRef,
    /// Exact page identity resolved by the provider.
    pub page_key: ClassicProjectilePageKey,
    /// Decoded RGBA8 page pixels shared for every frame on this page. These
    /// actual bytes are validated against the pinned prepared
    /// `page_key.rgba8_sha256` digest before use (see
    /// [`validate_resolved_projectile_frame`]); a forged pixel fails typed
    /// even when every identity/geometry field and the page key are intact.
    pub page: Arc<ClassicPageImage>,
    /// Visible frame center relative to the frame-origin anchor.
    pub center_offset: LogicalPoint,
}

/// Validated anchored quad geometry for one resolved projectile frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClassicLiveProjectileGeometry {
    /// Anchored source reference.
    pub source: SourceRef,
    /// Decoded page size.
    pub page_size: PixelSize,
    /// Visible center offset relative to the projectile anchor (right/down).
    pub center_offset: LogicalPoint,
    /// Anchored quad geometry relative to the anchor (Y-up pixels).
    pub quad: ClassicProjectileQuadGeometry,
}

/// Validate one provider-resolved projectile frame against the prepared
/// closed profile and requested `(direction, frame)`, returning the anchored
/// quad geometry. Pure; no asset, entity or cache is touched.
///
/// This single-shot API verifies the actual decoded page RGBA8 bytes against
/// the pinned prepared digest (`page_key.rgba8_sha256`); it hashes the page
/// once for this call. Hot renderer/provider paths reuse the bounded
/// [`ClassicProjectilePageVerifier`] through
/// [`validate_resolved_projectile_frame_with_verifier`] so a verified page
/// allocation is hashed once per strong `Arc` lifetime rather than per frame.
pub fn validate_resolved_projectile_frame(
    prepared: &ClassicLiveProjectilePreparedProfile,
    direction: u8,
    frame: u32,
    resolved: &ClassicLiveProjectileResolvedFrame,
) -> Result<ClassicLiveProjectileGeometry, ClassicLiveProjectileError> {
    let mut verifier = ClassicProjectilePageVerifier::new();
    validate_resolved_projectile_frame_with_verifier(
        prepared,
        direction,
        frame,
        resolved,
        &mut verifier,
    )
}

/// Validate one provider-resolved projectile frame using a bounded page
/// digest verifier cache. Every check (profile/direction/frame identity,
/// exact expected source rect, page key equality, page path/dimensions,
/// buffer length, actual decoded RGBA8 digest, packed-frame center offset and
/// anchored quad geometry) must pass before any geometry is returned.
pub fn validate_resolved_projectile_frame_with_verifier(
    prepared: &ClassicLiveProjectilePreparedProfile,
    direction: u8,
    frame: u32,
    resolved: &ClassicLiveProjectileResolvedFrame,
    verifier: &mut ClassicProjectilePageVerifier,
) -> Result<ClassicLiveProjectileGeometry, ClassicLiveProjectileError> {
    prepared.validate()?;
    let mismatch = |reason: String| ClassicLiveProjectileError::ResolvedFrameMismatch {
        profile: prepared.profile,
        reason,
    };
    if resolved.profile != prepared.profile {
        return Err(mismatch(format!(
            "resolved profile {:?} != {:?}",
            resolved.profile, prepared.profile
        )));
    }
    if resolved.direction != direction {
        return Err(mismatch(format!(
            "resolved direction {} != requested {direction}",
            resolved.direction
        )));
    }
    if resolved.frame != frame {
        return Err(mismatch(format!(
            "resolved frame {} != requested {frame}",
            resolved.frame
        )));
    }
    let expected_source =
        expected_primary_source_ref(&prepared.timing, u32::from(direction), frame)?;
    if resolved.source != expected_source {
        return Err(mismatch(format!(
            "resolved source {:?} != expected {:?}",
            resolved.source, expected_source
        )));
    }
    if resolved.page_key != prepared.page_key {
        return Err(mismatch(
            "resolved page identity disagrees with the prepared page key".to_string(),
        ));
    }
    let page = &resolved.page;
    let page_size = PixelSize::new(resolved.page_key.width, resolved.page_key.height);
    if page.path != resolved.page_key.asset_path
        || page.width != page_size.width
        || page.height != page_size.height
    {
        return Err(mismatch(
            "resolved page path/dimensions disagree with the prepared page key".to_string(),
        ));
    }
    let expected_bytes = u64::from(page.width)
        .checked_mul(u64::from(page.height))
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or_else(|| mismatch("resolved page byte length overflow".to_string()))?;
    if u64::try_from(page.rgba8.len()).ok() != Some(expected_bytes) {
        return Err(mismatch(format!(
            "resolved page buffer is {} bytes, expected {expected_bytes}",
            page.rgba8.len()
        )));
    }
    // The actual decoded RGBA8 bytes must hash to the pinned prepared digest
    // (trusted from preflight decode): a forged pixel under valid identity/
    // geometry fields fails typed here before any cache or asset mutation.
    verifier.verify_decoded_page_digest(prepared.profile, page, prepared.page_key.rgba8_sha256)?;
    let center_offset = packed_frame_center(resolved.source.trim, resolved.source.frame_box)?;
    if resolved.center_offset != center_offset {
        return Err(mismatch(format!(
            "resolved center offset {:?} != packed_frame_center {center_offset:?}",
            resolved.center_offset
        )));
    }
    let quad = classic_projectile_quad_geometry(resolved.source, page_size)?;
    Ok(ClassicLiveProjectileGeometry {
        source: resolved.source,
        page_size,
        center_offset,
        quad,
    })
}

/// Canonical validated values of one accepted `TimedProjectileView`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ValidatedTimedProjectile {
    /// Closed opening skill from the accepted view.
    pub skill: ProjectileSkillView,
    /// Matching closed asset profile.
    pub profile: ClassicProjectileProfile,
    /// Exact authoritative raw turn.
    pub direction_turn: u16,
    /// Derived 16-way sprite direction (`sprite_direction_for_turn` only).
    pub direction: u8,
    /// Exact completed post-spawn elapsed age (30,000 units/s).
    pub elapsed_units: u64,
    /// Exact absolute authoritative source clock (never used for frame pick).
    pub absolute_clock_units: i64,
    /// Exact initial/source lifetime units.
    pub lifetime_units: i64,
}

/// Map the closed view skill to its closed asset profile.
pub const fn profile_for_skill(skill: ProjectileSkillView) -> ClassicProjectileProfile {
    match skill {
        ProjectileSkillView::FireBolt => ClassicProjectileProfile::FireBolt,
        ProjectileSkillView::ChargedBolt => ClassicProjectileProfile::ChargedBolt,
        ProjectileSkillView::IceBolt => ClassicProjectileProfile::IceBolt,
    }
}

/// Validate one accepted timed projectile view through the canonical
/// client-api state and derive its exact raw turn direction.
pub fn validate_timed_projectile_view(
    view: TimedProjectileView,
) -> Result<ValidatedTimedProjectile, ClassicLiveProjectileError> {
    let canonical = view.to_client_state().ok_or_else(|| {
        ClassicLiveProjectileError::InvalidCanonicalState {
            reason: "canonical ClientTimedProjectileState validation rejected the view".to_string(),
        }
    })?;
    let elapsed_units = u64::try_from(canonical.elapsed_units).map_err(|_| {
        ClassicLiveProjectileError::InvalidCanonicalState {
            reason: "elapsed units are not representable as u64".to_string(),
        }
    })?;
    let profile = match canonical.skill {
        d2s_client_api::TimedProjectileSkill::FireBolt => ClassicProjectileProfile::FireBolt,
        d2s_client_api::TimedProjectileSkill::ChargedBolt => ClassicProjectileProfile::ChargedBolt,
        d2s_client_api::TimedProjectileSkill::IceBolt => ClassicProjectileProfile::IceBolt,
    };
    if profile_for_skill(view.skill) != profile {
        return Err(ClassicLiveProjectileError::InvalidCanonicalState {
            reason: "view skill disagrees with canonical skill".to_string(),
        });
    }
    let direction =
        d2s_classic_assets::missiles::sprite_direction_for_turn(canonical.direction_turn);
    Ok(ValidatedTimedProjectile {
        skill: view.skill,
        profile,
        direction_turn: canonical.direction_turn,
        direction,
        elapsed_units,
        absolute_clock_units: canonical.absolute_clock_units,
        lifetime_units: canonical.lifetime_units,
    })
}

/// Build the exact `Rgba8Unorm` raw source page `Image` with an explicit
/// linear sampler and validate it through the material foundation helper.
/// The original decoded RGBA8 bytes are cloned once per page; no color
/// conversion, premultiplication or alpha rewrite is performed.
pub fn projectile_page_image(page: &ClassicPageImage) -> Result<Image, ClassicLiveProjectileError> {
    if page.width == 0 || page.height == 0 {
        return Err(ClassicLiveProjectileError::SourceImage(
            ClassicProjectileSourceImageError::ZeroDimension {
                width: page.width,
                height: page.height,
            },
        ));
    }
    let expected = u64::from(page.width)
        .checked_mul(u64::from(page.height))
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or(ClassicLiveProjectileError::SourceImage(
            ClassicProjectileSourceImageError::DimensionTooLarge {
                width: page.width,
                height: page.height,
                max: 1 << 24,
            },
        ))?;
    if usize::try_from(expected).ok() != Some(page.rgba8.len()) {
        return Err(ClassicLiveProjectileError::SourceImage(
            ClassicProjectileSourceImageError::PixelDataLengthMismatch {
                expected,
                actual: page.rgba8.len(),
            },
        ));
    }
    let mut image = Image::new(
        Extent3d {
            width: page.width,
            height: page.height,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        page.rgba8.clone(),
        CLASSIC_PROJECTILE_SOURCE_TEXTURE_FORMAT,
        RenderAssetUsages::default(),
    );
    image.sampler = ImageSampler::linear();
    validate_classic_projectile_source_image(&image)?;
    Ok(image)
}

/// Validate a prepared camera compositing space through the material
/// foundation policy helper.
pub fn require_source_compositing_space(
    space: Option<bevy::camera::CompositingSpace>,
) -> Result<bevy::camera::CompositingSpace, ClassicLiveProjectileError> {
    Ok(validate_classic_projectile_compositing_space(space)?)
}

/// Compute the accepted projectile anchor placement:
/// * `anchor` is the logical frame-origin point (accepted authoritative
///   position verbatim, never derived from the hero or a bounding box center);
/// * `center_offset = packed_frame_center(source.trim, frame_box)` (exact
///   origin math, preserving `originY > frameHeight`);
/// * `logical_center = anchor + center_offset`;
/// * `depth_z = actor_depth_z(anchor.y)`;
/// * anchored mesh translation = `logical_to_bevy_translation(anchor, depth_z)`
///   and the equivalent center translation = `sprite_bevy_translation(anchor,
///   center_offset, depth_z)` (asserted consistent by tests).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClassicLiveProjectilePlacement {
    /// Accepted logical frame-origin anchor point.
    pub anchor: LogicalPoint,
    /// Visible frame center offset relative to the anchor (right/down px).
    pub center_offset: LogicalPoint,
    /// Logical visible center (`anchor + center_offset`).
    pub logical_center: LogicalPoint,
    /// Deterministic depth from anchor world Y.
    pub depth_z: f32,
    /// Anchored mesh entity translation (position [anchor.x, -anchor.y, z]).
    pub anchor_translation: [f32; 3],
    /// Equivalent visible-center translation (position center in Y-up).
    pub center_translation: [f32; 3],
}

/// Pure placement computation shared by validation and tests.
pub fn compute_projectile_placement(
    anchor: LogicalPoint,
    center_offset: LogicalPoint,
) -> Result<ClassicLiveProjectilePlacement, ClassicLiveProjectileError> {
    if !anchor.x.is_finite() || !anchor.y.is_finite() {
        return Err(ClassicLiveProjectileError::Placement(
            PlacementError::NonFinite {
                subject: "projectile anchor point",
            },
        ));
    }
    let depth_z = actor_depth_z(anchor.y)?;
    let logical_center = anchor.checked_add(center_offset)?;
    let anchor_translation = logical_to_bevy_translation(anchor, depth_z)?;
    let center_translation = sprite_bevy_translation(anchor, center_offset, depth_z)?;
    Ok(ClassicLiveProjectilePlacement {
        anchor,
        center_offset,
        logical_center,
        depth_z,
        anchor_translation,
        center_translation,
    })
}

/// Component for one live presented projectile mesh entity.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct ClassicLiveProjectileInfo {
    /// Accepted stable presentation identity (never a Bevy entity ID).
    pub presentation_id: PresentationEntityId,
    /// Closed projectile profile.
    pub profile: ClassicProjectileProfile,
    /// Exact accepted raw authoritative turn (`direction_turn`).
    pub direction_turn: u16,
    /// Derived 16-way sprite direction.
    pub direction: u8,
    /// Displayed primary frame index.
    pub frame: u32,
    /// Exact accepted elapsed age in 30,000 units/second.
    pub elapsed_units: u64,
    /// Exact accepted absolute authoritative clock (metadata only).
    pub absolute_clock_units: i64,
    /// Exact accepted initial/source lifetime.
    pub lifetime_units: i64,
    /// Logical frame-origin anchor point (accepted projectile position).
    pub anchor_logical: LogicalPoint,
    /// Visible frame center offset relative to the anchor.
    pub center_offset: LogicalPoint,
    /// Logical visible center (`anchor + center_offset`).
    pub logical_center: LogicalPoint,
    /// Deterministic depth from anchor world Y.
    pub depth_z: f32,
    /// Full source frame box size in pixels.
    pub frame_size: [u32; 2],
    /// Decoded source page size in pixels.
    pub page_size: [u32; 2],
    /// Exact decoded page identity and digests.
    pub page_key: ClassicProjectilePageKey,
    /// Deterministic `(profile, direction, frame)` visual/mesh key.
    pub visual_key: ClassicLiveProjectileVisualKey,
    /// Exact accepted typed `TimedProjectile` animation view.
    pub animation: crate::presentation::view::ClientAnimationView,
    /// Explicit deferred source secondary effects (not rendered here).
    pub deferred_effects: ClassicLiveProjectileDeferredEffects,
}

/// Deterministic projectile visual/mesh cache key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ClassicLiveProjectileVisualKey {
    /// Closed profile.
    pub profile: ClassicProjectileProfile,
    /// 16-way source direction row.
    pub direction: u8,
    /// Exact source primary frame index.
    pub frame: u32,
}

impl ClassicLiveProjectileVisualKey {
    /// Construct a projectile visual key.
    pub const fn new(profile: ClassicProjectileProfile, direction: u8, frame: u32) -> Self {
        Self {
            profile,
            direction,
            frame,
        }
    }
}

/// GPU material registration state for this app.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum ClassicLiveProjectileMaterialState {
    /// Windowed `AssetServer` + `RenderApp` exist and
    /// `register_classic_projectile_material` succeeded here.
    Registered,
    /// The material plugin was already registered on this app.
    AlreadyRegistered,
    /// No `AssetServer`/`RenderApp` exists (headless inspection builds
    /// `Assets<Image>/<Mesh>/<ClassicProjectileMaterial>` only; no GPU
    /// composition is claimed).
    #[default]
    HeadlessInspection,
    /// Windowed registration was attempted and failed; projectile rendering
    /// must fail typed rather than pretend a pipeline exists.
    RegistrationFailed(ClassicProjectileMaterialInitError),
}

/// One live projectile render entity tracked by stable presentation ID.
pub(crate) struct LiveProjectileRender {
    pub entity: Entity,
    pub profile: ClassicProjectileProfile,
    pub direction: u8,
    pub frame: u32,
    pub visual_key: ClassicLiveProjectileVisualKey,
}

/// Cached page image + material handles (one entry per unique page key).
#[derive(Clone)]
pub(crate) struct CachedProjectilePageAssets {
    pub image: Handle<Image>,
    pub material: Handle<ClassicProjectileMaterial>,
}

/// Deterministic bounded LRU for projectile frame meshes.
pub(crate) struct ProjectileMeshCache {
    capacity: usize,
    entries: BTreeMap<ClassicLiveProjectileVisualKey, Handle<Mesh>>,
    order: VecDeque<ClassicLiveProjectileVisualKey>,
}

impl ProjectileMeshCache {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            entries: BTreeMap::new(),
            order: VecDeque::new(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn get(&mut self, key: &ClassicLiveProjectileVisualKey) -> Option<Handle<Mesh>> {
        let handle = self.entries.get(key).cloned()?;
        self.touch(key);
        Some(handle)
    }

    pub fn insert(
        &mut self,
        key: ClassicLiveProjectileVisualKey,
        handle: Handle<Mesh>,
    ) -> Option<(ClassicLiveProjectileVisualKey, Handle<Mesh>)> {
        if let Some(existing) = self.entries.get_mut(&key) {
            *existing = handle;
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
        self.entries.insert(key, handle);
        self.order.push_back(key);
        evicted
    }

    pub fn drain_all(&mut self) -> Vec<(ClassicLiveProjectileVisualKey, Handle<Mesh>)> {
        self.order.clear();
        std::mem::take(&mut self.entries).into_iter().collect()
    }

    /// Remove and return every cached mesh whose key is not in `keep`.
    pub fn retain_only(
        &mut self,
        keep: &BTreeSet<ClassicLiveProjectileVisualKey>,
    ) -> Vec<Handle<Mesh>> {
        let removed_keys: Vec<ClassicLiveProjectileVisualKey> = self
            .entries
            .keys()
            .copied()
            .filter(|key| !keep.contains(key))
            .collect();
        let mut removed = Vec::with_capacity(removed_keys.len());
        for key in removed_keys {
            if let Some(handle) = self.entries.remove(&key) {
                removed.push(handle);
            }
            self.order.retain(|entry| entry != &key);
        }
        removed
    }

    fn touch(&mut self, key: &ClassicLiveProjectileVisualKey) {
        if let Some(position) = self.order.iter().position(|entry| entry == key) {
            self.order.remove(position);
        }
        self.order.push_back(*key);
    }
}

/// Bounded projectile scene bookkeeping embedded in the live render state.
pub(crate) struct ClassicLiveProjectileSceneState {
    pub projectiles: BTreeMap<PresentationEntityId, LiveProjectileRender>,
    pub retired: BTreeSet<PresentationEntityId>,
    pub retired_order: VecDeque<PresentationEntityId>,
    pub pages: BTreeMap<ClassicProjectilePageKey, CachedProjectilePageAssets>,
    pub frames: ProjectileMeshCache,
    pub page_verifier: ClassicProjectilePageVerifier,
    pub material_state: ClassicLiveProjectileMaterialState,
}

impl Default for ClassicLiveProjectileSceneState {
    fn default() -> Self {
        Self {
            projectiles: BTreeMap::new(),
            retired: BTreeSet::new(),
            retired_order: VecDeque::new(),
            pages: BTreeMap::new(),
            frames: ProjectileMeshCache::new(MAX_LIVE_PROJECTILE_FRAMES),
            page_verifier: ClassicProjectilePageVerifier::new(),
            material_state: ClassicLiveProjectileMaterialState::HeadlessInspection,
        }
    }
}

impl ClassicLiveProjectileSceneState {
    /// Record a retired projectile presentation ID in the bounded per-epoch
    /// recent-retired set.
    pub fn note_retired(&mut self, id: PresentationEntityId) {
        if self.retired.insert(id) {
            self.retired_order.push_back(id);
            while self.retired.len() > MAX_LIVE_RETIRED_PROJECTILES {
                let Some(oldest) = self.retired_order.pop_front() else {
                    break;
                };
                self.retired.remove(&oldest);
            }
        }
    }

    /// Despawn all currently tracked projectile render entities.
    pub fn clear_sprites(&mut self, commands: &mut Commands) {
        let projectiles = std::mem::take(&mut self.projectiles);
        for (_, render) in projectiles {
            commands.entity(render.entity).despawn();
        }
    }

    /// Clear the bounded per-epoch recently-retired projectile ID history
    /// (called only on a renderer epoch transition).
    pub fn clear_retired_history(&mut self) {
        self.retired.clear();
        self.retired_order.clear();
    }

    /// Remove every cached projectile Image/material/mesh asset while keeping
    /// the epoch retired-ID bookkeeping.
    pub fn clear_assets(
        &mut self,
        images: &mut Assets<Image>,
        materials: &mut Assets<ClassicProjectileMaterial>,
        meshes: &mut Assets<Mesh>,
    ) {
        let pages = std::mem::take(&mut self.pages);
        for (_, assets) in pages {
            images.remove(assets.image.id());
            materials.remove(assets.material.id());
        }
        for (_, handle) in self.frames.drain_all() {
            meshes.remove(handle.id());
        }
        self.page_verifier.clear();
    }

    /// Require that a windowed registration failure is not silently ignored
    /// when a projectile is actually requested.
    pub fn require_material_available(&self) -> Result<(), ClassicLiveProjectileError> {
        match self.material_state {
            ClassicLiveProjectileMaterialState::RegistrationFailed(error) => {
                Err(ClassicLiveProjectileError::MaterialUnavailable {
                    reason: error.to_string(),
                })
            }
            ClassicLiveProjectileMaterialState::Registered
            | ClassicLiveProjectileMaterialState::AlreadyRegistered
            | ClassicLiveProjectileMaterialState::HeadlessInspection => Ok(()),
        }
    }

    /// Ensure one page image + material handle exists for `page_key`.
    pub fn ensure_page_assets(
        &mut self,
        page_key: &ClassicProjectilePageKey,
        page: &ClassicPageImage,
        staged_images: &mut BTreeMap<ClassicProjectilePageKey, Image>,
        images: &mut Assets<Image>,
        materials: &mut Assets<ClassicProjectileMaterial>,
    ) -> Result<CachedProjectilePageAssets, ClassicLiveProjectileError> {
        if let Some(assets) = self.pages.get(page_key) {
            return Ok(assets.clone());
        }
        if self.pages.len() >= MAX_LIVE_PROJECTILE_PAGES {
            return Err(ClassicLiveProjectileError::TooManyProjectilePages {
                count: self.pages.len() + 1,
                max: MAX_LIVE_PROJECTILE_PAGES,
            });
        }
        let image = match staged_images.remove(page_key) {
            Some(image) => {
                validate_classic_projectile_source_image(&image)?;
                verify_projectile_image_digest(page_key, &image)?;
                image
            }
            None => {
                let image = projectile_page_image(page)?;
                verify_projectile_image_digest(page_key, &image)?;
                image
            }
        };
        let image_handle = images.add(image);
        let material_handle = materials.add(ClassicProjectileMaterial::from_texture(
            image_handle.clone(),
        ));
        let assets = CachedProjectilePageAssets {
            image: image_handle,
            material: material_handle,
        };
        self.pages.insert(page_key.clone(), assets.clone());
        Ok(assets)
    }

    /// Ensure one cached anchored quad mesh exists for `visual_key`.
    pub fn ensure_frame_mesh(
        &mut self,
        visual_key: ClassicLiveProjectileVisualKey,
        geometry: &ClassicLiveProjectileGeometry,
        meshes: &mut Assets<Mesh>,
    ) -> Result<Handle<Mesh>, ClassicLiveProjectileError> {
        if let Some(handle) = self.frames.get(&visual_key) {
            return Ok(handle);
        }
        let mesh = classic_projectile_quad_mesh(geometry.source, geometry.page_size)?;
        let handle = meshes.add(mesh);
        if let Some((_, evicted)) = self.frames.insert(visual_key, handle.clone()) {
            meshes.remove(evicted.id());
        }
        Ok(handle)
    }
}

/// Build a Bevy `MeshMaterial2d<ClassicProjectileMaterial>` component carrying
/// the cached page material handle.
pub(crate) fn projectile_material_component(
    assets: &CachedProjectilePageAssets,
) -> MeshMaterial2d<ClassicProjectileMaterial> {
    MeshMaterial2d(assets.material.clone())
}

/// Verify the prepared page `Rgba8Unorm` `Image` bytes about to be uploaded
/// against the pinned expected RGBA8 digest and dimensions. This is a
/// defense-in-depth check at the single upload point (called only when a new
/// page asset is created); mismatch returns the existing typed
/// [`ClassicLiveProjectileError::ResolvedFrameMismatch`] before `images.add`.
pub fn verify_projectile_image_digest(
    page_key: &ClassicProjectilePageKey,
    image: &Image,
) -> Result<(), ClassicLiveProjectileError> {
    let fail = |reason: String| ClassicLiveProjectileError::ResolvedFrameMismatch {
        profile: page_key.profile,
        reason,
    };
    let descriptor = &image.texture_descriptor;
    if descriptor.size.width != page_key.width || descriptor.size.height != page_key.height {
        return Err(fail(format!(
            "uploaded projectile image is {}x{}, expected {}x{}",
            descriptor.size.width, descriptor.size.height, page_key.width, page_key.height
        )));
    }
    let expected_bytes = u64::from(page_key.width)
        .checked_mul(u64::from(page_key.height))
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or_else(|| fail("uploaded projectile image byte length overflow".to_string()))?;
    let Some(data) = image.data.as_ref() else {
        return Err(fail(
            "uploaded projectile image has no RGBA8 pixel bytes".to_string(),
        ));
    };
    if u64::try_from(data.len()).ok() != Some(expected_bytes) {
        return Err(fail(format!(
            "uploaded projectile image has {} bytes, expected {expected_bytes}",
            data.len()
        )));
    }
    let actual = d2s_classic_assets::sha256_bytes(data);
    if actual != page_key.rgba8_sha256 {
        return Err(fail(format!(
            "uploaded projectile image RGBA8 digest {} disagrees with pinned digest {}",
            d2s_classic_assets::to_hex(&actual),
            d2s_classic_assets::to_hex(&page_key.rgba8_sha256)
        )));
    }
    Ok(())
}

/// Pure helper used by tests: whether a `ClassicLiveProjectileResolvedFrame`
/// page contents hash equals its declared RGBA digest. The production
/// validation path enforces the same check through
/// [`validate_resolved_projectile_frame`].
pub fn verify_page_rgba_digest(
    resolved: &ClassicLiveProjectileResolvedFrame,
) -> Result<bool, ClassicLiveProjectileError> {
    let expected = u64::from(resolved.page_key.width)
        .checked_mul(u64::from(resolved.page_key.height))
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or(ClassicLiveProjectileError::InvalidPreparedProfile {
            profile: resolved.profile,
            reason: "resolved page size overflow".to_string(),
        })?;
    if u64::try_from(resolved.page.rgba8.len()).ok() != Some(expected) {
        return Ok(false);
    }
    Ok(d2s_classic_assets::sha256_bytes(&resolved.page.rgba8) == resolved.page_key.rgba8_sha256)
}

/// Format one closed primary source frame box for diagnostics.
pub fn describe_primary_frame_box(profile: ClassicProjectileProfile) -> FrameBox {
    profile.primary_source_layout().frame_box
}

/// Required loop range for diagnostics.
pub fn primary_loop_range(profile: ClassicProjectileProfile) -> ProjectileLoopRange {
    profile.primary_source_layout().loop_range
}
