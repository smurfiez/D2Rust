//! Bounded typed additive material-profile preparation for Classic missiles.
//!
//! This module is preparation and classification only. It does **not** spawn
//! sprites, register a `Material2d`/`AssetServer` loader, touch the live scene
//! or claim graphical missile support before a renderer consumes the typed
//! profile. [`ClassicProjectileMaterialProfile::runtime`] is explicitly
//! [`ClassicProjectileMaterialRuntime::TypedAbsent`].
//!
//! # Source additive interpretation (evidence)
//!
//! Evidence read from the real Classic source bundle:
//!
//! * `missiles.json` art records carry `blend: "add"` (or `"normal"`). The
//!   missile loader receives that field as the sprite's `blendMode`
//!   (`fn460`/`fn461`/`fn593` in the read-only deminified
//!   `d2-survivors-web/work/deminified/web/assets/itemArt-B-9yAROa.js`).
//! * Missile page textures are created with
//!   `alphaMode: 'premultiply-alpha-on-upload'` (`fn433`/`fn447`/`fn450`).
//!   Pixi's blend-mode mapping in `GCManagedHash-BHmDG8O8.js` (`fn5` and
//!   `obj3 = { add: 'add-npm', normal: 'normal-npm', screen: 'screen-npm' }`)
//!   only rewrites to the `-npm` variant when the texture alpha mode is
//!   `no-premultiply-alpha`. For these premultiplied-on-upload textures the
//!   source therefore uses the plain `add` entry, and
//!   `WebGLRenderer-Bz8ffqEc.js` (`fn54`/`setBlendMode`) maps it to
//!   `[ONE, ONE]` via `gl.blendFunc(ONE, ONE)` with the default `FUNC_ADD`
//!   equation: both color and alpha are `1 * source + 1 * destination`.
//!   The `add-npm` variant (`[SRC_ALPHA, ONE, ONE, ONE]`) is **not** the
//!   source path here.
//! * Therefore the exact source GPU additive state is
//!   [`BlendState::ADDITIVE`]: color `src_factor = One`, `dst_factor = One`,
//!   `operation = Add`; alpha `src_factor = One`, `dst_factor = One`,
//!   `operation = Add`. [`source_additive_blend_state`] constructs those
//!   exact components explicitly and tests them against
//!   `BlendState::ADDITIVE`.
//! * Premultiplication is a texture-upload requirement, not a blend factor.
//!   The source uploads premultiplied alpha before sampling and then blends
//!   with `ONE/ONE`. Any future renderer material must preserve that
//!   interpretation (premultiply on upload or an equivalent explicit shader
//!   path) and must not silently fall back to standard alpha blending.
//!
//! # Bevy 0.20 API findings and typed absent runtime
//!
//! Inspected installed Bevy 0.20.1 sources:
//!
//! * `bevy_sprite_render::AlphaMode2d` has only `Opaque`, `Mask(f32)` and
//!   `Blend`; there is no additive alpha-mode variant. `ColorMaterial` only
//!   forwards `alpha_mode()` to `Material2d`; it cannot express `ONE/ONE`
//!   additive blending, and `AlphaMode2d::Blend` maps to the transparent
//!   phase with `BlendState::ALPHA_BLENDING` (`SrcAlpha`,
//!   `OneMinusSrcAlpha`, `Add`), which is generic alpha, not source ADD.
//!   Using `ColorMaterial` here would be a wrong fallback and is rejected.
//! * A custom `Material2d` can override `Material2d::specialize` and set
//!   `descriptor.fragment.targets[0].blend = Some(source_additive_blend_state())`.
//!   Bevy's built-in material/sprite shaders sample `Rgba8UnormSrgb`
//!   textures through a linear-light pipeline and do not implement the
//!   source's premultiplied-on-upload + encoded-space blend contract; this
//!   scope does not add a shader asset or assume source linear-light space.
//!   A runtime material/pipeline therefore cannot be validated here without
//!   guessing a shader/color-space interpretation or touching renderer
//!   integration code outside the assigned scope.
//! * Accordingly the exact typed blend profile and target-state helper
//!   ([`additive_color_target_state`]) are exposed and type-checked on
//!   native and WASM, while [`ClassicProjectileMaterialRuntime::TypedAbsent`]
//!   records that no GPU material/pipeline is registered or spawnable yet.
//!   Rendering integration (including color-space/premultiplication
//!   validation) remains future renderer work.
//!
//! # Explicitly unsupported visuals
//!
//! [`UnsupportedProjectileVisual`] is a closed enum covering unknown format,
//! unsupported layout, loop/metadata interplay (notably Charged Bolt's real
//! `loopStart = 2`, `loopEnd = 8`), non-additive blends, unsupported source
//! fps forms, declared events, non-source interpretation, and the deferred
//! overlay/explosion/light effect metadata that this material-only profile
//! does not render. Fire/Ice material profiles preserve those deferred
//! effect records explicitly instead of pretending the effects are supported.
//! Charged Bolt is explicitly blocked (loop metadata interplay) and its
//! overlay/light blockers are reported by
//! [`unsupported_projectile_visuals`]; it is never silently normalized to
//! `0..=9`, idle or Fire Bolt.

use bevy::render::render_resource::{
    BlendComponent, BlendFactor, BlendOperation, BlendState, ColorTargetState, ColorWrites,
    TextureFormat,
};
use d2s_classic_assets::geometry::FrameBox;
use d2s_classic_assets::missiles::{
    ClassicProjectileAssetTiming, ClassicProjectileFrame, ClassicProjectileProfile,
    MissileManifest, MissileSheet, ProjectileAssetError, ProjectileLoopRange, ProjectileSourceFps,
};
use d2s_classic_assets::path::AssetRelPath;

/// Version of this bounded projectile material-profile classification API.
pub const CLASSIC_PROJECTILE_VISUAL_PROFILE_VERSION: u32 = 1;

/// Exact source additive GPU blend state:
/// color `(One, One, Add)` and alpha `(One, One, Add)`.
///
/// Constructed explicitly from the source `gl.blendFunc(ONE, ONE)` additive
/// interpretation rather than relying on an opaque helper name.
pub const fn source_additive_blend_state() -> BlendState {
    BlendState {
        color: BlendComponent {
            src_factor: BlendFactor::One,
            dst_factor: BlendFactor::One,
            operation: BlendOperation::Add,
        },
        alpha: BlendComponent {
            src_factor: BlendFactor::One,
            dst_factor: BlendFactor::One,
            operation: BlendOperation::Add,
        },
    }
}

/// The source texture alpha-upload requirement paired with the additive blend
/// factors. Missile pages are uploaded `premultiply-alpha-on-upload`; the
/// `ONE/ONE` state then adds premultiplied sampled color.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClassicProjectileSourceAlphaUpload {
    PremultipliedOnUpload,
}

/// Source texture-upload requirement for additive missile material profiles.
pub const fn source_alpha_upload_requirement() -> ClassicProjectileSourceAlphaUpload {
    ClassicProjectileSourceAlphaUpload::PremultipliedOnUpload
}

/// Explicit color-space status for the source additive interpretation.
///
/// The read-only `d2-survivors-web` source uploads PNG texture bytes through
/// Pixi/WebGL with `premultiply-alpha-on-upload`; this preparation layer does
/// not assume or claim a source-linear-light-space equivalence with Bevy's
/// linearized `Rgba8UnormSrgb` sampling/rendering pipeline. The renderer
/// integration must resolve and validate the exact source color-space
/// interpretation before claiming pixel-for-pixel graphical equivalence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClassicProjectileSourceColorSpace {
    /// Source texture sampling/output color-space behavior is not modeled or
    /// assumed here; no linear-light or sRGB equivalence is claimed.
    UnresolvedNotModeled,
}

/// Explicit runtime-material status for this preparation layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClassicProjectileMaterialRuntime {
    /// No `Material2d` asset, plugin registration, shader or sprite spawn is
    /// produced by this module. The exact blend state is typed and tested,
    /// but a renderer must implement and validate the actual GPU pipeline
    /// (including premultiplied texture handling and source color space)
    /// before claiming graphical missile support.
    TypedAbsent,
}

impl ClassicProjectileMaterialRuntime {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::TypedAbsent => "typed-absent-not-integrated",
        }
    }
}

/// Build a Bevy 0.20 `ColorTargetState` carrying the exact source additive
/// blend state. This is a typed pipeline fragment for a future renderer and
/// does not register a material or shader here.
pub const fn additive_color_target_state(format: TextureFormat) -> ColorTargetState {
    ColorTargetState {
        format,
        blend: Some(source_additive_blend_state()),
        write_mask: ColorWrites::ALL,
    }
}

/// Closed set of explicitly unsupported projectile visual aspects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnsupportedProjectileVisual {
    /// Unknown manifest/profile format or missing expected profile entry.
    UnknownFormat { reason: String },
    /// Direction count, asset path/token or grid layout is not the evidenced
    /// 16-direction missile layout.
    UnsupportedLayout { reason: String },
    /// Loop/metadata interplay is not normalized (including Charged Bolt's
    /// real `loopStart = 2`, `loopEnd = 8`).
    UnsupportedLoopMetadata {
        profile: ClassicProjectileProfile,
        loop_range: Option<ProjectileLoopRange>,
        frames_per_direction: u32,
    },
    /// Non-empty declared event frames have no evidenced asset-playback rule.
    UnsupportedEvents { event_count: usize },
    /// Source `blend` is not `add`; no alpha fallback is permitted.
    NonAdditiveBlend { blend: String },
    /// Source fps is a non-integer/unsupported rational form that must not be
    /// guessed or truncated.
    UnsupportedSourceFps { reason: String },
    /// Overlay effect metadata (for example Charged Bolt `lightning`) is
    /// preserved but not rendered by the body material profile.
    Overlay { overlay: String },
    /// Explosion effect metadata is preserved but not rendered by the body
    /// material profile.
    Explosion { explosion: String },
    /// Light effect metadata is preserved but not rendered by the body
    /// material profile (including Charged Bolt flicker).
    Light {
        radius: u32,
        color: u32,
        flicker: Option<u32>,
    },
    /// Metadata exists outside the evidenced source interpretation (unknown
    /// sheet/light fields, unexpected profile metadata, etc.).
    UnsupportedSourceInterpretation { reason: String },
}

impl UnsupportedProjectileVisual {
    /// Whether this is effect metadata deferred from the body-only additive
    /// material profile rather than a blocker for the additive body draw.
    pub const fn is_deferred_effect(&self) -> bool {
        matches!(
            self,
            Self::Overlay { .. } | Self::Explosion { .. } | Self::Light { .. }
        )
    }
}

impl std::fmt::Display for UnsupportedProjectileVisual {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownFormat { reason } => {
                write!(f, "unknown projectile visual format: {reason}")
            }
            Self::UnsupportedLayout { reason } => {
                write!(f, "unsupported projectile layout: {reason}")
            }
            Self::UnsupportedLoopMetadata {
                profile,
                loop_range,
                frames_per_direction,
            } => write!(
                f,
                "projectile {profile:?} loop metadata {loop_range:?} for framesPerDirection {frames_per_direction} is not normalized"
            ),
            Self::UnsupportedEvents { event_count } => {
                write!(f, "projectile declares {event_count} unsupported events")
            }
            Self::NonAdditiveBlend { blend } => write!(
                f,
                "projectile blend {blend:?} is not the source additive blend; no alpha fallback"
            ),
            Self::UnsupportedSourceFps { reason } => {
                write!(f, "unsupported projectile source fps: {reason}")
            }
            Self::Overlay { overlay } => {
                write!(f, "projectile overlay effect {overlay:?} is not rendered")
            }
            Self::Explosion { explosion } => {
                write!(
                    f,
                    "projectile explosion effect {explosion:?} is not rendered"
                )
            }
            Self::Light {
                radius,
                color,
                flicker,
            } => write!(
                f,
                "projectile light effect radius {radius} color {color} flicker {flicker:?} is not rendered"
            ),
            Self::UnsupportedSourceInterpretation { reason } => {
                write!(f, "unsupported projectile source interpretation: {reason}")
            }
        }
    }
}

impl std::error::Error for UnsupportedProjectileVisual {}

/// Bounded typed additive material profile for one exact missile asset.
///
/// This is a value-carrying descriptor, not a Bevy material asset. It carries
/// the validated source timing/frame box, the exact GPU additive blend state
/// and upload requirement, explicit deferred unsupported effect metadata, and
/// the typed absent runtime status.
#[derive(Debug, Clone, PartialEq)]
pub struct ClassicProjectileMaterialProfile {
    pub version: u32,
    pub profile: ClassicProjectileProfile,
    pub asset_path: AssetRelPath,
    pub frame_box: FrameBox,
    pub timing: ClassicProjectileAssetTiming,
    pub blend_state: BlendState,
    pub source_alpha_upload: ClassicProjectileSourceAlphaUpload,
    pub source_color_space: ClassicProjectileSourceColorSpace,
    pub deferred_effects: Vec<UnsupportedProjectileVisual>,
    pub runtime: ClassicProjectileMaterialRuntime,
    sheet: MissileSheet,
}

impl ClassicProjectileMaterialProfile {
    pub fn material_runtime(&self) -> ClassicProjectileMaterialRuntime {
        self.runtime
    }

    pub fn sheet(&self) -> &MissileSheet {
        &self.sheet
    }

    /// Resolve a bounded projectile playback frame from the exact
    /// authoritative turn raw position and integer elapsed clock. For these
    /// Fire/Ice profiles this is the evidenced full-range loop policy; the
    /// frame still carries validated geometry through the shared grid helper.
    pub fn resolve_frame(
        &self,
        turn_raw: u16,
        elapsed_units: u64,
    ) -> Result<ClassicProjectileFrame, ProjectileAssetError> {
        self.sheet
            .resolve_playback_frame(self.profile, turn_raw, elapsed_units)
    }
}

/// Classify every unsupported visual aspect of `sheet` for `profile`,
/// including deferred effect metadata. Blockers and deferred effects are
/// returned in deterministic order; this never silently drops a field.
pub fn unsupported_projectile_visuals(
    profile: ClassicProjectileProfile,
    sheet: &MissileSheet,
) -> Vec<UnsupportedProjectileVisual> {
    let mut unsupported = Vec::new();
    if sheet.token() != profile.asset_token() || sheet.file().as_str() != profile.asset_path() {
        unsupported.push(UnsupportedProjectileVisual::UnsupportedLayout {
            reason: format!(
                "profile {profile:?} expects {}/{} but sheet is {}/{}",
                profile.asset_token(),
                profile.asset_path(),
                sheet.token(),
                sheet.file().as_str()
            ),
        });
    }
    if sheet.directions() != 16 {
        unsupported.push(UnsupportedProjectileVisual::UnsupportedLayout {
            reason: format!(
                "profile {profile:?} requires 16 directions, manifest declares {}",
                sheet.directions()
            ),
        });
    }
    if !sheet.unmodeled_fields().is_empty() {
        let keys: Vec<&str> = sheet
            .unmodeled_fields()
            .keys()
            .map(String::as_str)
            .collect();
        unsupported.push(
            UnsupportedProjectileVisual::UnsupportedSourceInterpretation {
                reason: format!("unmodeled missile sheet fields: {keys:?}"),
            },
        );
    }
    if let Some(light) = sheet.light()
        && !light.unmodeled_fields.is_empty()
    {
        let keys: Vec<&str> = light.unmodeled_fields.keys().map(String::as_str).collect();
        unsupported.push(
            UnsupportedProjectileVisual::UnsupportedSourceInterpretation {
                reason: format!("unmodeled light fields: {keys:?}"),
            },
        );
    }
    if let ProjectileSourceFps::UnsupportedNonInteger { raw } = sheet.fps() {
        unsupported.push(UnsupportedProjectileVisual::UnsupportedSourceFps {
            reason: format!(
                "source fps {raw} is a non-integer JSON value that cannot be preserved as an exact rational without guessing"
            ),
        });
    }
    if !sheet.blend().is_add() {
        unsupported.push(UnsupportedProjectileVisual::NonAdditiveBlend {
            blend: sheet.blend().as_str().to_string(),
        });
    }
    if !sheet.events().is_empty() {
        unsupported.push(UnsupportedProjectileVisual::UnsupportedEvents {
            event_count: sheet.events().event_count(),
        });
    }
    let loop_is_full_range = sheet
        .loop_range()
        .is_some_and(|range| range.is_full_range(sheet.frames_per_direction()));
    if profile == ClassicProjectileProfile::ChargedBolt || !loop_is_full_range {
        unsupported.push(UnsupportedProjectileVisual::UnsupportedLoopMetadata {
            profile,
            loop_range: sheet.loop_range(),
            frames_per_direction: sheet.frames_per_direction(),
        });
    }
    if let Some(overlay) = sheet.overlay() {
        unsupported.push(UnsupportedProjectileVisual::Overlay {
            overlay: overlay.to_string(),
        });
    }
    if let Some(explosion) = sheet.explosion() {
        unsupported.push(UnsupportedProjectileVisual::Explosion {
            explosion: explosion.to_string(),
        });
    }
    if let Some(light) = sheet.light() {
        unsupported.push(UnsupportedProjectileVisual::Light {
            radius: light.radius,
            color: light.color,
            flicker: light.flicker,
        });
    }
    unsupported
}

/// Build the bounded additive material profile for one exact missile sheet.
///
/// Returns the first body-blocking [`UnsupportedProjectileVisual`]; deferred
/// effect metadata (overlay/explosion/light) is preserved in
/// [`ClassicProjectileMaterialProfile::deferred_effects`] instead of being
/// silently treated as supported or dropped. Charged Bolt is explicitly
/// blocked by its loop/metadata interplay even at elapsed zero; its complete
/// blocker list is available through [`unsupported_projectile_visuals`].
pub fn build_classic_projectile_material_profile(
    profile: ClassicProjectileProfile,
    sheet: &MissileSheet,
) -> Result<ClassicProjectileMaterialProfile, UnsupportedProjectileVisual> {
    let mut deferred_effects = Vec::new();
    for feature in unsupported_projectile_visuals(profile, sheet) {
        if feature.is_deferred_effect() {
            deferred_effects.push(feature);
        } else {
            return Err(feature);
        }
    }
    let timing = sheet.asset_timing().map_err(|error| match error {
        ProjectileAssetError::UnsupportedSourceFps { .. } => {
            UnsupportedProjectileVisual::UnsupportedSourceFps {
                reason: error.to_string(),
            }
        }
        other => UnsupportedProjectileVisual::UnsupportedSourceInterpretation {
            reason: other.to_string(),
        },
    })?;
    Ok(ClassicProjectileMaterialProfile {
        version: CLASSIC_PROJECTILE_VISUAL_PROFILE_VERSION,
        profile,
        asset_path: sheet.file().clone(),
        frame_box: sheet.frame_box(),
        timing,
        blend_state: source_additive_blend_state(),
        source_alpha_upload: source_alpha_upload_requirement(),
        source_color_space: ClassicProjectileSourceColorSpace::UnresolvedNotModeled,
        deferred_effects,
        runtime: ClassicProjectileMaterialRuntime::TypedAbsent,
        sheet: sheet.clone(),
    })
}

/// Build the bounded additive material profile by selecting the exact
/// profile token from a parsed manifest. Missing or mismatched entries are
/// explicit [`UnsupportedProjectileVisual::UnknownFormat`]/
/// [`UnsupportedProjectileVisual::UnsupportedLayout`] failures.
pub fn build_classic_projectile_material_profile_from_manifest(
    profile: ClassicProjectileProfile,
    manifest: &MissileManifest,
) -> Result<ClassicProjectileMaterialProfile, UnsupportedProjectileVisual> {
    let sheet = manifest.sheet(profile.asset_token()).ok_or_else(|| {
        UnsupportedProjectileVisual::UnknownFormat {
            reason: format!(
                "missiles.json has no exact profile token {:?}",
                profile.asset_token()
            ),
        }
    })?;
    build_classic_projectile_material_profile(profile, sheet)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sheet_value(token: &str, extra: serde_json::Value) -> serde_json::Value {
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
        if let (Some(base_obj), serde_json::Value::Object(extra_obj)) =
            (base.as_object_mut(), extra)
        {
            for (key, value) in extra_obj {
                base_obj.insert(key, value);
            }
        }
        base
    }

    fn manifest_for(token: &str, extra: serde_json::Value) -> MissileManifest {
        let mut root = serde_json::Map::new();
        root.insert(token.to_string(), sheet_value(token, extra));
        MissileManifest::from_value(&serde_json::Value::Object(root)).unwrap()
    }

    #[test]
    fn additive_blend_state_matches_exact_source_factors() {
        let state = source_additive_blend_state();
        assert_eq!(state, BlendState::ADDITIVE);
        assert_eq!(
            state.color,
            BlendComponent {
                src_factor: BlendFactor::One,
                dst_factor: BlendFactor::One,
                operation: BlendOperation::Add,
            }
        );
        assert_eq!(state.alpha, state.color);
        // Not the source-registered `add-npm` factors and not generic alpha.
        assert_ne!(
            state.color,
            BlendComponent {
                src_factor: BlendFactor::SrcAlpha,
                dst_factor: BlendFactor::One,
                operation: BlendOperation::Add,
            }
        );
        assert_ne!(state, BlendState::ALPHA_BLENDING);
        let target = additive_color_target_state(TextureFormat::Rgba8UnormSrgb);
        assert_eq!(target.blend, Some(state));
        assert_eq!(target.write_mask, ColorWrites::ALL);
        assert_eq!(
            source_alpha_upload_requirement(),
            ClassicProjectileSourceAlphaUpload::PremultipliedOnUpload
        );
    }

    #[test]
    fn fire_profile_is_additive_with_explicit_deferred_effects() {
        let manifest = manifest_for(
            "firebolt",
            json!({
                "explosion": "fireexplode",
                "light": {"radius": 7, "color": 16757312}
            }),
        );
        let profile = build_classic_projectile_material_profile_from_manifest(
            ClassicProjectileProfile::FireBolt,
            &manifest,
        )
        .unwrap();
        assert_eq!(profile.version, 1);
        assert_eq!(profile.profile, ClassicProjectileProfile::FireBolt);
        assert_eq!(profile.asset_path.as_str(), "sprites/missiles/firebolt.png");
        assert_eq!(profile.frame_box.origin(), (58, 76));
        assert_eq!(profile.blend_state, BlendState::ADDITIVE);
        assert_eq!(
            profile.source_alpha_upload,
            ClassicProjectileSourceAlphaUpload::PremultipliedOnUpload
        );
        assert_eq!(
            profile.source_color_space,
            ClassicProjectileSourceColorSpace::UnresolvedNotModeled
        );
        assert_eq!(
            profile.material_runtime(),
            ClassicProjectileMaterialRuntime::TypedAbsent
        );
        assert_eq!(
            profile.deferred_effects,
            vec![
                UnsupportedProjectileVisual::Explosion {
                    explosion: "fireexplode".to_string()
                },
                UnsupportedProjectileVisual::Light {
                    radius: 7,
                    color: 16_757_312,
                    flicker: None
                }
            ]
        );
        // Deferred effects do not block additive body frame selection.
        let frame = profile.resolve_frame(16384, 1200).unwrap();
        assert_eq!(frame.direction, 4);
        assert_eq!(frame.frame, 1);
    }

    #[test]
    fn charged_profile_is_blocked_and_reports_overlay_light_and_loop() {
        let manifest = manifest_for(
            "chargedbolt",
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
        let visuals = unsupported_projectile_visuals(ClassicProjectileProfile::ChargedBolt, sheet);
        assert_eq!(
            visuals,
            vec![
                UnsupportedProjectileVisual::UnsupportedLoopMetadata {
                    profile: ClassicProjectileProfile::ChargedBolt,
                    loop_range: Some(ProjectileLoopRange { start: 2, end: 8 }),
                    frames_per_direction: 10,
                },
                UnsupportedProjectileVisual::Overlay {
                    overlay: "lightning".to_string()
                },
                UnsupportedProjectileVisual::Light {
                    radius: 3,
                    color: 16_777_215,
                    flicker: Some(4)
                },
            ]
        );
        assert!(matches!(
            build_classic_projectile_material_profile_from_manifest(
                ClassicProjectileProfile::ChargedBolt,
                &manifest
            ),
            Err(UnsupportedProjectileVisual::UnsupportedLoopMetadata {
                profile: ClassicProjectileProfile::ChargedBolt,
                ..
            })
        ));
    }

    type UnsupportedCase = (serde_json::Value, fn(&UnsupportedProjectileVisual) -> bool);

    #[test]
    fn unsupported_cases_are_typed_and_never_fall_back_to_alpha() {
        let cases: Vec<UnsupportedCase> = vec![
            (
                json!({"blend": "normal"}),
                |value| matches!(value, UnsupportedProjectileVisual::NonAdditiveBlend { blend } if blend == "normal"),
            ),
            (
                json!({"blend": "multiply"}),
                |value| matches!(value, UnsupportedProjectileVisual::NonAdditiveBlend { blend } if blend == "multiply"),
            ),
            (json!({"events": {"4": 1}}), |value| {
                matches!(
                    value,
                    UnsupportedProjectileVisual::UnsupportedEvents { event_count: 1 }
                )
            }),
            (json!({"fps": 12.5}), |value| {
                matches!(
                    value,
                    UnsupportedProjectileVisual::UnsupportedSourceFps { .. }
                )
            }),
            (json!({"directions": 8}), |value| {
                matches!(value, UnsupportedProjectileVisual::UnsupportedLayout { .. })
            }),
            (json!({"futureField": 7}), |value| {
                matches!(
                    value,
                    UnsupportedProjectileVisual::UnsupportedSourceInterpretation { .. }
                )
            }),
            (
                json!({
                    "loopStart": 2,
                    "loopEnd": 4
                }),
                |value| {
                    matches!(
                        value,
                        UnsupportedProjectileVisual::UnsupportedLoopMetadata { .. }
                    )
                },
            ),
        ];
        for (extra, predicate) in cases {
            let manifest = manifest_for("firebolt", extra);
            let sheet = manifest.sheet("firebolt").unwrap();
            let err = build_classic_projectile_material_profile(
                ClassicProjectileProfile::FireBolt,
                sheet,
            )
            .unwrap_err();
            assert!(predicate(&err), "unexpected error: {err:?}");
            assert!(!err.is_deferred_effect());
        }
        // Missing exact token is an explicit unknown format failure.
        let manifest = manifest_for("firebolt", json!({}));
        assert!(matches!(
            build_classic_projectile_material_profile_from_manifest(
                ClassicProjectileProfile::IceBolt,
                &manifest
            ),
            Err(UnsupportedProjectileVisual::UnknownFormat { .. })
        ));
    }
}
