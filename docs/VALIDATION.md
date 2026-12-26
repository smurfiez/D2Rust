# Validation runbook

The project distinguishes compilation, semantic validation and complete platform acceptance. Do not substitute one for another.

## Gate 0 baseline

## Validation entry point

Use `tools/validate-workspace.sh` from any directory in this checkout. It performs the locked debug/release workspace tests, Clippy, host tests, asset policies, native and WASM releases, exact `wasm-bindgen` 0.2.130 CLI verification and bindgen output. Set `D2S_REFERENCE_ROOT` to the local parent of `d2survivors-web` to also run the real content normalization plus fixture verification. Without it the script emits an explicit skip notice and does not pretend that semantic-reference checks ran.

The following baseline is the equivalent manual version:

```bash
cargo fmt --all -- --check
cargo test --workspace --locked
cargo test --workspace --release --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo build -p d2s-desktop --locked
cargo build -p d2s-web --target wasm32-unknown-unknown --locked
node --test tools/asset-check/check-assets.test.mjs
node tools/asset-check/check-assets.mjs
```

Native+WASM dependency/render probe is required before selecting the Bevy dependency release. Gate 0 also requires the mechanic inventory, dependency ownership DAG, provenance-aware minimal content and semantic fixture schema.

## Every integration gate

Record build/content/toolchain provenance, changed scope, independent Kimi and DeepSeek reviews at max effort, and actual executable evidence. Long jobs use asynchronous completion or bounded artifact/process checks, never self-matching polling patterns.

## Later behavior gates

- Unit tests and semantic scenarios tied to current-game references
- Repeated-run determinism native and WASM
- Save/load and content-version round-trips
- Full runs, not only first ticks or isolated examples
- Complete command/UI/save equivalence where a slice claims it
- p50/p95/p99 performance and peak RSS
- Invalid/unsupported/tampered input behavior
- Real platform smoke evidence for each claimed target

Replay is intentionally deferred until the new simulation is stable enough to record. A microbenchmark, reviewer approval or large number of generated files is not a completion gate by itself.
