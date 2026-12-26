//! Gate 0 web shell for D2Rust: the native+WASM Bevy compatibility probe.
//!
//! The crate is a `cdylib` (browser entrypoint) and `rlib` (native tests and
//! future reuse). It contains no game mechanics: [`build_app`] assembles a 2D
//! camera, a clear color and one procedural colored square so the browser build
//! proves the selected Bevy feature set renders through WebGL2.

pub mod shell;

pub use shell::build_app;

/// Web schema version reserved for the future browser bootstrap contract.
pub const WEB_SCHEMA_VERSION: u32 = 0;

/// No playable web application has been started; only the rendering probe runs.
pub fn status() -> &'static str {
    "D2Rust web foundation: no playable systems implemented yet (Gate 0 Bevy probe only)"
}

#[cfg(target_arch = "wasm32")]
use wasm_bindgen::prelude::*;

/// Browser entrypoint invoked by the generated `d2s_web.js` glue during `init()`.
///
/// Installs a panic hook so Rust panics surface in the browser console, then
/// runs the shared shell application. Only compiled for `wasm32`.
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen(start)]
pub fn start() {
    console_error_panic_hook::set_once();
    let _ = build_app().run();
}

#[cfg(test)]
mod tests {
    use crate::shell;

    const DESKTOP_SHELL: &str = include_str!("../../d2s-desktop/src/shell.rs");
    const WEB_SHELL: &str = include_str!("shell.rs");
    const INDEX_HTML: &str = include_str!("../web/index.html");
    const SERVE_MJS: &str = include_str!("../../../web-host/serve.mjs");
    const WEB_HOST_README: &str = include_str!("../../../web-host/README.md");
    const ROOT_GITIGNORE: &str = include_str!("../../../.gitignore");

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
    fn foundation_is_explicitly_not_playable() {
        assert!(super::status().contains("no playable systems"));
        assert_eq!(super::WEB_SCHEMA_VERSION, 0);
    }

    #[test]
    fn desktop_and_web_shells_share_identical_config_block() {
        let web_block = shared_config_block(WEB_SHELL);
        let desktop_block = shared_config_block(DESKTOP_SHELL);
        assert_eq!(web_block, desktop_block);

        // The shared block is the source of truth for the runtime constants.
        assert!(
            web_block.contains("pub const WINDOW_TITLE: &str = \"D2Rust - Gate 0 Bevy probe\";")
        );
        assert!(web_block.contains("pub const CANVAS_SELECTOR: &str = \"#bevy\";"));
        assert_eq!(shell::WINDOW_TITLE, "D2Rust - Gate 0 Bevy probe");
        assert_eq!(shell::CANVAS_SELECTOR, "#bevy");
    }

    #[test]
    fn desktop_shell_uses_the_same_window_and_scene_contract() {
        for required in [
            "DefaultPlugins",
            ".set(window_plugin())",
            "app.insert_resource(ClearColor(CLEAR_COLOR));",
            "app.add_systems(Startup, spawn_probe_scene);",
            "Sprite::from_color(",
            "fit_canvas_to_parent: true,",
        ] {
            assert!(
                DESKTOP_SHELL.contains(required),
                "desktop shell no longer matches the shared contract; missing: {required}"
            );
            assert!(
                WEB_SHELL.contains(required),
                "web shell no longer matches the shared contract; missing: {required}"
            );
        }
    }

    #[test]
    fn web_index_html_matches_canvas_and_bootstrap_contract() {
        let canvas_id = shell::CANVAS_SELECTOR
            .strip_prefix('#')
            .expect("web canvas selector must stay id-based for index.html");
        assert!(INDEX_HTML.contains(&format!("<canvas id=\"{canvas_id}\"")));
        assert!(INDEX_HTML.contains(&format!("<title>{}</title>", shell::WINDOW_TITLE)));
        assert!(INDEX_HTML.contains("<script type=\"module\">"));
        // The generated bindgen glue is emitted with `--out-name d2s_web`.
        assert!(INDEX_HTML.contains("import init from \"./d2s_web.js\";"));
        assert!(INDEX_HTML.contains("await init()"));
    }

    #[test]
    fn web_index_html_has_no_external_resources() {
        for forbidden in [
            "http://",
            "https://",
            "//cdn",
            "<link",
            "<script src",
            "@import",
            "url(",
        ] {
            assert!(
                !INDEX_HTML.contains(forbidden),
                "index.html must stay self-contained; found: {forbidden}"
            );
        }
    }

    #[test]
    fn web_host_serves_wasm_and_javascript_with_correct_mime_types() {
        assert!(SERVE_MJS.contains("'.wasm', 'application/wasm'"));
        assert!(SERVE_MJS.contains("'.js', 'text/javascript; charset=utf-8'"));
        assert!(SERVE_MJS.contains("join(REPO_ROOT, 'artifacts', 'web')"));
        assert!(SERVE_MJS.contains("method !== 'HEAD'") || SERVE_MJS.contains("'HEAD'"));
    }

    #[test]
    fn build_artifacts_stay_in_ignored_directories() {
        assert!(ROOT_GITIGNORE.contains("/artifacts/"));
        assert!(
            SERVE_MJS.contains("artifacts', 'web'"),
            "web host must serve the ignored artifacts/web directory"
        );
    }

    #[test]
    fn web_host_readme_documents_exact_build_and_serve_commands() {
        for command in [
            "cargo build -p d2s-desktop --locked",
            "cargo build -p d2s-web --target wasm32-unknown-unknown --release --locked",
            "wasm-bindgen --target web --out-dir artifacts/web --out-name d2s_web target/wasm32-unknown-unknown/release/d2s_web.wasm",
            "cp apps/d2s-web/web/index.html artifacts/web/index.html",
            "node web-host/serve.mjs",
            "node --test web-host/serve.test.mjs",
        ] {
            assert!(
                WEB_HOST_README.contains(command),
                "web-host/README.md is missing the documented command: {command}"
            );
        }
    }
}
