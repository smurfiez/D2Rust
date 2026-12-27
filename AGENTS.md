# D2Rust agent instructions

## Direction

Build a clean, ground-up Rust/Bevy implementation. Do not copy or transliterate the existing Rust replay implementation. Preserve D2 Survivors mechanics through typed, evidenced rules, not JavaScript-runtime emulation. Do not claim legacy JS replay compatibility.

Classic 2D is the default and first complete product. Optional D2R work must remain outside its critical path. Windows, macOS, Linux and web are target platforms; do not claim successful platform acceptance from compilation alone.

## Before editing

1. Read `docs/OWNERSHIP.md` and your task prompt.
2. Stay inside your assigned exclusive write scope. Shared root manifests, lockfiles, common module files and `docs/COVERAGE.md` are integration-owned unless explicitly reassigned.
3. Keep `/Users/smurf/games/d2`, `/Users/smurf/games/d2-survivors-web`, `/Users/smurf/games/d2rs` and the private server read-only unless the user gives separate integration authority.
4. Do not import legacy replay code. Reference read-only source behavior and mechanics evidence, then implement typed Rust from scratch.
5. Leave root plan/task ownership to the integration parent. Report evidence and remaining work rather than claiming a gate complete yourself.

## Simulation invariants

- Fixed-tick authoritative simulation with explicit system ordering.
- Stable entity and command IDs; deterministic iteration order.
- Seeded named RNG streams; never read wall clock or unseeded randomness in gameplay.
- No `unsafe` in workspace code.
- No nondeterministic authoritative parallel execution. Presentation may be parallel.
- Arithmetic precision is a game-rule decision documented in `docs/DETERMINISM.md`, not a decision to emulate JavaScript accidentally.
- Renderer state, Bevy entity IDs, particle state and cosmetic RNG never affect simulation state.
- Version save formats and content hashes. Unimplemented behavior must fail explicitly and visibly; never substitute guessed mechanics silently.

## Presentation

The renderer consumes `d2s-client-api`; gameplay code does not import Bevy. UI actions use typed commands rather than mutating authoritative state. Graphics profiles are host-only and cannot alter saves, RNG or replay outcomes. Classic always remains a complete performance fallback.

Optional D2R work must use actual source assets/effects. D2 Survivors-only UI may be custom D2R-style, never misrepresented as exact D2R UI. D2R terrain and D2R skill VFX are initially deferred.

## Asset policy

Never commit copyrighted D2 Survivors or D2R asset bytes, game bundles, sprites, textures, audio, models, CASC/MPQ archives or OPFS packs. Keep local generated assets in gitignored directories. Numerical/statistical game content and metadata require provenance/hashing and must stay distinct from media bytes.

Run `node tools/asset-check/check-assets.mjs` after changes to policy tooling or before integration.

## Validation

Use workspace unit tests and portable semantic fixtures. Run debug and release checks when behavior may differ. Test deterministic results on native and WASM where relevant. Long jobs use River Pilot asynchronous completion; never use a `pgrep -f` polling expression that matches the current polling shell.

Every integrated delivery receives an independent, read-only Kimi review at max effort with 1,000,000 tokens. At an explicitly marked major checkpoint (authoritative command/save/checkpoint/RNG/replay or schema semantics, a complete playable-slice acceptance, or platform/release acceptance), DeepSeek additionally reviews with 1,000,000 tokens and max effort. Kimi is the decision-making/integration model and may escalate an authority-risk finding to a major checkpoint with a concrete reason. Ordinary deliveries are not exempt from Kimi review; large file counts alone do not make a change major.

## Repository boundaries

- `D2Rust` is the public client-only repository.
- Replay verification belongs in a separate private `/Users/smurf/games/D2RustReplay` project, introduced after the core stabilizes.
- Server integration belongs in a separate private `/Users/smurf/games/D2RustServer` project. Do not add playback/verification workers here.
- Fresh D2/D2R re-imports go only into the ignored `.local/imports/` staging directory. Do not modify source installs or existing saves.

## Review

Before integration, each ordinary delivery receives Kimi's independent read-only review; an explicitly marked major checkpoint also receives DeepSeek's independent read-only review. Both use 1,000,000-token context and max effort. Keep findings in the assigned child thread until requested by the parent; do not create competing integration branches or merge others' work. Report exact changed files, tests, remaining unsupported behavior and known deviations.
