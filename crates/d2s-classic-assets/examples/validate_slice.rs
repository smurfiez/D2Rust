//! Bounded real-snapshot validation example (read-only, no side effects).
//!
//! Usage:
//!   cargo run -p d2s-classic-assets --locked --example validate_slice -- \
//!     <snapshot-root> [provenance.json]

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use d2s_classic_assets::{LocalClassicPack, PngDecodeLimits, validate_slice};

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let Some(root) = args.next() else {
        eprintln!("usage: validate_slice <snapshot-root> [provenance.json]");
        return ExitCode::from(2);
    };
    let root = PathBuf::from(root);
    let provenance = match args.next() {
        Some(path) => PathBuf::from(path),
        None => {
            let sibling = root
                .parent()
                .map(|parent| parent.join("provenance.json"))
                .unwrap_or_else(|| root.join("provenance.json"));
            if sibling.is_file() {
                sibling
            } else {
                root.join("provenance.json")
            }
        }
    };
    let started = Instant::now();
    let pack = match LocalClassicPack::open(&root, &provenance) {
        Ok(pack) => pack,
        Err(error) => {
            eprintln!("open failed: {error}");
            return ExitCode::from(1);
        }
    };
    match validate_slice(&pack, PngDecodeLimits::default()) {
        Ok(report) => {
            println!(
                "verified build {} ({} manifests), {} looks, {} flat grid tokens, {} decoded pages, {} RGBA bytes, {:.1} ms",
                report.build,
                report.verified_manifests.len(),
                report.looks.len(),
                report.flat_sheet_tokens,
                report.decoded_pages.len(),
                report.decoded_bytes(),
                started.elapsed().as_secs_f64() * 1000.0
            );
            for look in &report.looks {
                println!(
                    "  look {} {}: {} page(s), {} frames, declared {} bytes, pages {:?}, decoded {}",
                    look.token,
                    look.mode,
                    look.pages,
                    look.frames,
                    look.declared_bytes,
                    look.page_sizes
                        .iter()
                        .map(|size| size.to_string())
                        .collect::<Vec<_>>(),
                    look.decoded_pages
                );
            }
            for flat in &report.flat_sheets {
                println!(
                    "  flat {} {} {} dims {} {:?} frames",
                    flat.token,
                    flat.path,
                    flat.page_size,
                    flat.directions,
                    flat.frames_per_direction
                );
            }
            for page in &report.decoded_pages {
                println!(
                    "  decoded {} {} {:?} {} bytes",
                    page.path, page.size, page.encoding, page.decoded_bytes
                );
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("validation failed: {error}");
            ExitCode::from(1)
        }
    }
}
