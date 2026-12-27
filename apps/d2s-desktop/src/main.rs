//! D2Rust desktop shell: Gate 1 Bevy native demonstration app plus the
//! optional bounded Classic visual probe entrypoint.
//!
//! With no arguments this binary runs the shared Gate 1 demonstration app
//! ([`d2s_bevy::build_app`]) unchanged. With explicit Classic probe flags it
//! loads a bounded static Classic scene synchronously from a host-selected
//! snapshot root and provenance file, surfaces typed load failures before the
//! interactive scene starts, and runs the real Classic sprite/terrain
//! presentation probe:
//!
//! ```text
//! d2s-desktop \
//!   --classic-pack-root <classic-snapshot-root> \
//!   --classic-provenance <provenance.json> \
//!   [--classic-capture <ignored-artifact.png>]
//! ```
//!
//! With the explicit `--classic-normal` opt-in the binary instead runs the
//! **bounded staged Normal prototype**: a real native Bevy app over the
//! verified Normal Sorceress content with one explicit canonical-first-hand
//! staged Fallen fixture, real Classic live-scene sprites/floor, keyboard
//! movement, actual opening-card selection and explicit pause/resume. It is not
//! full Act I or a complete classic HUD, and `--classic-capture` is rejected
//! for this runtime (capture remains static-probe-only):
//!
//! ```text
//! d2s-desktop \
//!   --classic-pack-root <classic-snapshot-root> \
//!   --classic-provenance <provenance.json> \
//!   --classic-normal [--classic-seed <decimal-u32>]
//! ```
//!
//! No home directory is compiled in; no runtime file is written under the
//! pack. `--classic-capture` is an explicit opt-in bounded screenshot path for
//! the native probe. It is confined to the canonical workspace's gitignored
//! `.local/artifacts` root (relative to the workspace, or an absolute path
//! under that root), must use `.png`, must not escape via `..`, `.git`
//! components or symlinks, and is written through a guarded same-directory
//! temp file with atomic rename. No capture config means no artifact writes.

mod normal_app;
mod normal_runtime;

use std::ffi::OsString;
use std::path::PathBuf;

use d2s_bevy::{
    AppExit, CaptureArtifactRoot, ClassicCaptureConfig, build_app, build_classic_scene_app,
    prepare_classic_probe_scene,
};

const USAGE: &str = "usage: d2s-desktop [--classic-pack-root <snapshot-root> --classic-provenance <provenance.json> [--classic-capture <artifact.png>]] | d2s-desktop --classic-pack-root <snapshot-root> --classic-provenance <provenance.json> --classic-normal [--classic-seed <u32>]";

#[derive(Debug, Clone, PartialEq, Eq)]
enum Cli {
    Default,
    Help,
    Classic {
        pack_root: PathBuf,
        provenance: PathBuf,
        capture: Option<PathBuf>,
    },
    ClassicNormal {
        pack_root: PathBuf,
        provenance: PathBuf,
        seed: u32,
    },
}

fn parse_cli(args: impl IntoIterator<Item = OsString>) -> Result<Cli, String> {
    let mut args = args.into_iter().peekable();
    if args.peek().is_none() {
        return Ok(Cli::Default);
    }
    let mut pack_root: Option<PathBuf> = None;
    let mut provenance: Option<PathBuf> = None;
    let mut capture: Option<PathBuf> = None;
    let mut classic_normal = false;
    let mut seed: Option<u32> = None;
    while let Some(arg) = args.next() {
        let flag_text = arg.to_string_lossy().into_owned();
        match flag_text.as_str() {
            "--help" | "-h" => return Ok(Cli::Help),
            "--classic-pack-root" => {
                let value = args
                    .next()
                    .ok_or_else(|| "--classic-pack-root requires a path argument".to_string())?;
                if pack_root.replace(PathBuf::from(value)).is_some() {
                    return Err("--classic-pack-root was supplied more than once".to_string());
                }
            }
            "--classic-provenance" => {
                let value = args
                    .next()
                    .ok_or_else(|| "--classic-provenance requires a path argument".to_string())?;
                if provenance.replace(PathBuf::from(value)).is_some() {
                    return Err("--classic-provenance was supplied more than once".to_string());
                }
            }
            "--classic-capture" => {
                let value = args
                    .next()
                    .ok_or_else(|| "--classic-capture requires a path argument".to_string())?;
                if capture.replace(PathBuf::from(value)).is_some() {
                    return Err("--classic-capture was supplied more than once".to_string());
                }
            }
            "--classic-normal" => {
                if classic_normal {
                    return Err("--classic-normal was supplied more than once".to_string());
                }
                classic_normal = true;
            }
            "--classic-seed" => {
                let value = args
                    .next()
                    .ok_or_else(|| "--classic-seed requires a decimal u32 argument".to_string())?;
                if seed.is_some() {
                    return Err("--classic-seed was supplied more than once".to_string());
                }
                let text = value.into_string().map_err(|_| {
                    "--classic-seed must be a decimal u32 value without sign or whitespace"
                        .to_string()
                })?;
                if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
                    return Err(format!(
                        "invalid --classic-seed {text:?}: expected a decimal u32 value"
                    ));
                }
                let parsed = text.parse::<u32>().map_err(|_| {
                    format!("invalid --classic-seed {text:?}: value is outside u32 range")
                })?;
                seed = Some(parsed);
            }
            other => return Err(format!("unknown argument {other:?}")),
        }
    }
    let Some(pack_root) = pack_root else {
        return Err("--classic-pack-root is required when classic flags are used".to_string());
    };
    let Some(provenance) = provenance else {
        return Err("--classic-provenance is required with --classic-pack-root".to_string());
    };
    if classic_normal {
        if capture.is_some() {
            return Err(
                "--classic-capture is only supported for the static Classic probe and cannot be used with --classic-normal"
                    .to_string(),
            );
        }
        return Ok(Cli::ClassicNormal {
            pack_root,
            provenance,
            seed: seed.unwrap_or(normal_runtime::DEFAULT_PROTOTYPE_SEED),
        });
    }
    if seed.is_some() {
        return Err("--classic-seed requires --classic-normal".to_string());
    }
    Ok(Cli::Classic {
        pack_root,
        provenance,
        capture,
    })
}

/// Resolve `--classic-capture` through the strong capture guard. Relative
/// paths are interpreted against the canonical workspace root; absolute paths
/// must lie under its gitignored `.local/artifacts` root. When `workspace_root`
/// is `None`, the workspace is discovered from the current directory.
fn resolve_capture_config(
    requested: &std::path::Path,
    workspace_root: Option<&std::path::Path>,
    pack_root: &std::path::Path,
) -> Result<ClassicCaptureConfig, String> {
    let root = match workspace_root {
        Some(root) => CaptureArtifactRoot::from_workspace_root(root),
        None => CaptureArtifactRoot::discover_from_cwd(),
    }
    .map_err(|error| format!("classic capture root rejected: {error}"))?;
    let artifact = root
        .artifact(requested)
        .map_err(|error| format!("classic capture rejected: {error}"))?;
    artifact
        .ensure_outside_pack_root(pack_root)
        .map_err(|error| format!("classic capture rejected: {error}"))?;
    Ok(ClassicCaptureConfig::new(artifact))
}

/// Classic entrypoint with an explicit workspace root (used by unit tests for
/// CLI path-confinement checks). No window is created until all capture path
/// checks and bounded asset preparation succeed.
fn run_classic_in_workspace(
    pack_root: PathBuf,
    provenance: PathBuf,
    capture: Option<PathBuf>,
    workspace_root: Option<&std::path::Path>,
) -> AppExit {
    let capture_config = match capture.as_deref() {
        Some(requested) => match resolve_capture_config(requested, workspace_root, &pack_root) {
            Ok(config) => Some(config),
            Err(error) => {
                eprintln!("{error}");
                return AppExit::error();
            }
        },
        None => None,
    };
    let prepared = match prepare_classic_probe_scene(&pack_root, &provenance) {
        Ok(prepared) => prepared,
        Err(error) => {
            eprintln!("classic scene failed: {error}");
            return AppExit::error();
        }
    };
    for line in prepared.report.summary_lines() {
        println!("{line}");
    }
    match build_classic_scene_app(prepared, capture_config) {
        Ok(mut app) => app.run(),
        Err(error) => {
            eprintln!("classic scene app failed: {error}");
            AppExit::error()
        }
    }
}

fn run_classic(pack_root: PathBuf, provenance: PathBuf, capture: Option<PathBuf>) -> AppExit {
    run_classic_in_workspace(pack_root, provenance, capture, None)
}

/// Bounded native Classic Normal prototype entrypoint. Every validation
/// (pack/provenance, verified Normal content, canonical first-hand staged
/// fixture, queues) happens before the Bevy app/window is built. Startup
/// errors are printed visibly with pack/provenance paths redacted.
fn run_normal_in_workspace(pack_root: PathBuf, provenance: PathBuf, seed: u32) -> AppExit {
    let prepared = match normal_app::prepare_normal_startup(&pack_root, &provenance, seed) {
        Ok(prepared) => prepared,
        Err(error) => {
            eprintln!(
                "{}",
                normal_app::startup_error_text(&error, &pack_root, &provenance)
            );
            return AppExit::error();
        }
    };
    match normal_app::build_normal_runtime_app(prepared.runtime, prepared.prepared) {
        Ok(mut app) => app.run(),
        Err(error) => {
            eprintln!(
                "{}",
                normal_app::startup_error_text(&error, &pack_root, &provenance)
            );
            AppExit::error()
        }
    }
}

fn run_normal(pack_root: PathBuf, provenance: PathBuf, seed: u32) -> AppExit {
    run_normal_in_workspace(pack_root, provenance, seed)
}

/// Native entrypoint. No arguments run the shared Gate 1 demonstration app
/// with Bevy's default window-close exit handling; classic flags run the
/// bounded Classic visual probe.
fn main() -> AppExit {
    match parse_cli(std::env::args_os().skip(1)) {
        Ok(Cli::Default) => build_app().run(),
        Ok(Cli::Help) => {
            println!("{USAGE}");
            AppExit::Success
        }
        Ok(Cli::Classic {
            pack_root,
            provenance,
            capture,
        }) => run_classic(pack_root, provenance, capture),
        Ok(Cli::ClassicNormal {
            pack_root,
            provenance,
            seed,
        }) => run_normal(pack_root, provenance, seed),
        Err(error) => {
            eprintln!("{error}");
            eprintln!("{USAGE}");
            AppExit::from_code(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_uses_the_shared_gate1_demonstration_identity() {
        assert_eq!(d2s_bevy::APP_NAME, "D2Rust");
        assert_eq!(d2s_bevy::APP_VERSION, env!("CARGO_PKG_VERSION"));
        assert!(d2s_bevy::GATE_LABEL.contains("Gate 1"));
        assert!(d2s_bevy::GATE_LABEL.contains("Classic 2D"));
        assert!(d2s_bevy::WINDOW_TITLE.contains("Gate 1"));
        assert!(d2s_bevy::CANVAS_SELECTOR.starts_with('#'));
    }

    fn os_args(args: &[&str]) -> Vec<OsString> {
        args.iter().map(OsString::from).collect()
    }

    #[test]
    fn no_arguments_preserve_the_default_command() {
        assert_eq!(parse_cli(Vec::<OsString>::new()).unwrap(), Cli::Default);
        assert_eq!(parse_cli(os_args(&["--help"])).unwrap(), Cli::Help);
    }

    #[test]
    fn classic_flags_require_explicit_root_and_provenance() {
        assert_eq!(
            parse_cli(os_args(&[
                "--classic-pack-root",
                "/tmp/example-snapshot",
                "--classic-provenance",
                "/tmp/example-provenance.json"
            ]))
            .unwrap(),
            Cli::Classic {
                pack_root: PathBuf::from("/tmp/example-snapshot"),
                provenance: PathBuf::from("/tmp/example-provenance.json"),
                capture: None,
            }
        );
        assert_eq!(
            parse_cli(os_args(&[
                "--classic-pack-root",
                "snapshot",
                "--classic-provenance",
                "provenance.json",
                "--classic-capture",
                "artifacts/probe.png"
            ]))
            .unwrap(),
            Cli::Classic {
                pack_root: PathBuf::from("snapshot"),
                provenance: PathBuf::from("provenance.json"),
                capture: Some(PathBuf::from("artifacts/probe.png")),
            }
        );
        assert!(parse_cli(os_args(&["--classic-pack-root", "snapshot"])).is_err());
        assert!(parse_cli(os_args(&["--classic-provenance", "provenance.json"])).is_err());
        assert!(
            parse_cli(os_args(&[
                "--classic-pack-root",
                "a",
                "--classic-pack-root",
                "b",
                "--classic-provenance",
                "p"
            ]))
            .is_err()
        );
        assert!(parse_cli(os_args(&["--classic-pack-root"])).is_err());
        assert!(parse_cli(os_args(&["--unknown"])).is_err());
    }

    #[test]
    fn classic_normal_flag_is_explicit_and_seed_is_strictly_decimal() {
        assert_eq!(
            parse_cli(os_args(&[
                "--classic-pack-root",
                "snapshot",
                "--classic-provenance",
                "provenance.json",
                "--classic-normal"
            ]))
            .unwrap(),
            Cli::ClassicNormal {
                pack_root: PathBuf::from("snapshot"),
                provenance: PathBuf::from("provenance.json"),
                seed: normal_runtime::DEFAULT_PROTOTYPE_SEED,
            }
        );
        assert_eq!(normal_runtime::DEFAULT_PROTOTYPE_SEED, 0x00D2_0001);
        assert_eq!(
            parse_cli(os_args(&[
                "--classic-pack-root",
                "snapshot",
                "--classic-provenance",
                "provenance.json",
                "--classic-normal",
                "--classic-seed",
                "305419896"
            ]))
            .unwrap(),
            Cli::ClassicNormal {
                pack_root: PathBuf::from("snapshot"),
                provenance: PathBuf::from("provenance.json"),
                seed: 305_419_896,
            }
        );
        // Existing static probe parse remains exactly unchanged.
        assert_eq!(
            parse_cli(os_args(&[
                "--classic-pack-root",
                "snapshot",
                "--classic-provenance",
                "provenance.json"
            ]))
            .unwrap(),
            Cli::Classic {
                pack_root: PathBuf::from("snapshot"),
                provenance: PathBuf::from("provenance.json"),
                capture: None,
            }
        );
        // Explicit conflicts and invalid seeds fail before any app/window.
        for args in [
            vec!["--classic-normal"],
            vec!["--classic-pack-root", "snapshot", "--classic-normal"],
            vec![
                "--classic-provenance",
                "provenance.json",
                "--classic-normal",
            ],
            vec![
                "--classic-pack-root",
                "snapshot",
                "--classic-provenance",
                "provenance.json",
                "--classic-normal",
                "--classic-capture",
                ".local/artifacts/probe.png",
            ],
            vec![
                "--classic-pack-root",
                "snapshot",
                "--classic-provenance",
                "provenance.json",
                "--classic-seed",
                "7",
            ],
            vec![
                "--classic-pack-root",
                "snapshot",
                "--classic-provenance",
                "provenance.json",
                "--classic-normal",
                "--classic-seed",
                "-1",
            ],
            vec![
                "--classic-pack-root",
                "snapshot",
                "--classic-provenance",
                "provenance.json",
                "--classic-normal",
                "--classic-seed",
                "+1",
            ],
            vec![
                "--classic-pack-root",
                "snapshot",
                "--classic-provenance",
                "provenance.json",
                "--classic-normal",
                "--classic-seed",
                " 1",
            ],
            vec![
                "--classic-pack-root",
                "snapshot",
                "--classic-provenance",
                "provenance.json",
                "--classic-normal",
                "--classic-seed",
                "abc",
            ],
            vec![
                "--classic-pack-root",
                "snapshot",
                "--classic-provenance",
                "provenance.json",
                "--classic-normal",
                "--classic-seed",
                "4294967296",
            ],
            vec![
                "--classic-pack-root",
                "snapshot",
                "--classic-provenance",
                "provenance.json",
                "--classic-normal",
                "--classic-seed",
                "1",
                "--classic-seed",
                "2",
            ],
            vec![
                "--classic-pack-root",
                "snapshot",
                "--classic-provenance",
                "provenance.json",
                "--classic-normal",
                "--classic-normal",
            ],
            vec![
                "--classic-pack-root",
                "snapshot",
                "--classic-provenance",
                "provenance.json",
                "--classic-normal",
                "--classic-seed",
            ],
        ] {
            assert!(
                parse_cli(os_args(&args)).is_err(),
                "expected rejection for {args:?}"
            );
        }
    }

    #[test]
    fn cli_normal_rejects_missing_assets_before_app_or_window() {
        let ws = CliWorkspace::new("run-normal-reject");
        let exit = run_normal_in_workspace(
            ws.pack.clone(),
            ws.base.join("missing-provenance.json"),
            normal_runtime::DEFAULT_PROTOTYPE_SEED,
        );
        assert!(exit.is_error());
        assert_eq!(
            std::fs::read_dir(&ws.pack).unwrap().count(),
            0,
            "failed startup never writes into the pack directory"
        );
        assert!(!ws.workspace.join(".local/artifacts").exists());
    }

    struct CliWorkspace {
        base: PathBuf,
        workspace: PathBuf,
        pack: PathBuf,
    }

    impl CliWorkspace {
        fn new(tag: &str) -> Self {
            use std::sync::atomic::{AtomicU64, Ordering};
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let base = std::env::temp_dir().join(format!(
                "d2s-desktop-cli-{tag}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = std::fs::remove_dir_all(&base);
            let workspace = base.join("workspace");
            std::fs::create_dir_all(workspace.join(".git")).unwrap();
            std::fs::write(workspace.join("Cargo.toml"), "[workspace]\n").unwrap();
            std::fs::write(workspace.join(".gitignore"), "**/.local/\n").unwrap();
            let pack = base.join("pack");
            std::fs::create_dir_all(&pack).unwrap();
            Self {
                base,
                workspace,
                pack,
            }
        }
    }

    impl Drop for CliWorkspace {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.base);
        }
    }

    #[cfg(unix)]
    fn symlink(target: &std::path::Path, link: &std::path::Path) {
        std::os::unix::fs::symlink(target, link).unwrap();
    }

    #[test]
    fn cli_capture_resolution_is_confined_and_never_writes_on_denial() {
        let ws = CliWorkspace::new("confinement");
        let canonical = std::fs::canonicalize(&ws.workspace).unwrap();
        // Valid relative path into nonexistent .local/artifacts is accepted
        // and validation creates no directories or temp files.
        let config = resolve_capture_config(
            std::path::Path::new(".local/artifacts/classic-probe.png"),
            Some(&ws.workspace),
            &ws.pack,
        )
        .unwrap();
        assert_eq!(
            config.artifact().path(),
            canonical.join(".local/artifacts/classic-probe.png")
        );
        assert_eq!(config.artifact().file_name(), "classic-probe.png");
        assert!(!ws.workspace.join(".local/artifacts").exists());
        assert!(!ws.pack.exists() || !ws.pack.join("artifacts").exists());

        // Absolute path inside the canonical artifact root is accepted.
        let absolute = canonical.join(".local/artifacts/absolute.png");
        let abs_config = resolve_capture_config(&absolute, Some(&ws.workspace), &ws.pack).unwrap();
        assert_eq!(abs_config.artifact().path(), absolute);

        let git_path = ws.workspace.join(".git/review-should-not-write.png");
        let outside = ws.base.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        let adversarial: Vec<PathBuf> = vec![
            PathBuf::from(".git/review-should-not-write.png"),
            git_path.clone(),
            PathBuf::from("legacy/out.png"),
            PathBuf::from(".local/imports/out.png"),
            PathBuf::from("snapshots/out.png"),
            PathBuf::from("../escape.png"),
            PathBuf::from(".local/artifacts/../escape.png"),
            PathBuf::from(".local/artifacts/sub/../../escape.png"),
            PathBuf::from(".local/artifacts/out.jpg"),
            outside.join("shot.png"),
            canonical.join(".local/artifacts"),
        ];
        for case in &adversarial {
            assert!(
                resolve_capture_config(case, Some(&ws.workspace), &ws.pack).is_err(),
                "expected CLI denial for {}",
                case.display()
            );
        }
        assert!(!git_path.exists());
        assert!(!ws.workspace.join("legacy").exists());
        assert!(!outside.join("shot.png").exists());
        assert!(!ws.workspace.join(".local/artifacts").exists());
        // No guard attempt created a forced temp extension anywhere.
        assert!(
            !ws.workspace
                .join(".git/review-should-not-write.png.tmp")
                .exists()
        );

        // Capture destination that would be inside the host pack root is
        // rejected even when lexically inside the artifact root.
        let inside_pack = ws.pack.join("shot.png");
        // Pack is not under artifact root, so lexical guard rejects first; a
        // pack root covering `.local` also rejects through the pack check.
        assert!(resolve_capture_config(&inside_pack, Some(&ws.workspace), &ws.pack).is_err());
        std::fs::create_dir_all(ws.workspace.join(".local")).unwrap();
        assert!(
            resolve_capture_config(
                std::path::Path::new(".local/artifacts/shot.png"),
                Some(&ws.workspace),
                &ws.workspace.join(".local")
            )
            .is_err()
        );
        assert!(!ws.workspace.join(".local/artifacts").exists());
    }

    #[cfg(unix)]
    #[test]
    fn cli_capture_symlinks_are_rejected_and_sentinels_untouched() {
        let ws = CliWorkspace::new("symlink");
        let outside = ws.base.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        let secret = outside.join("secret.txt");
        std::fs::write(&secret, b"EXTERNAL-SECRET-SENTINEL").unwrap();
        let pack_source = ws.pack.join("tiles.json");
        std::fs::write(&pack_source, b"PACK-SOURCE-SENTINEL").unwrap();

        // Parent `.local` symlink to outside.
        let parent_link = ws.workspace.join(".local");
        symlink(&outside, &parent_link);
        assert!(
            resolve_capture_config(
                std::path::Path::new(".local/artifacts/shot.png"),
                Some(&ws.workspace),
                &ws.pack
            )
            .is_err()
        );
        assert!(!outside.join("artifacts").exists());
        assert_eq!(std::fs::read(&secret).unwrap(), b"EXTERNAL-SECRET-SENTINEL");
        std::fs::remove_file(&parent_link).unwrap();

        // Leaf symlink to external secret and to pack source.
        std::fs::create_dir_all(ws.workspace.join(".local/artifacts")).unwrap();
        let dest = ws.workspace.join(".local/artifacts/shot.png");
        symlink(&secret, &dest);
        assert!(resolve_capture_config(&dest, Some(&ws.workspace), &ws.pack).is_err());
        assert_eq!(std::fs::read(&secret).unwrap(), b"EXTERNAL-SECRET-SENTINEL");
        std::fs::remove_file(&dest).unwrap();
        symlink(&pack_source, &dest);
        assert!(resolve_capture_config(&dest, Some(&ws.workspace), &ws.pack).is_err());
        assert_eq!(
            std::fs::read(&pack_source).unwrap(),
            b"PACK-SOURCE-SENTINEL"
        );
        std::fs::remove_file(&dest).unwrap();

        // Leaf directory is rejected, never overwritten/renamed over.
        std::fs::create_dir(&dest).unwrap();
        assert!(resolve_capture_config(&dest, Some(&ws.workspace), &ws.pack).is_err());
        assert!(dest.is_dir());
    }

    #[test]
    fn cli_run_classic_rejects_bad_capture_before_asset_scene_startup() {
        let ws = CliWorkspace::new("run-reject");
        let sentinel = ws.workspace.join(".git/review-should-not-write.png");
        let exit = run_classic_in_workspace(
            ws.pack.clone(),
            ws.base.join("missing-provenance.json"),
            Some(PathBuf::from(".git/review-should-not-write.png")),
            Some(&ws.workspace),
        );
        assert!(exit.is_error());
        assert!(!sentinel.exists());
    }
}
