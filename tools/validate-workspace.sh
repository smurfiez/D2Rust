#!/usr/bin/env bash
# Integration validation. Run from anywhere inside the D2Rust repository.
set -euo pipefail
ROOT="$(git rev-parse --show-toplevel)"
cd "$ROOT"

printf '== Rust format/clippy ==\n'
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings

printf '== Workspace tests (debug/release) ==\n'
cargo test --workspace --locked
cargo test --workspace --release --locked

printf '== Encounter evidence ==
'
if [[ -f fixtures/content/normal-act1-opening.input.json ]]; then
  if [[ -n "${D2RUST_ENCOUNTER_SNAPSHOT_DIR:-}" || -n "${D2RUST_ENCOUNTER_KIT_JSON:-}" ]]; then
    [[ -d "${D2RUST_ENCOUNTER_SNAPSHOT_DIR:-}" ]] || {
      printf 'Configured encounter snapshot root is missing or not a directory\n' >&2
      exit 1
    }
    [[ -f "${D2RUST_ENCOUNTER_KIT_JSON:-}" ]] || {
      printf 'Configured encounter kit descriptor is missing or not a file\n' >&2
      exit 1
    }
    cargo test -p d2s-content --test encounter_content --locked
    cargo test -p d2s-content --test encounter_content --release --locked
  else
    printf 'SKIP real encounter evidence: D2RUST_ENCOUNTER_SNAPSHOT_DIR and D2RUST_ENCOUNTER_KIT_JSON unset\n'
  fi
fi

printf '== Host tests and asset policy ==\n'
node --test web-host/serve.test.mjs
if [[ -f web-host/serve.pack.test.mjs ]]; then
  node --test web-host/serve.pack.test.mjs
fi
node --test web-host/serve.provenance.test.mjs
node --test tools/asset-check/check-assets.test.mjs
node tools/asset-check/check-assets.mjs

printf '== Native and WASM builds ==\n'
cargo build -p d2s-desktop --locked
cargo build -p d2s-web --target wasm32-unknown-unknown --release --locked

BINDGEN="$(git rev-parse --show-toplevel)/target/bindgen-version.txt"
command -v wasm-bindgen >/dev/null || {
  printf 'wasm-bindgen CLI is required (expected 0.2.130)\n' >&2
  exit 1
}
printf '%s\n' "$(wasm-bindgen --version)" > "$BINDGEN"
if [[ "$(cat "$BINDGEN")" != "wasm-bindgen 0.2.130" ]]; then
  printf 'CLI mismatch: wanted wasm-bindgen 0.2.130, got %s\n' "$(cat "$BINDGEN")" >&2
  exit 1
fi
count="$(cargo tree -p d2s-web --target wasm32-unknown-unknown --locked -i wasm-bindgen | sed -n 's/^wasm-bindgen v//p' | sort -u | wc -l | tr -d ' ')"
if [[ "$count" != "1" ]]; then
  printf 'Expected exactly one wasm-bindgen crate version; found %s entries\n' "$count" >&2
  exit 1
fi
version="$(cargo tree -p d2s-web --target wasm32-unknown-unknown --locked -i wasm-bindgen | sed -n 's/^wasm-bindgen v//p' | head -1)"
if [[ "$version" != "0.2.130" ]]; then
  printf 'Unexpected wasm-bindgen dependency version: %s\n' "$version" >&2
  exit 1
fi
mkdir -p artifacts/web
wasm-bindgen --target web --out-dir artifacts/web --out-name d2s_web target/wasm32-unknown-unknown/release/d2s_web.wasm
cp apps/d2s-web/web/index.html artifacts/web/index.html

printf '== Content fixtures ==\n'
if [[ -n "${D2S_REFERENCE_ROOT:-}" ]]; then
  D2S_REFERENCE_ROOT="$D2S_REFERENCE_ROOT" node --test tools/content-import/test tools/behavior-reference/test
  node tools/content-import/normalize-content.mjs \
    --input fixtures/content/barbarian-fresh-start.input.json \
    --out artifacts/content/barbarian-fresh-start.content.json
  node tools/behavior-reference/validate-fixtures.mjs \
    --fixture fixtures/semantic/barbarian-fresh-start.fixture.json \
    --content artifacts/content/barbarian-fresh-start.content.json
  if [[ -f fixtures/content/sorceress-fresh-start.input.json ]]; then
    node tools/content-import/normalize-content.mjs \
      --input fixtures/content/sorceress-fresh-start.input.json \
      --out artifacts/content/sorceress-fresh-start.content.json
    node tools/behavior-reference/validate-fixtures.mjs \
      --fixture fixtures/semantic/sorceress-timing-boundaries.fixture.json \
      --content artifacts/content/sorceress-fresh-start.content.json
  fi
else
  printf 'SKIP real semantic verification: D2S_REFERENCE_ROOT is unset\n'
fi
if [[ -n "${D2S_CLASSIC_ASSETS_ROOT:-}" ]]; then
  printf '== Local classic assets ==\n'
  if [[ ! -f crates/d2s-classic-assets/examples/validate_slice.rs ]]; then
    printf 'A real classic-asset slice was requested but validate_slice is not available\n' >&2
    exit 1
  fi
  provenance="${D2S_CLASSIC_ASSETS_PROVENANCE:-$D2S_CLASSIC_ASSETS_ROOT/../provenance.json}"
  if [[ ! -f "$provenance" ]]; then
    printf 'Missing local classic provenance: %s\n' "$provenance" >&2
    exit 1
  fi
  cargo run -p d2s-classic-assets --locked --example validate_slice -- \
    "$D2S_CLASSIC_ASSETS_ROOT" "$provenance"
fi
printf 'Validation complete\n'
