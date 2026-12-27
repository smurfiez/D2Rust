# Ownership and dependency DAG

The integration parent assigns exclusive write scopes per thread. A worker must never guess ownership from directory names alone; its prompt is authoritative. Specific worker allocation of a normally shared file/directory is allowed but must be explicit and non-overlapping.

## Integration-owned unless explicitly delegated

- `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml`, `.gitignore`, `AGENTS.md`, `README.md` and this DAG
- Cross-crate interfaces and shared save/content formats before they are frozen
- Common `lib.rs`/`mod.rs` files that re-export assigned modules
- `docs/OWNERSHIP.md`, `docs/COVERAGE.md`, `docs/SWARM.md`, `docs/BUILD-PIN.md`, `docs/DETERMINISM.md`, `docs/MECHANICS.md`, `docs/EARLY-ENCOUNTER.md`, `docs/VALIDATION.md` and other shared root contract documents
- Shared `tools/`, `fixtures/`, `oracle/` and foundation `apps/` unless a named worker has explicit ownership
- Plan task statuses and accepted gate reports
- Final integration branches and merges

## Dependency direction

**`A → B` means “B depends on A.” Arrows show consumption, not reverse build order.** No line in the diagram grants a dependency not allowed by the text below it.

```text
d2s-content → d2s-model → d2s-sim → d2s-client-api
d2s-content, d2s-sim and d2s-client-api → d2s-host

d2s-content and d2s-client-api → d2s-classic-assets
d2s-client-api and d2s-classic-assets → d2s-bevy
d2s-bevy → apps/d2s-desktop
d2s-bevy → apps/d2s-web

d2s-client-api → /Users/smurf/games/D2RustReplay
  (a separate private project created only when replay work begins)

client-api plus an optional later d2s-d2r-assets → d2s-enhanced-d2r
  (optional, never on the Classic critical path)
```

Rules:

- Simulation crates never depend on Bevy, web-host, a renderer or replay I/O.
- `d2s-sim` depends only on model/content primitives, never on the renderer-facing client API.
- `d2s-host` hosts authoritative Normal controllers and versioned read-only presentation snapshots. It may depend on `d2s-content`, `d2s-sim` and `d2s-client-api`, but never on Bevy, browsers, network services or replay I/O. Presentation checkpoints, coordinates, entity IDs and animation availability cannot modify authoritative game state or RNG. Authoritative projection inputs and strictly paired producer/consumer resume points stay internal to typed simulation/client-API contracts; simulation modules must not depend on `d2s-host`.
- Replay/server code belongs in sibling private repos, never in this public client repo.
- The public repo may expose versioned client simulation interfaces for a private replay repo to consume.
- `d2s-d2r-assets` is a proposed later crate, not permission to introduce it before the optional D2R track starts.

## Registration before implementation

The Gate 0 workspace registers the two foundation apps and skeletal crates for `d2s-model`, `d2s-content`, `d2s-sim`, `d2s-client-api`, `d2s-classic-assets` and `d2s-bevy`, using workspace package/lint inheritance and the shared `Cargo.lock`. These skeletons only verify registration; they do not implement production behavior. Each subsequent implementation wave receives exclusive paths and exact `cargo test -p <crate> --locked` commands. Any further shared crates follow the same integration-created registration step before fan-out. `cargo test --workspace --locked` must execute the registered crate's tests rather than silently skip it.

Workers may edit a root lockfile only when their task explicitly delegates dependency changes. Otherwise integration resolves shared manifests and lockfile conflicts during merge. Workers never create a hidden nested workspace to bypass registration or the workspace's `unsafe_code = "forbid"` rule.

## Initial dependency gates

1. **Gate 0:** repository, build/reference pin, behavior inventory, fixture schema, ownership DAG.
2. **Gate 1:** model/content/sim contracts; client snapshots/deltas; native/web Classic spike.
3. **Gate 2:** one complete offline Classic run with save/load and deterministic command reproduction.
4. **Gate 3:** parallel shared combat/world/item/class/act/mode behavior.
5. **Gate 4:** complete Classic client and real platform coverage.
6. **Gate 5:** new-engine recording and replay verification in the private replay sibling.
7. **Gate 6:** optional Enhanced D2R presentation without delaying Classic.

Shared schema/API changes must finish and be reviewed before dependent waves start. Content-only balance work should not require simulator interface changes. Conflict-prone shared files are not made concurrent simply to increase agent count.

## Build capacity

Worker worktrees and target caches consume substantial disk/RSS; the host currently has 10 CPU cores and 34 GB RAM. Check the actual current free disk before each build/review wave rather than treating this document's earlier free-space figure as permanent. The integration parent must account for these resources and provider limits before choosing wave size. A target of 24–48 writers is a post-vertical-slice maximum, not permission for uncontrolled compilation or duplicate media/target caches. Clean unused reproducible `target/` outputs without deleting local import/provenance data. Share reference data read-only; keep D2/D2R staging under the single ignored `.local/imports/` root in the appropriate worktree or a documented shared read-only location.

New D2Rust worktrees use `scripts/new-wt.sh`, not direct `git worktree add` creation or a shared mutable `CARGO_TARGET_DIR`. The helper uses the preferred reflink-capable tooling for checked-out files and seeds a separate per-worktree target from an existing warm cache through verified cloning. See `scripts/README.md` for local tool installation, platform fallbacks and apparent-versus-exclusive size measurement limits. Bind to the resulting existing checkout through the host instead of creating a second ordinary checkout through it. Existing worktrees are listed and preserved unless a later migration is explicitly authorized; never remove uncommitted/unmerged work, active workers, local imports or proof artifacts as part of a storage change.
