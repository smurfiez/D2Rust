//! D2Rust desktop shell: Gate 1 Bevy native demonstration app.
//!
//! This binary owns only the native entrypoint. All app assembly, window
//! configuration (including native window-close exit behavior), renderer
//! selection and the demonstration scene live in the shared `d2s-bevy` crate.
//! No playable systems exist yet.

use d2s_bevy::{AppExit, build_app};

/// Native entrypoint running the shared demonstration app.
///
/// Closing the window returns the shared shell's [`AppExit`] (`Success`, code
/// 0) from Bevy's default window-close handling.
fn main() -> AppExit {
    build_app().run()
}

#[cfg(test)]
mod tests {
    #[test]
    fn desktop_uses_the_shared_gate1_demonstration_identity() {
        assert_eq!(d2s_bevy::APP_NAME, "D2Rust");
        assert_eq!(d2s_bevy::APP_VERSION, env!("CARGO_PKG_VERSION"));
        assert!(d2s_bevy::GATE_LABEL.contains("Gate 1"));
        assert!(d2s_bevy::GATE_LABEL.contains("Classic 2D"));
        assert!(d2s_bevy::WINDOW_TITLE.contains("Gate 1"));
        assert!(d2s_bevy::CANVAS_SELECTOR.starts_with('#'));
    }
}
