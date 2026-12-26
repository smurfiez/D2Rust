//! Gate 0 Bevy shell for the native desktop binary.
//!
//! Mirrors `apps/d2s-web/src/shell.rs` because the desktop binary must not
//! depend on the `d2s-web` crate. The block between `BEGIN shared-shell-config`
//! and `END shared-shell-config` is duplicated verbatim and compared byte for
//! byte with the web shell by tests in both crates. Gate 1 replaces this probe
//! with the planned `d2s-bevy` crate.

use bevy::prelude::*;
use bevy::render::RenderPlugin;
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

/// Builds the Gate 0 Bevy shell application without running it.
///
/// Native rendering keeps Bevy's default backend selection (Metal on macOS,
/// DX12/Vulkan on Windows, Vulkan on Linux); the browser shell overrides the
/// renderer to WebGL2 in `apps/d2s-web`.
pub fn build_app() -> App {
    let mut app = App::new();
    app.add_plugins(
        DefaultPlugins
            .set(window_plugin())
            .set(RenderPlugin::default()),
    );
    app.insert_resource(ClearColor(CLEAR_COLOR));
    app.add_systems(Startup, spawn_probe_scene);
    app
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::window::ExitCondition;

    const WEB_SHELL: &str = include_str!("../../d2s-web/src/shell.rs");

    const BEGIN_MARKER: &str = "// BEGIN shared-shell-config";
    const END_MARKER: &str = "// END shared-shell-config";

    /// Returns the `BEGIN`/`END`-delimited configuration block from a shell source file.
    fn shared_config_block(source: &str) -> &str {
        let start = source
            .find(BEGIN_MARKER)
            .expect("shell source is missing the BEGIN shared-shell-config marker");
        let end = source
            .find(END_MARKER)
            .expect("shell source is missing the END shared-shell-config marker");
        assert!(start < end, "shared config markers are out of order");
        &source[start..end + END_MARKER.len()]
    }

    #[test]
    fn shared_config_block_matches_the_web_shell_verbatim() {
        let sample = shared_config_block(include_str!("shell.rs"));
        assert_eq!(sample, shared_config_block(WEB_SHELL));
    }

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
