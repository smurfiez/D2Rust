//! D2Rust desktop shell: Gate 0 Bevy native rendering probe.
//!
//! No playable systems exist yet. The binary opens a native window showing one
//! procedural square; closing the window returns [`AppExit::Success`] from
//! Bevy's default window-close handling and exits the process with code 0.

mod shell;

use bevy::app::AppExit;

fn main() -> AppExit {
    shell::build_app().run()
}
