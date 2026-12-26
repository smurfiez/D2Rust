# D2Rust

A clean, ground-up Rust/Bevy implementation of D2 Survivors.

## Current phase

**Gate 0 — foundation and mechanic/content inventory.** The project is not yet a playable game.

- Mechanics reference: D2 Survivors `20261224.1` (`b9cdbd537`), pinned for the first port.
- Default and first complete presentation: Classic 2D.
- Targets: Windows, macOS, Linux and web (`wasm32-unknown-unknown`).
- Authoritative gameplay: deterministic Rust, with explicitly ordered systems and seeded named RNG streams.
- No JavaScript-runtime bit parity, JS world-hash compatibility or legacy replay compatibility is required.
- New replay verification will be derived later from the new stable Rust core.
- D2R characters and D2R-style UI are optional later enhancements and never block Classic.

- Review decision-making/orchestration: Kimi 3.1 Pro, max effort. Every integrated delivery requires independent reviews from both Kimi and DeepSeek, each at 1M context and max effort.
- Repository boundaries: `D2Rust` is the public client-only repo. `/Users/smurf/games/D2RustReplay` and `/Users/smurf/games/D2RustServer` are separate private replay/server projects created when those tracks start; no replay verifier or server code belongs in this client repo.
- Fresh D2/D2R re-imports are allowed into the ignored `.local/imports/` staging directory for provenance; existing installs/saves remain untouched and no third-party media is committed.

## Repositories

- Public client: https://github.com/smurfiez/D2Rust
- Private replay sibling: https://github.com/smurfiez/D2RustReplay (empty until replay work starts)
- Private server sibling: https://github.com/smurfiez/D2RustServer (empty until server work starts)

## Workspace rules

Read [AGENTS.md](AGENTS.md) and [docs/OWNERSHIP.md](docs/OWNERSHIP.md) before editing. Only write within your assigned scope. Do not modify the legacy `d2`, `d2-survivors-web`, `d2rs` or private-server repositories.

No copyrighted game bundle, sprite, texture, audio, model, CASC/MPQ archive or OPFS pack may be committed. Local generated assets live under the ignored `assets/` directory. Committed fixtures describe permitted mechanics and expected behavior without embedding proprietary art bytes.

## Build

The workspace currently contains only foundation binaries; this is not a playable application.

```bash
# Complete integration validation (including the real semantic-content checks)
D2S_REFERENCE_ROOT=/Users/smurf/games tools/validate-workspace.sh

# Or run only the baseline (warns that real semantic checks are skipped)
tools/validate-workspace.sh

# Or invoke individual checks
cargo test --workspace --locked
cargo test --workspace --release --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo build -p d2s-desktop --locked
cargo build -p d2s-web --target wasm32-unknown-unknown --locked
node --test tools/asset-check/check-assets.test.mjs
node tools/asset-check/check-assets.mjs
```

## Documentation

- [Build pin](docs/BUILD-PIN.md)
- [Mechanics inventory](docs/MECHANICS.md)
- [Client/simulation interfaces](docs/INTERFACES.md)
- [Content import](docs/CONTENT-SNAPSHOT.md)
- [Determinism contract](docs/DETERMINISM.md)
- [Ownership and dependency DAG](docs/OWNERSHIP.md)
- [Swarm operating model](docs/SWARM.md)
- [Coverage](docs/COVERAGE.md)
- [Validation](docs/VALIDATION.md)
