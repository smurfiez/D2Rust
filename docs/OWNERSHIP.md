# Ownership and dependency DAG

The integration parent assigns exclusive write scopes per thread. A worker must never guess ownership from directory names alone; its prompt is authoritative.

## Integration-owned unless explicitly delegated

- Root `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml`, `AGENTS.md` and this DAG
- Cross-crate interfaces and shared save/content formats before they are frozen
- Common `lib.rs`/`mod.rs` files that re-export assigned modules
- `docs/OWNERSHIP.md`, `docs/COVERAGE.md`, `docs/SWARM.md`
- Plan task statuses and accepted gate reports
- Final integration branches and merges

## Allowed dependency direction

```text
d2s-content ───────────────┐
                           ▼
d2s-model → d2s-sim → d2s-client-api
                           ├→ d2s-classic-assets
                           ├→ d2s-bevy → apps/d2s-desktop + apps/d2s-web
                           └→ /Users/smurf/games/D2RustReplay (separate private repo, later)
               
d2s-enhanced-d2r (optional) may depend on client-api and D2R asset adapters.
Simulation crates never depend on Bevy, web-host, a renderer or replay I/O.
Replay/server code belongs in sibling private repos, never in this public client repo.
The public repo can expose versioned client simulation interfaces for a private replay repo to consume.
```

The raw crate skeletons are not all created in Gate 0. Each owner creates its assigned crate and does not touch shared registrations; the integration parent updates root manifests/lockfile while merging accepted branches.

## Initial dependency gates

1. **Gate 0:** repository, build/reference pin, behavior inventory, fixture schema, ownership DAG.
2. **Gate 1:** model/content/sim contracts; client snapshots/deltas; native/web Classic spike.
3. **Gate 2:** one complete offline Classic run with save/load and deterministic command reproduction.
4. **Gate 3:** parallel shared combat/world/item/class/act/mode behavior.
5. **Gate 4:** complete Classic client and real platform coverage.
6. **Gate 5:** new-engine recording and replay verification.
7. **Gate 6:** optional Enhanced D2R presentation without delaying Classic.

Shared schema/API changes must finish and be reviewed before dependent waves start. Content-only balance work should not require simulator interface changes. Conflict-prone shared files are not made concurrent simply to increase agent count.

## Build capacity

Worker worktrees and target caches consume substantial disk/RSS. The integration parent must account for machine resources and provider limits before choosing wave size. A target of 24–48 writers is a post-vertical-slice maximum, not a requirement to run uncontrolled compiles or overlap ownership.
