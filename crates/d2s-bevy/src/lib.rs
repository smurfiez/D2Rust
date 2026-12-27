//! Classic 2D Bevy presentation for D2Rust.
//!
//! Gate 1 owns the shared native/web Bevy shell and the data-fed Classic 2D
//! presentation bridge. The crate contains **no simulation, replay or gameplay
//! rules**, and never exposes a `Game` controller or mutable simulation state.
//!
//! ## Shared native/web startup
//!
//! [`build_app`] is the one public startup helper used by both the desktop
//! binary and the wasm entrypoint. Native and web share the same scene
//! composition, window/canvas configuration and presentation plugin; the only
//! platform branch is inside [`render_plugin`], where the browser selects
//! WebGL2 (`Backends::GL` + `WgpuSettingsPriority::WebGL2`) and native keeps
//! Bevy's default backend selection.
//!
//! [`App`] and [`AppExit`] are re-exported so host apps can keep their entry
//! points (`main() -> AppExit` and the wasm `#[wasm_bindgen(start)]`) without a
//! second Bevy dependency or duplicated feature selection.
//!
//! ## Static rendering smoke support
//!
//! [`build_app`] starts with a static rendering smoke scene: [`Camera2d`], a
//! clear color and one procedural colored square generated from constants
//! ([`spawn_probe_scene`]). It uses no external assets and is **not simulation**;
//! it only proves the restricted Bevy 0.20.1 feature set renders on each
//! platform. Real presentation data enters only through
//! [`presentation::PresentationFrameCursor`] / [`presentation::PresentationBridge`].
//!
//! The Bevy feature set is deliberately restricted to Gate 0: no default
//! features, no `multi_threaded`, no 3D/UI/audio/gamepad/PBR/glTF features.
//! UI is therefore data-only in the bridge (`UiSnapshotView`, including the
//! versioned semantic screen payload) and is never interpolated or rendered as
//! game widgets.
//!
//! ## Bounded real Classic live scene (Normal staged fixture)
//!
//! [`classic::live_scene`] adds a separate headless-capable Bevy plugin,
//! [`ClassicLiveScenePlugin`], plus in-memory asset preparation
//! ([`prepare_classic_live_scene_from_pack`], native
//! [`prepare_classic_live_scene`], and
//! [`ClassicBrowserPackPlan::from_live_provenance_bytes`] /
//! [`ClassicBrowserPackPlan::finish_live`]) for a bounded Normal staged fixture
//! with one Sorceress hero and up to five distinct accepted `fallen1` actors. It consumes the
//! validated presentation frame stream plus a typed motion sidecar and never
//! mounts the procedural colored-square presentation systems. It is an
//! explicit bounded fixture (not a source director, full game, attack/timing
//! model, world spawner or replay parity claim). Live errors are sticky typed
//! [`classic::ClassicLiveRuntimeStatus`] values: the first bridge/renderer
//! error stops the update batch, removes actors/caches, and clears only after
//! a newly delivered matching self-contained keyframe fully validates and
//! renders; [`classic::ClassicLiveMotionQueue`] is typed capacity-bounded.
//! The static [`ClassicScenePlugin`] probe remains unchanged.
//!
//! ## Feeding presentation frames: exact adapter contract
//!
//! The reviewed production adapter is
//! [`presentation::ClientFrameAdapter`]: a host feeds it sealed
//! `d2s_client_api::PublishedFrame` handles through a bounded
//! [`presentation::SealedFrameSource`] (for example
//! [`presentation::BoundedSealedFrameQueue`]), the adapter routes every frame
//! through `d2s_client_api::FrameCursor` validation, then maps only accepted
//! frames to [`presentation::PresentationFrameView`]. Hosts that need a custom
//! cursor implement [`presentation::PresentationFrameCursor`] and insert
//! [`presentation::PresentationFrameSource`] as a resource before
//! running/updating the app. No `Command` type or event channel is introduced;
//! the renderer pulls validated keyframe/delta views.
//!
//! The cursor implementation is the validation/identity boundary and MUST:
//!
//! 1. Return only frames already validated by the `d2s-client-api` per-tick
//!    keyframe/delta validator (schema, base, session, generation, sequence,
//!    entity uniqueness/order, UI revision and slot monotonicity checks).
//! 2. Supply [`presentation::VerifiedPayloadDigest`] via
//!    [`VerifiedPayloadDigest::from_client_api_sha256`] using the
//!    whole-structured SHA-256 computed by `d2s-client-api` over schema version
//!    plus snapshot fields. Do not pass arbitrary bytes or a bare snapshot ID;
//!    the renderer only compares this verified digest, it does not hash the
//!    renderer view itself.
//! 3. Translate the protocol `TickDuration` to the exact rational canonical
//!    `1/30` second ([`presentation::TickDurationView::CANONICAL_1_30`]) rather
//!    than truncating it through a `Duration`.
//! 4. Treat `request_keyframe()` as a non-authoritative renderer-local hint;
//!    it must never mutate simulation state, change command acceptance or
//!    increment a controller generation.
//!
//! Frame data is presentation-only after acceptance: procedural placeholder
//! appearance resolution, cosmetic event handling, interpolation/animation
//! playheads, renderer-local keyframe requests and the renderer epoch may all
//! intentionally differ from simulation without affecting saves, RNG, commands
//! or authoritative state. Rejection latches `needs_keyframe`; replaying the
//! identical accepted keyframe or delivering a fresh self-contained keyframe
//! recovers and bumps `render_epoch`, dropping mapped Bevy objects/caches.
//!
//! Interpolation follows Bevy's `Time<Virtual>`: pausing it holds/snaps the
//! latest accepted state without interpolation carry, and resuming clears
//! remaining interpolation.

use bevy::prelude::*;
use bevy::render::RenderPlugin;
#[cfg(target_arch = "wasm32")]
use bevy::render::settings::RenderCreation;
use bevy::render::settings::{Backends, WgpuSettings, WgpuSettingsPriority};
use bevy::window::{WindowPlugin, WindowResolution};

pub mod classic;
pub mod presentation;

pub use bevy::app::{App, AppExit};

pub use classic::{
    ACTOR_Z_BASE, BoundedLruCache, CLASSIC_PROBE_DOWN_DIRECTION, CLASSIC_PROBE_FALLEN1_FOOT,
    CLASSIC_PROBE_FRAME, CLASSIC_PROBE_SORCERESS_FOOT, CLASSIC_PROBE_VARIANT,
    CLASSIC_PROBE_VISUAL_FALLEN1, CLASSIC_PROBE_VISUAL_MAP_VERSION, CLASSIC_PROBE_VISUAL_SORCERESS,
    CLASSIC_SCENE_WINDOW_TITLE, CaptureArtifact, CaptureArtifactRoot, CapturePathError,
    CaptureTemp, ClassicActorReport, ClassicActorRole, ClassicBrowserPackPhase,
    ClassicBrowserPackPlan, ClassicCameraConfig, ClassicCaptureConfig, ClassicDepthKey,
    ClassicFacing, ClassicFloorReport, ClassicFrameDiagnostics, ClassicFrameKey, ClassicImageKey,
    ClassicPageImage, ClassicResolvedFrame, ClassicResolvedSurface, ClassicSceneError,
    ClassicScenePlugin, ClassicSceneReport, ClassicSceneState, ClassicSpriteInfo,
    ClassicSpriteRole, ClassicVisualProfile, DEFAULT_CAPTURE_ARTIFACT_ROOT, FALLEN1_MANIFEST_PATH,
    FLOOR_Z, GEAR_METADATA_PATH, LOGICAL_VIEWPORT_HEIGHT, LOGICAL_VIEWPORT_HEIGHT_F32,
    LOGICAL_VIEWPORT_WIDTH, LOGICAL_VIEWPORT_WIDTH_F32, LogicalPoint, MAX_CACHED_FRAMES,
    MAX_CACHED_PAGES, MAX_PREPARED_ATLASES, MAX_PREPARED_IMAGE_BYTES, MAX_PREPARED_IMAGES,
    MAX_PREPARED_SPRITES, PROBE_FLOOR_GRID_RADIUS, PROBE_TERRAIN_AREA, PlacementError,
    PreparedAtlas, PreparedClassicScene, PreparedImage, PreparedSprite,
    SORCERESS_GEAR_MANIFEST_PATH, TERRAIN_MANIFEST_PATH, actor_depth_z, actor_role,
    atlas_layout_from_prepared, classic_camera_translation, classic_facing, classic_scene_report,
    classic_sprite_translation, gear_frame_center, grid_frame_center, image_from_rgba8,
    logical_to_bevy_point, logical_to_bevy_translation, packed_frame_center,
    sprite_bevy_translation, tile_center_logical,
};
pub use classic::{
    CLASSIC_LIVE_FLOOR_CELLS, CLASSIC_LIVE_FLOOR_RADIUS, CLASSIC_LIVE_PREPARED_PROFILES,
    ClassicBrowserPackScope, ClassicHeroMotion, ClassicLiveActiveInfo, ClassicLiveActorInfo,
    ClassicLiveActorRole, ClassicLiveActorVisual, ClassicLiveClipState, ClassicLiveFixtureOpening,
    ClassicLiveFloor, ClassicLiveFrameProvider, ClassicLiveMotionCursor, ClassicLiveMotionQueue,
    ClassicLiveMotionQueueError, ClassicLiveMotionSource, ClassicLiveRuntimeState,
    ClassicLiveRuntimeStatus, ClassicLiveSceneError, ClassicLiveScenePlugin,
    ClassicLiveSceneProfile, ClassicLiveSceneSystems, ClassicLiveStage, ClassicLiveVisualKey,
    DEFAULT_LIVE_MOTION_QUEUE_CAPACITY, MAX_LIVE_ACTORS, MAX_LIVE_CACHED_FRAMES,
    MAX_LIVE_CACHED_PAGES, MAX_LIVE_MOTION_QUEUE_CAPACITY, PreparedClassicLiveScene,
    prepare_classic_live_scene_from_pack,
};
#[cfg(not(target_arch = "wasm32"))]
pub use classic::{
    ClassicFrameResolver, ClassicResolverStats, prepare_classic_live_scene,
    prepare_classic_probe_scene, prepare_classic_probe_scene_from_pack,
};

pub use d2s_classic_assets::{ClassicPackReader, MemoryPackLimits, PackRequest, PackRequestKind};

pub use presentation::{
    AdapterShared, AdapterStats, AdapterStatus, AnimSemanticView, AnimStateView, AppearanceView,
    BoundedSealedFrameQueue, CardOfferView, ClassicPresentationPlugin, ClientAdapterError,
    ClientFrameAdapter, ClientMapError, CosmeticEventKind, CosmeticEventPayloadView,
    CosmeticEventView, DEFAULT_SEALED_QUEUE_CAPACITY, DeltaView, EntitySection, EntityUpdateView,
    FacingView, FrameHeaderView, FrameOutcome, FrameRejection, GenerationId, HudUiView,
    KeyframeRecoveryAdvice, KeyframeView, MAX_FRAMES_PER_UPDATE, MAX_SEALED_QUEUE_CAPACITY,
    NormalOfferView, PRESENTATION_VIEW_SCHEMA_VERSION, PositionView, PresentationAnimation,
    PresentationAppearance, PresentationBridge, PresentationEntityId, PresentationEntityRef,
    PresentationEntityState, PresentationEntityView, PresentationFacing, PresentationFrameCursor,
    PresentationFrameSource, PresentationFrameView, PresentationPayloadView, PresentationPlugin,
    PresentationSystems, SealedFrameSource, SealedQueueError, SessionId, SnapshotId, Tick,
    TickDurationView, UI_SEMANTIC_VIEW_VERSION, UiScreenClass, UiScreenSemanticView, UiScreenView,
    UiSnapshotView, UiTextIdView, UnknownUiScreenId, VerifiedPayloadDigest, VisualIdView,
    canonical_ui_text_id, decode_ui_screen_class, map_tick,
};

/// Application name used by hosts for logical session/save identification.
pub const APP_NAME: &str = "D2Rust";
/// Shared crate/workspace version for host logical session metadata.
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
/// Gate 1 demonstration label, distinct from a playable build claim.
pub const GATE_LABEL: &str = "Gate 1 Classic 2D presentation";
/// Native window title and browser tab title.
pub const WINDOW_TITLE: &str = "D2Rust - Gate 1 Classic 2D presentation";
/// CSS selector of the canvas Bevy renders into on the web target.
pub const CANVAS_SELECTOR: &str = "#bevy";
/// Background clear color as sRGB channels in the 0.0..=1.0 range.
pub const CLEAR_COLOR_SRGB: [f32; 3] = [0.020, 0.027, 0.043];
/// Procedural probe square fill color as sRGB channels.
pub const PROBE_SQUARE_SRGB: [f32; 3] = [0.870, 0.306, 0.145];
/// Probe square edge length in logical pixels.
pub const PROBE_SQUARE_SIZE: [f32; 2] = [160.0, 160.0];
/// Probe square center offset from the camera center in logical pixels.
pub const PROBE_SQUARE_OFFSET: [f32; 2] = [0.0, 0.0];

/// Clear color resource value derived from [`CLEAR_COLOR_SRGB`].
pub const CLEAR_COLOR: Color = Color::srgb(
    CLEAR_COLOR_SRGB[0],
    CLEAR_COLOR_SRGB[1],
    CLEAR_COLOR_SRGB[2],
);

/// Procedural square fill color derived from [`PROBE_SQUARE_SRGB`].
pub const PROBE_SQUARE_COLOR: Color = Color::srgb(
    PROBE_SQUARE_SRGB[0],
    PROBE_SQUARE_SRGB[1],
    PROBE_SQUARE_SRGB[2],
);

/// Primary window configuration shared by native and web builds.
///
/// `canvas` and `fit_canvas_to_parent` have no effect on native targets; they
/// live in the shared window configuration so that both shells stay identical.
pub fn primary_window() -> Window {
    Window {
        title: WINDOW_TITLE.to_owned(),
        canvas: Some(CANVAS_SELECTOR.to_owned()),
        fit_canvas_to_parent: true,
        ..default()
    }
}

/// Window plugin configured for the shared shell.
///
/// `close_when_requested` and `exit_condition` stay at Bevy's defaults, so the
/// native window close button exits the application.
pub fn window_plugin() -> WindowPlugin {
    WindowPlugin {
        primary_window: Some(primary_window()),
        ..default()
    }
}

/// Spawns the static Classic 2D rendering smoke scene.
///
/// One [`Camera2d`] and one procedural colored square generated from plain
/// color/size constants: no external asset dependency and **not simulation**.
pub fn spawn_probe_scene(mut commands: Commands) {
    commands.spawn(Camera2d);
    commands.spawn((
        Sprite::from_color(
            PROBE_SQUARE_COLOR,
            Vec2::new(PROBE_SQUARE_SIZE[0], PROBE_SQUARE_SIZE[1]),
        ),
        Transform::from_xyz(PROBE_SQUARE_OFFSET[0], PROBE_SQUARE_OFFSET[1], 0.0),
    ));
}

/// Browser renderer settings: WebGL2 through the GL backend.
///
/// Kept as a plain function so native tests can assert the browser contract even
/// though only the `wasm32` build passes it to Bevy.
pub fn wasm_wgpu_settings() -> WgpuSettings {
    WgpuSettings {
        backends: Some(Backends::GL),
        priority: WgpuSettingsPriority::WebGL2,
        ..default()
    }
}

/// Render plugin: WebGL2 on the web target, Bevy's default backends natively.
///
/// This is the only native/web branch in the shared startup composition.
pub fn render_plugin() -> RenderPlugin {
    #[cfg(target_arch = "wasm32")]
    {
        RenderPlugin {
            render_creation: RenderCreation::Automatic(Box::new(wasm_wgpu_settings())),
            ..default()
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        RenderPlugin::default()
    }
}

/// Shared plugin group used by [`build_app`].
///
/// Exposed to crate tests so default App composition can be asserted without
/// constructing a winit event loop inside a test worker thread.
fn shell_plugin_group_with_window(window: WindowPlugin) -> bevy::app::PluginGroupBuilder {
    DefaultPlugins.set(window).set(render_plugin())
}

fn shell_plugin_group() -> bevy::app::PluginGroupBuilder {
    shell_plugin_group_with_window(window_plugin())
}

/// Classic probe window plugin: fixed logical `800x600` viewport for the
/// bounded classic art scene. The shared default [`window_plugin`] is kept
/// unchanged for [`build_app`].
fn classic_window_plugin() -> WindowPlugin {
    let mut window = primary_window();
    window.title = CLASSIC_SCENE_WINDOW_TITLE.to_owned();
    window.resolution = WindowResolution::new(800, 600).with_scale_factor_override(1.0);
    WindowPlugin {
        primary_window: Some(window),
        ..default()
    }
}

/// Builds the shared Classic 2D Bevy application without running it.
///
/// Both native and wasm entrypoints call this exact helper. The returned `App`
/// contains the restricted [`DefaultPlugins`] feature set, the shared window
/// configuration, the static probe scene and the presentation bridge plugin
/// ([`ClassicPresentationPlugin`]). It inserts no simulation state and no
/// frame cursor; hosts may optionally insert [`PresentationFrameSource`]
/// before running or updating.
pub fn build_app() -> App {
    let mut app = App::new();
    app.add_plugins(shell_plugin_group());
    app.add_plugins(ClassicPresentationPlugin);
    app
}

/// Builds the bounded Classic visual probe app from an already validated
/// [`PreparedClassicScene`] without running it.
///
/// Reuses the same restricted [`DefaultPlugins`] group and shared window
/// setup as [`build_app`], adding [`ClassicScenePlugin`] instead of the
/// procedural probe square. It contains no simulation, no frame cursor and no
/// authoritative timing; the optional native capture config enables the
/// bounded screenshot driver only when explicitly supplied.
pub fn build_classic_scene_app(
    prepared: PreparedClassicScene,
    capture: Option<ClassicCaptureConfig>,
) -> Result<App, ClassicSceneError> {
    let plugin = ClassicScenePlugin::new(prepared, capture)?;
    let mut app = App::new();
    app.add_plugins(shell_plugin_group_with_window(classic_window_plugin()));
    app.add_plugins(plugin);
    Ok(app)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::app::TaskPoolPlugin;
    use bevy::render::settings::RenderCreation;
    use bevy::time::{TimePlugin, TimeUpdateStrategy};
    use bevy::window::ExitCondition;
    use bevy::winit::WinitPlugin;

    use super::*;

    #[test]
    fn window_config_matches_canvas_contract() {
        let window = primary_window();
        assert_eq!(window.title, WINDOW_TITLE);
        assert_eq!(window.canvas.as_deref(), Some(CANVAS_SELECTOR));
        assert!(window.fit_canvas_to_parent);
        assert_eq!(CANVAS_SELECTOR, "#bevy");
        assert_eq!(WINDOW_TITLE, "D2Rust - Gate 1 Classic 2D presentation");
        assert_eq!(APP_NAME, "D2Rust");
        assert_eq!(APP_VERSION, env!("CARGO_PKG_VERSION"));
        assert!(GATE_LABEL.contains("Gate 1"));
    }

    #[test]
    fn native_window_close_behavior_is_preserved() {
        let plugin = window_plugin();
        assert!(plugin.close_when_requested);
        assert!(matches!(plugin.exit_condition, ExitCondition::OnAllClosed));
        assert!(plugin.primary_window.is_some());
    }

    #[test]
    fn clear_color_and_probe_square_constants_are_valid() {
        assert_eq!(
            CLEAR_COLOR,
            Color::srgb(
                CLEAR_COLOR_SRGB[0],
                CLEAR_COLOR_SRGB[1],
                CLEAR_COLOR_SRGB[2]
            )
        );
        assert_eq!(
            PROBE_SQUARE_COLOR,
            Color::srgb(
                PROBE_SQUARE_SRGB[0],
                PROBE_SQUARE_SRGB[1],
                PROBE_SQUARE_SRGB[2]
            )
        );
        assert!(CLEAR_COLOR_SRGB.iter().all(|c| (0.0..=1.0).contains(c)));
        assert!(PROBE_SQUARE_SRGB.iter().all(|c| (0.0..=1.0).contains(c)));
        assert!(PROBE_SQUARE_SIZE.iter().all(|edge| *edge > 0.0));
        assert_ne!(CLEAR_COLOR, PROBE_SQUARE_COLOR);
    }

    #[test]
    fn wasm_wgpu_settings_select_gl_backend_and_webgl2_priority() {
        let settings = wasm_wgpu_settings();
        assert_eq!(settings.backends, Some(Backends::GL));
        assert!(matches!(settings.priority, WgpuSettingsPriority::WebGL2));
    }

    #[test]
    fn render_plugin_is_cfg_gated_webgl2_on_wasm_and_default_native() {
        let plugin = render_plugin();
        let RenderCreation::Automatic(settings) = plugin.render_creation else {
            panic!("render plugin must select automatic backend configuration");
        };
        #[cfg(target_arch = "wasm32")]
        {
            assert_eq!(settings.backends, Some(Backends::GL));
            assert!(matches!(settings.priority, WgpuSettingsPriority::WebGL2));
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            assert!(
                matches!(settings.priority, WgpuSettingsPriority::Functionality),
                "native rendering must not force the WebGL2 priority"
            );
            assert_ne!(settings.backends, Some(Backends::GL));
        }
    }

    #[test]
    fn crate_manifest_keeps_gate0_restricted_bevy_feature_set() {
        let manifest = include_str!("../Cargo.toml");
        for required in [
            "bevy = { version = \"=0.20.1\", default-features = false, features = [",
            "\"2d_bevy_render\"",
            "\"default_app\"",
            "\"bevy_winit\"",
            "\"mouse\"",
            "\"keyboard\"",
            "target.'cfg(target_os = \"linux\")'",
            "\"x11\"",
            "\"wayland\"",
            "target.'cfg(target_arch = \"wasm32\")'",
            "\"webgl2\"",
        ] {
            assert!(
                manifest.contains(required),
                "d2s-bevy manifest no longer matches the restricted Gate 0 Bevy feature contract; missing: {required}"
            );
        }
        let non_comment: String = manifest
            .lines()
            .filter(|line| !line.trim_start().starts_with('#'))
            .collect::<Vec<_>>()
            .join("\n");
        for forbidden in [
            "multi_threaded",
            "\"bevy_ui\"",
            "\"bevy_audio\"",
            "\"bevy_gilrs\"",
            "\"bevy_pbr\"",
            "\"bevy_gltf\"",
            "\"3d_bevy_render\"",
            "\"bevy_text\"",
        ] {
            assert!(
                !non_comment.contains(forbidden),
                "d2s-bevy manifest must not enable forbidden Bevy feature/term: {forbidden}"
            );
        }
    }

    #[test]
    fn default_plugin_group_composition_matches_gate0_contract() {
        let group = shell_plugin_group();
        assert!(group.contains::<WindowPlugin>());
        assert!(group.enabled::<WindowPlugin>());
        assert!(group.contains::<RenderPlugin>());
        assert!(group.enabled::<RenderPlugin>());
        assert!(group.contains::<WinitPlugin>());
        assert!(group.enabled::<WinitPlugin>());
        assert!(group.contains::<TimePlugin>());
        assert!(group.contains::<TaskPoolPlugin>());
        // Judge/manifest feature assertions cover UI/audio/gamepad/PBR/glTF
        // absence; those plugin types are not even compiled under Gate 0.
        assert_eq!(primary_window().title, WINDOW_TITLE);
    }

    #[test]
    fn classic_plugin_composes_shared_scene_and_bridge_headlessly() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
            16,
        )));
        app.add_plugins(ClassicPresentationPlugin);
        app.update();

        let world = app.world_mut();
        assert_eq!(world.resource::<ClearColor>().0, CLEAR_COLOR);
        assert!(world.get_resource::<PresentationBridge>().is_some());
        assert_eq!(
            world.resource::<PresentationBridge>().entity_count(),
            0,
            "the static probe square is not presentation-simulated"
        );

        let mut cameras = world.query::<&Camera2d>();
        assert_eq!(cameras.iter(world).count(), 1);

        let mut squares = world.query::<(&Sprite, &Transform)>();
        let squares: Vec<_> = squares.iter(world).collect();
        assert_eq!(squares.len(), 1);
        let (sprite, transform) = squares[0];
        assert_eq!(sprite.color, PROBE_SQUARE_COLOR);
        assert_eq!(
            sprite.custom_size,
            Some(Vec2::new(PROBE_SQUARE_SIZE[0], PROBE_SQUARE_SIZE[1]))
        );
        assert_eq!(sprite.image, Handle::default());
        assert_eq!(
            transform.translation,
            Vec3::new(PROBE_SQUARE_OFFSET[0], PROBE_SQUARE_OFFSET[1], 0.0)
        );
        let mut links = world.query::<&PresentationEntityRef>();
        assert_eq!(links.iter(world).count(), 0);
    }

    #[test]
    fn public_build_helper_has_safe_reusable_entrypoint_api() {
        // Compile-time API checks; calling build_app() would construct a winit
        // event loop in a test worker thread, which integration covers on the
        // real entrypoints instead.
        let builder: fn() -> App = build_app;
        let _run_signature: fn(App) -> AppExit = |mut app| app.run();
        let _builder = builder;
        // Re-exports give native/wasm apps the same types and logical constants.
        let _: App = App::new();
        let _: fn() -> Window = primary_window;
        let _: fn() -> WindowPlugin = window_plugin;
        let _: fn() -> RenderPlugin = render_plugin;
    }
}
