# Gate 1 client/simulation interface contract

Status: integration draft for Gate 1. Static facade APIs and data-only shapes may be implemented in parallel by assigned crate owners. Gameplay behavior is deliberately separate and reviewed independently.

## Ownership

- `d2s-model`: stable typed state/entity/command/content IDs and versioned models.
- `d2s-content`: content schemas/loaders, hashes and validation, never gameplay logic or media bytes.
- `d2s-sim`: fixed-tick authoritative simulation and read-only accessors. No Bevy or presentation dependency.
- `d2s-client-api`: versioned commands, presentation/UI projections, keyframe/delta validation. It may adapt a read-only `d2s-sim` view; simulation never depends on it.
- `d2s-classic-assets`: local-only validated media/metadata access for classic presentation. It does not supply gameplay stat values or JS bundle fields.
- `d2s-bevy`: Bevy entities, render passes, interpolation, cameras, media playback and layout. It consumes client-api data only.

Arrow notation in docs remains consumption-direction (`A` is consumed by `B`). Do not reverse an interface to introduce a dependency cycle: a simulation owns its authoritative state; a projection reads it through intentionally exposed read-only methods.

## Deterministic clock and ordering

- `Tick(u64)` is one authoritative `1/30 s` step, evidenced by `/src/game/config.ts`. There is no 60 Hz assumption.
- Public systems take explicit game state and optionally one tick's intent. They never receive variable frame-time deltas.
- Hosts accumulate at most `MAX_FRAME = 1/5 s` when selecting fixed ticks. Hosts stop emitting catch-up ticks as soon as a tick leaves `Playing`; paused/level-up/menu time does not advance. Carry and interpolation reset on resume.
- System order is an explicit ordered pipeline, not a list of Bevy plugin schedules.
- Commands have stable contiguous `seq: u32` and nondecreasing `tick` order. Unknown session/generation, duplicate entity/command IDs and malformed payloads are rejected before state changes.
- Cooldowns/timers use the conversion chosen for each mechanic, not float accumulation. Due timers run in stable FIFO order at their declared phase; timer/cooldown overshoot and insertion during phase follow tested semantic fixtures.
- `CardGrace` and other UI milliseconds are presentation concerns, not ticks or RNG inputs.

Detailed current-evidence constraints live in `docs/DETERMINISM.md` and the `db37a026` timing research result. `Game::step_tick()` must work without a window, timer loop or Bevy event loop, allowing semantic and deterministic direct-tick tests on native and WASM.

## Commands/facade

The initial `d2s-client-api` facade is a projection, not another game engine:

```rust
Game::new(initial_state, content, seed)
Game::apply_commands(&mut self, commands) -> Result<CommandReceipt, SimError>
Game::step_tick(&mut self) -> Result<TickOutcome, SimError>
Game::export_save(&self) -> Result<SaveState, SaveError>
```

Inputs use explicit seed values and versioned content/state. Save/status implementations must explicitly say whether the requested state is resumable. Do not invent mid-act checkpoint semantics: the evidenced initial Act I has no resumable checkpoint while a later act can use the reference's act-start behavior versioned deliberately for D2Rust.

Typed commands include a session, generation, target tick, sequence, and optionally the expected UI revision. Mutations require at most state plus a typed command. UI actions never directly inject arbitrary renderer fields. Unsupported actions return an explicit typed error without side effects.

## Seed and random streams

- `u32` is the basic evidence-backed RNG output; identity values in JSON schemas are deliberately bounded to safe integer representations for their format rather than relying on a generic JavaScript number.
- Core RNG uses wrapping arithmetic; add only owned tests sourced from current `simRandom` semantics. Do not copy legacy job/state files.
- Seeded streams have stable names/purposes. Draw counts are part of scenarios for cards, spawn selection, loot, and any reseeding/act begin behavior.
- Cosmetic streams never affect authoritative state or draw counts. Item IDs and other special-purpose streams must not move ordinary gameplay draws. Splitting streams for isolation is a new design decision and needs explicit semantic-fixture migration, not accidental rule reseeding.

## Snapshot versioning and identity

```rust
struct SessionId(u64);
struct GenerationId(u32);
struct PresentationEntityId { slot: u32, generation: u32 };
struct SnapshotId { generation: GenerationId, seq: u64 };
```

- Session changes occur on a new game/load.
- Generation changes on acts, class/hero remounts or any reset requiring presentation identity invalidation. The corresponding generation counter is not a simulation outcome by itself; it is lifecycle metadata.
- Snapshot `seq` starts at 1 per generation, never derives from wall-clock time.
- Stable ordering is `(slot, generation)` for entities and original typed order for visual/event streams.
- IDs do not identify Bevy entities or reference internal pointers/maps by address.

Coordinates use an explicitly converted fixed-point wire encoding that preserves deterministic transport. This imposes no arithmetic/model representation on simulation. Authoritative facing and semantic animation values are included so clients need not infer them from previous-frame mutation detection.

```rust
struct PresentationEntity {
    id: PresentationEntityId,
    kind: EntityKind,
    appearance: AppearanceRef, // interned VisualId + variant, not bytes/path
    position: WorldPos,
    facing: Facing,
    animation: AnimState,
}

struct AnimState {
    semantic: AnimSemantic,
    variant: u16,
    sequence: u32,
    elapsed_ticks: u32,
    duration_ticks: Option<u32>,
}
```

`AnimSemantic` covers state such as idle/move/attack/cast/hit/death/dead/spawn/interaction and can be extended compatibly with versioned discriminants. Client-specific clip/weapon/direction indices are resolved by presentation asset maps, not unvalidated free-form strings in state. Animation completion never causes combat outcomes.

## Frame protocol

```rust
enum FrameBody {
    Keyframe { entities: Vec<PresentationEntity>, ui: Option<UiSnapshot> },
    Delta(Delta),
}

struct FrameHeader {
    schema: u16,
    snapshot: SnapshotId,
    base: Option<SnapshotId>, // None iff keyframe
    tick: Tick,
    tick_duration: TickDuration,
}

struct Delta {
    spawns: Vec<PresentationEntity>,
    motion: Vec<MotionUpdate>,
    appearances: Vec<AppearanceUpdate>,
    retired: Vec<PresentationEntityId>,
    cosmetic_events: Vec<PresentationEvent>,
    ui: Option<UiSnapshot>,
}
```

- Keyframes can initialize everything with no prior world. They are created on lifecycle resets and periodically at deterministic intervals, including before an over-capacity renderer must rejoin.
- Deltas apply atomically only if schema/session/generation/base match and `snapshot.seq == base.seq + 1`; otherwise reject everything and require a keyframe. Never partially apply a delta.
- Same entity appears at most once in motion, appearance or retired per delta. Apply retire → spawn/updates → appearance → cosmetic events → UI.
- UI revisions separate changes to screens/UI commands from visual interpolation. Static UI is not interpolated.
- Cosmetic events provide presentation/audio hints only. They are safe to drop for replay/bots and never determine gameplay state transitions.
- A renderer can read immutable shared buffers without cloning or mutating authoritative state. Publishing/advancing simulation must not wait for rendering or transport acknowledgment.

Generation reset discards entities, animation identities, appearance caches, interpolation buffers, UI revision, and stale commands. A new generation's self-contained keyframe is then required. Boss spawns, new actions and new animation sequences reset presentation-local transitions, but simulation timing continues unchanged.

## Attributes/content

- Simulation content is typed IDs/ranges/rules, including provenance/version hashes. No media paths, pixel buffers or `itemstats.json` `skills` rows are Survivors skill/card definitions.
- `d2s-client-api` may expose semantic `VisualId`s and numeric geometry. Asset paths/raw bytes remain local/host adapters.
- `d2s-classic-assets` validates manifests/pages/shape/provenance and rejects incorrect/missing/unsupported input. It never mutates reference packs or guesses a replacement asset.
- Typed hero/class/weapon-look/mode IDs are resolved through presentation maps. Missing mappings are errors, not a route to unknown sprite substitutions.

## Classic asset geometry and media contracts

The read-only Classic study confirms the following rules that the Gate 1 loader must model (full detail is `6cea05bb`):

- Grid rows are directions; columns are frame indices. `framesPerDirection`, frame width/height and origin match each page/sheet. Anchor derives from origin / frame dimension and empty-frame values are explicit.
- Packed frame records are direction-major with page index, source rect and trim offsets. Supporting multiple pages is required. Initial slice tables use one page but the loader must not globally assume one.
- Pixel-indexed PNG + tRNS and RGBA inputs exist. Palette/tint remapping keeps index 0 transparent. Gear `.bin` media has versioned packed layout and must be validated before indexing payload offsets.
- File/list schema identifiers are semantic IDs, not arbitrary strings for asset filenames. Path construction is relative, uses `/`, and rejects `..`, NUL, roots, drive prefixes and scheme separators.
- Index/timing cross-validation includes per-page area-byte totals and matching frame counts/fps. Missing hash/provenance implies explicit unverified status, not silently current content.

All-read-only media can remain in `.local/imports/` or another explicitly selected ignored path. Native uses an asset root argument/environment. Web uses a same-origin pack URL mapped by the thin host; do not hardcode an install/home path or use an unrestricted static-file bypass.

## Required foundation tests

1. Fixed-accumulator/direct-tick equivalence, capped stalls, pause/resume and stop-on-level-up.
2. Opening tick/card count and between-tick commands, then cooldown-zero first cast on the next eligible tick, with exact currently-evidenced skill values.
3. Timer order/cooldown overshoot and pickup→event→offer ordering.
4. Known RNG vectors/seeds/draw counts; item and cosmetic streams cannot perturb ordinary gameplay.
5. Keyframe/delta round-trip, integer overflow/bounds, out-of-order/base rejection and generation recovery.
6. Save/content version mismatch, impossible claims and explicit unsupported result types.
7. Asset-safe relative-path fixtures, grid/packed-frame/tint tests, hash/dimension failures and source/build mismatch.
8. Deterministic native and WASM semantic outputs; benchmark separately 450+ changed entities and multiple change densities for allocation/buffer growth. Do not pass compilation off as platform acceptance or infer frontend cost from a microbenchmark alone.
