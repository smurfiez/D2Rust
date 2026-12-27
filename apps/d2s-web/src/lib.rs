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
/// Status label used for the bounded Normal browser runtime; it is an
/// explicit bounded prototype, not a full Act I or complete HUD claim.
pub const NORMAL_STATUS_LABEL: &str = "Normal bounded staged browser runtime (not full Act I)";
/// Per-request timeout for one bounded same-origin read.
pub const REQUEST_TIMEOUT_MS: u32 = 30_000;
/// Overall bootstrap deadline covering provenance, all pack reads and staging.
pub const OVERALL_BOOTSTRAP_TIMEOUT_MS: u32 = 120_000;
/// Bounded readiness deadline for the Bevy renderer + Classic scene `Startup`
/// (measured after the validated scene has been prepared and the app started).
pub const READINESS_TIMEOUT_MS: u32 = 30_000;
/// Bound on stream read iterations for one file (each chunk is also byte
/// budget-checked before cloning).
pub const MAX_STREAM_READS_PER_FILE: usize = 65_536;

/// Gate 1 demonstration label: the shell renders but no playable game exists.
pub fn status() -> &'static str {
    "D2Rust web Gate 1 demonstration shell: no playable systems implemented yet"
}

/// Outward-facing sanitized label for a Classic scene failure.
///
/// Every browser reachable `ClassicSceneError` display, promise rejection and
/// status update routes through this export. It preserves the typed error
/// text and only explicitly allowlisted MIME media values, and redacts
/// path/URI-shaped untrusted tokens first (quoted or unquoted absolute and
/// relative asset paths, Windows drive/UNC and `file:`/network URIs, including
/// paths containing spaces) and then long hex digests, replaces control
/// characters and bounds the length so raw provenance values can never be
/// echoed to the page.
pub fn scene_error(error: &d2s_bevy::ClassicSceneError) -> String {
    protocol::scene_error_display(error)
}

// Host-independent transport and diagnostic sanitization rules. Compiled on
// every target so the outward `scene_error` label is available natively too.
#[cfg_attr(not(any(target_arch = "wasm32", test)), allow(dead_code))]
mod protocol;

#[cfg(target_arch = "wasm32")]
mod browser;
#[cfg(target_arch = "wasm32")]
mod browser_normal;
#[cfg_attr(not(any(target_arch = "wasm32", test)), allow(dead_code))]
mod normal_app;
#[cfg_attr(not(any(target_arch = "wasm32", test)), allow(dead_code))]
mod normal_runtime;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{
        ClassicBootstrapError, ExpectedMime, ResponseContractError, browser_diagnostic,
        browser_diagnostic_with_limit, check_content_type, checked_chunk_total,
        expected_mime_for_asset_path, pack_asset_url_path, parse_content_length,
        provenance_max_bytes, redact_hex_digests, sanitize_for_message, scene_error_display,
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
        assert!(NORMAL_STATUS_LABEL.contains("Normal"));
        assert!(NORMAL_STATUS_LABEL.contains("not full Act I"));
        assert_eq!(REQUEST_TIMEOUT_MS, 30_000);
        assert_eq!(OVERALL_BOOTSTRAP_TIMEOUT_MS, 120_000);
        const { assert!(MAX_STREAM_READS_PER_FILE >= 1024) };
        assert_eq!(READINESS_TIMEOUT_MS, 30_000);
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

            // Mutated provenance: real hashes/bytes except the first manifest
            // path points at a private absolute source path. The browser-visible
            // status must preserve the typed relative-path failure while the
            // absolute path and filename are redacted.
            let mutated_path = String::from_utf8(provenance.clone()).unwrap().replacen(
                r#""path": "gear.json""#,
                r#""path": "/Users/smurf/games/d2-survivors-web/CONTROLLED-SOURCE-PATH.json""#,
                1,
            );
            assert!(mutated_path.contains("CONTROLLED-SOURCE-PATH.json"));
            let path_error =
                match ClassicBrowserPackPlan::from_provenance_bytes(mutated_path.as_bytes()) {
                    Err(error) => error,
                    Ok(_) => panic!("mutated absolute manifest path must fail plan construction"),
                };
            assert!(matches!(path_error, d2s_bevy::ClassicSceneError::Asset(_)));
            let scene_mapped = scene_error(&path_error);
            assert_eq!(scene_mapped, scene_error_display(&path_error));
            assert!(scene_mapped.contains("classic asset failure:"));
            assert!(scene_mapped.contains("classic pack is unverified"));
            assert!(
                scene_mapped.contains("provenance manifest path \"<redacted-path>\" is invalid")
            );
            assert!(scene_mapped.contains("asset path must be relative, not absolute"));
            assert!(scene_mapped.len() <= 512 + 3);
            let status = format!(
                "{CLASSIC_STATUS_LABEL} failed: {}",
                ClassicBootstrapError::Scene(path_error)
            );
            for forbidden in [
                "/Users",
                "smurf",
                "d2-survivors-web",
                "CONTROLLED-SOURCE-PATH",
                "secret.json",
            ] {
                assert!(
                    !status.contains(forbidden),
                    "browser status leaked {forbidden:?}: {status}"
                );
            }
            assert!(status.starts_with(
                "Classic presentation probe (not gameplay) failed: classic scene failure: classic asset failure:"
            ));
            assert!(status.contains("asset path must be relative, not absolute"));

            // The same mutated path embedded in another classic-asset wrapper
            // is redacted no matter which prefix introduced the quote.
            let generic = browser_diagnostic(
                "provenance media root \"/private/var/folders/ab/secret media root.json\" is invalid: asset path must use '/' separators, not backslash",
            );
            assert_eq!(
                generic,
                "provenance media root \"<redacted-path>\" is invalid: asset path must use '/' separators, not backslash"
            );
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
        assert!(text.contains("GET pack/gear.json returned HTTP 404, expected HTTP 200"));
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

        // Displayed Classic scene failures are path-redacted, digest-redacted,
        // sanitized and bounded, so a server-supplied provenance path value
        // cannot flood or leak into the status element.
        let oversized_scene =
            ClassicBootstrapError::Scene(d2s_bevy::ClassicSceneError::InvalidPreparedScene {
                reason: format!("{} {}", "a".repeat(4096), "b\u{1}".repeat(64)),
            })
            .to_string();
        assert!(oversized_scene.len() <= 23 + 512 + 3);
        assert!(oversized_scene.contains("classic scene failure:"));
        assert!(!oversized_scene.contains('\u{1}'));

        // Exact escalated payloads: relative two-segment paths and quoted
        // forms are redacted, not just absolute paths.
        assert_eq!(
            browser_diagnostic(
                "provenance source install \"d2-survivors-web/CONTROLLED-SOURCE-PATH.json\" and account \"Users/smurf\""
            ),
            "provenance source install \"<redacted-path>\" and account \"<redacted-path>\""
        );
        assert_eq!(browser_diagnostic("\"Users/smurf\""), "\"<redacted-path>\"");
        assert_eq!(browser_diagnostic("Users/smurf"), "<redacted-path>");
        assert_eq!(
            browser_diagnostic("d2-survivors-web/CONTROLLED-SOURCE-PATH.json"),
            "<redacted-path>"
        );
        assert_eq!(
            scene_error(&d2s_bevy::ClassicSceneError::UnsupportedAsset {
                subject: "probe".to_string(),
                reason: "d2-survivors-web/CONTROLLED-SOURCE-PATH.json".to_string(),
            }),
            "classic asset probe is unsupported: <redacted-path>"
        );
        assert_eq!(
            scene_error(&d2s_bevy::ClassicSceneError::UnsupportedAsset {
                subject: "probe".to_string(),
                reason: "account \"Users/smurf\"".to_string(),
            }),
            "classic asset probe is unsupported: account \"<redacted-path>\""
        );
        // Path-shaped untrusted tokens are redacted whole (including quoted
        // paths with spaces and relative asset paths), for any absolute
        // prefix — never only /Users — while typed MIME/HTTP/separator text
        // survives intact.
        assert_eq!(
            browser_diagnostic(
                "provenance manifest path \"/Users/smurf/games/d2-survivors-web/CONTROLLED-SOURCE-PATH.json\" is invalid: asset path must be relative, not absolute"
            ),
            "provenance manifest path \"<redacted-path>\" is invalid: asset path must be relative, not absolute"
        );
        assert_eq!(
            browser_diagnostic("provenance manifest path \"/etc/passwd\" is invalid"),
            "provenance manifest path \"<redacted-path>\" is invalid"
        );
        assert_eq!(
            browser_diagnostic("open \"/home/other/My Documents/secret.json\" failed"),
            "open \"<redacted-path>\" failed"
        );
        assert_eq!(
            browser_diagnostic("open '/var/private/secret file.json' failed"),
            "open '<redacted-path>' failed"
        );
        assert_eq!(
            browser_diagnostic("windows \"C:\\Users\\smurf\\secret.json\" rejected"),
            "windows \"<redacted-path>\" rejected"
        );
        assert_eq!(
            browser_diagnostic("windows \"D:/Projects/private/secret.json\" rejected"),
            "windows \"<redacted-path>\" rejected"
        );
        assert_eq!(
            browser_diagnostic("unc \"\\\\server\\share\\x.json\" rejected"),
            "unc \"<redacted-path>\" rejected"
        );
        assert_eq!(
            browser_diagnostic("uri \"file:///Users/smurf/secret.json\" rejected"),
            "uri \"<redacted-path>\" rejected"
        );
        assert_eq!(
            browser_diagnostic(
                "unquoted /Users/smurf/secret.json and C:\\Users\\x and file:///etc/x"
            ),
            "unquoted <redacted-path> and <redacted-path> and <redacted-path>"
        );
        assert_eq!(
            browser_diagnostic("key=/home/other/secret.txt: tail"),
            "key=<redacted-path>: tail"
        );
        assert_eq!(
            browser_diagnostic("relative ../secret and ./hidden and sprites/monsters/fallen1.json"),
            "relative <redacted-path> and <redacted-path> and <redacted-path>"
        );
        // Unterminated quoted path: nothing of the path is echoed.
        let unterminated = browser_diagnostic("open \"/Users/smurf/secret");
        assert_eq!(unterminated, "open \"<redacted-path>");
        assert!(!unterminated.contains("smurf"));
        // Non-ASCII inside and around a path never panics and is redacted.
        let unicode = browser_diagnostic("path \"/Users/日本語/ファイル.json\" café ok");
        assert_eq!(unicode, "path \"<redacted-path>\" caf? ok");
        assert!(!unicode.contains("日本語"));
        // Huge quoted path is truncated at the shared 8192-scalar input
        // window (before the closing quote), then redacted to the bounded
        // marker with an explicit truncation marker and no payload echo.
        let huge = format!("\"/Users/{}\"", "a".repeat(10_000));
        let huge_bounded = browser_diagnostic(&huge);
        assert_eq!(huge_bounded, "\"<redacted-path>...");
        assert!(huge_bounded.len() < 32);

        // MIME types, HTTP phrases and the '/' separator note are preserved;
        // relative asset paths are redacted like any other path.
        for preserved in [
            "content type application/json",
            "expected application/json",
            "expected HTTP 200",
            "asset path must use '/' separators, not backslash",
            "text/html; charset=utf-8",
            "application/octet-stream",
            "source hash mismatch for gear.json",
        ] {
            assert_eq!(
                browser_diagnostic(preserved),
                preserved,
                "safe typed text must be preserved: {preserved:?}"
            );
        }
        // Relative asset paths are not exempted in arbitrary diagnostics.
        assert_eq!(
            browser_diagnostic("sprites/monsters/fallen1.json mode NU"),
            "<redacted-path> mode NU"
        );
        assert_eq!(
            browser_diagnostic("tiles/blood-moor.png"),
            "<redacted-path>"
        );
        assert_eq!(
            browser_diagnostic_with_limit("text/html; charset=utf-8", 64),
            "text/html; charset=utf-8"
        );
        // Transport URL paths are Rust-derived (`/pack/...`) and stay in the
        // transport error variants, never passed through the scene sanitizer.
        assert_eq!(
            ClassicBootstrapError::HttpStatus {
                path: "/pack/gear.json".to_string(),
                status: 404,
            }
            .to_string(),
            "GET pack/gear.json returned HTTP 404, expected HTTP 200"
        );
        // Absolute URL-looking tokens are redacted by the generic scanner.
        assert_eq!(
            browser_diagnostic("redirected to https://example.invalid/private/x"),
            "redirected to <redacted-path>"
        );
        // A path embedded after an arbitrary delimiter/prefix is redacted from
        // the delimiter onward while the typed prefix survives.
        assert_eq!(
            browser_diagnostic("CONTROLLED-STUB-FAILURE::/Users/smurf/games/d2-survivors-web/XXXX"),
            "CONTROLLED-STUB-FAILURE::<redacted-path>"
        );
        // Unquoted path tokens stop at whitespace; the absolute part is still
        // redacted (quoted paths with spaces are redacted whole above).
        assert_eq!(
            browser_diagnostic("prefix:/home/other/secret key/file.json tail"),
            "prefix:<redacted-path> <redacted-path> tail"
        );
        assert_eq!(
            browser_diagnostic("x=(/var/private/secret.json)"),
            "x=<redacted-path>)"
        );
        // The sanitizer is context-free: any slash-leading token is untrusted
        // path-shaped text (including /pack/... lookalikes), so no exemption
        // trusts attacker-controlled paths. Rust transport errors format their
        // trusted path fields relative to the transport without a leading '/'.
        assert_eq!(
            browser_diagnostic("GET /pack/gear.json"),
            "GET <redacted-path>"
        );
        assert_eq!(
            browser_diagnostic(
                "classic asset probe is unsupported: manifest path \"/pack/Users/smurf/games/d2-survivors-web/CONTROLLED-SOURCE-PATH.json\" rejected"
            ),
            "classic asset probe is unsupported: manifest path \"<redacted-path>\" rejected"
        );
        assert_eq!(
            browser_diagnostic("GET pack/gear.json returned HTTP 404, expected HTTP 200"),
            "GET <redacted-path> returned HTTP 404, expected HTTP 200"
        );
        assert_eq!(
            browser_diagnostic("GET pack-provenance.json returned HTTP 404"),
            "GET pack-provenance.json returned HTTP 404"
        );
        // Quoted content containing an embedded path after an arbitrary prefix
        // or a key=path pair is redacted inside the quotes.
        assert_eq!(
            browser_diagnostic(
                "CONTROLLED-STUB-FAILURE::\"/Users/smurf/games/d2-survivors-web/CONTROLLED-SOURCE-PATH.json\""
            ),
            "CONTROLLED-STUB-FAILURE::\"<redacted-path>\""
        );
        assert_eq!(
            browser_diagnostic("\"key=/home/other/secret.json\""),
            "\"key=<redacted-path>\""
        );
        assert_eq!(
            browser_diagnostic("\"prefix:/var/private/secret\""),
            "\"prefix:<redacted-path>\""
        );
        assert_eq!(
            browser_diagnostic("\"/(private)/file.json\""),
            "\"<redacted-path>\""
        );
        // Arbitrary delimiter characters before a slash and alphanumeric
        // prefixes are all treated as path-shaped.
        for (input, expected) in [
            (
                "CONTROLLED?/Users/smurf/secret",
                "CONTROLLED?<redacted-path>",
            ),
            (
                "CONTROLLED#/Users/smurf/secret",
                "CONTROLLED#<redacted-path>",
            ),
            (
                "CONTROLLED`/Users/smurf/secret`",
                "CONTROLLED`<redacted-path>",
            ),
            (
                "CONTROLLED~/Users/smurf/secret",
                "CONTROLLED~<redacted-path>",
            ),
            (
                "CONTROLLED}/Users/smurf/secret",
                "CONTROLLED}<redacted-path>",
            ),
            (
                "\"prefix?/Users/smurf/secret\"",
                "\"prefix?<redacted-path>\"",
            ),
            ("x1/Users/smurf/secret", "<redacted-path>"),
            ("x1/Users/smurf/secret.json", "<redacted-path>"),
            ("\"unterminated safe text", "\"unterminated safe text"),
        ] {
            assert_eq!(
                browser_diagnostic(input),
                expected,
                "unexpected delimiter redaction for {input:?}"
            );
        }
        assert_eq!(
            browser_diagnostic("\"prefix:/Users/smurf/games/d2-survivors-web/secret.json\""),
            "\"prefix:<redacted-path>\""
        );
        assert_eq!(
            browser_diagnostic("\"key=/Users/smurf/games/d2-survivors-web/secret.json\""),
            "\"key=<redacted-path>\""
        );
        assert_eq!(
            browser_diagnostic("\"FILE:/Users/smurf/games/d2-survivors-web/secret\""),
            "\"<redacted-path>\""
        );
        // Arbitrary non-alphanumeric delimiters (reachable via untrusted
        // manifest keys such as `foo|/Users/...`) introduce a path.
        assert_eq!(
            browser_diagnostic(
                "gear metadata field foo|/Users/smurf/games/d2-survivors-web/secret is invalid"
            ),
            "gear metadata field foo|<redacted-path> is invalid"
        );
        assert_eq!(
            browser_diagnostic("\"gear key foo|/Users/smurf/games/d2-survivors-web/secret\""),
            "\"<redacted-path>\""
        );
        for (input, expected) in [
            ("x>/Users/smurf/secret", "x><redacted-path>"),
            ("x@/Users/smurf/secret", "x@<redacted-path>"),
            ("x-/Users/smurf/secret", "x-<redacted-path>"),
            ("x)/Users/smurf/secret", "x)<redacted-path>"),
            ("x1/Users/smurf/secret", "<redacted-path>"),
            ("x1/Users/smurf/secret.json", "<redacted-path>"),
            ("a\u{1}b", "a?b"),
            ("caf\u{e9}", "caf?"),
            ("\u{202e}abc", "?abc"),
            ("FILE:/Users/smurf/secret", "<redacted-path>"),
        ] {
            assert_eq!(
                browser_diagnostic(input),
                expected,
                "unexpected redaction for {input:?}"
            );
        }
        // MIME-shaped tokens are only preserved for the real media types the
        // bootstrap uses; arbitrary token/token shapes are redacted.
        for (input, expected) in [
            (
                "gear metadata field gear.json.anims.CONTROLLED/SECRET is invalid: bad key",
                "gear metadata field <redacted-path> is invalid: bad key",
            ),
            (
                "gear metadata field gear.json.anims.x1/Users is invalid: bad key",
                "gear metadata field <redacted-path> is invalid: bad key",
            ),
            (
                "\"gear.json.anims.CONTROLLED/SECRET\"",
                "\"<redacted-path>\"",
            ),
            (
                "content type application/json",
                "content type application/json",
            ),
            ("text/html; charset=utf-8", "text/html; charset=utf-8"),
            ("image/png", "image/png"),
            ("application/octet-stream", "application/octet-stream"),
            // Safe keyed MIME values are preserved; relative asset paths are
            // redacted like any other path-shaped token.
            ("CONTENT=application/json", "CONTENT=application/json"),
            ("path=sprites/monsters/fallen1.json", "path=<redacted-path>"),
            ("key=/home/other/secret.json", "key=<redacted-path>"),
        ] {
            assert_eq!(
                browser_diagnostic(input),
                expected,
                "unexpected MIME-shaped handling for {input:?}"
            );
        }
        // Huge quoted path: both implementations apply the same 8192-scalar
        // head/tail input window, redact the path prefix and add an explicit
        // truncation marker (no safe whitespace-aligned tail exists).
        let huge_quoted = format!("\"/Users/{}\"", "a".repeat(10000));
        assert_eq!(browser_diagnostic(&huge_quoted), "\"<redacted-path>...");
        let long_plain = "z".repeat(10000);
        let bounded_long = browser_diagnostic(&long_plain);
        assert_eq!(bounded_long.chars().count(), 414);
        assert!(bounded_long.ends_with("..."));
        // Over-window diagnostics with whitespace-aligned tail keep bounded
        // terminal failure info; a path split at the cut boundary never leaks.
        let with_tail = browser_diagnostic(&format!("{} final failure detail", "z".repeat(9000)));
        assert!(with_tail.contains(" ... "));
        assert!(with_tail.ends_with("final failure detail"));
        assert!(with_tail.chars().count() <= 512);
        let split = browser_diagnostic(&format!(
            "{} /Users/smurf/secret.json is invalid",
            "x".repeat(8190)
        ));
        assert!(!split.contains("smurf"));
        assert!(!split.contains("/Users"));
        // Tail cut mid-quoted-path: the retained tail must not expose quoted
        // path content or filenames whose slash-bearing prefix was cut away.
        {
            let secret = "CONTROLLED-SOURCE-PATH.json";
            let base = format!("smurf/private \"{secret}\"");
            let pad = 256usize.saturating_sub(base.chars().count());
            let tail = format!("{base}{}", "a".repeat(pad));
            let input = format!("{}\"/Users/{tail}", "x".repeat(9000));
            let bounded = browser_diagnostic(&input);
            assert!(
                !bounded.contains("CONTROLLED-SOURCE-PATH"),
                "leaked secret: {bounded}"
            );
            assert!(!bounded.contains("smurf"), "leaked user: {bounded}");
            assert!(!bounded.contains("private"), "leaked path part: {bounded}");
            assert!(bounded.ends_with("..."), "over-window marker: {bounded}");
            assert!(bounded.chars().count() <= 512);
        }
        // Long quoted path below the window keeps terminal detail in both
        // implementations (quoted scan spans the full bounded input).
        {
            let input = format!("\"/Users/{}\" terminal detail", "z".repeat(5000));
            let bounded = browser_diagnostic(&input);
            assert_eq!(bounded, "\"<redacted-path>\" terminal detail");
        }
        // Appending a delimiter+slash to a relative path must not preserve the
        // path-like prefix before the delimiter.
        for (input, expected) in [
            (
                "provenance manifest path \"d2-survivors-web/CONTROLLED-SOURCE-PATH.json?/x\" is invalid: fragment",
                "provenance manifest path \"<redacted-path>\" is invalid: fragment",
            ),
            (
                "gear metadata field gear.json.anims.CONTROLLED/SECRET?/x is invalid: bad key",
                "gear metadata field <redacted-path> is invalid: bad key",
            ),
            ("gear.json.anims.x1/Users?/x", "<redacted-path>"),
            ("\"Users/smurf?/x\"", "\"<redacted-path>\""),
            ("\"Users/smurf#/x\"", "\"<redacted-path>\""),
            ("\"Users/smurf//x\"", "\"<redacted-path>\""),
            (
                "provenance manifest path \"d2-survivors-web/CONTROLLED-SOURCE-PATH.json#/x\" is invalid",
                "provenance manifest path \"<redacted-path>\" is invalid",
            ),
            (
                "provenance manifest path \"d2-survivors-web/CONTROLLED-SOURCE-PATH.json//x\" is invalid",
                "provenance manifest path \"<redacted-path>\" is invalid",
            ),
        ] {
            assert_eq!(
                browser_diagnostic(input),
                expected,
                "unexpected delimiter-suffix redaction for {input:?}"
            );
        }
        // Over-window tail whose internal whitespace is inside a quoted path
        // must not echo the quoted-path suffix.
        for tail in [
            "\"Users/smurf/secret file.json\"".to_string(),
            "\"d2-survivors-web/CONTROLLED SOURCE PATH.json\"".to_string(),
            format!("\"{} MKRLEAK secret.json\"", "a".repeat(240)),
        ] {
            let input = format!("{}{tail}", "x".repeat(10000));
            let bounded = browser_diagnostic(&input);
            for forbidden in ["secret", "file.json", "SOURCE", "MKRLEAK", "smurf", "Users"] {
                assert!(
                    !bounded.contains(forbidden),
                    "over-window tail leaked {forbidden:?}: {bounded}"
                );
            }
            assert!(bounded.ends_with("..."));
        }
        // Quoted content inside the 8192 window uses a full-window scan in
        // both implementations (no 4096 cap).
        assert_eq!(
            browser_diagnostic(&format!("\"/Users/{}\" tail", "q".repeat(4200))),
            "\"<redacted-path>\" tail"
        );
        // Unicode whitespace inside quoted slash content matches in both.
        assert_eq!(browser_diagnostic("\"a\u{a0}b/c\""), "\"<redacted-path>\"");
        assert_eq!(
            browser_diagnostic("\"secret\u{2028}dir/file\""),
            "\"<redacted-path>\""
        );
        // U+FEFF is whitespace in JS \s but not in Rust; U+0085 is the
        // reverse. Both implementations must tokenize identically.
        assert_eq!(
            browser_diagnostic("\"CONTROLLED-SOURCE-PATH\u{feff}dir/file.json\""),
            "\"<redacted-path>\""
        );
        assert_eq!(
            browser_diagnostic("\"CONTROLLED-SOURCE-PATH\u{85}dir/file.json\""),
            "\"<redacted-path>\""
        );
        // Over-window UNTERMINATED quoted path: the opening quote and path
        // prefix are in the head, so no tail may be retained and the filename
        // must not leak.
        {
            let input = format!(
                "{}\"\"/Users/smurf/private CONTROLLED-UNTERMINATED-TAIL.json",
                "x".repeat(9000)
            );
            let bounded = browser_diagnostic(&input);
            assert!(
                !bounded.contains("CONTROLLED-UNTERMINATED-TAIL"),
                "leaked: {bounded}"
            );
            assert!(!bounded.contains("smurf"), "leaked: {bounded}");
            assert!(bounded.ends_with("..."), "marker: {bounded}");
        }
        // Over-window input with balanced quotes in the head also drops the
        // tail conservatively.
        {
            let input = format!("\"key\" {} final failure detail", "z".repeat(9000));
            let bounded = browser_diagnostic(&input);
            assert!(bounded.ends_with("..."), "marker: {bounded}");
            assert!(!bounded.contains("final failure detail"));
        }
        // Over-window quote/path context inside the DROPPED MIDDLE (neither in
        // the head nor in the retained tail ring) must also drop the tail.
        for middle in [
            "\"/Users/smurf/private".to_string(),
            "C:\\Users\\smurf\\private".to_string(),
        ] {
            let input = format!(
                "{}{}{} CONTROLLED-TAIL.json",
                "x".repeat(7936),
                middle,
                "B".repeat(234)
            );
            let bounded = browser_diagnostic(&input);
            assert!(!bounded.contains("CONTROLLED-TAIL"), "leaked: {bounded}");
            assert!(!bounded.contains("smurf"), "leaked: {bounded}");
            assert!(bounded.ends_with("..."), "marker: {bounded}");
            assert!(bounded.chars().count() <= 512);
        }
        // Over-window path context that STARTS in the head and continues
        // through the evicted middle (so the head holds only path characters,
        // not a quote, and the tail ring holds only the filename) must also
        // drop the tail.
        for prefix in [
            "/Users/smurf/private",
            "C:\\Users\\smurf\\private",
            // Slash-less drive/URI-scheme prefixes are path-shaped in the
            // token redactor, so they must also mark head context in the
            // windowed tail check.
            "C:Users.smurf.private",
            "file:Users.smurf.private",
        ] {
            for offset in [7920usize, 7926, 7936] {
                let input = format!(
                    "{}{}{} CONTROLLED-TAIL.json",
                    "x".repeat(offset),
                    prefix,
                    "B".repeat(234)
                );
                let bounded = browser_diagnostic(&input);
                assert!(
                    !bounded.contains("CONTROLLED-TAIL"),
                    "head-path leak at offset {offset}: {bounded}"
                );
                assert!(!bounded.contains("smurf"), "leak at {offset}: {bounded}");
                assert!(bounded.ends_with("..."), "marker: {bounded}");
                assert!(bounded.chars().count() <= 512);
            }
        }
        // Same shape through the public scene-error boundary
        // (`prepared classic scene is invalid: ` is 35 chars, shifting the
        // offsets).
        {
            let message = format!(
                "{}{}{} CONTROLLED-TAIL.json",
                "x".repeat(7885),
                "/Users/smurf/private",
                "B".repeat(234)
            );
            let error = d2s_bevy::ClassicSceneError::InvalidPreparedScene { reason: message };
            let out = scene_error(&error);
            assert!(!out.contains("CONTROLLED-TAIL"), "leaked: {out}");
            assert!(!out.contains("smurf"), "leaked: {out}");
            assert!(
                out.starts_with("prepared classic scene is invalid: "),
                "typed prefix: {out}"
            );
        }
        // Slash-less drive/URI-scheme prefix through the public scene-error
        // boundary (`classic asset probe is unsupported: ` is 36 chars, so
        // 7884 leading x's put the prefix at scalar 7920).
        {
            let message = format!(
                "{}{}{} CONTROLLED-TAIL.json",
                "x".repeat(7884),
                "C:Users.smurf.private",
                "B".repeat(234)
            );
            let error = d2s_bevy::ClassicSceneError::UnsupportedAsset {
                subject: "probe".to_string(),
                reason: message,
            };
            let out = scene_error(&error);
            assert!(!out.contains("CONTROLLED-TAIL"), "leaked: {out}");
            assert!(!out.contains("smurf"), "leaked: {out}");
            assert!(
                out.starts_with("classic asset probe is unsupported: "),
                "typed prefix: {out}"
            );
        }
        // Slash-less drive/URI-scheme prefixes embedded after an alphanumeric
        // run inside displayed head / full-window output (and the companion
        // whitespace-separated filename) must not leak either.
        for prefix in ["C:Users.smurf.private", "file:Users.smurf.private"] {
            // Over-window: prefix lands in the displayed head.
            let input = format!(
                "{}{}{} CONTROLLED-TAIL.json",
                "x".repeat(362),
                prefix,
                "Q".repeat(7800)
            );
            let bounded = browser_diagnostic(&input);
            assert!(!bounded.contains("smurf"), "head leak: {bounded}");
            assert!(!bounded.contains("private"), "head leak: {bounded}");
            assert!(!bounded.contains("CONTROLLED-TAIL"), "tail leak: {bounded}");
            assert!(bounded.ends_with("..."), "marker: {bounded}");
            // Public scene_error boundaries (35-char InvalidPreparedScene and
            // 36-char UnsupportedAsset typed prefixes).
            for error in [
                d2s_bevy::ClassicSceneError::UnsupportedAsset {
                    subject: "probe".to_string(),
                    reason: format!(
                        "{}{}{} CONTROLLED-TAIL.json",
                        "x".repeat(350),
                        prefix,
                        "Q".repeat(7800)
                    ),
                },
                d2s_bevy::ClassicSceneError::InvalidPreparedScene {
                    reason: format!(
                        "{}{}{} CONTROLLED-TAIL.json",
                        "x".repeat(350),
                        prefix,
                        "Q".repeat(7800)
                    ),
                },
            ] {
                let out = scene_error(&error);
                assert!(!out.contains("smurf"), "scene leak: {out}");
                assert!(!out.contains("private"), "scene leak: {out}");
                assert!(!out.contains("CONTROLLED-TAIL"), "scene leak: {out}");
            }
            // Under-window: embedded prefix plus a separate filename token.
            let input = format!(
                "{}{}{} CONTROLLED-TAIL.json",
                "x".repeat(10),
                prefix,
                "Q".repeat(234)
            );
            let bounded = browser_diagnostic(&input);
            assert!(!bounded.contains("smurf"), "under-window leak: {bounded}");
            assert!(!bounded.contains("private"), "under-window leak: {bounded}");
            assert!(
                !bounded.contains("CONTROLLED-TAIL"),
                "under-window leak: {bounded}"
            );
        }
        // Digest redaction must not erase the drive-letter context: 31 hex
        // characters + a drive letter (`C:`, `A:`, `D:`) would otherwise
        // become `<digest>:Users...`, where `:` no longer follows an ASCII
        // letter. Cover `a*31 + C:`, `0*32 + A:`, `F*31 + D:`, `file:`, and
        // quoted variants.
        for (filler, prefix) in [
            ("a".repeat(31), "C:Users.smurf.private"),
            ("0".repeat(32), "A:Users.smurf.private"),
            ("F".repeat(31), "D:Users.smurf.private"),
            ("a".repeat(31), "file:Users.smurf.private"),
            ("f".repeat(31), "E:Users.smurf.private"),
        ] {
            let input = format!(
                "{}{}{} CONTROLLED-TAIL.json",
                filler,
                prefix,
                "Q".repeat(234)
            );
            let bounded = browser_diagnostic(&input);
            assert!(!bounded.contains("smurf"), "digest-context leak: {bounded}");
            assert!(
                !bounded.contains("private"),
                "digest-context leak: {bounded}"
            );
            assert!(
                !bounded.contains("CONTROLLED-TAIL"),
                "digest-context leak: {bounded}"
            );
            // Over-window: lands in displayed head.
            let over = format!(
                "{}{}{} CONTROLLED-TAIL.json",
                "a".repeat(362),
                prefix,
                "Q".repeat(7800)
            );
            let bounded = browser_diagnostic(&over);
            assert!(!bounded.contains("smurf"), "digest head leak: {bounded}");
            assert!(!bounded.contains("private"), "digest head leak: {bounded}");
            assert!(
                !bounded.contains("CONTROLLED-TAIL"),
                "digest head leak: {bounded}"
            );
            for error in [
                d2s_bevy::ClassicSceneError::UnsupportedAsset {
                    subject: "probe".to_string(),
                    reason: format!(
                        "{}{}{} CONTROLLED-TAIL.json",
                        "a".repeat(350),
                        prefix,
                        "Q".repeat(7800)
                    ),
                },
                d2s_bevy::ClassicSceneError::InvalidPreparedScene {
                    reason: format!(
                        "{}{}{} CONTROLLED-TAIL.json",
                        "a".repeat(350),
                        prefix,
                        "Q".repeat(7800)
                    ),
                },
            ] {
                let out = scene_error(&error);
                assert!(!out.contains("smurf"), "scene digest leak: {out}");
                assert!(!out.contains("private"), "scene digest leak: {out}");
                assert!(!out.contains("CONTROLLED-TAIL"), "scene digest leak: {out}");
            }
        }
        // Quoted digest-prefixed variant.
        for prefix in ["C:Users.smurf.private", "file:Users.smurf.private"] {
            let input = format!(
                "\"{}{}{} CONTROLLED-TAIL.json\"",
                "a".repeat(31),
                prefix,
                "Q".repeat(234)
            );
            let bounded = browser_diagnostic(&input);
            assert!(!bounded.contains("smurf"), "quoted digest leak: {bounded}");
            assert!(
                !bounded.contains("private"),
                "quoted digest leak: {bounded}"
            );
            assert!(
                !bounded.contains("CONTROLLED-TAIL"),
                "quoted digest leak: {bounded}"
            );
        }
        // Digest redaction still applies to benign hashes after path redaction.
        assert_eq!(
            browser_diagnostic(
                "expected efa4981362548191726d26cf79f8561510c55d284b2528c6f47bad7edb553ead, got 44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a"
            ),
            "expected <digest>, got <digest>"
        );
        // Companion filename redaction only applies directly after a redacted
        // path token; nominal typed filenames elsewhere survive.
        assert_eq!(
            browser_diagnostic("source hash mismatch for gear.json"),
            "source hash mismatch for gear.json"
        );
        assert_eq!(
            browser_diagnostic(
                "source hash mismatch for gear.json: expected <digest>, got <digest>"
            ),
            "source hash mismatch for gear.json: expected <digest>, got <digest>"
        );
        assert_eq!(
            browser_diagnostic("key=/home/other/secret.txt: tail"),
            "key=<redacted-path>: tail"
        );
        // MIME parsing whitelist parity unaffected by U+FEFF/U+0085 trim.
        assert_eq!(
            browser_diagnostic("application/json\u{feff}"),
            "<redacted-path>"
        );
        assert_eq!(
            browser_diagnostic("\"application/json\u{85}\""),
            "\"application/json?\""
        );
        assert_eq!(
            browser_diagnostic("\"text/html; charset=utf-8\u{feff}\""),
            "\"<redacted-path>\""
        );

        // An embedded delimiter before a slash is honored during token
        // redaction (keeping the typed prefix), even for all-lowercase
        // leftovers; there is no safe-relative exemption.
        for (input, expected) in [
            (
                "cache-/private/var/folders/ab/secret.json",
                "cache-<redacted-path>",
            ),
            ("prefix_/etc/passwd", "prefix_<redacted-path>"),
            ("prefix./etc/passwd", "prefix.<redacted-path>"),
            ("prefix+/etc/passwd", "prefix+<redacted-path>"),
            ("CONTENT=application/json", "CONTENT=application/json"),
            ("key=cache-/private/secret.json", "key=<redacted-path>"),
        ] {
            assert_eq!(
                browser_diagnostic(input),
                expected,
                "unexpected embedded/all-lowercase redaction for {input:?}"
            );
        }
        // ASCII mapping/empty/bound parity with the JS describeError helper.
        assert_eq!(browser_diagnostic(""), "<empty>");
        assert_eq!(browser_diagnostic("a\tb"), "a?b");
        assert_eq!(browser_diagnostic("😀"), "?");
        assert_eq!(
            browser_diagnostic("prefix\tkey/Users/smurf/secret"),
            "prefix?<redacted-path>"
        );
        let z = "z".repeat(600);
        let bounded = browser_diagnostic(&z);
        assert_eq!(bounded.chars().count(), 515);
        assert!(bounded.ends_with("..."));

        // Only lone '/' and single non-path tokens survive; every relative
        // asset path is redacted from arbitrary diagnostics.
        for preserved_slash in ["/", "pack-provenance.json", "gear.json"] {
            assert_eq!(
                browser_diagnostic(preserved_slash),
                preserved_slash,
                "safe slash text must be preserved: {preserved_slash:?}"
            );
        }

        // Nested Classic scene errors route through the lib.rs scene_error()
        // export and the typed ClassicBootstrapError::Scene display.
        let nested_scene = d2s_bevy::ClassicSceneError::UnsupportedAsset {
            subject: "sorceress STF-NU".to_string(),
            reason: "manifest path \"/home/other/My Documents/secret.json\" rejected".to_string(),
        };
        let mapped = scene_error(&nested_scene);
        assert_eq!(mapped, scene_error_display(&nested_scene));
        assert!(mapped.contains("classic asset sorceress STF-NU is unsupported"));
        assert!(mapped.contains("\"<redacted-path>\" rejected"));
        assert!(!mapped.contains("/home/other"));
        assert!(!mapped.contains("My Documents"));
        let nested_display = ClassicBootstrapError::Scene(nested_scene).to_string();
        assert_eq!(nested_display, format!("classic scene failure: {mapped}"));

        // Hash mismatch display keeps relative asset path and redacts digests.
        let hash_text = ClassicBootstrapError::Scene(d2s_bevy::ClassicSceneError::InvalidPreparedScene {
            reason: "source hash mismatch for gear.json: expected efa4981362548191726d26cf79f8561510c55d284b2528c6f47bad7edb553ead, got 44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a".to_string(),
        })
        .to_string();
        assert!(
            hash_text
                .contains("source hash mismatch for gear.json: expected <digest>, got <digest>")
        );
        assert!(
            !hash_text.contains("efa4981362548191726d26cf79f8561510c55d284b2528c6f47bad7edb553ead")
        );

        // UnknownAssetContentType display path is redacted too.
        assert_eq!(
            ClassicBootstrapError::UnknownAssetContentType {
                path: "sprites/evil.dat".to_string(),
            }
            .to_string(),
            "asset <redacted-path> has no supported typed media type"
        );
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
        assert!(INDEX_HTML.contains("await withHostFailure(wasm.demo());"));
        assert!(INDEX_HTML.contains("await withHostFailure(wasm.runClassic());"));
        assert!(INDEX_HTML.contains("globalThis.__d2sReportFailure ="));
        assert!(INDEX_HTML.contains("function clearSceneDataset()"));
        assert!(INDEX_HTML.contains("const CLASSIC_DATASET_KEYS = ["));
        assert!(INDEX_HTML.contains("clearSceneDataset();"));
        assert!(INDEX_HTML.contains("\"classicRendererReady\""));
        assert!(INDEX_HTML.contains("\"classicStarted\""));
        assert!(INDEX_HTML.contains("__d2sReportFailure"));
        assert!(INDEX_HTML.contains("Promise.race([promise, hostFailure, fallback])"));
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
        // JS error display routes every route's failure through the shared
        // describeError helper: normalized, path-then-digest redacted,
        // control-sanitized, bounded by Unicode scalar values with explicit
        // "..." truncation, and never logs raw failure objects or stacks.
        assert!(INDEX_HTML.contains("const MAX_ERROR_TEXT = 512;"));
        assert!(INDEX_HTML.contains("const MAX_ERROR_INPUT = 8192;"));
        assert!(INDEX_HTML.contains("function describeError(error)"));
        assert!(INDEX_HTML.contains("function redactPathLikeTokens(raw)"));
        assert!(INDEX_HTML.contains("function redactedQuotedContent(content)"));
        assert!(INDEX_HTML.contains("function embeddedPathStart(token)"));
        assert!(INDEX_HTML.contains("function redactHexDigests(raw)"));
        // No context-free /pack/ or relative-path exemption trusts
        // attacker-controlled paths.
        assert!(!INDEX_HTML.contains("isSafePackUrlPath"));
        assert!(!INDEX_HTML.contains("isSafeRelativeToken"));
        assert!(!INDEX_HTML.contains("leafHasKnownAssetExtension"));
        // Printable-ASCII-only sanitization matching the Rust sanitizer.
        assert!(INDEX_HTML.contains("const scalars = Array.from(clean);"));
        assert!(
            INDEX_HTML.contains("return scalars.slice(0, MAX_ERROR_TEXT).join(\"\") + \"...\";")
        );
        assert!(INDEX_HTML.contains("if (clean === \"\") return \"<empty>\";"));
        assert!(INDEX_HTML.contains("showError(message)"));
        assert!(INDEX_HTML.contains("status.textContent = describeError(message);"));
        assert!(
            INDEX_HTML.contains("const prefix = \"D2Rust Gate 1 demonstration shell failed\";")
        );
        assert!(!INDEX_HTML.contains("console.error"));
        assert!(!INDEX_HTML.contains(".stack"));
        assert!(INDEX_HTML.contains("failed to start"));
        assert!(INDEX_HTML.contains("Gate 1"));
        // Status is only hidden after the awaited classic bootstrap resolves,
        // never merely when init() resolves or fetch completes.
        let classic_await = INDEX_HTML
            .find("await withHostFailure(wasm.runClassic());")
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
    #[test]
    fn web_index_html_normal_route_and_dataset_contract_are_strict() {
        assert!(INDEX_HTML.contains(
            "const NORMAL_LABEL = \"Normal bounded staged browser runtime (not full Act I)\";"
        ));
        assert!(INDEX_HTML.contains("?mode=normal"));
        assert!(INDEX_HTML.contains(
            "if (mode === \"normal\" && modes.length === 1 && keys.length === 1) return \"normal\";"
        ));
        assert!(INDEX_HTML.contains("if (mode === \"classic\" && modes.length === 1 && keys.length === 1) return \"classic\";"));
        assert!(INDEX_HTML.contains(
            "if (mode === \"demo\" && modes.length === 1 && keys.length === 1) return \"demo\";"
        ));
        assert!(INDEX_HTML.contains("await withHostFailure(wasm.runNormal());"));
        assert!(INDEX_HTML.contains("id=\"normal-hud\""));
        assert!(INDEX_HTML.contains("role=\"status\""));
        assert!(INDEX_HTML.contains("const NORMAL_DATASET_KEYS = ["));
        assert!(
            INDEX_HTML
                .contains("for (const key of NORMAL_DATASET_KEYS) delete canvas.dataset[key];")
        );
        for key in crate::protocol::NORMAL_DATASET_KEYS {
            assert!(
                INDEX_HTML.contains(&format!("\"{key}\"")),
                "index.html clear list is missing Normal dataset key {key}"
            );
        }
        for attr in crate::protocol::NORMAL_DATASET_ATTRIBUTES {
            assert!(
                attr.starts_with("data-normal-"),
                "Normal dataset attribute stays in the data-normal-* namespace: {attr}"
            );
        }
        // Exact route: normal is only selected with a single mode key/value;
        // the error message names all three explicit modes and never accepts
        // extra or duplicate parameters.
        assert!(INDEX_HTML.contains("Unknown or ambiguous page mode; use the default page, ?mode=demo, ?mode=classic or ?mode=normal"));
        let parse_at = INDEX_HTML
            .find("function parseRoute()")
            .expect("parseRoute");
        let parse_end = INDEX_HTML[parse_at..]
            .find("async function main()")
            .expect("main");
        let parse_body = &INDEX_HTML[parse_at..parse_at + parse_end];
        assert!(parse_body.contains("params.getAll(\"mode\")"));
        assert!(parse_body.contains("keys.length === 1"));
        assert!(!parse_body.contains("params.get(\"pack\""));
        // Normal status is hidden only after the awaited runNormal resolves
        // (which itself waits for real host readiness), never before.
        let normal_await = INDEX_HTML
            .find("await withHostFailure(wasm.runNormal());")
            .expect("normal bootstrap await");
        let hide_after_normal = INDEX_HTML[normal_await..]
            .find("status.hidden = true")
            .expect("normal status hide after await");
        assert!(hide_after_normal > 0);
        // HUD textContent only; no innerHTML assignment anywhere in the page.
        assert!(!INDEX_HTML.contains("innerHTML"));
        assert!(!INDEX_HTML.contains("Date.now"));
        assert!(!INDEX_HTML.contains("performance.now"));
        assert!(!INDEX_HTML.contains("console.error"));
    }

    #[test]
    fn normal_dataset_attributes_and_keys_match_the_page_clear_list() {
        assert_eq!(
            crate::protocol::NORMAL_DATASET_ATTRIBUTES.len(),
            crate::protocol::NORMAL_DATASET_KEYS.len()
        );
        let expected_pairs = [
            ("data-normal-ready", "normalReady"),
            ("data-normal-screen", "normalScreen"),
            ("data-normal-tick", "normalTick"),
            ("data-normal-ui-revision", "normalUiRevision"),
            ("data-normal-snapshot-seq", "normalSnapshotSeq"),
            ("data-normal-session", "normalSession"),
            ("data-normal-context-lost", "normalContextLost"),
            ("data-normal-started", "normalStarted"),
            ("data-normal-pack-files", "normalPackFiles"),
            ("data-normal-pack-bytes", "normalPackBytes"),
            ("data-normal-provenance-bytes", "normalProvenanceBytes"),
        ];
        for (attr, key) in expected_pairs {
            assert!(crate::protocol::NORMAL_DATASET_ATTRIBUTES.contains(&attr));
            assert!(crate::protocol::NORMAL_DATASET_KEYS.contains(&key));
            assert!(INDEX_HTML.contains(&format!("\"{key}\"")));
        }
    }
}
