//! Gate 1 web entrypoint for D2Rust: the Bevy native+WASM demonstration shell.
//!
//! The crate is a `cdylib` (browser entrypoint) and `rlib` (native tests and
//! future reuse). All app assembly, window configuration, renderer selection
//! and scene composition live in the shared `d2s-bevy` crate; this app only
//! owns the web entrypoint lifecycle and bootstrap-page contract. It contains
//! no game mechanics and no playable systems yet.

/// Shared app builder re-exported for the browser entrypoint and native tests.
pub use d2s_bevy::build_app;

/// Shared application name for logical session/save identification.
pub use d2s_bevy::APP_NAME;

/// Shared crate/workspace version for logical session metadata.
pub use d2s_bevy::APP_VERSION;

/// Shared Gate 1 demonstration label (not a playable-build claim).
pub const GATE_LABEL: &str = d2s_bevy::GATE_LABEL;

/// Web schema version reserved for the future browser bootstrap contract.
pub const WEB_SCHEMA_VERSION: u32 = 0;

/// Gate 1 demonstration label: the shell renders but no playable game exists.
pub fn status() -> &'static str {
    "D2Rust web Gate 1 demonstration shell: no playable systems implemented yet"
}

#[cfg(target_arch = "wasm32")]
use wasm_bindgen::prelude::*;

/// Browser entrypoint invoked by the generated `d2s_web.js` glue during `init()`.
///
/// Installs a panic hook so Rust panics surface in the browser console, then
/// runs the shared `d2s-bevy` demonstration app. Only compiled for `wasm32`.
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen(start)]
pub fn start() {
    console_error_panic_hook::set_once();
    let _ = build_app().run();
}

#[cfg(test)]
mod tests {
    use super::*;

    const INDEX_HTML: &str = include_str!("../web/index.html");
    const SERVE_MJS: &str = include_str!("../../../web-host/serve.mjs");
    const WEB_HOST_README: &str = include_str!("../../../web-host/README.md");
    const ROOT_GITIGNORE: &str = include_str!("../../../.gitignore");

    #[test]
    fn demonstration_app_is_labeled_and_not_playable() {
        assert_eq!(APP_NAME, d2s_bevy::APP_NAME);
        assert_eq!(APP_NAME, "D2Rust");
        assert_eq!(APP_VERSION, d2s_bevy::APP_VERSION);
        assert_eq!(APP_VERSION, env!("CARGO_PKG_VERSION"));
        assert!(GATE_LABEL.contains("Gate 1"));
        assert_eq!(WEB_SCHEMA_VERSION, 0);
        let label = status();
        assert!(label.contains("Gate 1 demonstration"));
        assert!(label.contains("no playable systems"));
    }

    #[test]
    fn web_index_html_matches_canvas_and_bootstrap_contract() {
        let canvas_id = d2s_bevy::CANVAS_SELECTOR
            .strip_prefix('#')
            .expect("shared canvas selector must stay id-based for index.html");
        assert!(INDEX_HTML.contains(&format!("<canvas id=\"{canvas_id}\"")));
        assert!(INDEX_HTML.contains(&format!("<title>{}</title>", d2s_bevy::WINDOW_TITLE)));
        assert!(INDEX_HTML.contains("<script type=\"module\">"));
        // The generated bindgen glue is emitted with `--out-name d2s_web`.
        assert!(INDEX_HTML.contains("import init from \"./d2s_web.js\";"));
        assert!(INDEX_HTML.contains("await init()"));
        assert!(INDEX_HTML.contains("id=\"shell-status\""));
        assert!(INDEX_HTML.contains("Gate 1"));
        assert!(INDEX_HTML.contains("failed to start"));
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
        assert!(SERVE_MJS.contains("method !== 'GET' && method !== 'HEAD'"));
    }

    #[test]
    fn web_host_pack_mount_is_explicit_opt_in_only() {
        assert!(SERVE_MJS.contains("export const PACK_PREFIX = '/pack/';"));
        assert!(SERVE_MJS.contains("'--pack-root'"));
        assert!(SERVE_MJS.contains("pack root is not enabled"));
        assert!(SERVE_MJS.contains("export const PACK_MIME_TYPES"));
        assert!(SERVE_MJS.contains("'Cache-Control': 'no-store'"));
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
            "cargo fmt --all -- --check",
            "cargo test -p d2s-web --locked",
            "cargo test -p d2s-desktop --locked",
            "cargo build -p d2s-desktop --locked",
            "cargo build -p d2s-web --target wasm32-unknown-unknown --release --locked",
            "wasm-bindgen --target web --out-dir artifacts/web --out-name d2s_web target/wasm32-unknown-unknown/release/d2s_web.wasm",
            "cp apps/d2s-web/web/index.html artifacts/web/index.html",
            "node web-host/serve.mjs",
            "node --test web-host/serve.test.mjs",
            "node --test web-host/serve.pack.test.mjs",
            "--pack-root <dir>",
        ] {
            assert!(
                WEB_HOST_README.contains(command),
                "web-host/README.md is missing the documented command/contract: {command}"
            );
        }
    }
}
