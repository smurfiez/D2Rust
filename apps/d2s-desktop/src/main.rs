//! D2Rust desktop shell: Gate 1 Bevy native demonstration app plus the
//! optional bounded Classic visual probe entrypoint.
//!
//! With no arguments this binary runs the shared Gate 1 demonstration app
//! ([`d2s_bevy::build_app`]) unchanged. With explicit Classic flags it loads a
//! bounded Classic scene synchronously from a host-selected snapshot root and
//! provenance file, surfaces typed load failures before the interactive scene
//! starts, and runs the real Classic sprite/terrain presentation probe:
//!
//! ```text
//! d2s-desktop \
//!   --classic-pack-root <classic-snapshot-root> \
//!   --classic-provenance <provenance.json> \
//!   [--classic-capture <ignored-artifact.png>]
//! ```
//!
//! No home directory is compiled in; no runtime file is written under the
//! pack. `--classic-capture` is an explicit opt-in bounded screenshot path for
//! the native probe (it must be outside the pack root and use `.png`).

use std::ffi::OsString;
use std::path::PathBuf;

use d2s_bevy::{
    AppExit, ClassicCaptureConfig, build_app, build_classic_scene_app, prepare_classic_probe_scene,
};

const USAGE: &str = "usage: d2s-desktop [--classic-pack-root <snapshot-root> --classic-provenance <provenance.json> [--classic-capture <artifact.png>]]";

#[derive(Debug, Clone, PartialEq, Eq)]
enum Cli {
    Default,
    Help,
    Classic {
        pack_root: PathBuf,
        provenance: PathBuf,
        capture: Option<PathBuf>,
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
            other => return Err(format!("unknown argument {other:?}")),
        }
    }
    let Some(pack_root) = pack_root else {
        return Err("--classic-pack-root is required when classic flags are used".to_string());
    };
    let Some(provenance) = provenance else {
        return Err("--classic-provenance is required with --classic-pack-root".to_string());
    };
    Ok(Cli::Classic {
        pack_root,
        provenance,
        capture,
    })
}

fn run_classic(pack_root: PathBuf, provenance: PathBuf, capture: Option<PathBuf>) -> AppExit {
    let capture = capture.map(ClassicCaptureConfig::new);
    if let Some(config) = &capture
        && let Err(error) = config.ensure_outside_pack_root(&pack_root)
    {
        eprintln!("classic capture rejected: {error}");
        return AppExit::error();
    }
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
    match build_classic_scene_app(prepared, capture) {
        Ok(mut app) => app.run(),
        Err(error) => {
            eprintln!("classic scene app failed: {error}");
            AppExit::error()
        }
    }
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
}
