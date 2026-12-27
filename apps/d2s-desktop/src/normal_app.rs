//! Native Bevy app assembly for the bounded staged Classic Normal prototype.
//!
//! Exactly one `ClassicLiveScenePlugin` owns the camera/floor/sprite scene and
//! the single bounded drain of `PresentationFrameSource` + shared motion
//! sidecars. The static `ClassicPresentationPlugin` / colored-square fallback
//! and the static probe `ClassicScenePlugin` are never composed here. One
//! `ClassicHudPlugin` consumes the real source UI pack and follows that same
//! camera; it never creates another camera or reports ready from scene metadata
//! without a matching accepted HUD plan. The app does not add a `FixedUpdate`
//! simulation loop; each `Update` supplies the
//! actual `Time<Virtual>` frame seconds to `NormalSession::advance_window`
//! through [`NormalRuntime::advance_frame`]. Input edges are processed in a
//! system ordered before the advance, and window title/console diagnostics are
//! refreshed after the live scene syncs its accepted snapshot.

use bevy::input::keyboard::KeyCode;
use bevy::prelude::*;
use bevy::time::{TimeUpdateStrategy, Virtual};
use bevy::window::{PrimaryWindow, WindowResolution};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use d2s_bevy::classic::hud::{
    ClassicHudOverlayAnchor, ClassicHudPlugin, ClassicHudRuntime, ClassicHudSystems,
};
#[cfg(test)]
use d2s_bevy::prepare_classic_live_scene;
use d2s_bevy::{
    ClassicLiveScenePlugin, ClassicLiveSceneProfile, ClassicLiveSceneSystems,
    PreparedClassicLiveScene, prepare_classic_live_scene_from_pack,
};
use d2s_classic_assets::LocalClassicPack;
use d2s_classic_assets::ui::ClassicUiAssets;
use d2s_classic_assets::ui::normal_card_assets::NormalCardAssets;

#[cfg(test)]
use crate::normal_runtime::NormalRuntimeError;
use crate::normal_runtime::{
    NormalRuntime, NormalStartupError, PROTOTYPE_WINDOW_TITLE, PrototypeKey,
    prototype_projectile_appearance, prototype_scene_profile,
};

#[path = "normal_hud_visuals.rs"]
mod normal_hud_visuals;
use normal_hud_visuals::install_normal_hud_graphics;

/// Validated startup products produced before any Bevy app/window exists.
pub struct PreparedNormalStartup {
    pub runtime: PreparedNormalRuntime,
    pub prepared: PreparedClassicLiveScene,
}

/// The unchanged desktop entrypoint passes this value directly into native app
/// construction. It pairs the logic-owned runtime with independently validated
/// Classic UI source assets; no filesystem path or ambient global is consulted
/// later while Bevy is running.
pub struct PreparedNormalRuntime {
    runtime: NormalRuntime,
    hud_assets: ClassicUiAssets,
    normal_card_assets: Arc<NormalCardAssets>,
}

/// Validate verified Normal content/session and the real Classic pack/provenance
/// synchronously. No window or Bevy app is constructed here; every failure is a
/// typed error returned before startup.
pub fn prepare_normal_startup(
    pack_root: &Path,
    provenance: &Path,
    seed: u32,
) -> Result<PreparedNormalStartup, NormalStartupError> {
    let runtime = NormalRuntime::new(seed).map_err(NormalStartupError::Normal)?;
    // One verified reader supplies both the existing live scene and the exact
    // bounded UI loader. There is no parallel pack-root enumeration, source
    // fallback, or metadata-only HUD startup path.
    let pack = LocalClassicPack::open(pack_root, provenance)
        .map_err(|error| hud_prepare_error(format!("CLASSIC_UI_PACK_OPEN_ERROR: {error}")))?;
    let hud_assets = ClassicUiAssets::from_reader_default(&pack)
        .map_err(|error| hud_prepare_error(format!("CLASSIC_UI_ASSET_LOAD_ERROR: {error}")))?;
    println!(
        "[d2s-normal-hud] validated source UI manifest={} manifest_bytes={} manifest_sha256={}",
        hud_assets.manifest_path(),
        hud_assets.manifest_source_byte_len(),
        hud_assets.manifest_source_sha256_hex(),
    );
    let normal_card_assets = Arc::new(
        NormalCardAssets::from_reader(&hud_assets, &pack)
            .map_err(|error| hud_prepare_error(format!("NORMAL_CARD_ASSET_LOAD_ERROR: {error}")))?,
    );
    let prepared =
        prepare_classic_live_scene_from_pack(pack).map_err(NormalStartupError::ClassicLive)?;
    Ok(PreparedNormalStartup {
        runtime: PreparedNormalRuntime {
            runtime,
            hud_assets,
            normal_card_assets,
        },
        prepared,
    })
}

fn hud_prepare_error(reason: String) -> NormalStartupError {
    NormalStartupError::ClassicLive(d2s_bevy::ClassicLiveSceneError::InvalidPreparedScene {
        reason,
    })
}

/// Named ordered system sets for the app-side Normal pipeline.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NormalRuntimeSystems {
    /// Keyboard edge/focus input and Escape lifecycle transitions.
    Input,
    /// One `NormalSession::advance_window` call per app `Update`.
    Advance,
    /// Window title/console diagnostics from accepted UI + live status.
    Ui,
}

#[cfg(test)]
#[derive(Resource, Default)]
pub(crate) struct NativeInputTelemetry {
    pub(crate) events: Vec<(PrototypeKey, bool, Result<(), NormalRuntimeError>)>,
}

/// Shared native window configuration reusing the engine shell's primary
/// window helper with the honest prototype title.
fn normal_window_plugin() -> WindowPlugin {
    let mut plugin = d2s_bevy::window_plugin();
    if let Some(window) = plugin.primary_window.as_mut() {
        window.title = PROTOTYPE_WINDOW_TITLE.to_owned();
        window.resolution = WindowResolution::new(800, 600).with_scale_factor_override(1.0);
    }
    plugin
}

/// Register the app's ordered Normal systems around the already-added
/// `ClassicLiveScenePlugin` systems.
fn add_normal_runtime_systems(app: &mut App) {
    app.configure_sets(
        Update,
        NormalRuntimeSystems::Input
            .before(NormalRuntimeSystems::Advance)
            .before(ClassicLiveSceneSystems::ApplyFrames),
    );
    app.configure_sets(
        Update,
        NormalRuntimeSystems::Advance.before(ClassicLiveSceneSystems::ApplyFrames),
    );
    app.configure_sets(
        Update,
        NormalRuntimeSystems::Ui.after(ClassicLiveSceneSystems::SyncRenderState),
    );
    app.add_systems(
        Update,
        normal_input_system.in_set(NormalRuntimeSystems::Input),
    );
    app.add_systems(
        Update,
        normal_advance_system.in_set(NormalRuntimeSystems::Advance),
    );
    app.add_systems(Update, normal_ui_system.in_set(NormalRuntimeSystems::Ui));
}

/// Build the actual native windowed bounded Normal prototype app.
///
/// All validation (pack/provenance, Normal content, session, staged fixture,
/// queues) has already completed before this function is called. The app uses
/// the restricted Bevy feature set from `d2s-bevy`, the real
/// `ClassicLiveScenePlugin` live scene, and one frame consumer.
pub fn build_normal_runtime_app(
    runtime: PreparedNormalRuntime,
    prepared: PreparedClassicLiveScene,
) -> Result<App, NormalStartupError> {
    let PreparedNormalRuntime {
        runtime,
        hud_assets,
        normal_card_assets,
    } = runtime;
    build_normal_app_with_optional_hud(
        runtime,
        prepared,
        prototype_scene_profile(),
        false,
        Some(hud_assets),
        Some(normal_card_assets),
    )
}

/// Build a headless app using the same runtime systems and the real
/// `ClassicLiveScenePlugin` over an in-memory/test prepared live scene. Used by
/// deterministic tests; production startup uses
/// [`build_normal_runtime_app`].
#[cfg(test)]
pub fn build_normal_headless_app(
    runtime: NormalRuntime,
    prepared: PreparedClassicLiveScene,
) -> Result<App, NormalStartupError> {
    build_normal_app_with_plugins(runtime, prepared, prototype_scene_profile(), true)
}

#[cfg(test)]
fn build_normal_app_with_plugins(
    runtime: NormalRuntime,
    prepared: PreparedClassicLiveScene,
    profile: ClassicLiveSceneProfile,
    headless: bool,
) -> Result<App, NormalStartupError> {
    build_normal_app_with_optional_hud(runtime, prepared, profile, headless, None, None)
}

fn build_normal_app_with_optional_hud(
    mut runtime: NormalRuntime,
    prepared: PreparedClassicLiveScene,
    profile: ClassicLiveSceneProfile,
    headless: bool,
    hud_assets: Option<ClassicUiAssets>,
    normal_card_assets: Option<Arc<NormalCardAssets>>,
) -> Result<App, NormalStartupError> {
    if !headless && hud_assets.is_none() {
        return Err(hud_prepare_error(
            "CLASSIC_UI_ASSET_LOAD_ERROR: native startup requires validated HUD source assets"
                .to_owned(),
        ));
    }
    if !headless && normal_card_assets.is_none() {
        return Err(hud_prepare_error(
            "NORMAL_CARD_ASSET_LOAD_ERROR: native startup requires validated Normal card assets"
                .to_owned(),
        ));
    }
    let plugin = ClassicLiveScenePlugin::new_with_projectiles(
        prepared,
        profile,
        prototype_projectile_appearance(),
    )
    .map_err(NormalStartupError::ClassicLive)?;
    let frame_source = runtime
        .take_presentation_frame_source()
        .map_err(NormalStartupError::Normal)?;
    let motion_source = runtime.motion_source();
    let mut app = App::new();
    if headless {
        app.add_plugins(MinimalPlugins);
        // Headless tests drive real `ButtonInput`/`KeyboardInput` scheduling
        // through the same Bevy input plugin the native app uses.
        app.add_plugins(bevy::input::InputPlugin);
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO));
    } else {
        app.add_plugins(
            DefaultPlugins
                .set(normal_window_plugin())
                .set(d2s_bevy::render_plugin()),
        );
    }
    app.add_plugins(plugin);
    if let Some(hud_assets) = hud_assets {
        let mut plugin = ClassicHudPlugin::new(hud_assets, ClassicHudOverlayAnchor::CALIBRATION);
        if let Some(cards) = normal_card_assets {
            plugin = plugin.with_normal_card_assets(cards);
        }
        app.add_plugins(plugin);
        // The single live camera is never duplicated. Accepted semantic frames
        // publish after live-camera/HUD-anchor sync, apply in the approved
        // foundation, then report/clear typed failures before window status.
        app.configure_sets(
            Update,
            ClassicHudSystems::SyncAnchor.after(ClassicLiveSceneSystems::SyncRenderState),
        );
        app.configure_sets(
            Update,
            NormalRuntimeSystems::Ui.after(ClassicHudSystems::ApplyFrames),
        );
        install_normal_hud_graphics(&mut app);
    }
    app.insert_resource(frame_source);
    app.insert_resource(motion_source);
    app.insert_resource(runtime);
    add_normal_runtime_systems(&mut app);
    Ok(app)
}

fn normal_advance_system(
    mut runtime: ResMut<NormalRuntime>,
    live: Res<d2s_bevy::ClassicLiveRuntimeStatus>,
    time: Res<Time<Virtual>>,
) {
    // Frame seconds come from ordinary native virtual time; the authoritative
    // 30 Hz accumulator inside `NormalSession::advance_window` owns clamping,
    // tick planning, non-playing carry reset and catch-up interruption.
    let _ = runtime.advance_frame(time.delta_secs_f64(), &live);
}

fn normal_input_system(
    mut runtime: ResMut<NormalRuntime>,
    mut keys: Option<ResMut<ButtonInput<KeyCode>>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    #[cfg(test)] mut telemetry: Option<ResMut<NativeInputTelemetry>>,
) {
    if let Some(window) = windows.iter().next() {
        runtime.observe_focus(window.focused);
    }
    let Some(keys) = keys.as_deref_mut() else {
        return;
    };
    // New presses are ignored while the window is observed unfocused (including
    // an initially unfocused window); releases and focus-loss Stop still run.
    // Every edge is consumed even when ignored so a stale unfocused press can
    // never replay as a phantom input after refocus.
    let allow_presses = runtime.accepts_new_key_presses();
    // Fixed order makes same-frame edges deterministic. Direction edges are
    // processed first, then opening-card picks, then Escape so a same-frame
    // pick is admitted before any transition/flush consideration.
    const INPUT_KEYS: [(KeyCode, PrototypeKey); 13] = [
        (KeyCode::KeyW, PrototypeKey::W),
        (KeyCode::KeyA, PrototypeKey::A),
        (KeyCode::KeyS, PrototypeKey::S),
        (KeyCode::KeyD, PrototypeKey::D),
        (KeyCode::ArrowUp, PrototypeKey::ArrowUp),
        (KeyCode::ArrowDown, PrototypeKey::ArrowDown),
        (KeyCode::ArrowLeft, PrototypeKey::ArrowLeft),
        (KeyCode::ArrowRight, PrototypeKey::ArrowRight),
        (KeyCode::Digit1, PrototypeKey::Digit1),
        (KeyCode::Digit2, PrototypeKey::Digit2),
        (KeyCode::Digit3, PrototypeKey::Digit3),
        (KeyCode::Escape, PrototypeKey::Escape),
        (KeyCode::Space, PrototypeKey::Space),
    ];
    for (code, key) in INPUT_KEYS {
        if keys.just_pressed(code) {
            if allow_presses {
                let result = runtime.handle_key_event(key, true);
                #[cfg(test)]
                if let Some(telemetry) = telemetry.as_deref_mut() {
                    telemetry.events.push((key, true, result.clone()));
                }
                let _ = result;
            }
            keys.clear_just_pressed(code);
        }
        if keys.just_released(code) {
            let result = runtime.handle_key_event(key, false);
            #[cfg(test)]
            if let Some(telemetry) = telemetry.as_deref_mut() {
                telemetry.events.push((key, false, result.clone()));
            }
            let _ = result;
            keys.clear_just_released(code);
        }
    }
}

fn normal_ui_system(
    mut runtime: ResMut<NormalRuntime>,
    live: Res<d2s_bevy::ClassicLiveRuntimeStatus>,
    hud: Option<Res<ClassicHudRuntime>>,
    mut windows: Query<&mut Window, With<PrimaryWindow>>,
) {
    let model = if let Some(hud) = hud {
        runtime.ui_model_with_hud(&live, &hud)
    } else {
        // Legacy scene-only deterministic tests deliberately omit the HUD.
        runtime.ui_model(&live)
    };
    if let Some(mut window) = windows.iter_mut().next() {
        if window.title != model.title {
            window.title = model.title.clone();
        }
        if model.console_changed {
            println!("[d2s-normal] {}", model.console_line);
        }
    }
}

/// Sanitize a visible pre-startup error: redact the supplied pack/provenance
/// path strings (and their canonical forms when resolvable), replace long hex
/// digest runs, strip control characters and bound the length. The typed error
/// code/message remains visible before any window opens.
pub fn sanitize_startup_error(message: &str, redacted_paths: &[&Path]) -> String {
    let mut replacements: Vec<String> = Vec::new();
    for path in redacted_paths {
        let raw = path.to_string_lossy().into_owned();
        if raw != "/" && raw != "." && raw.len() >= 2 {
            replacements.push(raw);
        }
        if let Ok(canonical) = std::fs::canonicalize(path) {
            let canonical = canonical.to_string_lossy().into_owned();
            if canonical != "/" && canonical != "." && canonical.len() >= 2 {
                replacements.push(canonical);
            }
        }
    }
    replacements.sort_by_key(|item| std::cmp::Reverse(item.len()));
    replacements.dedup();
    let mut redacted = message.to_owned();
    for needle in &replacements {
        redacted = redacted.replace(needle, "<redacted-path>");
    }
    let mut out = String::with_capacity(redacted.len().min(640));
    let chars: Vec<char> = redacted.chars().collect();
    let mut index = 0usize;
    while index < chars.len() {
        let ch = chars[index];
        if ch == '\n' || ch == '\r' || ch == '\t' || ch.is_control() {
            out.push(' ');
            index += 1;
            continue;
        }
        // Redact long hex digest runs (for example provenance content hashes).
        let mut run = 0usize;
        while index + run < chars.len() && chars[index + run].is_ascii_hexdigit() {
            run += 1;
        }
        if run >= 32 {
            out.push_str("<redacted-digest>");
            index += run;
            continue;
        }
        out.push(ch);
        index += 1;
        if out.chars().count() >= 700 {
            out.push_str("...<truncated>");
            break;
        }
    }
    out
}

/// Format one pre-startup failure for stderr with path/digest redaction.
pub fn startup_error_text(
    error: &NormalStartupError,
    pack_root: &Path,
    provenance: &Path,
) -> String {
    let raw = format!("normal runtime startup failed [{}]: {error}", error.code());
    sanitize_startup_error(&raw, &[pack_root, provenance])
}

#[cfg(test)]
mod tests;
