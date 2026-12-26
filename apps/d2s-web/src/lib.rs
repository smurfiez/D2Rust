//! Gate 1 web entrypoint for D2Rust: the Bevy native+WASM demonstration shell
//! plus the bounded same-origin Classic asset browser bootstrap.
//!
//! The crate is a `cdylib` (browser entrypoint) and `rlib` (native tests and
//! future reuse). All app assembly, window configuration, renderer selection
//! and scene composition live in the shared `d2s-bevy` crate; this app only
//! owns the web entrypoint lifecycle, the bootstrap-page contract and the
//! browser Classic pack transport. It contains no game mechanics and no
//! playable systems yet.
//!
//! # Page routes
//!
//! - default page (no query string) or `?mode=demo`: explicit original Gate 1
//!   procedural demonstration shell;
//! - `?mode=classic`: bounded browser Classic asset bootstrap. It fetches
//!   exactly `/pack-provenance.json`, drives `ClassicBrowserPackPlan` from
//!   Rust-derived requests under `/pack/`, seals/prepares the validated
//!   `PreparedClassicScene`, and only then builds and starts the
//!   `ClassicScenePlugin` app;
//! - any other mode value, duplicate/ambiguous mode or extra query parameter is
//!   an explicit error, never a silent fallback. No query parameter can select
//!   a filesystem root, provenance path or base URL.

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

/// Exact same-origin URL prefix for Rust-derived raw pack asset paths.
pub const PACK_URL_PREFIX: &str = "/pack/";
/// Exact same-origin URL path of the bounded provenance document.
pub const PACK_PROVENANCE_URL_PATH: &str = "/pack-provenance.json";
/// Status label used for the Classic presentation probe; it is not gameplay.
pub const CLASSIC_STATUS_LABEL: &str = "Classic presentation probe (not gameplay)";
/// Per-request timeout for one bounded same-origin read.
pub const REQUEST_TIMEOUT_MS: u32 = 30_000;
/// Overall bootstrap deadline covering provenance, all pack reads and staging.
pub const OVERALL_BOOTSTRAP_TIMEOUT_MS: u32 = 120_000;
/// Bound on stream read iterations for one file (each chunk is also byte
/// budget-checked before cloning).
pub const MAX_STREAM_READS_PER_FILE: usize = 65_536;

/// Gate 1 demonstration label: the shell renders but no playable game exists.
pub fn status() -> &'static str {
    "D2Rust web Gate 1 demonstration shell: no playable systems implemented yet"
}

#[cfg(any(target_arch = "wasm32", test))]
mod protocol;

#[cfg(target_arch = "wasm32")]
mod browser;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{
        ClassicBootstrapError, ExpectedMime, ResponseContractError, check_content_type,
        checked_chunk_total, expected_mime_for_asset_path, pack_asset_url_path,
        parse_content_length, provenance_max_bytes, redact_hex_digests, sanitize_for_message,
        validate_response_contract,
    };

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
        assert!(CLASSIC_STATUS_LABEL.contains("Classic presentation probe"));
        assert!(CLASSIC_STATUS_LABEL.contains("not gameplay"));
        assert_eq!(PACK_URL_PREFIX, "/pack/");
        assert_eq!(PACK_PROVENANCE_URL_PATH, "/pack-provenance.json");
        assert_eq!(REQUEST_TIMEOUT_MS, 30_000);
        assert_eq!(OVERALL_BOOTSTRAP_TIMEOUT_MS, 120_000);
        const { assert!(MAX_STREAM_READS_PER_FILE >= 1024) };
    }

    #[test]
    fn default_memory_pack_limits_are_the_bounded_probe_defaults() {
        let limits = d2s_bevy::MemoryPackLimits::default();
        assert_eq!(limits.max_file_bytes, 4 * 1024 * 1024);
        assert_eq!(limits.max_total_bytes, 16 * 1024 * 1024);
        assert_eq!(provenance_max_bytes(), limits.max_file_bytes);
        assert_ne!(limits.max_file_bytes, 0);
        assert_ne!(limits.max_total_bytes, 0);
    }

    #[test]
    fn browser_bootstrap_protocol_rules_are_strict_and_typed() {
        // Exact raw relative path under /pack/, no percent/stem/fragment rewrite.
        assert_eq!(
            pack_asset_url_path("sprites/monsters/fallen1-NU.png").unwrap(),
            "/pack/sprites/monsters/fallen1-NU.png"
        );
        for bad in [
            "",
            "/gear.json",
            "gear.json/",
            "gear//sorceress.json",
            "gear/../sorceress.json",
            "gear/./sorceress.json",
            "gear%2f.json",
            "gear.json?x=1",
            "gear.json#frag",
            "gear\\sorceress.json",
        ] {
            match pack_asset_url_path(bad) {
                Err(ClassicBootstrapError::InvalidAssetUrlPath { .. }) => {}
                other => panic!("expected InvalidAssetUrlPath for {bad:?}, got {other:?}"),
            }
        }

        // Typed expected MIME from extension; unknown extension fails typed.
        assert_eq!(
            expected_mime_for_asset_path("gear.json").unwrap(),
            ExpectedMime::Json
        );
        assert_eq!(
            expected_mime_for_asset_path("tiles/blood-moor.PNG").unwrap(),
            ExpectedMime::Png
        );
        assert_eq!(
            expected_mime_for_asset_path("sprites/gear/sorceress/a.bin").unwrap(),
            ExpectedMime::OctetStream
        );
        for bad in ["gear.html", "gear.js", "gear", "gear.png.html", "gear.dat"] {
            match expected_mime_for_asset_path(bad) {
                Err(ClassicBootstrapError::UnknownAssetContentType { .. }) => {}
                other => panic!("expected UnknownAssetContentType for {bad:?}, got {other:?}"),
            }
        }

        // HTTP contract: 200 only, explicit 206 rejection, redirect and final
        // URL checks.
        assert_eq!(
            validate_response_contract(
                200,
                true,
                false,
                "http://127.0.0.1/pack/a",
                "http://127.0.0.1/pack/a"
            ),
            Ok(())
        );
        assert_eq!(
            validate_response_contract(
                206,
                true,
                false,
                "http://127.0.0.1/pack/a",
                "http://127.0.0.1/pack/a"
            ),
            Err(ResponseContractError::PartialContent)
        );
        assert_eq!(
            validate_response_contract(
                404,
                false,
                false,
                "http://127.0.0.1/pack/a",
                "http://127.0.0.1/pack/a"
            ),
            Err(ResponseContractError::NonOk(404))
        );
        assert_eq!(
            validate_response_contract(
                200,
                true,
                true,
                "http://127.0.0.1/pack/a",
                "http://127.0.0.1/pack/a"
            ),
            Err(ResponseContractError::Redirected)
        );
        assert_eq!(
            validate_response_contract(
                200,
                true,
                false,
                "http://127.0.0.1/pack/b",
                "http://127.0.0.1/pack/a"
            ),
            Err(ResponseContractError::FinalUrlMismatch)
        );

        // Strict content type policy (JSON charset exception only).
        assert!(check_content_type(ExpectedMime::Json, Some("application/json")).is_ok());
        assert!(
            check_content_type(ExpectedMime::Json, Some("application/json; charset=utf-8")).is_ok()
        );
        assert!(
            check_content_type(ExpectedMime::Json, Some("Application/JSON ; CHARSET=UTF-8"))
                .is_ok()
        );
        assert!(check_content_type(ExpectedMime::Json, Some("text/html")).is_err());
        assert!(check_content_type(ExpectedMime::Json, None).is_err());
        assert!(
            check_content_type(ExpectedMime::Json, Some("application/json, text/html")).is_err()
        );
        assert!(
            check_content_type(
                ExpectedMime::Json,
                Some("application/json; charset=utf-8; x=1")
            )
            .is_err()
        );
        assert!(check_content_type(ExpectedMime::Png, Some("image/png")).is_ok());
        assert!(check_content_type(ExpectedMime::Png, Some("text/html")).is_err());
        assert!(check_content_type(ExpectedMime::Png, Some("image/png; charset=utf-8")).is_err());
        assert!(
            check_content_type(ExpectedMime::OctetStream, Some("application/octet-stream")).is_ok()
        );
        assert!(check_content_type(ExpectedMime::OctetStream, Some("application/json")).is_err());

        // Content-Length parsing before allocation.
        assert_eq!(parse_content_length(None), Ok(None));
        assert_eq!(parse_content_length(Some("0")), Ok(Some(0)));
        assert_eq!(parse_content_length(Some(" 4096 ")), Ok(Some(4096)));
        assert_eq!(parse_content_length(Some("abc")), Err(()));
        assert_eq!(parse_content_length(Some("-1")), Err(()));
        assert_eq!(parse_content_length(Some("1, 1")), Err(()));
        assert_eq!(parse_content_length(Some("")), Err(()));
        assert_eq!(parse_content_length(Some("18446744073709551616")), Err(()));

        // u64 chunk budget check before any JS chunk clone/copy.
        assert_eq!(checked_chunk_total(0, 0, 4), Some(0));
        assert_eq!(checked_chunk_total(3, 1, 4), Some(4));
        assert_eq!(checked_chunk_total(4, 0, 4), Some(4));
        assert_eq!(checked_chunk_total(4, 1, 4), None);
        assert_eq!(checked_chunk_total(u64::MAX, 1, u64::MAX), None);
        assert_eq!(
            checked_chunk_total(u64::MAX - 1, 1, u64::MAX),
            Some(u64::MAX)
        );
        assert_eq!(checked_chunk_total(0, 16, 8), None);

        // End-to-end: the real ClassicBrowserPackPlan called with the protocol
        // rules (not simulated fetch) rejects HTML provenance typed, rejects a
        // wrong manifest hash typed, and derives the sorted request order.
        {
            use d2s_bevy::ClassicBrowserPackPlan;
            let html = b"<!doctype html><p>not provenance</p>\n";
            let empty_sha = "44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a";
            let make_provenance = |sha: &str| -> Vec<u8> {
                let manifests = ["gear.json", "monsters.json", "tiles.json", "timings.json"]
                    .iter()
                    .map(|path| format!(r#"{{"path": "{path}", "bytes": 2, "sha256": "{sha}"}}"#))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!(
                    r#"{{
                        "probe": "Matching player-owned CLASSIC-install bounded test fixture",
                        "build_pin": {{"build": "test-build"}},
                        "run_status": {{"exitCode": 0, "error": null}},
                        "checks": {{
                            "all_selected_manifests_present_and_valid_json": true,
                            "all_selected_pinned_manifest_names_match": true
                        }},
                        "parts": [{{
                            "part": "Bounded probe",
                            "manifests": [{manifests}],
                            "media": [{{"path": "gear", "files": 1}}]
                        }}]
                    }}"#
                )
                .into_bytes()
            };
            let provenance = make_provenance(empty_sha);
            let mut plan = ClassicBrowserPackPlan::from_provenance_bytes(&provenance)
                .expect("fixture provenance initializes plan");
            assert_eq!(
                plan.pending_requests()
                    .unwrap()
                    .iter()
                    .map(|request| request.path.as_str())
                    .collect::<Vec<_>>(),
                vec!["gear.json", "monsters.json", "tiles.json", "timings.json"]
            );
            // HTML bytes for a hashed manifest fail typed at stage_file.
            let first = plan.pending_requests().unwrap();
            let wrong_hash_err = plan.stage_file(&first[0].path, html).unwrap_err();
            let wrong_hash_text = wrong_hash_err.to_string();
            assert!(wrong_hash_text.contains("gear.json"));
            assert!(wrong_hash_text.to_lowercase().contains("hash"));
            assert!(!wrong_hash_text.contains("/Users/"));
            assert_eq!(plan.staged_total_bytes(), 0);
            // Raw HTML provenance never initializes the plan.
            let html_text = match ClassicBrowserPackPlan::from_provenance_bytes(html) {
                Err(error) => error.to_string(),
                Ok(_) => panic!("HTML provenance must not initialize a plan"),
            };
            assert!(html_text.contains("unverified") || html_text.contains("provenance"));
            assert!(!html_text.contains("<!doctype"));
            assert!(!html_text.contains("/Users/"));
            // Mismatched required-byte fixture: JSON provenance with wrong
            // sha256 for every manifest still initializes, then typed
            // mismatch on the first staged file.
            let zeroed = make_provenance(&"0".repeat(64));
            let mut zero_plan = ClassicBrowserPackPlan::from_provenance_bytes(&zeroed).unwrap();
            let first = zero_plan.pending_requests().unwrap();
            let hash_text = zero_plan
                .stage_file(&first[0].path, b"{}")
                .unwrap_err()
                .to_string();
            assert!(hash_text.contains("gear.json"));
            assert!(hash_text.to_lowercase().contains("hash"));
            assert_eq!(zero_plan.staged_total_bytes(), 0);
            assert!(!zero_plan.is_sealed());
        }

        // Displayed scene failures redact long hex digests (provenance metadata)
        // while keeping the typed meaning and relative path.
        assert_eq!(
            redact_hex_digests(
                "source hash mismatch for gear.json: expected efa4981362548191726d26cf79f8561510c55d284b2528c6f47bad7edb553ead, got 44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a"
            ),
            "source hash mismatch for gear.json: expected <digest>, got <digest>"
        );
        assert_eq!(
            redact_hex_digests("short abc123 and gear.json"),
            "short abc123 and gear.json"
        );

        let sanitized = sanitize_for_message("text/html\r\n\u{1}\u{7f}abc", 64);
        assert_eq!(sanitized, "text/html????abc");
        let long = "a".repeat(200);
        let shortened = sanitize_for_message(&long, 64);
        assert!(shortened.ends_with("..."));
        assert!(shortened.len() <= 67);
        assert_eq!(sanitize_for_message("", 64), "<empty>");

        let err = ClassicBootstrapError::HttpStatus {
            path: "/pack/gear.json".to_string(),
            status: 404,
        };
        let text = err.to_string();
        assert!(text.contains("/pack/gear.json"));
        assert!(text.contains("404"));
        assert!(!text.contains("/Users/"));
        assert!(!text.contains("/tmp/"));

        let err = ClassicBootstrapError::ContentType {
            path: "/pack/gear.json".to_string(),
            expected: "application/json",
            actual: sanitize_for_message("<html><body>nope", 64),
        };
        let text = err.to_string();
        assert!(text.contains("application/json"));
        assert!(text.contains("<html><body>nope"));
        assert!(!text.contains("innerHTML"));

        // Displayed Classic scene failures are digest-redacted, sanitized and
        // bounded, so a server-supplied provenance path value cannot flood the
        // status element.
        let oversized_scene =
            ClassicBootstrapError::Scene(d2s_bevy::ClassicSceneError::InvalidPreparedScene {
                reason: format!("{} {}", "a".repeat(4096), "b\u{1}".repeat(64)),
            })
            .to_string();
        assert!(oversized_scene.len() <= 46 + 512 + 3);
        assert!(oversized_scene.contains("classic scene failure:"));
        assert!(!oversized_scene.contains('\u{1}'));

        let err = ClassicBootstrapError::LimitExceeded {
            path: "/pack/gear.json".to_string(),
            limit: 4,
            actual: 5,
        };
        assert!(err.to_string().contains("4"));
        assert!(err.to_string().contains("5"));
    }

    #[test]
    fn web_index_html_matches_canvas_and_bootstrap_contract() {
        let canvas_id = d2s_bevy::CANVAS_SELECTOR
            .strip_prefix('#')
            .expect("shared canvas selector must stay id-based for index.html");
        assert!(INDEX_HTML.contains(&format!("<canvas id=\"{canvas_id}\"")));
        assert!(INDEX_HTML.contains(&format!("<title>{}</title>", d2s_bevy::WINDOW_TITLE)));
        assert!(INDEX_HTML.contains("<script type=\"module\">"));
        // The generated bindgen glue is emitted with `--out-name d2s_web`; it is
        // imported dynamically inside the guarded bootstrap so load/parse/link
        // failures surface in #shell-status, init returns the wasm exports and
        // the module does not auto-run the demo.
        assert!(!INDEX_HTML.contains("import init from"));
        assert!(INDEX_HTML.contains("const glue = await import(\"./d2s_web.js\");"));
        assert!(INDEX_HTML.contains("let wasm;"));
        assert!(INDEX_HTML.contains("wasm = await glue.default();"));
        assert!(INDEX_HTML.contains("wasm.demo();"));
        assert!(INDEX_HTML.contains("await wasm.runClassic();"));
        let import_at = INDEX_HTML
            .find("await import(\"./d2s_web.js\")")
            .expect("guarded glue import");
        let try_at = INDEX_HTML[..import_at]
            .rfind("try {")
            .expect("glue import inside try");
        assert!(try_at < import_at);
        assert!(INDEX_HTML.contains("id=\"shell-status\""));
        assert!(INDEX_HTML.contains("role=\"status\""));
        assert!(INDEX_HTML.contains("<link rel=\"icon\" href=\"data:,\" />"));
        assert!(INDEX_HTML.contains("Classic presentation probe (not gameplay)"));
        assert!(INDEX_HTML.contains("new URLSearchParams(window.location.search)"));
        assert!(INDEX_HTML.contains("params.get(\"mode\")"));
        assert!(INDEX_HTML.contains("params.getAll(\"mode\")"));
        assert!(INDEX_HTML.contains("\"classic\""));
        assert!(INDEX_HTML.contains("Unknown or ambiguous page mode"));
        assert!(INDEX_HTML.contains("textContent"));
        assert!(!INDEX_HTML.contains("innerHTML"));
        assert!(INDEX_HTML.contains("failed to start"));
        assert!(INDEX_HTML.contains("Gate 1"));
        // Status is only hidden after the awaited classic bootstrap resolves,
        // never merely when init() resolves or fetch completes.
        let classic_await = INDEX_HTML
            .find("await wasm.runClassic();")
            .expect("classic bootstrap await");
        let hide_after_classic = INDEX_HTML[classic_await..]
            .find("status.hidden = true")
            .expect("classic status hide after await");
        assert!(hide_after_classic > 0);
        assert!(!INDEX_HTML.contains("<p id=\"shell-status\" role=\"status\" hidden"));
        // No transport path or pack root can be supplied through the page URL.
        for forbidden_param in [
            "get(\"pack\"",
            "get(\"provenance\"",
            "get(\"root\"",
            "get(\"base\"",
            "get(\"url\"",
        ] {
            assert!(
                !INDEX_HTML.contains(forbidden_param),
                "index.html must not read a transport override parameter: {forbidden_param}"
            );
        }
    }

    #[test]
    fn web_index_html_has_no_external_resources() {
        for forbidden in [
            "http://",
            "https://",
            "//cdn",
            "<script src",
            "@import",
            "url(",
            "rel=\"stylesheet\"",
        ] {
            assert!(
                !INDEX_HTML.contains(forbidden),
                "index.html must stay self-contained; found: {forbidden}"
            );
        }
        // Only the inline data-URI favicon link is allowed; it suppresses an
        // automatic /favicon.ico request without fetching any external byte.
        let links: Vec<&str> = INDEX_HTML
            .lines()
            .filter(|line| line.contains("<link"))
            .map(str::trim)
            .collect();
        assert_eq!(links, vec!["<link rel=\"icon\" href=\"data:,\" />"]);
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
