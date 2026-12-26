# Gate 1 client/simulation interface contract

Status: contract candidate for Gate 1 review. It defines data contracts, not an implemented or accepted simulation. Subject to Kimi and DeepSeek review before delegation. No gameplay, replay verification or platform acceptance is claimed.

## 1. Ownership and direction

- `d2s-model`: typed entities/state, IDs, canonical command payloads and `SaveState`. It has no renderer dependency.
- `d2s-content`: numeric/statistical content, content schemas, provenance and loaders. It is not a Survivors skill/card definitions database by itself.
- `d2s-sim`: authoritative fixed-tick simulation and the mutable **host-owned controller** of `Game`. It consumes `d2s-model`/`d2s-content` primitives and owns validation and mutations. It never imports Bevy, `d2s-client-api`, web-host or replay I/O.
- `d2s-client-api`: versioned presentation commands, **read-only** projections, keyframe/delta validators and UI snapshots. It may wrap or re-export model/sim types but does not own canonical gameplay mutations or provide `Game` to Bevy.
- `d2s-classic-assets`: validated local classic media/metadata. It supplies appearance/sprite payloads, not gameplay stat values or archived JS fields.
- `d2s-bevy`: consumes `d2s-client-api` projections plus `d2s-classic-assets` media/metadata adapters. It never sees the mutable `Game` controller or authoritative state.

Canonical ownership:

```text
content → model → sim/controller
client-api/projections + classic-assets → Bevy presentation
```

`A → B` means `A` is consumed by `B`. `A → B` means `A` is consumed by `B`. The required consumption edge is `sim → client-api`; the forbidden reverse edge is `client-api → sim`. Host applications own the controller and route raw input into typed commands; projection adapters read the controller only through designated read-only views.

New-game/load validation failures are typed controller-construction errors and are surfaced by the host, not swallowed by a rendering fallback.

## 2. Tick, commands and step boundaries

The pinned `/src/game/config.ts` defines `TICK = 1/30` (30 Hz), with `MAX_FRAME = 1/5` for host accumulation.

- `Tick(u64)` is a post-step boundary: successful step `N` ends at `N / 30` seconds. `N=0` is initial construction/keyframe state. The first `step_tick` starts at `N=1`.
- Public simulation systems receive state and at most one tick of intent, never variable frame deltas. Hosts accumulate up to 0.2 s per host frame and emit complete ticks. Numeric time units/conversion are documented per mechanic rather than implicitly accumulating `f64`.
- Hosts stop emitting catch-up ticks as soon as a tick leaves `Playing`. Paused/level-up/menu time does not advance; remaining carry and render interpolation reset on resume.
- A direct-tick call when not `Playing` returns a typed `NoAdvance { state }` and does not advance time, timers or RNG.

`CommandEnvelope` owns an explicit deduplication identity:

```rust
struct CommandEnvelope {
    id: CommandId,
    session: SessionId,
    generation: GenerationId,
    target_tick: Tick,
    seq: u32,
    expected_ui_revision: Option<u64>,
    payload: ClientCommand,
}
```

- `target_tick = N` is processed immediately before step `N`. `N=1` is the first gameplay step. A frameObserved at N describes state after those commands and step have run.
- `seq` is contiguous starting at zero per `(session, target_tick)`. Each admitted command stream has one sequencer; client-native sources are ordered by the host before admission. Duplicate `CommandId`s within the session scope are stable rejections or idempotent returns by contract, never silently duplicated actions.
- `GenerationId` increments on each new act/class remount or presentation lifecycle reset. Sequence overflow is a typed error, never wrapping or random reuse. Stale generation/session commands are rejected.
- `apply_commands` validates and enqueues a batch; it does not immediately mutate. Each batch is **all-or-nothing**: if any envelope is invalid, nothing in the batch is queued and `CommandRejection { command_ids, reasons }` reports them. Valid input returns an admission receipt, not a claim the batch has executed.
- Each target must be the next expected tick. Past, future/out-of-order or already-consumed targets return typed `CommandOrder` errors. Scheduled future events use a separately validated typed queue in simulation, not renderer-constructed deadline modifications.
- Optional `expected_ui_revision` is checked by the projection wrapper against the current already-produced UI snapshot. A stale value rejects the command. Presentation widgets never produce hidden mutation paths or mutate authoritative state to make it match.
- Unknown payload variants, state inconsistent with the command and unimplemented actions are explicit typed errors before state changes. `step_tick` applies admitted commands in `(target_tick, seq)` order and advances once.

"Timestamped commands" always means **tick plus typed sequence**, never wall-clock timestamps or UI performance counters. CardGrace and similar UI millisecond guards never advance simulation or consume its RNG.

### Timer/pause discipline

Due timers are evaluated at the stated tick/phase with explicit inclusive expiry and insertion ordering. Same-tick due timers use stable FIFO. Timers scheduled from within the timer phase wait for the correct later phase. Skill cooldowns use explicit decrement/overshoot fixtures instead of accumulating floating time or running through `MAX_FRAME` while paused.

Detailed sequencing research is `/src/game/config.ts`, `/src/game/Game.ts`, `/src/game/simRandom.ts`, `/src/game/effects.ts`, `/src/game/skills.ts`, `/src/game/attack.ts`, `/src/game/experience.ts` and `/src/game/upgrades.ts` in the local `modules.json.gz` kit, with `tools/replay/worker.mjs` confirming direct authoritative fixed-tick updates.

## 3. Save and construction

The host-facing `d2s-sim` controller exposes typed construction/admittance, not a raw state injector:

```rust
Game::new(initial_state, content, seed) -> Result<Game, GameInitError>
Game::apply_commands(&mut self, batch) -> Result<CommandReceipt, CommandRejection>
Game::step_tick(&mut self) -> Result<TickOutcome, SimError>
Game::export_save(&self) -> Result<SaveState, SaveError>
```

A supported resumable save contains the tick and phase, authoritative state, content/save-schema versions, all named RNG stream states and any pending validated scheduled commands. A missing component is an explicit unsupported save result. Do not pretend initial Act I has a resumable checkpoint; the currently evidenced behavior there is no resumable run. Later act-start behavior gets a deliberate new D2Rust version and semantic fixture rather than silently extending Act I.

`d2s-client-api` may re-export inspection of these results, but it never turns save construction/command mutation into a renderer-level operation.

## 4. RNG and content identity

- Core RNG uses wrapping 32-bit arithmetic; original seeded-state is the explicit new-game input, never copied from legacy replay job files.
- `/src/game/simRandom.ts` uses wrapping mulberry32 generation and fmix32-style seed mixing. `actBegan` inputs are the run seed, act and begin count, with versioned fixtures rather than inferred defaults.
- Seeded named domains track name and draw count for seed repro/cases. Special-purpose streams for item IDs (`0x1d5eed`) and Shattered Light (`5951975`) cannot shift ordinary gameplay streams. Cosmetic RNG cannot shift authoritative output or hashes.
- Optional finer-grained stream isolation is a new design migration tested as such; never claim unchanged results without accounting for reference draw ordering.

External text/JSON representations of tick/seed/counter IDs must use a safe explicit encoding. For this reference-to-Rust contract, values stay within defined numeric bounds. Identity counters are not hostile arbitrary-precision guesses; overflow is a typed error.

## 5. Presentation identity and keyframes

```rust
struct SessionId(u64);
struct GenerationId(u32);
struct PresentationEntityId { slot: u32, generation: GenerationId };
struct SnapshotId { session: SessionId, generation: GenerationId, seq: u64 };
```

`SessionId` changes on a fresh game/load. `GenerationId` increments when an act/class/reset requires replacement of all presentation lifetimes. These IDs are lifecycle metadata, not gameplay outcomes and must match exactly. Slots are allocated monotonically within a generation and never reused within it; their tombstones survive to generation reset, preventing ABA ambiguity. Overflow is explicitly an allocation error. IDs never become Bevy handles or pointer addresses.

Snapshot numbers start at 1 for each generation and increase by **one for every published frame**, including empty frames and keyframes. They do not derive from wall-clock time. Position/coordinate transport uses an explicitly converted and bounded fixed-point encoding with defined rounding; this is a wire/compat requirement reviewed separately from each sim's numeric rule.

Presentation entities carry stable visual IDs, valid variants, semantic animation, current facing, position and timing:

```rust
struct AnimState {
    semantic: AnimSemantic,
    variant: u16,
    sequence: u32,
    elapsed_ticks: u32,
    duration_ticks: Option<u32>,
}
```

Core animation semantics include idle/move/attack/cast/hit/death/dead/spawn/interact and are versioned discriminants. Human-facing weapon, direction and clip mappings belong in presentation asset resolution, not ad-hoc raw strings. Presentation changes do not cause combat results.

## 6. Frame protocol and recovery

```rust
struct FrameHeader {
    schema: u16,
    snapshot: SnapshotId,
    base: Option<SnapshotId>, // None iff keyframe
    tick: Tick,               // post-step boundary
    tick_duration: TickDuration,
}

struct Keyframe {
    entities: Vec<PresentationEntity>,
    ui: UiSnapshot,           // screen None, or complete current UI; never "unchanged"
}

struct Delta {
    spawns: Vec<PresentationEntity>,
    motion: Vec<MotionUpdate>,
    appearances: Vec<AppearanceUpdate>,
    retired: Vec<PresentationEntityId>,
    cosmetic_events: Vec<PresentationEvent>,
    ui: Option<UiSnapshot>,   // None means no change from last keyframe/full UI revision
}
```

A keyframe can initialize everything absent any prior input. New lifecycle generations produce them at reset and every 300 ticks thereafter (an initial bounded cadence to revise by measured integration results). A self-contained keyframe always carries whole UI even if that UI is the explicitly empty `UiScreen::None`.

For a valid delta the reader requires matching schema/session/generation/base plus `snapshot.seq == base.seq + 1`. Every structural and semantic invariant is validated before applying any part. Wrong base, missing history, wrong generation or invalid data rejects all candidate changes and latches `needs_keyframe`.

Recovery:

- Non-adjacent or expired base means discard pending deltas and request/mandatory await a self-contained keyframe. Do not fill gaps with guessed history.
- A self-contained valid keyframe clears `needs_keyframe`, resets the accepted base and permits normal deltas afterward. Replaying an identical accepted frame (schema/session/generation/hash-match) is idempotent. A stale frame or an update to an unknown existing entity, duplicate spawn or retire is rejected.
- Each entity appears at most once across all `spawns`, `motion`, `appearances` and `retired` in one delta. `spawns` cannot coexist with any later motion/appearance entry for that entity in the same delta; replacement instead allocates a fresh slot so there is no alias. An existing entity carries changed movement/state/appearance through **one canonical `EntityUpdate`**: `{ position: Option<...>, facing: Option<...>, animation: Option<...>, appearance: Option<...> }`. Optional facets are nested in this one frame entry; multiple updates for one entity in the same emission are invalid.
- Replacing an old slot always allocates a **fresh slot**. Retired-slot reuse is allowed only after generation reset, when stale session/generation checks make the new identity unambiguous.
- Apply retire → spawn/updates → appearance → cosmetic events → UI only after full validation. Cosmetic events retain their explicit source order and are droppable presentation/audio hints, never game state transitions.
- FPS-independent reader interpolation resets on session/generation changes and on animation sequence changes. UI revisions never interpolate.

## 7. Bounded immutable buffers

Every assignment publishes a complete immutable buffer/owner handle. Writers cannot mutate a published allocation, and readers cannot observe partial history. Controller advance never waits for rendering, a reader acknowledgement or a GPU fence.

Producer retains at most 256 historical frames by default. Consumer-visible cursor lag beyond that bound is lost history, so producer **must publish a complete fresh keyframe immediately** rather than emitting an indelible unrecoverable delta. Eviction discards the oldest committed frame only if it is not being read; readers with an expired base latch `needs_keyframe`. Sequence allocation still advances for every published frame to preserve strict-base verification.

These are reviewed starting limits, not a promise of performance or an instruction to uncap memory. Alternative frame-lag limits or reusable pool strategies require measured integration evidence plus review. Missing keyframes/overflow/resource exhaustion produce typed failure rather than leaked growth, unchecked aliasing or assumed renderer coordination.

## 8. Classic asset and presentation mapping

Simulation content includes IDs/ranges/rules with content hashes, not media paths or pixel buffers. `itemstats.json.skills` is Diablo II/legacy metadata, not Survivors skill/card definitions. `d2s-client-api` supplies semantic `VisualId`/geometry; host-local presentation maps connect those to validated local asset paths.

`d2s-classic-assets` verifies direction-major grid/packed frames, page/source/trim rects, frame/animation dimensions, per-page RGBA area totals, frame counts/fps, palette remap index 0 transparency, valid packed gear layout, source hashes/versions and manifest relative URIs. It supports multi-page records, indexed PNG+tRNS and RGBA inputs. It never substitutes unknown media or turns existing media into new semantic content.

Path construction is relative with `/` and rejects root/drive/scheme/absolute components, `..`, NUL and backslash. Native pack roots are explicit CLI/environment selection, not hardcoded home paths. Web packs use an explicitly mounted same-origin URL prefix, never an unrestricted static filesystem route.

Missing required content is a typed `MissingRequiredContent` failure at a defined boundary. Excluded snapshot groups cannot be silently replaced by fabricated manifests, guessed sprites or omitted behaviors. Provenance-less data is for local inspection only; `UnverifiedContent` cannot be treated as a verified input.

## 9. Validated repository evidence

Use source packet/module evidence directly, rather than bare worker request IDs:

- `d2-survivors-web/extracted/desktop/dist/replay-kit/modules.json.gz`: `/src/game/config.ts`, `/src/game/Game.ts`, `/src/game/skills.ts`, `/src/game/simRandom.ts`, `/src/game/effects.ts`, `/src/game/attack.ts`, `/src/game/experience.ts`, `/src/game/upgrades.ts`, `/src/game/resume.ts`, `/src/game/runSave.ts` and `tools/replay/worker.mjs`.
- `d2rs/web/hero3d/hero3d.js`, `actor-runtime.js`, `actor-registry.js`, `gear3d.js`, `d2rs/web/enemies3d/enemies3d.js`: coordinate mapping, clip/weapon semantics, calibration, bone attachment and pooling. Reference only, not Bevy code to copy.
- Current pinned game wiki pages and fresh local extraction provenance in `.local/imports/`: numerical/statistical facts plus media-only input distinctions. Do not confuse D2 data tables with Survivors-specific rules, or D2R-only groups with a classic source.

Warp research results `db37a026-f197-4825-8401-9e533396a768` and `6cea05bb-9432-46e7-9e82-93bd58257d4a` also document the evidence and proposed new design. They are reports about the above sources, not runtime references or legacy code imports.

## 10. Required foundation tests

1. Fixed-accumulator/direct-tick equivalence for jitter, cap-exceeding stalls and three ordering classes; next-tick/post-step details including the initial tick-zero frame.
2. Opening tick/card offer, between-tick card command, next eligible cooldown-zero cast, pause/carry reset and direct non-playing no-advance outcomes.
3. Due timer ordering/overshoot, card/pickup/event sequencing and timer insertion during an active timer phase.
4. Known RNG vectors/seeds/draw counts and special/cosmetic-stream isolation.
5. Command deduplication/admission/all-or-nothing failures, target ordering, sequence overflow and save-version/content-version mismatches.
6. Keyframe initialization, idempotency, delta order, duplicate/spawn/unknown-entity and stale-session rejection, generation recovery and mandatory-keyframe capacity recovery.
7. Cursor lag/eviction/allocation integrity proving published buffers do not mutate and capped producers recover without waiting for readers.
8. Asset-safe relative paths, grid/packed/tint/dimension/hash validation, actual local PNG/Packed `.bin` smoke where allowed, and blocked missing/provenance-mismatched data.
9. Deterministic native and WASM outputs. Separately benchmark 450+ changed actors at several densities and recovery rates, measuring bytes, allocations, retained capacity, recovery latency and p50/p95/p99. Compile success alone is not platform acceptance or proof of frame-rate performance.
