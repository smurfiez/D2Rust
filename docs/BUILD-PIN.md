# Build and reference pin

## Behavior reference

- Product: D2 Survivors, not Diablo II or D2R game mechanics.
- Reference build: **20261224.1**.
- Reference commit: **b9cdbd537**.
- Reference replay-kit ID: `20261224.1-b9cdbd537-2cb7169d4143`.
- Reference kit SHA-256: `2cb7169d4143b226bd4b7f2990aecbb0a39fbad4cf5343d2d342413217ac7b98`.

The current game is a semantic/mechanic reference. JavaScript runtime quirks, JS world hashes, legacy replay bytecode and legacy verdict formats are not architecture constraints for D2Rust. Moving to another game build is an explicit migration, not an implicit mid-gate dependency update.

## New workspace provenance

- Directory: `/Users/smurf/games/D2Rust`.
- Initialized clean on 2026-12-26; no legacy Rust replay code is imported.
- Rust toolchain: `1.99.1` (`58cf8f9c3`, 2026-10-13).
- Rust edition: 2024.
- Native build host: `aarch64-apple-darwin`.
- The repository also has `x86_64-unknown-linux-gnu` installed explicitly under the pinned `1.99.1` toolchain for compile checks; cross-compilation is not a Linux runtime acceptance test.
- Node reference/tooling: `v26.15.1`.
- Bevy is pinned to `=0.20.1` with a restricted 2D/winit feature set; no default or multithreaded features. Both current shell apps resolve this release.
- WASM rendering uses `webgl2` (GL); `webgpu`, default features and 3D/UI/audio collections are not enabled.
- WASM JavaScript binding generation is pinned to `wasm-bindgen =0.2.130`; the matching verified CLI is installed locally. CLI and crate versions must remain in lockstep rather than float separately.

## Reference roots (read-only)

- `/Users/smurf/games/d2`
- `/Users/smurf/games/d2-survivors-web`
- `/Users/smurf/games/d2rs`
- `/Users/smurf/games/D2RustReplay` — private sibling created at https://github.com/smurfiez/D2RustReplay; empty until replay work starts.
- `/Users/smurf/games/D2RustServer` — private sibling created at https://github.com/smurfiez/D2RustServer; empty until server work starts.

The public D2Rust repository is client-only. Simulation code needed by the client may be public; replay workers, queue/server logic and verification-specific private integration live in those sibling projects. Fresh D2/D2R re-imports may be staged under the ignored `.local/imports/` directory for provenance, but existing installs and saves must remain untouched.

## Redistribution gate

Public distribution requires an explicit later permission/license review. No generated media or proprietary game bundle belongs in this repository or release artifact without the corresponding rights.
