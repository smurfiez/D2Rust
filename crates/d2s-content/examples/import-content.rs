//! Narrow native CLI wrapper for the bounded evidence importer.
//!
//! Reads an explicit `d2rust.content-input/1` spec and writes canonical
//! manifest JSON only inside the repository's ignored `artifacts/` directory.
//! It never executes JavaScript, spawns subprocesses or writes reference
//! files; reference and stock roots must be selected explicitly via
//! `--reference-root`/`D2S_REFERENCE_ROOT` and `--stock-root`/`D2S_STOCK_ROOT`.

#[cfg(not(target_arch = "wasm32"))]
fn main() {
    use std::path::Path;

    use d2s_content::{CliOutcome, run_native_cli};

    let args: Vec<String> = std::env::args().skip(1).collect();
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let Some(repo_root) = manifest_dir.parent().and_then(Path::parent) else {
        eprintln!("content-import: ERROR: cannot locate repository root from build manifest");
        std::process::exit(1);
    };
    let reference_root_env = std::env::var("D2S_REFERENCE_ROOT").ok();
    let stock_root_env = std::env::var("D2S_STOCK_ROOT").ok();
    match run_native_cli(
        &args,
        repo_root,
        reference_root_env.as_deref(),
        stock_root_env.as_deref(),
    ) {
        Ok(CliOutcome::Help(text)) => print!("{text}"),
        Ok(CliOutcome::Written {
            input_arg,
            out_arg,
            out_path,
            summary,
        }) => {
            let _ = out_path;
            eprintln!("normalized {input_arg} -> {out_arg} ({summary})");
        }
        Err(failure) => {
            eprintln!("content-import: {}: {}", failure.code, failure.message);
            std::process::exit(1);
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn main() {
    eprintln!("content-import: native filesystem CLI is unavailable on wasm32");
    std::process::exit(1);
}
