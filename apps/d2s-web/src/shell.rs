//! Gate 0 Bevy shell: the smallest native+WASM rendering probe for D2Rust.
//!
//! This module contains no game mechanics. It configures the default Bevy
//! plugin group (restricted feature set), a 2D camera, a clear color and one
//! procedural colored square. Gate 1 replaces this probe with the planned
//! `d2s-bevy` crate.
//!
//! The block between `BEGIN shared-shell-config` and `END shared-shell-config`
//! is duplicated verbatim in `apps/d2s-desktop/src/shell.rs` because the
//! desktop binary must not depend on `d2s-web`; tests in both crates compare the
//! two blocks byte for byte.

use bevy::prelude::*;
use bevy::render::RenderPlugin;
#[cfg(target_arch = "wasm32")]
use bevy::render::settings::RenderCreation;
use bevy::render::settings::{Backends, WgpuSettings, WgpuSettingsPriority};
use bevy::window::WindowPlugin;

// BEGIN shared-shell-config
/// Native window title and browser tab title.
pub const WINDOW_TITLE: &str = "D2Rust - Gate 0 Bevy probe";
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
// END shared-shell-config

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

/// Window plugin configured for the shell.
///
/// `close_when_requested` and `exit_condition` stay at Bevy's defaults, so the
/// native window close button exits the application.
pub fn window_plugin() -> WindowPlugin {
    WindowPlugin {
        primary_window: Some(primary_window()),
        ..default()
    }
}

/// Spawns the Gate 0 probe scene: one 2D camera and one procedural square.
///
/// The square is generated from plain color and size constants; it is not game
/// art and carries no asset dependency.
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

/// Renderer settings for the browser build: WebGL2 through the GL backend.
///
/// Kept as a plain function so the native test build can assert the browser
/// renderer contract even though only the `wasm32` build passes it to Bevy.
pub fn wasm_wgpu_settings() -> WgpuSettings {
    WgpuSettings {
        backends: Some(Backends::GL),
        priority: WgpuSettingsPriority::WebGL2,
        ..default()
    }
}

/// Render plugin: WebGL2 on the web target, Bevy's default backends natively.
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

/// Builds the Gate 0 Bevy shell application without running it.
///
/// Public startup logic shared by the wasm entrypoint and native tests. The
/// browser build runs the returned [`App`] from the wasm-bindgen entrypoint;
/// the native build does not depend on this crate and keeps a duplicated copy
/// of the configuration.
pub fn build_app() -> App {
    let mut app = App::new();
    app.add_plugins(DefaultPlugins.set(window_plugin()).set(render_plugin()));
    app.insert_resource(ClearColor(CLEAR_COLOR));
    app.add_systems(Startup, spawn_probe_scene);
    app
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::window::ExitCondition;

    #[test]
    fn window_config_matches_canvas_contract() {
        let window = primary_window();
        assert_eq!(window.title, WINDOW_TITLE);
        assert_eq!(window.canvas.as_deref(), Some(CANVAS_SELECTOR));
        assert!(window.fit_canvas_to_parent);
        assert_eq!(CANVAS_SELECTOR, "#bevy");
        assert_eq!(WINDOW_TITLE, "D2Rust - Gate 0 Bevy probe");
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
    fn probe_scene_spawns_one_camera_and_one_procedural_square() {
        let mut app = App::new();
        app.add_systems(Startup, spawn_probe_scene);
        app.update();

        let world = app.world_mut();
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
    }
}
