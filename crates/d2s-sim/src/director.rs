//! Bounded initial Normal Act I / Blood Moor spawn-director foundation.
//!
//! This module is a new, typed, deterministic Rust implementation of the **opening Normal
//! Blood Moor field** of pinned D2 Survivors `20261224.1` / `b9cdbd537`. It is a bounded
//! foundation for the integration parent to connect after its live combat phases. It is
//! **not** a complete Act I, a complete area generator, or a claim that the full early
//! roster is playable.
//!
//! # Evidence (read-only, never executed or embedded)
//!
//! Evidence modules are pinned `replay-kit` modules at build `20261224.1`, commit
//! `b9cdbd537` (`/Users/smurf/games/d2-survivors-web/extracted/desktop/dist/replay-kit/
//! modules.json.gz`, compressed gzip file SHA-256
//! `b317035255d16a886050fce964310a0ff930fe4efed8d4fea0e7f31f2c708d4f`; the digest covers
//! the compressed gzip bytes, not the decompressed module JSON; 473 modules). Numeric monster facts come from the ignored build-matched snapshot
//! `.local/imports/classic-sorceress-a1-0-2m/snapshot/monster-catalog.json`
//! (SHA-256 `08115ef44c636c395b7b98c602afd1c23734cb6114ce6e1aa0516d3e51ae81ea`) and are bound
//! to the two accepted rows through `d2s_content::encounter::MonsterOpeningRow`
//! (validated by `MonsterDefinition::from_opening_row`).
//!
//! - `acts/act1.ts`: phase 1 is Blood Moor (`until: 1` minute) with roster
//!   `["fallen1", "fallen1", {id: "fallenshaman1", weight: 0.5}, "quillrat1", "zombie1"]`;
//!   first event `at: 55` is super unique `corpsefire` (`monster: "zombie1"`).
//! - `acts/index.ts`: `ACT_LENGTH = 6 * 60` (360 s), `CHAMPION_EVERY = 90`,
//!   `phaseAt` is `phases.find(p => minute < p.until) ?? last` (strict `<`, so an exact
//!   phase boundary belongs to the next phase), and a champion event is inserted at each
//!   90 s multiple that has no event already.
//! - `stage.ts`: `Director.batchTimer`/`propTimer` cadence, `startAct` reset fields,
//!   constructor's five initial scenery props, `update` order (top-up spawns before events,
//!   then `placeProps`), `spawnPack`, `pickMonster`/`weighted`/`between`, `randomProp`,
//!   `propTimer`/`placeProps` (`PROPS = 10`), `SECTORS = 8`, `RING_AIM = false`.
//! - `field.ts`: `OPENING = 25`, `PER_MINUTE = 13`, `FLOORS = [[8, 80], [45, 90], [60, 110],
//!   [70, 115], [80, 125]]`, `PEAK_MINUTE = 5`, `ACT_I_OPENED = 2`, `CONTINUED_FROM = 2`,
//!   `LEFT_BEHIND = 2`, `FIRST_FLOOR = 8`, `FIRST_RANGED = 2`, `RANGED_FROM = 30`,
//!   `GENTLE = 60`, `RANGED_SHARE = 1/3`, `RANGED_FLOOR = 30`, `rangedCap`,
//!   `openingFloor`, `openingRangedCap`, `openingBatch`, `rangedFull`, `fromAfar`,
//!   `countField`, `keepsDistance`.
//! - `bestiary.ts`: `FIELD_LONE = {fallen1, scarab1}` forces group `[1, 1]`;
//!   `fromCatalog` group/party/minions (`party ?? [0,0]`, `group` fallback `[1,1]`),
//!   `partyKinds` = `minions.slice(0, max(party))`, `fieldPack` (group roll, then per
//!   member a party roll only when minion kinds exist; member 0 always, further members
//!   while spawned count `< budget`), `packDebt`, `BEHAVIOUR_BY_AI.FallenShaman = "shaman"`,
//!   and `KEEPS_DISTANCE` containing `"shaman"` and the ranged behaviour.
//! - `enemies.ts`: `offscreenPoint(world, angle = simRandom()*2π, extra = 40)` places at
//!   `player + cos/sin(angle) * (spawnReach(view, angle) + extra)`; `spawnEnemy` consumes one
//!   `simRandom()` draw for `skillCooldown` (unless the AI is `andariel` or an `egg`).
//! - `simRandom.ts`: `SimRandom` mulberry32 with wrapping state and `actBegan(act, given)`
//!   reseed `state = mix(seed ^ mix(imul(act + 1, 2654435761) ^ mix(imul(times + 1,
//!   2146121005))))`; `newWorld` sets `state = seed`; `Game.reset` constructs `Director`
//!   (initial scenery draws) and then `enterAct` calls `world.random.actBegan(actStream())`
//!   where `actStream()` for Act I is `1 * ACTS.length + 0 = 5`. Special streams
//!   (`item_id`, `shattered_light`) are derived apart and never consumed by the director.
//! - `difficulty.ts`: `densityClock(world) = clamp(world.time - world.actStart, 0, 360)`,
//!   `phaseMonsters` returns the phase roster unchanged on Normal, `continuedRun = false`
//!   for a fresh Normal run, and `playersAt` for Normal is
//!   `min(4, 1 + floor(actTime * 4 / 360))` (the 1:30 gate from 1 to 2 players).
//! - `Game.ts`: `stepWorld` increments `world.time += dt` before `director.update`; the
//!   director phase runs before enemies/skills; `Director` is constructed before `enterAct`.
//! - `reach.ts`/`config.ts`: `VIEW_HEIGHT = 600`, `FIELD_VIEW = {halfW: 600*16/9/2, halfH: 300}`,
//!   `FIELD_RADIUS = hypot(halfW, halfH)`, `MAX_ENEMIES = 450`, `TICK = 1/30`.
//!
//! # What is source-only vs a new-engine numeric decision
//!
//! Source-only (preserved as typed rules, checked by tests):
//! pool order/weights, group/party/minion sizes, `fromAfar` classification, field floor/
//! ranged-cap/batch formulas, phase and event timing, RNG draw order and counts (including
//! scenery), monotonic producer timers, cap boundaries (`ranged >= cap` inclusive),
//! weighted selection first-match order (`roll -= w; roll < 0`, equality goes to the next
//! entry), `phaseAt` strict `<`, and `spawnEnemy` consuming one `skillCooldown` draw.
//!
//! Explicit new-engine numeric decisions (NOT JavaScript/f64 bit parity):
//! - Authoritative time is the fixed 30 Hz tick index. Second comparisons are exact
//!   rational `tick / 30`; `Math.round` of a non-negative value is exact integer
//!   round-half-up `floor(num/den + 1/2)`. Timers are exact ticks (`1 s = 30 ticks`).
//! - Angles: one gameplay draw `raw` maps to a Q16.16 [`Turn`] by its top 16 bits
//!   (`floor(raw / 2^32 * 65536) = raw >> 16`). The direction is
//!   [`UnitVector::from_turn`] (deterministic quarter-wave table, error <= 1 raw unit).
//!   There is no JS `atan2`/`sin`/`cos` emulation. On Normal the source's `fieldAngle`
//!   short-circuits `RING_AIM = false || difficulty === "normal"` to
//!   `simRandom() * 2π`; the 8-sector `ringAngle` logic is **not** on the Normal path and
//!   is not used here (the `SECTORS = 8` tie rule is documented but unreachable on Normal).
//! - Coordinates: Q16.16 world units. The canonical source view is the 16:9 field view of
//!   D2's 600 units (`halfW = 1600/3`, `halfH = 300`); on that view `spawnReach(view, angle)`
//!   equals `FIELD_RADIUS` for every angle because `viewEdge <= FIELD_RADIUS` with equality
//!   only at corners. The engine fixes that canonical 16:9 field so a host screen/graphics
//!   profile can never change simulation positions or RNG. `FIELD_RADIUS` rounded to
//!   Q16.16 is `FIELD_RADIUS_RAW = 40_102_701` (`611.918658... * 65536`,
//!   source formula `sqrt(1600^2 + 900^2) / 3`), and `FIELD_SPAWN_RADIUS_RAW =
//!   FIELD_RADIUS_RAW + 40 * 65536 = 42_724_141`. A wider/narrower live screen in the source
//!   can differ; this is an explicit screen-independent engine rule.
//! - Pack offsets: source `(rand - 0.5) * width`; new engine
//!   `centered_offset_raw(raw, width) = round((2*raw - 2^32) * width / 2^17)` Q16.16 raw
//!   units (nearest, ties away from zero). Widths are source `50x40` for a group member
//!   and `70x50` for a party member.
//! - Scenery radial jitter: source `120 + rand*160` (initial) and `40 + rand*300`
//!   (placeProps `extra`, which is the *entire* `offscreenPoint` third argument: radius is
//!   `FIELD_RADIUS + 40 + rand*300 = FIELD_SPAWN_RADIUS_RAW + rand*300`; the default 40 is
//!   never added twice). New engine converts `rand * units` to Q16.16 by nearest rounding.
//! - Initial facing of an ordinary actor: source `spawnEnemy` has `direction: 0` and no
//!   heading and only faces on its first chase tick; [`MonsterActor::spawn`] requires a
//!   continuous unit facing, so this layer explicitly carries the outward radial spawn
//!   direction `UnitVector::from_turn(spawn_turn)` as a documented engine decision.
//! - Host art readiness is assumed always ready (as in the source's lockstep mode), so no
//!   draw or timing depends on asset loading, `performance.now()`, or screen state.
//! - `playersAt` is carried on each spawn request; in the bounded window (< 55 s) it is
//!   always 1, so the baseline `MonsterDefinition` from the verified Normal level-1 row is
//!   exact and no scaling is applied here.
//!
//! # Fresh constructor precondition
//!
//! [`Director::start_normal_act_i`] models the source's fresh-run creation point: in
//! `Game.reset` the `Director` constructor runs before `enterAct`'s `actBegan(5, None)` and
//! before the first opening hand (three card-tree gameplay draws) or any other gameplay
//! draw. It therefore **requires a fresh Normal Act I `RngStreams`**:
//! - gameplay draw count is exactly `0` (no preexisting `simRandom()` draws),
//! - the gameplay per-act begin map is empty (no act has begun yet),
//! - gameplay seed equals `run_seed` and gameplay state equals that fresh seed.
//!
//! Failure is typed and checked before any staged clone, draw, `actBegan`, or director
//! mutation: [`DirectorError::PreexistingGameplayDraws`] (with the found draw count),
//! [`DirectorError::PreexistingActBegin`], [`DirectorError::RngGameplaySeedMismatch`] or
//! [`DirectorError::NonFreshGameplayState`]. The complete `RngStreams` snapshot is left
//! byte-for-byte unchanged (no draw consumed, `begun` unchanged, item-id/Shattered Light
//! untouched). Already-advanced gameplay state cannot be reused by the constructor.
//!
//! The unused `item_id` and `shattered_light` streams may carry their own states/draw
//! counts and are preserved bit-for-bit by construction; only the gameplay stream is drawn (20
//! scenery draws) and then begun. Callers with preexisting gameplay draws (for example a
//! late constructor call after the opening hand) must restore a saved world from
//! [`DirectorCheckpoint`] with [`DirectorCheckpoint::into_parts_with_actors`] instead of
//! reconstructing; the constructor deliberately rejects rather than persisting an offset
//! that checkpoint verification cannot attribute to construction.
//!
//! # RNG draw sequence (exact evidence)
//!
//! Construction (`Director::new` in `Game.reset`, before `enterAct`):
//! 1. `Director` ctor places 5 initial props (`PROPS` scenery): each draws
//!    angle, radius, `randomProp`, `spawnEnemy` `skillCooldown` = 4 draws, 20 draws total
//!    from the gameplay stream at its pre-act state (`state = run_seed`).
//! 2. `enterAct` calls `world.random.actBegan(5, None)` which resets the gameplay state to
//!    the act stream (`begun[5] = 1`); the 20 draws remain in the engine draw counter.
//!
//! Per tick (source `Director.update`, then `placeProps`):
//! 3. Top-up/batch spawn loop: at most 8 tries; each try consumes 1 weighted-pick draw;
//!    a held ranged pick (`fromAfar && ranged >= cap`) consumes only that pick draw;
//!    an accepted pack consumes 1 `fieldAngle` draw, then `between(group)` (1),
//!    then `between(party)` (1) when minion kinds exist, then per spawned member/follower
//!    2 offset draws + 1 `spawnEnemy` `skillCooldown` draw (3 each).
//! 4. `placeProps` runs on its 1 s timer; each prop placed consumes 4 draws in order
//!    `extra radius` (third argument evaluated first), `angle` (default parameter),
//!    `randomProp`, `skillCooldown`. On tick 1 the 5 constructor props count as breakable,
//!    so 5 more are placed to reach `PROPS = 10` (20 draws); afterwards none while the 10
//!    remain. This is the exact evidence for the "20 extra draws"; do not add more.
//! 5. No other gameplay draws happen in the bounded window (no per-entity, camera, cosmetic
//!    or item draws). Item ids and Shattered Light stay on their separate streams.
//!
//! # Bounded supported window and explicit unsupported encounters
//!
//! The bounded state starts at tick 0 (fresh Normal Act I, Act time 0 s, hero at the
//! supplied position) and can commit ticks `1..=1649` (Act time `< 55 s`). At tick 1650
//! (Act time 55 s) `act1.ts` fires its first event, super unique `Corpsefire`, which needs
//! boss/minion mechanics that are not implemented; the step returns
//! [`UnsupportedEncounter::ScheduledEvent`] and rolls back completely. The 1:00 phase
//! change (Cold Plains), batches (`openingBatch` at 60 s), elite/champion packs (`GENTLE`),
//! `/players` 1:30 gate (and later scaling), and every later Act I event/phase/boss are
//! outside this module (see [`act_one_phase_at_tick`], [`normal_opening_batch_at_tick`],
//! [`normal_players_at_tick`] for the audited formulas, not claimed as implemented).
//!
//! The Blood Moor pool is never filtered to the two playable monsters. All five weighted
//! roster entries are kept; `fallenshaman1` and `quillrat1` are legal picks. Before 30 s
//! `openingRangedCap = 0`, so such picks are held (`rangedFull`) exactly as the source
//! says: no spawn and only the pick draw is consumed. From 30 s the cap becomes 2; if a
//! ranged candidate would actually spawn (`ranged < cap`) this module returns
//! [`UnsupportedEncounter::PoolMonster`] and rolls back the whole step. A deterministic
//! seed/removal scenario that happens to choose only `fallen1`/`zombie1` can therefore run
//! past 30 s without claiming the full roster is supported.
//!
//! Explicit boundaries that are not implemented here: full-area terrain/scenery/collision/
//! walls; breakable prop actors and their destruction (scenery placements are returned as
//! explicit typed [`ScenerySpawnRequest`] values and their live count is tracked for the
//! `PROPS` cap, never silently dropped); offscreen relocation/recycle (`leftBehind` in
//! `enemies.ts`, which also draws `simRandom`); separation/knockback/stationary effects;
//! ranged/caster/shaman AI, raising, missiles, Elites/champions/uniques/super uniques/
//! bosses, rings/swarms; gold/item/potion drops and chests; kill pace/elite pack accrual;
//! `/players` scaling; act transitions and saves beyond this bounded director checkpoint.
//!
//! # Integrating with the parent controller
//!
//! - Construct once per fresh Normal Act I with [`Director::start_normal_act_i`] and the
//!   same fresh, **zero-gameplay-draw** `RngStreams` the world owns: this performs the 20
//!   pre-act scenery draws and the `actBegan(5, None)` reset in source order. It rejects
//!   typed if gameplay already has draws/act-begins or a non-fresh state, leaving RNG
//!   byte-identical. Call it before the first opening-hand draw. Do not call it on a
//!   resumed/continued run.
//! - Run [`Director::step`] at the source's director phase position (after hero movement,
//!   before enemies/skills in `Game.stepWorld`), or, for a parent that connects after its
//!   combat phases, pass the hero position and first call [`Director::remove_actor`] for
//!   actors killed/compacted since the previous tick. The set of live actors at the call
//!   is what source `countField` would count; removal never frees or reuses an id.
//!   **Tick 1 must be stepped before any opening-hand or other gameplay draw** (history
//!   validation requires the tick-1 start at exactly 20 draws); later director steps may
//!   start after any number of legitimate intervening world-phase draws (for example the
//!   opening hand's three draws, which make tick 2 start at 71), recorded in the audited
//!   step history and bounded by the total-draw ceiling. See "Scope of the director's
//!   history audit" below: this is a consistency audit, not authentication of other
//!   world-phase draw history.
//! - Map each [`SpawnRequest`] to a bounded `MonsterActor` through the validated
//!   [`DirectorContent::definition`] with the request's id, position and facing. Scenery
//!   requests are explicit breakable placements, not ordinary actor requests, and allocate
//!   no `MonsterId`.
//! - Before a quiescent checkpoint, call [`Director::sync_quiescent_context`] with the
//!   current world `RngStreams` and the live authoritative `&[MonsterActor]` list; then
//!   create [`DirectorCheckpoint::new`] / restore with [`DirectorCheckpoint::validate_against`].
//!   Removing killed actors/scenery goes through [`Director::remove_actor`] /
//!   [`Director::remove_scenery`]; `MonsterActor` itself is read-only to this module.
//! - Resume/restore a saved world only with [`DirectorCheckpoint::into_parts_with_actors`]
//!   (director + exact RNG + authoritative `MonsterActor` snapshot preserving health,
//!   animation clocks, cooldowns and chill). There is deliberately no actor-dropping
//!   `into_parts`; never rerun [`Director::start_normal_act_i`] on load.
//! - Checkpoint and restore [`DirectorCheckpoint`] (director plus exact `RngStreams` and
//!   authoritative `MonsterActor` snapshot) together; resuming must continue at the next
//!   tick with the same RNG snapshot, actor positions and high-water ids, never calling
//!   construction again. `DirectorInit::initial_scenery` / `DirectorStepOutcome::scenery`
//!   are spawn/placement requests; the persisted authoritative scenery list is
//!   [`Director::scenery`] (reconcile live world props by `SceneryId`, never respawn the
//!   whole list on load and never drop it to empty).
//!
//! # Scenery persistence and authoritative-world coherence
//!
//! `placeProps` uses the **entire** extra margin `40 + rand*300` in `offscreenPoint(world,
//! undefined, 40 + rand*300)`: because [`FIELD_SPAWN_RADIUS_RAW`] already contains the
//! default 40-unit margin, the placed radius is `FIELD_SPAWN_RADIUS_RAW + round(rand*300)`
//! (no second 40). RNG draw order/count and resulting states are unchanged by this numeric
//! correction.
//!
//! The director persists its own live breakable scenery records (with monotonic
//! [`SceneryId`], origin, radius, turn, draw and tick metadata): constructor placements are
//! ids `1..=5` at tick 0, `placeProps` placements start at id `6`. A tick-0 or later
//! checkpoint therefore never loses initial scenery and never re-spawns or re-draws it.
//! [`Director::remove_scenery`] is the controlled removal for a broken prop, and
//! `PROPS = 10` spacing counts the persistent list.
//!
//! **Tick-0/tick-1 completeness, audited step history and allocation provenance
//! (schema 4):**
//! - A tick-0 checkpoint must hold exactly the five live `Initial` scenery records with ids
//!   `1..=5`, zero removed ranges, zero actors/packs and zero monster/pack allocations, and
//!   the RNG binding must be exactly the fresh construction point (20 draws at the
//!   `actBegan(5)` state). Each live initial record is checked against the deterministic
//!   20-draw constructor sequence re-derived from the bound `run_seed` (kind, quantized
//!   turn, radius, `skillCooldown` draw) and the persisted `initial_hero_position`. Empty
//!   or partial tick-0 scenery, or in-range field/position forgeries, fail typed
//!   (`InitialSceneryIncomplete`, `InitialSceneryContentMismatch`), so a tick-0 reload
//!   always resumes the golden tick 1 (five placements ids `6..=10`, 68 draws) rather than
//!   re-placing ids `6..=15` with 88 draws. A tick-0 downgrade of an advanced world is
//!   rejected because the binding draws/state no longer match the fresh point.
//! - Prop destruction with [`Director::remove_scenery`] is modeled from tick 2 onward. At
//!   tick 0 and tick 1 the deterministic constructor/tick-1 props must remain intact (no
//!   tick-0 or tick-1 removals are accepted), so a tick-1 checkpoint holds exactly the
//!   five `Initial` ids `1..=5` and the five tick-1 `placeProps` ids `6..=10`, with
//!   cumulative scenery `10`, no tombstones and matching draw state. Empty/partial initial
//!   scenery, missing placed records, copied/forged placed ids (for example copies
//!   `11..=20`) or in-range field/position forgeries fail typed
//!   (`InitialSceneryIncomplete`, `TickOneSceneryIncomplete`,
//!   `SceneryProvenanceMismatch`). Tick 1 always fills the live props to `PROP_CAP`
//!   (ten), and since removal is rejected at ticks 0 and 1, tick 2's recorded
//!   `scenery_live_before` must be exactly `10`; a history claiming fewer (implying an
//!   illegal pre-tick-2 removal) fails typed even when later removals are legal and the
//!   final live set is consistent. From tick 2 onward removals and replacements at the
//!   next `placeProps` second (tick `1, 31, 61, ...`) are supported with monotonic ids,
//!   and later ticks may start with fewer live props after those legal removals.
//! - Every committed tick is recorded in [`Director::step_history`] (`StepRecord`: tick,
//!   hero position, start/end gameplay draws, alive/ranged/scenery-live before, cumulative
//!   counters, owed and held flag). Validation replays **every** tick from the RNG state at
//!   its recorded `start_draws` (the gameplay state is a pure function of draw count from
//!   the fresh act begin) and requires exact draw delta, allocation counts, cumulative
//!   counters, owed and held flag, and the draw chain (`tick 1` starts at exactly 20 draws
//!   before the opening hand; each later tick's start draws are >= the previous end draws
//!   and <= the bound RNG snapshot draws, bounded by [`MAX_TOTAL_BOUND_DRAWS`]).
//! - Live-count history is closed against the checkpoint's final live sets. For every
//!   tick `k`, `alive_before` must be >= the number of **final live actors** with
//!   `spawned_tick < k` (they existed at tick `k`'s start and were never respawned or
//!   tombstoned), `alive_before <=` the previous recorded live-after, and
//!   `scenery_live_before` is bounded the same way by final live scenery with
//!   `spawned_tick < k` and the previous live-after. After the last tick the final live
//!   actor/scenery counts must not exceed the last history live-after counts (only removals
//!   may follow). This rejects restoring an older live actor/prop snapshot while clearing
//!   its tombstones and keeping an undercounted `*_before` (impossible `countField`), and
//!   likewise over-cap hidden scenery; legitimate removals remain supported.
//! - Fresh tick 0 requires `owed == 0` and `ranged_held == false` directly at validation and
//!   deserialization (not only when tick 1 is replayed).
//! - Cumulative allocation counters `monster_allocated`, `pack_allocated`,
//!   `scenery_allocated` (starts at 5) are persisted independently of live tables and
//!   satisfy `next_* == *_allocated + 1`; removals never decrement them. Every allocation
//!   is live or recorded in a merged, sorted, non-adjacent [`RemovedRange`] ledger
//!   (`monster_removed`, `pack_removed`, `scenery_removed`), and live IDs plus removed
//!   ranges must partition `1..=allocated` with no gap, overlap, duplicate or out-of-range
//!   entry. Removing all actors/scenery therefore keeps the high-water and can never
//!   reissue ids; `next_* = 1/1/6` after pruning is rejected. Counters may only be
//!   *advanced* beyond the audited step-history high-water together with matching
//!   tombstones (used for boundary tests; this cannot reuse ids), never lowered; at tick 1
//!   they must equal the audited first tick exactly. Live packs, actors and placed scenery
//!   are additionally checked against the replayed provenance (anchor, kind, membership,
//!   spawn tick, placement position/kind/turn/radius/draw) so records cannot be substituted
//!   independently of the history. Timers must also match the 30-tick cadence for `ticks`.
//!
//! **Scope of the director's history audit (and world-draw qualification):** the audit
//! above validates a coherent director history against a caller-supplied quiescent
//! `RngStreams` snapshot and authoritative actor list: for the recorded step intervals it
//! re-derives every director draw (selection, packs, positions, `placeProps`), allocation,
//! cumulative counter, owed/held state, draw delta and live-count relation, so with the
//! same recorded RNG snapshot and history, erased/rewound counters, forged scenery, or
//! older surviving actors undercounted by `alive_before`/`scenery_live_before` fail typed
//! (`StepHistoryInvalid`, `StepReplayMismatch`, provenance errors). It does **not**
//! authenticate gameplay draws consumed by other world phases between director ticks.
//! Because the gameplay generator state is a pure function of its draw count, legitimate
//! world-phase draws (opening-hand card draws, monster/skill phases, etc.) change the
//! RNG state a later director tick starts from and therefore legitimately alter that
//! tick's selection: the same public API can reach, for example, a tick 2 starting at 71
//! draws after the three opening-hand draws or at a larger draw count where all picks are
//! held and a tick allocates nothing. A checkpoint whose recorded start/end draws and RNG
//! snapshot describe such a reachable alternate draw sequence is a valid alternate
//! history, not proof of tampering (any intervening draw count up to the bounded delta and
//! total-draw ceiling may be legitimate). Cross-phase tamper resistance (binding known
//! opening-hand/monster/skill draw phases and a world-owned per-phase draw ledger into
//! the world checkpoint) belongs to the Game/world integration, not this standalone
//! director; this module neither requires fixed world draw deltas nor claims to
//! distinguish an authenticated world log from a consistent alternate one.
//!
//! A [`DirectorCheckpoint`] also binds the director to its authoritative world context:
//! - its [`DirectorRngBinding`] stores the run seed, gameplay stream seed, Act I begin
//!   count and last observed gameplay `state`/`draws`; [`Director::start_normal_act_i`] and
//!   every successful [`Director::step`] refresh it. `step` verifies a bounded monotonic
//!   draw-delta fingerprint from the bound state before using the stream;
//! - [`Director::sync_quiescent_context`] is the controlled quiescent-phase call: the
//!   parent supplies the current [`RngStreams`] and the live authoritative `&[MonsterActor]`
//!   list (read-only; no `MonsterActor` change is needed). It verifies RNG seed/begin/state
//!   lineage, requires every actor's full `definition()` to equal the pinned content
//!   definition for its kind, and syncs the director's actor view (ids, kinds, current
//!   positions, facings) without drawing or changing gameplay state;
//! - [`DirectorCheckpoint::new`] then accepts only a director that is already synced to the
//!   supplied RNG and authoritative actors (1:1 ids/kinds/live state/current
//!   position/facing), stores a clone of the authoritative `MonsterActor` snapshot, and on
//!   deserialization re-validates director <-> RNG <-> authoritative actors. The gameplay
//!   state is also re-derived from the pinned construction point (`20` draws after
//!   `actBegan(5)`) up to the checkpoint draw count (bounded by
//!   [`MAX_TOTAL_BOUND_DRAWS`]), so an unrelated or inconsistent counterpart is rejected
//!   typed; a consistent alternate world-draw history remains an accepted alternate (see
//!   "Scope of the director's history audit" above).
//!   [`DirectorCheckpoint::validate_against`] verifies a loaded checkpoint against the
//!   caller's live RNG/actor context before installation.
//!
//! **Pinned content binding:** the director stores the two accepted Normal actor
//! definitions (`DirectorContent`: `fallen1`, `zombie1`) and validation requires their
//! `MonsterDefinition` fields (the fields consumed by the bounded actor) to equal the
//! canonical pinned definitions compiled from the source facts (`ContentBindingMismatch` /
//! `DefinitionNotPinned`). This is definition-level equality, not a claim that raw
//! `MonsterOpeningRow` fields unused by `MonsterDefinition` (for example poison resistance)
//! are equal; the director roster group/party facts are checked separately when building
//! content. A forged self-consistent `MonsterDefinition` (for example
//! `damage_a1_half = 1234`, or `life_half`/health maximum `200`) is rejected on
//! `sync_actors`, checkpoint creation, checkpoint deserialization and restore because each
//! authoritative `MonsterActor::definition()` must equal `director.content().definition(kind)`
//! (`ActorDefinitionMismatch`). Reload needs no installed files or external content.
//!
//! Legitimately moved actors are accepted (positions are authoritative and never compared
//! with original spawn coordinates after sync); dead actors must be removed with
//! [`Director::remove_actor`] before syncing/checkpointing. Pack structure is cross-bound:
//! every pack has a member-0 leader anchor (and only member 0 carries the anchor), group
//! members are contiguous `0..group`, every follower references an existing leader with
//! `party_index < party_size`, follower counts equal `party_size`, and packs are contiguous
//! and monotonically ordered in the canonical creation order.
//!
//! # Atomicity and checkpoints
//!
//! Every fallible operation stages a cloned [`Director`] and cloned [`RngStreams`] and
//! commits both only after the whole step succeeds (including geometry bounds, ID space,
//! RNG safe-integer draw bound, and unsupported-encounter checks). [`Director`] and
//! [`DirectorCheckpoint`] use strict bounded-integer serde (`deny_unknown_fields`, validated
//! version, phase/generation/timers/high-water IDs/actor identity invariants). The parent
//! must checkpoint and restore the exact [`RngStreams`] snapshot alongside the director;
//! the director never reseeds, rerolls or reuses IDs on resume. [`MonsterId`] and
//! [`PackId`] are monotonic from 1 and never wrap or reuse after removal/compaction; at
//! the `u32::MAX` allocation boundary the operation fails typedly and rolls back.

use std::collections::BTreeMap;
use std::fmt;

use d2s_content::encounter::{
    DamageRaw, DamageUnits, ENCOUNTER_RECORD_ID, EncounterSliceManifest, ExactRational,
    MONSTER_FALLEN1, MONSTER_ZOMBIE1, ModeTiming, MonsterOpeningRow, MonsterTimings, TimingEvent,
    derive_damage_units, derive_radius,
};
use d2s_model::geometry::{
    GeometryError, Q16_16_SCALE, Turn, UnitVector, WorldCoord, WorldPoint, WorldVector,
};
use serde::de::Error as DeError;
use serde::{Deserialize, Deserializer, Serialize};

use crate::ids::TICKS_PER_SECOND;
use crate::monster::{MonsterActor, MonsterDefinition, MonsterId, MonsterKind};
use crate::rng::{RngError, RngStreams, StreamId};

/// Director checkpoint schema version (independent of the RNG stream schema).
pub const DIRECTOR_SCHEMA_VERSION: u32 = 4;
/// Checkpoint envelope schema version.
pub const DIRECTOR_CHECKPOINT_SCHEMA: u32 = 4;

/// Normal Act I index (`act1` at `ACTS[0]`).
pub const NORMAL_ACT_INDEX: u32 = 0;
/// `SimRandom.actBegan` stream id for a fresh Normal Act I
/// (`actStream() = 1 * ACTS.length + 0 = 5`).
pub const NORMAL_ACT_STREAM_ID: u32 = 5;
/// Fresh Normal Act I generation counter (never 0; preserved by checkpoints).
pub const INITIAL_DIRECTOR_GENERATION: u32 = 1;

/// Blood Moor phase length in ticks (`until: 1` minute).
pub const BLOOD_MOOR_END_TICKS: u64 = 60 * TICKS_PER_SECOND as u64;
/// Act I length in ticks (`ACT_LENGTH = 6 * 60` seconds).
pub const ACT_LENGTH_TICKS: u64 = 6 * 60 * TICKS_PER_SECOND as u64;
/// Last tick that can commit in the bounded supported window (Act time `< 55 s`;
/// tick 1650 is the first scheduled event).
pub const LAST_SUPPORTED_TICK: u64 = 54 * TICKS_PER_SECOND as u64 + 29;
/// First scheduled Act I event in ticks (`at: 55` s, super unique Corpsefire).
pub const FIRST_EVENT_TICK: u64 = 55 * TICKS_PER_SECOND as u64;

/// `OPENING` field floor (`field.ts`).
pub const FIELD_OPENING: u32 = 25;
/// `PER_MINUTE` field floor climb (`field.ts`).
pub const FIELD_PER_MINUTE: u32 = 13;
/// `ACT_I_OPENED` minute (`field.ts`).
pub const FIELD_ACT_I_OPENED: u32 = 2;
/// `PEAK_MINUTE` (`field.ts`).
pub const FIELD_PEAK_MINUTE: u32 = 5;
/// Act I peak floor `FLOORS[0][1]` (`field.ts`).
pub const FIELD_ACT_I_PEAK: u32 = 80;
/// Active-monster cap `MAX_ENEMIES` (`config.ts`).
pub const MAX_ENEMIES: u32 = 450;
/// `TOP_UP_PER_FRAME` (`stage.ts`).
pub const TOP_UP_PER_FRAME: u32 = 8;
/// `PROPS` (`stage.ts`).
pub const PROP_CAP: u32 = 10;
/// Constructor initial props (`for i < 5`, `stage.ts`).
pub const INITIAL_PROPS: u32 = 5;
/// `GENTLE` seconds (`field.ts`).
pub const GENTLE_SECONDS: u64 = 60;
/// `RANGED_FROM` seconds (`field.ts`).
pub const RANGED_FROM_SECONDS: u64 = 30;
/// `FIRST_FLOOR` (`field.ts`).
pub const FIRST_FLOOR: u32 = 8;
/// `FIRST_RANGED` (`field.ts`).
pub const FIRST_RANGED: u32 = 2;
/// `RANGED_FLOOR` (`field.ts`).
pub const RANGED_FLOOR: u32 = 30;
/// `LEFT_BEHIND` view radii (`field.ts`; boundary documentation only).
pub const LEFT_BEHIND_VIEW_RADII: u32 = 2;
/// `SECTORS` ring sectors (`stage.ts`; dead on Normal because `RING_AIM = false`).
pub const RING_SECTORS: u32 = 8;

/// Canonical 16:9 field radius in Q16.16 raw units:
/// `round(hypot(600 * 16 / 9 / 2, 300) * 65536) = 40_102_701`.
pub const FIELD_RADIUS_RAW: i32 = 40_102_701;
/// `offscreenPoint` default extra margin in world units (`enemies.ts`).
pub const OFFSCREEN_EXTRA_UNITS: i32 = 40;
/// Canonical spawn ring radius `FIELD_RADIUS + 40` in Q16.16 raw.
pub const FIELD_SPAWN_RADIUS_RAW: i32 = FIELD_RADIUS_RAW + OFFSCREEN_EXTRA_UNITS * Q16_16_SCALE;

/// Source initial-scenery radius base (`120 + rand * 160`).
pub const INITIAL_PROP_RADIUS_BASE_UNITS: i32 = 120;
/// Source initial-scenery radius random span.
pub const INITIAL_PROP_RADIUS_SPAN_UNITS: u32 = 160;
/// Source `placeProps` extra base (`40 + rand * 300`). This 40 is the default
/// `offscreenPoint` margin already included in [`FIELD_SPAWN_RADIUS_RAW`]; placed radii add
/// only the `rand * 300` jitter through [`PLACE_PROP_RADIUS_MIN_RAW`].
pub const PLACE_PROP_EXTRA_BASE_UNITS: i32 = 40;
/// Source `placeProps` extra random span.
pub const PLACE_PROP_EXTRA_SPAN_UNITS: u32 = 300;

/// Group member offset widths `(x, y)` from source `spawnPack` (`* 50`, `* 40`).
pub const MEMBER_OFFSET_X_UNITS: u32 = 50;
/// Group member y offset width (`* 40`).
pub const MEMBER_OFFSET_Y_UNITS: u32 = 40;
/// Party follower offset widths `(x, y)` from source `spawnPack` (`* 70`, `* 50`).
pub const PARTY_OFFSET_X_UNITS: u32 = 70;
/// Party follower y offset width (`* 50`).
pub const PARTY_OFFSET_Y_UNITS: u32 = 50;

/// Storage bound on the `owed` batch debt counter (source arithmetic stays far below it
/// inside the supported window; a tampered checkpoint above it is rejected).
pub const MAX_OWED: u64 = 1_000_000;
/// Maximum actors retained in a checkpoint.
pub const MAX_DIRECTOR_ACTORS: usize = MAX_ENEMIES as usize;
/// Storage bound on saved timer ticks (`1 s = 30 ticks`).
pub const MAX_TIMER_TICKS: u32 = TICKS_PER_SECOND;
/// Storage bound on `member_index` / party fields.
pub const MAX_PACK_MEMBERS: u16 = 16;
/// Storage bound on a party's size field.
pub const MAX_PARTY_SIZE: u16 = 16;
/// Bounded maximum of gameplay stream draws since construction for fingerprint replay at
/// checkpoint creation/load (`20` construction draws + up to this many world draws).
pub const MAX_TOTAL_BOUND_DRAWS: u64 = 1_000_000;
/// Maximum draw delta between two director-controlled RNG bindings (per tick/world phase).
pub const MAX_BIND_DRAW_DELTA: u64 = 65_536;
/// Draw count immediately after `Director::start_normal_act_i` (5 props * 4 draws).
pub const INITIAL_CONSTRUCTION_DRAWS: u64 = 20;
/// Initial scenery radius base in Q16.16 raw (`120 * 65536`).
pub const INITIAL_PROP_RADIUS_MIN_RAW: i32 = INITIAL_PROP_RADIUS_BASE_UNITS * Q16_16_SCALE;
/// Initial scenery radius maximum in Q16.16 raw (`(120 + 160) * 65536`).
pub const INITIAL_PROP_RADIUS_MAX_RAW: i32 =
    (INITIAL_PROP_RADIUS_BASE_UNITS + INITIAL_PROP_RADIUS_SPAN_UNITS as i32) * Q16_16_SCALE;
/// `placeProps` radius minimum in Q16.16 raw (`FIELD_RADIUS + 40`, no extra 40).
pub const PLACE_PROP_RADIUS_MIN_RAW: i32 = FIELD_SPAWN_RADIUS_RAW;
/// `placeProps` radius maximum in Q16.16 raw (`FIELD_RADIUS + 40 + 300`, no extra 40).
pub const PLACE_PROP_RADIUS_MAX_RAW: i32 =
    FIELD_SPAWN_RADIUS_RAW + PLACE_PROP_EXTRA_SPAN_UNITS as i32 * Q16_16_SCALE;
/// Bound on tracked monotonic allocation history: the cumulative high-water allocation
/// count (`monster_allocated`, `pack_allocated`, `scenery_allocated`) must never exceed
/// this documented storage bound, and the merged removed-range ledgers may hold at most
/// this many entries. Within the supported 55 s window the worst case is far below it.
pub const MAX_TRACKED_ALLOCATIONS: u64 = u32::MAX as u64;
/// Bound on one merged removed-ID range ledger.
pub const MAX_REMOVED_RANGE_ENTRIES: usize = 65_536;
/// `placeProps` runs at ticks `1, 31, 61, ...` (once per second of director time after
/// the constructor timer starts at `0`).
pub const PLACE_PROP_TICK_PERIOD: u64 = TICKS_PER_SECOND as u64;
/// Minimum cumulative scenery allocations after the first director tick: five initial
/// constructor props plus at least five `placeProps` placements to reach `PROPS = 10`.
pub const MIN_SCENERY_ALLOCATED_AFTER_FIRST_TICK: u64 =
    (INITIAL_PROPS as u64) + (INITIAL_PROPS as u64);

/// Exact-rational source weight scale: source weights `[1, 1, 0.5, 1, 1]` are stored as
/// integer halves `[2, 2, 1, 2, 2]` with total `9` (`2 * 4.5`). No floating point is used.
pub const BLOOD_MOOR_POOL_WEIGHT_TOTAL: u32 = 9;

/// The actual pinned Blood Moor phase-1 roster in source order, with integer weights in
/// half-units. Duplicate `fallen1` slots are preserved (two separate weight-1 entries).
pub const BLOOD_MOOR_POOL: [(EarlyMonsterKind, u32); 5] = [
    (EarlyMonsterKind::Fallen1, 2),
    (EarlyMonsterKind::Fallen1, 2),
    (EarlyMonsterKind::FallenShaman1, 1),
    (EarlyMonsterKind::QuillRat1, 2),
    (EarlyMonsterKind::Zombie1, 2),
];

/// Logical roster ids in the Blood Moor phase-1 pool. `FallenShaman1` and `QuillRat1` are
/// real legal candidates, never filtered out, and are reported as unsupported whenever
/// they would actually spawn.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EarlyMonsterKind {
    /// `fallen1` (supported ordinary melee actor).
    Fallen1,
    /// `fallenshaman1` (unsupported shaman AI; leads `fallen1` party).
    FallenShaman1,
    /// `quillrat1` (unsupported ranged AI).
    QuillRat1,
    /// `zombie1` (supported ordinary melee actor).
    Zombie1,
}

impl EarlyMonsterKind {
    /// Pinned logical content id.
    pub const fn content_id(self) -> &'static str {
        match self {
            Self::Fallen1 => MONSTER_FALLEN1,
            Self::FallenShaman1 => "fallenshaman1",
            Self::QuillRat1 => "quillrat1",
            Self::Zombie1 => MONSTER_ZOMBIE1,
        }
    }

    /// The bounded playable actor kind, when this layer can realize it.
    pub const fn supported_monster_kind(self) -> Option<MonsterKind> {
        match self {
            Self::Fallen1 => Some(MonsterKind::Fallen1),
            Self::Zombie1 => Some(MonsterKind::Zombie1),
            Self::FallenShaman1 | Self::QuillRat1 => None,
        }
    }

    /// Source `fromAfar` classification for this roster member: `keepsDistance` (shaman and
    /// ranged behaviour) or `breather`/`council` (none in Blood Moor phase 1).
    pub const fn from_afar(self) -> bool {
        match self {
            Self::Fallen1 | Self::Zombie1 => false,
            Self::FallenShaman1 | Self::QuillRat1 => true,
        }
    }
}

/// Source roster entry facts for one Blood Moor kind (group/party/minions/fromAfar).
#[derive(Copy, Clone, Debug)]
struct PoolFacts {
    from_afar: bool,
    /// `type.group` after the `FIELD_LONE` override.
    group: [u32; 2],
    /// `type.party` (defaults to `[0, 0]`).
    party: [u32; 2],
    /// `type.minions` from the pinned catalog.
    minions: &'static [EarlyMonsterKind],
    supported: bool,
}

const FALLEN1_FACTS: PoolFacts = PoolFacts {
    from_afar: false,
    group: [1, 1],
    party: [2, 3],
    minions: &[EarlyMonsterKind::Fallen1],
    supported: true,
};

const FALLEN_SHAMAN1_FACTS: PoolFacts = PoolFacts {
    from_afar: true,
    group: [1, 1],
    party: [2, 6],
    minions: &[EarlyMonsterKind::Fallen1],
    supported: false,
};

const QUILLRAT1_FACTS: PoolFacts = PoolFacts {
    from_afar: true,
    group: [1, 2],
    party: [0, 0],
    minions: &[],
    supported: false,
};

const ZOMBIE1_FACTS: PoolFacts = PoolFacts {
    from_afar: false,
    group: [1, 2],
    party: [0, 0],
    minions: &[],
    supported: true,
};

fn pool_facts(kind: EarlyMonsterKind) -> &'static PoolFacts {
    match kind {
        EarlyMonsterKind::Fallen1 => &FALLEN1_FACTS,
        EarlyMonsterKind::FallenShaman1 => &FALLEN_SHAMAN1_FACTS,
        EarlyMonsterKind::QuillRat1 => &QUILLRAT1_FACTS,
        EarlyMonsterKind::Zombie1 => &ZOMBIE1_FACTS,
    }
}

/// Act I phase schedule (`acts/act1.ts` `phases`). Only [`ActOnePhase::BloodMoor`] is
/// implemented by this bounded module; the remaining phases are typed audit boundaries.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActOnePhase {
    /// Blood Moor, minutes `[0, 1)`.
    BloodMoor,
    /// Cold Plains, minutes `[1, 2)`.
    ColdPlains,
    /// Stony Field, minutes `[2, 3)`.
    StonyField,
    /// Dark Wood, minutes `[3, 4)`.
    DarkWood,
    /// Tamoe Highland, minutes `[4, 5)`.
    TamoeHighland,
    /// Catacombs, minutes `>= 5`.
    Catacombs,
}

/// Typed Act I scheduled event kinds (act1.ts events plus exact-90 s champion insertion in
/// acts/index.ts). The first event (`SuperUniqueCorpsefire` at 55 s) is the supported
/// window's hard stop.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActOneEventKind {
    /// `55 s`: super unique Corpsefire (`zombie1`).
    SuperUniqueCorpsefire,
    /// `60 s`: ring of 30 `fallen1`.
    RingFallen1,
    /// `75 s`: super unique Bishibosh (`fallenshaman1`).
    SuperUniqueBishibosh,
    /// `90 s`: inserted champion pack.
    ChampionPack,
    /// `110 s`: super unique Bonebreaker (`skeleton1`).
    SuperUniqueBonebreaker,
    /// `145 s`: unique Blood Raven.
    UniqueBloodRaven,
    /// `160 s`: swarm of 20 `foulcrow1`.
    SwarmFoulCrow1,
    /// `180 s`: super unique Coldcrow (`cr_archer1`).
    SuperUniqueColdcrow,
    /// `215 s`: super unique Rakanishu (`fallen2`).
    SuperUniqueRakanishu,
    /// `250 s`: super unique Treehead WoodFist (`brute2`).
    SuperUniqueTreeheadWoodfist,
    /// `265 s`: ring of 36 `fallen4`.
    RingFallen4,
    /// `270 s`: inserted champion pack.
    ChampionPackLate,
    /// `285 s`: super unique Griswold (`griswold`).
    SuperUniqueGriswold,
    /// `315 s`: super unique The Countess (`corruptrogue3`).
    SuperUniqueCountess,
    /// `345 s`: super unique The Smith (`smith`).
    SuperUniqueSmith,
}

/// One scheduled Act I event (source `at` seconds).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActOneEvent {
    /// Act-time seconds (`at` in `act1.ts`).
    pub at_seconds: u32,
    /// Typed event identity.
    pub kind: ActOneEventKind,
}

/// Complete Act I event schedule in source order (act1.ts events plus 90 s champion packs
/// where no event already exists at that second, sorted by `at`).
pub const ACT_ONE_EVENTS: [ActOneEvent; 15] = [
    ActOneEvent {
        at_seconds: 55,
        kind: ActOneEventKind::SuperUniqueCorpsefire,
    },
    ActOneEvent {
        at_seconds: 60,
        kind: ActOneEventKind::RingFallen1,
    },
    ActOneEvent {
        at_seconds: 75,
        kind: ActOneEventKind::SuperUniqueBishibosh,
    },
    ActOneEvent {
        at_seconds: 90,
        kind: ActOneEventKind::ChampionPack,
    },
    ActOneEvent {
        at_seconds: 110,
        kind: ActOneEventKind::SuperUniqueBonebreaker,
    },
    ActOneEvent {
        at_seconds: 145,
        kind: ActOneEventKind::UniqueBloodRaven,
    },
    ActOneEvent {
        at_seconds: 160,
        kind: ActOneEventKind::SwarmFoulCrow1,
    },
    ActOneEvent {
        at_seconds: 180,
        kind: ActOneEventKind::SuperUniqueColdcrow,
    },
    ActOneEvent {
        at_seconds: 215,
        kind: ActOneEventKind::SuperUniqueRakanishu,
    },
    ActOneEvent {
        at_seconds: 250,
        kind: ActOneEventKind::SuperUniqueTreeheadWoodfist,
    },
    ActOneEvent {
        at_seconds: 265,
        kind: ActOneEventKind::RingFallen4,
    },
    ActOneEvent {
        at_seconds: 270,
        kind: ActOneEventKind::ChampionPackLate,
    },
    ActOneEvent {
        at_seconds: 285,
        kind: ActOneEventKind::SuperUniqueGriswold,
    },
    ActOneEvent {
        at_seconds: 315,
        kind: ActOneEventKind::SuperUniqueCountess,
    },
    ActOneEvent {
        at_seconds: 345,
        kind: ActOneEventKind::SuperUniqueSmith,
    },
];

/// Director profile identity (`Normal` fresh Act I Blood Moor).
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DirectorProfileId {
    /// Pinned Normal Act I Blood Moor opening profile.
    NormalAct1BloodMoor,
}

/// Monotonic pack-frame identity (never reused or wrapped).
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PackId(u32);

impl PackId {
    /// Construct from a raw id (`1..=u32::MAX`). Zero is not a valid allocated id and is
    /// rejected by checkpoint validation, not by this plain value constructor.
    pub const fn new(raw: u32) -> Self {
        Self(raw)
    }

    /// Raw id value.
    pub const fn get(self) -> u32 {
        self.0
    }
}

/// Monotonic director-scoped scenery placement identity (`1..=u32::MAX`; never reused or
/// wrapped; zero is invalid in checkpoints).
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SceneryId(u32);

impl SceneryId {
    /// Raw id value constructor.
    pub const fn new(raw: u32) -> Self {
        Self(raw)
    }

    /// Raw id value.
    pub const fn get(self) -> u32 {
        self.0
    }
}

/// One inclusive, maximal, merged range of allocated-then-removed monotonic IDs.
///
/// Removed IDs are tracked independently of live tables so controlled removals never
/// decrement allocation high-water counters and a checkpoint cannot truncate history to
/// reuse an ID. Ranges are strictly increasing, non-overlapping and non-adjacent.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RemovedRange {
    /// First removed raw id in the range (>= 1).
    pub start: u32,
    /// Last removed raw id in the range (inclusive, >= `start`, <= allocated high-water).
    pub end: u32,
}

impl RemovedRange {
    /// Number of allocated IDs in this inclusive range.
    pub const fn count(self) -> u64 {
        (self.end as u64) - (self.start as u64) + 1
    }
}

/// Scenery breakable kind spawned by `randomProp()` (`simRandom() < 0.5 ? "barrel" : "urn"`).
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SceneryKind {
    /// Barrel.
    Barrel,
    /// Urn.
    Urn,
}

/// Where a scenery placement came from.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SceneryOrigin {
    /// The source `Director` constructor's 5 initial placements (`spawned_tick = 0`,
    /// ids `1..=5`).
    Initial,
    /// A `placeProps` placement (`spawned_tick >= 1`, ids `> 5`).
    PlaceProps,
}

/// Explicit typed scenery placement request and persistent director scenery record.
///
/// Props/breakables are not ordinary bounded actors and are not simulated here; their
/// placements are emitted in [`DirectorInit`]/[`DirectorStepOutcome`] and persisted in the
/// director's live scenery list (so checkpoints preserve them and never respawn/re-draw).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScenerySpawnRequest {
    /// Monotonic director-scoped id (never reused, including after removal).
    pub scenery_id: SceneryId,
    /// Barrel or urn.
    pub kind: SceneryKind,
    /// Q16.16 world position.
    pub position: WorldPoint,
    /// Quantized angle turn used for the placement.
    pub angle_turn: Turn,
    /// Q16.16 radius from the hero.
    pub radius_raw: i32,
    /// Source `spawnEnemy` `skillCooldown` draw consumed at spawn (1 gameplay draw).
    pub skill_cooldown_draw: u32,
    /// Constructor placement or `placeProps` placement.
    pub origin: SceneryOrigin,
    /// `0` for constructor placements, else the placing tick.
    pub spawned_tick: u64,
}

/// Explicit typed ordinary-actor spawn request from a field pack.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpawnRequest {
    /// Stable director-scoped identity allocated monotonically from 1.
    pub monster_id: MonsterId,
    /// Bounded supported actor kind (`fallen1` or `zombie1`).
    pub kind: MonsterKind,
    /// Q16.16 world position.
    pub position: WorldPoint,
    /// Outward radial initial facing policy (see module docs).
    pub facing: UnitVector,
    /// Frame/membership metadata for this bounded ordinary actor.
    pub pack: PackMembership,
    /// Normal `/players` value at spawn time (always 1 in the supported window).
    pub players_at_spawn: u32,
    /// Source `spawnEnemy` `skillCooldown` draw consumed at spawn (1 gameplay draw). The
    /// bounded ordinary melee actor does not model a ranged skill cooldown; the draw is
    /// exposed so callers can account for it.
    pub skill_cooldown_draw: u32,
}

/// Frame/membership metadata for a bounded ordinary spawn request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackMembership {
    /// Monotonic pack-frame id allocated once per accepted `spawnPack` call.
    pub pack_id: PackId,
    /// Pack anchor point `p` from `offscreenPoint(world, fieldAngle(world))`.
    pub anchor: WorldPoint,
    /// Index of the group member within the pack (`0`-based).
    pub member_index: u16,
    /// `None` for the group member (leader); `Some(j)` for its `j`-th party follower.
    pub party_index: Option<u16>,
    /// Number of party followers spawned with this member (`0` when none).
    pub party_size: u16,
    /// Source `spawnEnemy` `options.leader` field: field packs pass no leader, so this is
    /// always `None`. Typed explicitly so no unearned AI ownership is implied.
    pub source_leader: Option<MonsterId>,
}

/// One live ordinary field actor recorded by the director for field counting and
/// checkpoint/resume identity.
///
/// `position`/`facing` start as spawn values and are refreshed from the authoritative
/// `MonsterActor` view by [`Director::sync_actors`]/[`Director::sync_quiescent_context`];
/// legitimate movement is therefore accepted and never compared with spawn coordinates.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FieldActorRecord {
    /// Stable identity.
    pub monster_id: MonsterId,
    /// Roster kind (only supported kinds may be live in this bounded layer).
    pub pool_kind: EarlyMonsterKind,
    /// Pack frame it came from.
    pub pack_id: PackId,
    /// Group-member index within the pack (`0..group_size`, contiguous per pack frame).
    pub member_index: u16,
    /// Party follower index, if any (`None` for the group member itself).
    pub party_index: Option<u16>,
    /// Source `spawnEnemy` `options.leader`; always `None` for field packs.
    pub source_leader: Option<MonsterId>,
    /// Tick that spawned it (`1..=director ticks`).
    pub spawned_tick: u64,
    /// Current authoritative Q16.16 world position.
    pub position: WorldPoint,
    /// Current authoritative continuous facing.
    pub facing: UnitVector,
}

/// Director <-> RNG fingerprint binding persisted in director state and cross-checked
/// against the exact `RngStreams` snapshot at checkpoint creation/load.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DirectorRngBinding {
    run_seed: u32,
    gameplay_seed: u32,
    act_began: u32,
    state: u32,
    draws: u64,
}

impl DirectorRngBinding {
    /// Run seed bound to this director.
    pub const fn run_seed(&self) -> u32 {
        self.run_seed
    }

    /// Gameplay stream seed (`== run_seed`).
    pub const fn gameplay_seed(&self) -> u32 {
        self.gameplay_seed
    }

    /// Act I `actBegan` count (always `1` for fresh bounded Normal Act I).
    pub const fn act_began(&self) -> u32 {
        self.act_began
    }

    /// Last bound gameplay state.
    pub const fn state(&self) -> u32 {
        self.state
    }

    /// Last bound gameplay draw count.
    pub const fn draws(&self) -> u64 {
        self.draws
    }
}

/// Input to one fixed-tick director step.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct DirectorInput {
    /// Hero position at the start of this tick's director phase.
    pub hero_position: WorldPoint,
}

/// Successful tick outcome.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirectorStepOutcome {
    /// Tick committed (1-based act ticks).
    pub tick: u64,
    /// Living ordinary actors before spawning.
    pub alive_before: u32,
    /// Ranged (`fromAfar`) living actors before spawning.
    pub ranged_before: u32,
    /// Top-up floor (`openingFloor(fieldMinimum(...))`) for this tick.
    pub minimum: u32,
    /// Ranged cap (`openingRangedCap(rangedCap(minimum))`) for this tick.
    pub ranged_cap: u32,
    /// Batch size added this second (`openingBatch`, 0 before 60 s).
    pub batch: u32,
    /// Spawn budget after batch/cap (`planned`).
    pub planned: u32,
    /// Remaining budget after the at-most-8 spawn tries (can be negative on a pack
    /// overshoot, matching source `spawns`).
    pub remaining_budget: i32,
    /// Explicit typed ordinary spawn requests in source creation order.
    pub spawns: Vec<SpawnRequest>,
    /// Explicit typed scenery placement requests in source creation order.
    pub scenery: Vec<ScenerySpawnRequest>,
    /// Living ordinary actors after spawning.
    pub alive_after: u32,
    /// Persisted batch-debt counter after this tick.
    pub owed: u64,
}

/// Successful fresh director construction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirectorInit {
    /// Fresh director state.
    pub director: Director,
    /// The five initial scenery placements requested by the source constructor.
    pub initial_scenery: Vec<ScenerySpawnRequest>,
}

/// Why an encounter is legally reachable in the source but not supported by this bounded
/// layer. Every variant triggers a complete rollback of director and RNG state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UnsupportedEncounter {
    /// A legal roster pick (`fallenshaman1` or `quillrat1`) would spawn (ranged cap not
    /// holding it). The source pack/minion spawn needs unsupported AI/actors.
    PoolMonster {
        /// Tick at which it would have spawned.
        at_tick: u64,
        /// The legal roster kind selected.
        kind: EarlyMonsterKind,
    },
    /// The next scheduled Act I event came due (first: Corpsefire at 55 s); events need
    /// unsupported elite/minion/ring/swarm mechanics.
    ScheduledEvent {
        /// Tick at which the event became due.
        at_tick: u64,
        /// The scheduled source event.
        event: ActOneEvent,
    },
}

impl fmt::Display for UnsupportedEncounter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PoolMonster { at_tick, kind } => write!(
                f,
                "unsupported legal Blood Moor roster pick {} at tick {at_tick}",
                kind.content_id()
            ),
            Self::ScheduledEvent { at_tick, event } => write!(
                f,
                "unsupported scheduled Act I event {:?} at {} s (tick {at_tick})",
                event.kind, event.at_seconds
            ),
        }
    }
}

/// Invalid verified/content input for the director profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InvalidDirectorContent {
    /// The accepted `fallen1` row's `raw_group` does not match the source roster fact.
    FallenRawGroupMismatch,
    /// The accepted `fallen1` row's `group` does not match the source `FIELD_LONE` fact.
    FallenGroupMismatch,
    /// The accepted `fallen1` row's `party` does not match the source roster fact.
    FallenPartyMismatch,
    /// The accepted `fallen1` row's lone override flag does not match.
    FallenLoneOverrideMismatch,
    /// The accepted `zombie1` row's `raw_group` does not match.
    ZombieRawGroupMismatch,
    /// The accepted `zombie1` row's `group` does not match.
    ZombieGroupMismatch,
    /// The accepted `zombie1` row's `party` does not match the source roster fact.
    ZombiePartyMismatch,
    /// The accepted `zombie1` row's lone override flag does not match.
    ZombieLoneOverrideMismatch,
    /// The verified encounter manifest has no row for a required monster key.
    MissingEncounterMonster(&'static str),
    /// The supplied Normal opening rows are internally self-consistent, and agree on the
    /// director roster group/party facts, but the resulting `MonsterDefinition` fields
    /// consumed by the bounded actor differ from the pinned accepted `fallen1`/`zombie1`
    /// definitions. This is definition-level equality, not equality of every raw row field
    /// unused by `MonsterDefinition`.
    DefinitionNotPinned,
}

impl fmt::Display for InvalidDirectorContent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::FallenRawGroupMismatch => {
                f.write_str("fallen1 row raw_group must be [2, 3] from the pinned catalog")
            }
            Self::FallenGroupMismatch => {
                f.write_str("fallen1 row group must be [1, 1] via the source FIELD_LONE override")
            }
            Self::FallenPartyMismatch => {
                f.write_str("fallen1 row party must be [2, 3] from the pinned catalog")
            }
            Self::FallenLoneOverrideMismatch => {
                f.write_str("fallen1 row group_lone_override must be true")
            }
            Self::ZombieRawGroupMismatch => {
                f.write_str("zombie1 row raw_group must be [1, 2] from the pinned catalog")
            }
            Self::ZombieGroupMismatch => {
                f.write_str("zombie1 row group must be [1, 2] from the pinned catalog")
            }
            Self::ZombiePartyMismatch => {
                f.write_str("zombie1 row party must be [0, 0] (absent default)")
            }
            Self::ZombieLoneOverrideMismatch => {
                f.write_str("zombie1 row group_lone_override must be false")
            }
            Self::MissingEncounterMonster(key) => {
                write!(
                    f,
                    "verified encounter manifest is missing required monster {key}"
                )
            }
            Self::DefinitionNotPinned => f.write_str(
                "director content actor definitions must equal the pinned Normal fallen1/zombie1 definition fields",
            ),
        }
    }
}

/// Typed invalid saved-director-state reason.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InvalidDirectorState {
    /// Unknown schema version.
    UnsupportedSchema(u32),
    /// Wrong act index.
    WrongActIndex(u32),
    /// Wrong act RNG stream id.
    WrongActStream(u32),
    /// Generation must be the initial positive generation.
    WrongGeneration(u32),
    /// Tick counter outside the supported committed range `0..=1649`.
    TickOutOfSupportedRange(u64),
    /// Stored phase does not match the tick-derived phase.
    PhaseMismatch,
    /// Event cursor out of range or advanced in the supported window.
    EventCursorInvalid(u32),
    /// Timer value outside `0..=30`.
    TimerOutOfRange(&'static str, u32),
    /// `next_monster_id` outside `1..=2^32`.
    MonsterIdCounterOutOfRange(u64),
    /// `next_pack_id` outside `1..=2^32`.
    PackIdCounterOutOfRange(u64),
    /// Failed live actor count bound.
    ActorCountOutOfRange(usize),
    /// Actor id zero or not below the high-water id.
    ActorIdInvalid(u32),
    /// Actor ids are not strictly increasing (duplicate or unsorted).
    ActorOrderInvalid,
    /// Actor kind is not one of the supported bounded ordinary kinds.
    ActorKindUnsupported,
    /// Actor pack id zero or not below the high-water pack id.
    ActorPackIdInvalid(u32),
    /// Actor spawned at tick zero or beyond the director tick.
    ActorSpawnTickInvalid(u64),
    /// Actor membership indices outside bounded ranges or inconsistent party index.
    ActorMembershipInvalid,
    /// Duplicate `(pack_id, member_index, party_index)` membership triple.
    ActorMembershipDuplicate,
    /// `owed` exceeds its storage bound.
    OwedOutOfRange(u64),
    /// Persistent scenery count exceeds `PROPS`.
    BreakablePropsOutOfRange(u32),
    /// Actor party fields outside bounds.
    PartyFieldsOutOfRange,
    /// `next_scenery_id` outside `INITIAL_PROPS + 1 ..= 2^32`.
    SceneryIdCounterOutOfRange(u64),
    /// Scenery id zero or not below `next_scenery_id`.
    SceneryIdInvalid(u32),
    /// Scenery ids are not strictly increasing.
    SceneryOrderInvalid,
    /// Scenery origin/id/tick relation is invalid.
    SceneryOriginInvalid,
    /// Scenery tick is zero with non-Initial origin or beyond director ticks.
    SceneryTickInvalid(u64),
    /// Scenery radius outside the pinned source range for its origin.
    SceneryRadiusOutOfRange(i32),
    /// Pack anchor missing on member-0 leader or present on a non-anchor record.
    PackAnchorInvalid,
    /// Pack group/leader/follower structure invalid (missing member 0, gaps, wrong count).
    PackStructureInvalid,
    /// Follower party index/count does not match the leader's `party_size`.
    PartySizeMismatch,
    /// `source_leader` must be `None` for bounded field packs.
    SourceLeaderInvalid,
    /// RNG binding fields violate bounded internal invariants.
    RngBindingInvalid(&'static str),
    /// `next_*` high-water does not equal `*_allocated + 1` (or allocated out of bound).
    AllocationCounterMismatch(&'static str),
    /// Live plus removed IDs do not partition `1..=allocated` (gap/overlap/out-of-range).
    AllocationLedgerInvalid(&'static str),
    /// A merged removed-range ledger exceeds its bound or is malformed.
    RemovedRangeLedgerInvalid(&'static str),
    /// Stored pinned Normal content binding does not match the canonical accepted rows.
    ContentBindingMismatch,
    /// Tick-0 checkpoint must hold exactly the five live initial scenery records.
    InitialSceneryIncomplete,
    /// Live initial scenery record does not match the deterministic constructor draw from
    /// the bound run seed (kind/turn/radius/skill draw/hero origin).
    InitialSceneryContentMismatch(u32),
    /// Per-tick step history does not match the committed ticks/order/draw chain/bounds.
    StepHistoryInvalid(&'static str),
    /// Replaying a step-history tick from its recorded RNG start did not reproduce the
    /// stored allocation/draw/owed/held results exactly.
    StepReplayMismatch(&'static str),
    /// Director timers do not match the deterministic 30-tick cadence for this tick.
    TimerMismatch(&'static str),
    /// Live pack frame does not match the replayed allocation for its pack id.
    PackProvenanceMismatch(u32),
    /// Live actor record does not match the replayed allocation for its monster id.
    ActorProvenanceMismatch(u32),
    /// Live placed scenery record does not match the replayed placement for its id.
    SceneryProvenanceMismatch(u32),
    /// Tick-1 checkpoint must hold the exact five initial and five tick-1 placed props
    /// (ids 1..=10) with no removed scenery and no later allocations.
    TickOneSceneryIncomplete,
}

impl fmt::Display for InvalidDirectorState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedSchema(schema) => write!(f, "unsupported director schema {schema}"),
            Self::WrongActIndex(index) => write!(f, "director act index {index} is not Act I"),
            Self::WrongActStream(stream) => {
                write!(f, "director act stream {stream} is not Normal Act I (5)")
            }
            Self::WrongGeneration(generation) => {
                write!(
                    f,
                    "director generation {generation} must be {INITIAL_DIRECTOR_GENERATION}"
                )
            }
            Self::TickOutOfSupportedRange(ticks) => {
                write!(
                    f,
                    "director tick {ticks} is outside the supported 0..={LAST_SUPPORTED_TICK} range"
                )
            }
            Self::PhaseMismatch => f.write_str("director stored phase does not match the tick"),
            Self::EventCursorInvalid(index) => {
                write!(
                    f,
                    "director event cursor {index} is invalid in the bounded window"
                )
            }
            Self::TimerOutOfRange(name, ticks) => {
                write!(
                    f,
                    "director {name} timer {ticks} is outside 0..={MAX_TIMER_TICKS}"
                )
            }
            Self::MonsterIdCounterOutOfRange(value) => {
                write!(f, "director next_monster_id {value} is outside 1..=2^32")
            }
            Self::PackIdCounterOutOfRange(value) => {
                write!(f, "director next_pack_id {value} is outside 1..=2^32")
            }
            Self::ActorCountOutOfRange(count) => {
                write!(
                    f,
                    "director actor count {count} exceeds {MAX_DIRECTOR_ACTORS}"
                )
            }
            Self::ActorIdInvalid(id) => write!(f, "director actor id {id} is invalid"),
            Self::ActorOrderInvalid => {
                f.write_str("director actors are not strictly sorted by unique monster id")
            }
            Self::ActorKindUnsupported => {
                f.write_str("director actor kind is not a supported bounded ordinary monster")
            }
            Self::ActorPackIdInvalid(id) => write!(f, "director actor pack id {id} is invalid"),
            Self::ActorSpawnTickInvalid(tick) => {
                write!(f, "director actor spawn tick {tick} is invalid")
            }
            Self::ActorMembershipInvalid => {
                f.write_str("director actor pack membership fields are invalid")
            }
            Self::ActorMembershipDuplicate => {
                f.write_str("director actor pack membership triple is duplicated")
            }
            Self::OwedOutOfRange(owed) => {
                write!(f, "director owed counter {owed} exceeds {MAX_OWED}")
            }
            Self::BreakablePropsOutOfRange(count) => {
                write!(
                    f,
                    "director breakable prop count {count} exceeds {PROP_CAP}"
                )
            }
            Self::PartyFieldsOutOfRange => {
                f.write_str("director actor party fields exceed the bounded storage limits")
            }
            Self::SceneryIdCounterOutOfRange(value) => {
                write!(
                    f,
                    "director next_scenery_id {value} is outside {}..=2^32",
                    INITIAL_PROPS + 1
                )
            }
            Self::SceneryIdInvalid(id) => write!(f, "director scenery id {id} is invalid"),
            Self::SceneryOrderInvalid => {
                f.write_str("director scenery ids are not strictly increasing")
            }
            Self::SceneryOriginInvalid => {
                f.write_str("director scenery origin does not match its id/tick")
            }
            Self::SceneryTickInvalid(tick) => {
                write!(f, "director scenery spawn tick {tick} is invalid")
            }
            Self::SceneryRadiusOutOfRange(radius) => {
                write!(
                    f,
                    "director scenery radius {radius} is outside its source range"
                )
            }
            Self::PackAnchorInvalid => {
                f.write_str("director pack anchor must be present only on member-0 leader")
            }
            Self::PackStructureInvalid => {
                f.write_str("director pack group/leader/follower structure is invalid")
            }
            Self::PartySizeMismatch => {
                f.write_str("director party index/count does not match leader party_size")
            }
            Self::SourceLeaderInvalid => {
                f.write_str("director source_leader must be None for bounded field packs")
            }
            Self::RngBindingInvalid(reason) => {
                write!(f, "director RNG binding is invalid: {reason}")
            }
            Self::AllocationCounterMismatch(name) => {
                write!(
                    f,
                    "AllocationCounterMismatch: director {name} high-water counter does not match its cumulative allocation count"
                )
            }
            Self::AllocationLedgerInvalid(name) => {
                write!(
                    f,
                    "AllocationLedgerInvalid: director {name} live and removed IDs do not partition the allocated ID ledger"
                )
            }
            Self::RemovedRangeLedgerInvalid(name) => {
                write!(f, "RemovedRangeLedgerInvalid: director {name} removed-range ledger is invalid")
            }
            Self::ContentBindingMismatch => {
                f.write_str("ContentBindingMismatch: director content binding does not match the pinned Normal definitions")
            }
            Self::InitialSceneryIncomplete => f.write_str(
                "InitialSceneryIncomplete: fresh tick-0 director must hold exactly the five initial scenery props",
            ),
            Self::InitialSceneryContentMismatch(id) => {
                write!(
                    f,
                    "InitialSceneryContentMismatch: director initial scenery id {id} does not match the constructor draw sequence"
                )
            }
            Self::StepHistoryInvalid(tag) => {
                write!(f, "StepHistoryInvalid: director step history is invalid: {tag}")
            }
            Self::StepReplayMismatch(tag) => {
                write!(
                    f,
                    "StepReplayMismatch: director step replay does not match stored state: {tag}"
                )
            }
            Self::TimerMismatch(tag) => {
                write!(f, "TimerMismatch: director timer does not match tick cadence: {tag}")
            }
            Self::PackProvenanceMismatch(id) => {
                write!(
                    f,
                    "PackProvenanceMismatch: director pack {id} does not match the replayed allocation"
                )
            }
            Self::ActorProvenanceMismatch(id) => {
                write!(
                    f,
                    "ActorProvenanceMismatch: director actor {id} does not match the replayed allocation"
                )
            }
            Self::SceneryProvenanceMismatch(id) => {
                write!(
                    f,
                    "SceneryProvenanceMismatch: director scenery {id} does not match the replayed placement"
                )
            }
            Self::TickOneSceneryIncomplete => f.write_str(
                "TickOneSceneryIncomplete: tick-1 checkpoint must hold the exact initial and tick-1 placed props with no removals",
            ),
        }
    }
}

/// Director error; every failure leaves caller-visible director and RNG state untouched.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DirectorError {
    /// RNG stream boundary or save-integrity failure.
    Rng(RngError),
    /// Bounded geometry arithmetic failure.
    Geometry(GeometryError),
    /// Verified content manifest failure.
    Content(d2s_content::ContentError),
    /// Monster definition validation failure from the accepted content row.
    Monster(crate::monster::MonsterError),
    /// Content row facts disagree with the pinned director roster facts.
    InvalidContent(InvalidDirectorContent),
    /// A legal but unsupported source encounter would occur; step rolled back.
    Unsupported(UnsupportedEncounter),
    /// Attempted removal of an unknown/not-live field actor.
    UnknownFieldActor(MonsterId),
    /// Monotonic `MonsterId` space (`1..=u32::MAX`) is exhausted; no wrap/reuse.
    MonsterIdentityExhausted,
    /// Monotonic `PackId` space (`1..=u32::MAX`) is exhausted; no wrap/reuse.
    PackIdentityExhausted,
    /// A checked counter overflowed its storage bound.
    CounterOverflow(&'static str),
    /// Invalid stored director/checkpoint state (tamper or wrong schema).
    InvalidState(InvalidDirectorState),
    /// Run seed of the supplied RNG does not match the director binding.
    RngRunSeedMismatch { expected: u32, found: u32 },
    /// Gameplay stream seed does not match the binding/run seed.
    RngGameplaySeedMismatch { expected: u32, found: u32 },
    /// Gameplay act-begin state is not exactly one begin for Normal Act I stream 5.
    RngActBeganMismatch,
    /// Supplied RNG draw count is below the bound draw count (lineage regressed).
    RngDrawsRegressed { bound: u64, found: u64 },
    /// Checkpoint RNG draw count does not equal the persisted bound draw count.
    RngDrawsMismatch { bound: u64, found: u64 },
    /// Draw delta since the last bound state exceeds the bounded fingerprint window.
    RngFingerprintDeltaTooLarge { delta: u64 },
    /// Gameplay stream state does not match the state derived from the bound state/draws.
    RngFingerprintMismatch { expected: u32, found: u32 },
    /// Checkpoint total draw count exceeds the bounded fingerprint replay limit.
    RngTotalDrawsTooLarge { total: u64 },
    /// Live authoritative actor list does not match the director live set (missing/extra).
    ActorSetMismatch,
    /// Live authoritative actor list is not strictly sorted by `MonsterId`.
    ActorOrderMismatch,
    /// Authoritative actor kind differs from the director record kind.
    ActorKindMismatch { actor: MonsterId },
    /// Authoritative actor position differs from the synced director record.
    ActorPositionMismatch { actor: MonsterId },
    /// Authoritative actor facing differs from the synced director record.
    ActorFacingMismatch { actor: MonsterId },
    /// A live field actor recorded by the director is missing from the authoritative list.
    MissingFieldActor(MonsterId),
    /// A dead actor is still listed in the authoritative live context.
    DeadFieldActor(MonsterId),
    /// Monotonic `SceneryId` space is exhausted; no wrap/reuse.
    SceneryIdentityExhausted,
    /// Unknown/removed scenery id.
    UnknownScenery(SceneryId),
    /// Checkpoint RNG streams snapshot differs from the supplied world RNG.
    RngStreamsMismatch,
    /// Constructor requires a fresh gameplay stream with zero draws; found existing draws.
    PreexistingGameplayDraws { found: u64 },
    /// Constructor requires no recorded per-act begins on the fresh gameplay stream.
    PreexistingActBegin,
    /// Constructor requires the fresh gameplay state to equal its seed at zero draws.
    NonFreshGameplayState { expected: u32, found: u32 },
    /// Authoritative actor definition does not equal the director's pinned content
    /// definition for its kind (e.g. tampered damage/life/speed/timings).
    ActorDefinitionMismatch { actor: MonsterId },
}

impl fmt::Display for DirectorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Rng(error) => write!(f, "director RNG error: {error}"),
            Self::Geometry(error) => write!(f, "director geometry error: {error}"),
            Self::Content(error) => write!(f, "director content error: {error}"),
            Self::Monster(error) => write!(f, "director monster error: {error}"),
            Self::InvalidContent(error) => write!(f, "director content mismatch: {error}"),
            Self::Unsupported(encounter) => write!(f, "unsupported encounter: {encounter}"),
            Self::UnknownFieldActor(id) => {
                write!(f, "field actor {} is not live in the director", id.get())
            }
            Self::MonsterIdentityExhausted => {
                f.write_str("director MonsterId space is exhausted (no wrap or reuse)")
            }
            Self::PackIdentityExhausted => {
                f.write_str("director PackId space is exhausted (no wrap or reuse)")
            }
            Self::CounterOverflow(name) => write!(f, "director counter {name} overflowed"),
            Self::InvalidState(state) => write!(f, "invalid director state: {state}"),
            Self::RngRunSeedMismatch { expected, found } => {
                write!(
                    f,
                    "director RNG run seed {found} does not match bound {expected}"
                )
            }
            Self::RngGameplaySeedMismatch { expected, found } => {
                write!(
                    f,
                    "director gameplay seed {found} does not match expected {expected}"
                )
            }
            Self::RngActBeganMismatch => {
                f.write_str("director RNG gameplay stream is not a fresh Normal Act I begin")
            }
            Self::RngDrawsRegressed { bound, found } => {
                write!(f, "director RNG draw count {found} is below bound {bound}")
            }
            Self::RngDrawsMismatch { bound, found } => {
                write!(
                    f,
                    "director RNG draw count {found} does not match bound {bound}"
                )
            }
            Self::RngFingerprintDeltaTooLarge { delta } => {
                write!(
                    f,
                    "director RNG draw delta {delta} exceeds {MAX_BIND_DRAW_DELTA}"
                )
            }
            Self::RngFingerprintMismatch { expected, found } => {
                write!(
                    f,
                    "director RNG gameplay state {found:#010x} does not match derived {expected:#010x}"
                )
            }
            Self::RngTotalDrawsTooLarge { total } => {
                write!(
                    f,
                    "director RNG total draw count {total} exceeds bounded replay {MAX_TOTAL_BOUND_DRAWS}"
                )
            }
            Self::ActorSetMismatch => {
                f.write_str("director actor records do not match the authoritative actor list")
            }
            Self::ActorOrderMismatch => {
                f.write_str("authoritative actor list is not strictly sorted by MonsterId")
            }
            Self::ActorKindMismatch { actor } => {
                write!(
                    f,
                    "authoritative actor {} kind differs from director record",
                    actor.get()
                )
            }
            Self::ActorPositionMismatch { actor } => {
                write!(
                    f,
                    "authoritative actor {} position differs from synced director record",
                    actor.get()
                )
            }
            Self::ActorFacingMismatch { actor } => {
                write!(
                    f,
                    "authoritative actor {} facing differs from synced director record",
                    actor.get()
                )
            }
            Self::MissingFieldActor(id) => {
                write!(
                    f,
                    "director field actor {} is missing from the live context",
                    id.get()
                )
            }
            Self::DeadFieldActor(id) => {
                write!(
                    f,
                    "director field actor {} is dead and must be removed",
                    id.get()
                )
            }
            Self::SceneryIdentityExhausted => {
                f.write_str("director SceneryId space is exhausted (no wrap or reuse)")
            }
            Self::UnknownScenery(id) => {
                write!(f, "director scenery {} is not live", id.get())
            }
            Self::RngStreamsMismatch => {
                f.write_str("checkpoint RNG streams differ from the supplied world RNG")
            }
            Self::PreexistingGameplayDraws { found } => {
                write!(
                    f,
                    "PreexistingGameplayDraws: director constructor requires fresh Normal Act I RNG: gameplay stream already has {found} draws"
                )
            }
            Self::PreexistingActBegin => {
                f.write_str(
                    "PreexistingActBegin: director constructor requires fresh Normal Act I RNG: gameplay stream already recorded act begins",
                )
            }
            Self::NonFreshGameplayState { expected, found } => {
                write!(
                    f,
                    "NonFreshGameplayState: director constructor requires fresh gameplay state {expected:#010x}, found {found:#010x}"
                )
            }
            Self::ActorDefinitionMismatch { actor } => {
                write!(
                    f,
                    "ActorDefinitionMismatch: authoritative actor {} definition does not match the pinned content",
                    actor.get()
                )
            }
        }
    }
}

impl std::error::Error for DirectorError {}

impl From<RngError> for DirectorError {
    fn from(error: RngError) -> Self {
        Self::Rng(error)
    }
}

impl From<GeometryError> for DirectorError {
    fn from(error: GeometryError) -> Self {
        Self::Geometry(error)
    }
}

impl From<InvalidDirectorState> for DirectorError {
    fn from(state: InvalidDirectorState) -> Self {
        Self::InvalidState(state)
    }
}

/// Verified Normal Act I content usable to construct the bounded director. Only the two
/// accepted rows (`fallen1`, `zombie1`) become playable definitions; their group/party
/// facts are checked against the pinned Blood Moor roster before use.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DirectorContent {
    fallen1: MonsterDefinition,
    zombie1: MonsterDefinition,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDirectorContent {
    fallen1: MonsterDefinition,
    zombie1: MonsterDefinition,
}

impl<'de> Deserialize<'de> for DirectorContent {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = RawDirectorContent::deserialize(deserializer)?;
        let content = Self {
            fallen1: raw.fallen1,
            zombie1: raw.zombie1,
        };
        let canonical = Self::canonical_pinned().map_err(D::Error::custom)?;
        if content != canonical {
            return Err(D::Error::custom(
                "ContentBindingMismatch: DirectorContent stored definitions do not match the pinned Normal fallen1/zombie1 definition fields",
            ));
        }
        Ok(content)
    }
}

impl DirectorContent {
    /// Canonical pinned Normal opening rows (build `20261224.1`, commit `b9cdbd537`) as
    /// typed source facts: `fallen1` and `zombie1` catalog rows with timings from
    /// `timings.json` (identical to the accepted encounter content records). These are
    /// numeric/statistical game facts with provenance, not guessed defaults; they anchor
    /// the director's content binding without requiring installed files at reload.
    fn canonical_pinned_rows() -> Result<(MonsterOpeningRow, MonsterOpeningRow), DirectorError> {
        fn rational(num: i64, den: u64) -> Result<ExactRational, DirectorError> {
            ExactRational::from_ratio(num, den).map_err(DirectorError::Content)
        }
        fn timing(
            frames: u32,
            fps: (i64, u64),
            event: Option<u32>,
        ) -> Result<ModeTiming, DirectorError> {
            Ok(ModeTiming {
                frames_per_direction: frames,
                fps: rational(fps.0, fps.1)?,
                events: event
                    .map(|frame| vec![TimingEvent { frame, count: 1 }])
                    .unwrap_or_default(),
            })
        }
        let fallen_timings = MonsterTimings {
            nu: Some(timing(20, (25, 1), None)?),
            wl: Some(timing(10, (25, 1), None)?),
            rn: None,
            a1: Some(timing(10, (25, 1), Some(7))?),
            a2: Some(timing(15, (25, 1), Some(8))?),
            gh: Some(timing(7, (25, 1), None)?),
            dt: Some(timing(20, (25, 1), None)?),
            unavailable_modes: vec!["RN".to_owned()],
        };
        let zombie_timings = MonsterTimings {
            nu: Some(timing(8, (125, 16), None)?),
            wl: Some(timing(12, (325, 32), None)?),
            rn: Some(timing(8, (25, 2), None)?),
            a1: Some(timing(16, (25, 1), Some(9))?),
            a2: Some(timing(16, (25, 1), Some(9))?),
            gh: Some(timing(5, (475, 32), None)?),
            dt: Some(timing(19, (325, 16), None)?),
            unavailable_modes: Vec::new(),
        };
        let fallen = MonsterOpeningRow {
            logical_key: MONSTER_FALLEN1.to_owned(),
            ai_name: "Fallen".to_owned(),
            level_normal: 1,
            hp_raw: [1, 4],
            life: 10,
            radius: derive_radius(2).map_err(DirectorError::Content)?,
            size: 2,
            stationary: false,
            exp_raw: 18,
            xp: 1,
            cold_effect_percent: -50,
            poison_resist_percent: 0,
            aip: [30, 10, 50, 20, 0, 0, 0, 0],
            melee_aip_index: Some(3),
            melee_chance_percent: 50,
            speed_raw: [5, 5],
            walk_speed: 90,
            chase_speed: 90,
            damage_raw: DamageRaw {
                a1: [1, 2],
                a2: [1, 2],
            },
            damage_units: DamageUnits {
                a1: derive_damage_units([1, 2]).map_err(DirectorError::Content)?,
                a2: derive_damage_units([1, 2]).map_err(DirectorError::Content)?,
            },
            raw_group: [2, 3],
            group: [1, 1],
            party: [2, 3],
            group_lone_override: true,
            timings: fallen_timings,
        };
        let zombie = MonsterOpeningRow {
            logical_key: MONSTER_ZOMBIE1.to_owned(),
            ai_name: "Zombie".to_owned(),
            level_normal: 1,
            hp_raw: [7, 12],
            life: 38,
            radius: derive_radius(2).map_err(DirectorError::Content)?,
            size: 2,
            stationary: false,
            exp_raw: 33,
            xp: 2,
            cold_effect_percent: -50,
            poison_resist_percent: 50,
            aip: [30, 10, 0, 20, 0, 0, 0, 0],
            melee_aip_index: None,
            melee_chance_percent: 100,
            speed_raw: [1, 3],
            walk_speed: 34,
            chase_speed: 62,
            damage_raw: DamageRaw {
                a1: [1, 3],
                a2: [2, 3],
            },
            damage_units: DamageUnits {
                a1: derive_damage_units([1, 3]).map_err(DirectorError::Content)?,
                a2: derive_damage_units([2, 3]).map_err(DirectorError::Content)?,
            },
            raw_group: [1, 2],
            group: [1, 2],
            party: [0, 0],
            group_lone_override: false,
            timings: zombie_timings,
        };
        Ok((fallen, zombie))
    }

    /// Build the canonical pinned definition binding from the source facts.
    pub fn canonical_pinned() -> Result<Self, DirectorError> {
        let (fallen, zombie) = Self::canonical_pinned_rows()?;
        let fallen1 =
            MonsterDefinition::from_opening_row(&fallen).map_err(DirectorError::Monster)?;
        let zombie1 =
            MonsterDefinition::from_opening_row(&zombie).map_err(DirectorError::Monster)?;
        Ok(Self { fallen1, zombie1 })
    }

    /// Whether this content equals the canonical pinned Normal definitions.
    pub fn is_pinned(&self) -> Result<bool, DirectorError> {
        Ok(*self == Self::canonical_pinned()?)
    }

    /// Build from the two accepted Normal opening rows (sorted content order is not
    /// required for the arguments; each row is validated against its own pinned facts).
    pub fn from_opening_rows(
        fallen1: &MonsterOpeningRow,
        zombie1: &MonsterOpeningRow,
    ) -> Result<Self, DirectorError> {
        if fallen1.logical_key != MONSTER_FALLEN1 {
            return Err(DirectorError::Monster(
                crate::monster::MonsterError::Unsupported(
                    crate::monster::UnsupportedMonsterRule::UnsupportedMonsterKind,
                ),
            ));
        }
        if zombie1.logical_key != MONSTER_ZOMBIE1 {
            return Err(DirectorError::Monster(
                crate::monster::MonsterError::Unsupported(
                    crate::monster::UnsupportedMonsterRule::UnsupportedMonsterKind,
                ),
            ));
        }
        if fallen1.raw_group != [2, 3] {
            return Err(DirectorError::InvalidContent(
                InvalidDirectorContent::FallenRawGroupMismatch,
            ));
        }
        if fallen1.group != [1, 1] {
            return Err(DirectorError::InvalidContent(
                InvalidDirectorContent::FallenGroupMismatch,
            ));
        }
        if fallen1.party != [2, 3] {
            return Err(DirectorError::InvalidContent(
                InvalidDirectorContent::FallenPartyMismatch,
            ));
        }
        if !fallen1.group_lone_override {
            return Err(DirectorError::InvalidContent(
                InvalidDirectorContent::FallenLoneOverrideMismatch,
            ));
        }
        if zombie1.raw_group != [1, 2] {
            return Err(DirectorError::InvalidContent(
                InvalidDirectorContent::ZombieRawGroupMismatch,
            ));
        }
        if zombie1.group != [1, 2] {
            return Err(DirectorError::InvalidContent(
                InvalidDirectorContent::ZombieGroupMismatch,
            ));
        }
        if zombie1.party != [0, 0] {
            return Err(DirectorError::InvalidContent(
                InvalidDirectorContent::ZombiePartyMismatch,
            ));
        }
        if zombie1.group_lone_override {
            return Err(DirectorError::InvalidContent(
                InvalidDirectorContent::ZombieLoneOverrideMismatch,
            ));
        }
        let fallen1 =
            MonsterDefinition::from_opening_row(fallen1).map_err(DirectorError::Monster)?;
        let zombie1 =
            MonsterDefinition::from_opening_row(zombie1).map_err(DirectorError::Monster)?;
        let content = Self { fallen1, zombie1 };
        if !content.is_pinned()? {
            return Err(DirectorError::InvalidContent(
                InvalidDirectorContent::DefinitionNotPinned,
            ));
        }
        Ok(content)
    }

    /// Build from a verified build-pinned Normal opening encounter manifest. The manifest
    /// must pass `require_verified()` and contain the `run.normal_opening_encounter`
    /// record with both accepted rows.
    pub fn from_verified_encounter(
        manifest: &EncounterSliceManifest,
    ) -> Result<Self, DirectorError> {
        manifest
            .require_verified()
            .map_err(DirectorError::Content)?;
        let record = manifest
            .record(ENCOUNTER_RECORD_ID)
            .map_err(DirectorError::Content)?;
        let monsters = &record.data().monsters;
        let fallen1 = monsters
            .iter()
            .find(|row| row.logical_key == MONSTER_FALLEN1)
            .ok_or(DirectorError::InvalidContent(
                InvalidDirectorContent::MissingEncounterMonster(MONSTER_FALLEN1),
            ))?;
        let zombie1 = monsters
            .iter()
            .find(|row| row.logical_key == MONSTER_ZOMBIE1)
            .ok_or(DirectorError::InvalidContent(
                InvalidDirectorContent::MissingEncounterMonster(MONSTER_ZOMBIE1),
            ))?;
        Self::from_opening_rows(fallen1, zombie1)
    }

    /// Profile identity carried by this verified content.
    pub const fn profile(&self) -> DirectorProfileId {
        DirectorProfileId::NormalAct1BloodMoor
    }

    /// The validated `fallen1` definition.
    pub const fn fallen1(&self) -> &MonsterDefinition {
        &self.fallen1
    }

    /// The validated `zombie1` definition.
    pub const fn zombie1(&self) -> &MonsterDefinition {
        &self.zombie1
    }

    /// Definition for a bounded supported kind.
    pub const fn definition(&self, kind: MonsterKind) -> &MonsterDefinition {
        match kind {
            MonsterKind::Fallen1 => &self.fallen1,
            MonsterKind::Zombie1 => &self.zombie1,
        }
    }
}

// ---------------------------------------------------------------------------
// Pure source-rule and numeric-policy helpers (independently testable)
// ---------------------------------------------------------------------------

/// Exact non-negative integer round-half-up `floor(num / den + 1/2)` for `den > 0`.
const fn round_half_up_u64(num: u64, den: u64) -> u64 {
    (num * 2 + den) / (2 * den)
}

/// Signed integer nearest rounding, ties away from zero, for `den > 0`.
fn round_half_away_i64(num: i64, den: i64) -> i64 {
    if num >= 0 {
        (num * 2 + den) / (2 * den)
    } else {
        -((-num * 2 + den) / (2 * den))
    }
}

/// `FLOORS[0]` Act I field floor at `minute` (clamped to `PEAK_MINUTE`), rounded as
/// `Math.round` (non-negative half-up) and capped at `MAX_ENEMIES - 60`.
pub fn normal_field_minimum_at_minute(minute: u32) -> u32 {
    let t = minute.min(FIELD_PEAK_MINUTE);
    let floor = if t <= FIELD_ACT_I_OPENED {
        FIELD_OPENING + t * FIELD_PER_MINUTE
    } else {
        // `floor = OPENING + ACT_I_OPENED * PER_MINUTE + (peak - OPENING - ACT_I_OPENED *
        // PER_MINUTE) * (t - ACT_I_OPENED) / (PEAK_MINUTE - ACT_I_OPENED)`.
        let base = FIELD_OPENING + FIELD_ACT_I_OPENED * FIELD_PER_MINUTE;
        let climb = FIELD_ACT_I_PEAK - base;
        let span = FIELD_PEAK_MINUTE - FIELD_ACT_I_OPENED;
        let num = u64::from(base) * u64::from(span) + u64::from(climb) * u64::from(t - 2);
        u32::try_from(round_half_up_u64(num, u64::from(span))).unwrap_or(u32::MAX)
    };
    floor.min(MAX_ENEMIES - 60)
}

/// `densityClock(world)` in ticks: `clamp(world.time - actStart, 0, 360 s)` on the fixed
/// 30 Hz tick grid.
pub fn density_clock_ticks(tick: u64) -> u64 {
    tick.min(ACT_LENGTH_TICKS)
}

/// Source `phaseAt(acts.act1, groundTime(actTime))`: strict `minute < phase.until`, so exact
/// minute boundaries belong to the next phase.
pub fn act_one_phase_at_tick(tick: u64) -> ActOnePhase {
    let minute = tick / (60 * TICKS_PER_SECOND as u64);
    match minute {
        0 => ActOnePhase::BloodMoor,
        1 => ActOnePhase::ColdPlains,
        2 => ActOnePhase::StonyField,
        3 => ActOnePhase::DarkWood,
        4 => ActOnePhase::TamoeHighland,
        _ => ActOnePhase::Catacombs,
    }
}

/// Source `fieldMinimum(minute, stage)` for a fresh Normal Act I (`act: 0`, not farm, not
/// lair, not continued), using density-clock minutes (clamped at 360 s).
pub fn normal_field_minimum_at_tick(tick: u64) -> u32 {
    let clamped = density_clock_ticks(tick);
    let minute = (clamped / (60 * TICKS_PER_SECOND as u64)) as u32;
    normal_field_minimum_at_minute(minute)
}

/// Source `openingFloor(seconds, minimum)` for Act I (`rise` half-up rounding in ticks).
pub fn normal_opening_floor_at_tick(tick: u64) -> u32 {
    let clamped = density_clock_ticks(tick);
    let minimum = normal_field_minimum_at_tick(tick);
    let gentle = GENTLE_SECONDS * TICKS_PER_SECOND as u64;
    let double_gentle = gentle * 2;
    let raised = if clamped < gentle {
        FIRST_FLOOR
    } else if clamped >= double_gentle {
        minimum
    } else {
        let num =
            u64::from(FIRST_FLOOR) * gentle + u64::from(minimum - FIRST_FLOOR) * (clamped - gentle);
        u32::try_from(round_half_up_u64(num, gentle)).unwrap_or(u32::MAX)
    };
    minimum.min(raised)
}

/// Source `rangedCap(minimum) = max(RANGED_FLOOR, round(minimum * 1/3))`.
pub fn ranged_cap_for_minimum(minimum: u32) -> u32 {
    let rounded = round_half_up_u64(u64::from(minimum), 3);
    RANGED_FLOOR.max(u32::try_from(rounded).unwrap_or(u32::MAX))
}

/// Source `openingRangedCap(seconds, cap)` for Act I.
pub fn normal_opening_ranged_cap_at_tick(tick: u64) -> u32 {
    let clamped = density_clock_ticks(tick);
    let minimum = normal_opening_floor_at_tick(tick);
    let cap = ranged_cap_for_minimum(minimum);
    let ranged_from = RANGED_FROM_SECONDS * TICKS_PER_SECOND as u64;
    let gentle = GENTLE_SECONDS * TICKS_PER_SECOND as u64;
    let double_gentle = gentle * 2;
    if clamped < ranged_from {
        0
    } else if clamped < gentle {
        cap.min(FIRST_RANGED)
    } else if clamped >= double_gentle {
        cap
    } else {
        let num =
            u64::from(FIRST_RANGED) * gentle + u64::from(cap - FIRST_RANGED) * (clamped - gentle);
        let raised = u32::try_from(round_half_up_u64(num, gentle)).unwrap_or(u32::MAX);
        cap.min(raised)
    }
}

/// Source `openingBatch(seconds, 1 + floor(minute / 3))`: zero before 60 s.
pub fn normal_opening_batch_at_tick(tick: u64) -> u32 {
    let clamped = density_clock_ticks(tick);
    let gentle = GENTLE_SECONDS * TICKS_PER_SECOND as u64;
    if clamped < gentle {
        0
    } else {
        let minute = (clamped / (60 * TICKS_PER_SECOND as u64)) as u32;
        1 + minute / 3
    }
}

/// Source Normal `playersAt`: `min(4, 1 + floor(actTime * 4 / 360))`, with act time
/// clamped to `ACT_LENGTH`. Reaches 2 at 1:30 (tick 2700), 3 at 3:00, 4 at 4:30.
pub fn normal_players_at_tick(tick: u64) -> u32 {
    let clamped = density_clock_ticks(tick);
    let steps = (clamped * 4) / ACT_LENGTH_TICKS;
    (1 + steps).min(4) as u32
}

/// Source `weighted` over [`BLOOD_MOOR_POOL`]. One gameplay draw selects a slot as
/// `bucket = floor(raw * 9 / 2^32)`; the first slot whose cumulative integer weight is
/// strictly greater than `bucket` wins (`roll -= w; roll < 0` semantics; equality goes to
/// the next slot). Stable source order with both `fallen1` entries preserved.
pub fn blood_moor_pick_slot(raw: u32) -> u8 {
    let bucket = ((u64::from(raw) * u64::from(BLOOD_MOOR_POOL_WEIGHT_TOTAL)) >> 32) as u32;
    let mut cumulative = 0u32;
    for (index, (_, weight)) in BLOOD_MOOR_POOL.iter().enumerate() {
        cumulative += *weight;
        if bucket < cumulative {
            return index as u8;
        }
    }
    (BLOOD_MOOR_POOL.len() - 1) as u8
}

/// Selected roster kind for one gameplay draw over the Blood Moor pool.
pub fn blood_moor_pick(raw: u32) -> EarlyMonsterKind {
    BLOOD_MOOR_POOL[usize::from(blood_moor_pick_slot(raw))].0
}

/// Source `between([min, max])` with integer division replacing JS floating-point
/// multiplication/floor: `min + floor(raw * (max - min + 1) / 2^32)`. Requires
/// `min <= max`; the returned value is bounded by `max`.
pub fn roll_inclusive(raw: u32, min: u32, max: u32) -> u32 {
    debug_assert!(min <= max);
    let span = u64::from(max - min) + 1;
    let value = (u128::from(raw) * u128::from(span)) >> 32;
    min + value as u32
}

/// New angle policy: top 16 bits of a gameplay draw map to the model [`Turn`] domain
/// (`floor(raw / 2^32 * 65536)`).
pub const fn turn_from_angle_draw(raw: u32) -> Turn {
    Turn::from_raw((raw >> 16) as u16)
}

/// `round(raw / 2^32 * units * 65536)` Q16.16 raw units, nearest half-up for non-negative.
pub fn scaled_fraction_raw(raw: u32, units: u32) -> Result<i32, DirectorError> {
    if units > 1 << 20 {
        return Err(DirectorError::CounterOverflow("scaled_fraction_units"));
    }
    let product = u64::from(raw) * u64::from(units);
    let rounded = round_half_up_u64(product, 1 << 16);
    i32::try_from(rounded).map_err(|_| DirectorError::CounterOverflow("scaled_fraction_raw"))
}

/// Source centered offset `(rand - 0.5) * width` in Q16.16 raw units:
/// `round((2*raw - 2^32) * width / 2^17)` nearest, ties away from zero.
pub fn centered_offset_raw(raw: u32, width: u32) -> Result<i32, DirectorError> {
    if width > 1 << 20 {
        return Err(DirectorError::CounterOverflow("centered_offset_width"));
    }
    let midpoint = 1i64 << 32;
    let num = (2 * i64::from(raw) - midpoint) * i64::from(width);
    let rounded = round_half_away_i64(num, 1 << 17);
    i32::try_from(rounded).map_err(|_| DirectorError::CounterOverflow("centered_offset_raw"))
}

fn point_on_ring(
    origin: WorldPoint,
    turn: Turn,
    radius_raw: i32,
) -> Result<WorldPoint, DirectorError> {
    let magnitude = WorldCoord::from_raw(radius_raw).map_err(DirectorError::Geometry)?;
    let vector = UnitVector::from_turn(turn)
        .scaled(magnitude)
        .map_err(DirectorError::Geometry)?;
    origin
        .checked_add_vector(vector)
        .map_err(DirectorError::Geometry)
}

fn draw_gameplay_raw(rng: &mut RngStreams) -> Result<u32, DirectorError> {
    rng.gameplay_mut()
        .next_raw_named(StreamId::Gameplay.name())
        .map_err(DirectorError::Rng)
}

fn prop_kind_from_draw(raw: u32) -> SceneryKind {
    if raw < 0x8000_0000 {
        SceneryKind::Barrel
    } else {
        SceneryKind::Urn
    }
}

/// One wrapping-32 mulberry32 step from `/src/game/simRandom.ts` (`next()`), returning the
/// new state and raw 32-bit output. Used only for bounded RNG lineage/fingerprint checks;
/// authoritative draws always go through `SimRandom::next_raw`.
const fn mulberry32_step(state: u32) -> (u32, u32) {
    let next_state = state.wrapping_add(1_831_565_813);
    let mut t = next_state;
    t = (t ^ (t >> 15)).wrapping_mul(t | 1);
    t ^= t.wrapping_add((t ^ (t >> 7)).wrapping_mul(t | 61));
    (next_state, t ^ (t >> 14))
}

/// Advance a gameplay stream state by `steps` source mulberry32 draws. The caller bounds
/// `steps` (`MAX_BIND_DRAW_DELTA` or `MAX_TOTAL_BOUND_DRAWS`).
fn advance_gameplay_state(mut state: u32, steps: u64) -> u32 {
    for _ in 0..steps {
        state = mulberry32_step(state).0;
    }
    state
}

/// Fresh-constructor precondition for [`Director::start_normal_act_i`]: the supplied
/// `RngStreams` must be a brand-new Normal Act I run (gameplay draws `0`, no act begins,
/// gameplay seed and state equal the run seed). Read-only; any failure leaves the complete
/// RNG snapshot unchanged and occurs before the 20 construction draws.
fn verify_fresh_constructor_rng(rng: &RngStreams) -> Result<(), DirectorError> {
    let gameplay = rng.gameplay();
    if gameplay.draw_count() != 0 {
        return Err(DirectorError::PreexistingGameplayDraws {
            found: gameplay.draw_count(),
        });
    }
    if !gameplay.act_begins().is_empty() {
        return Err(DirectorError::PreexistingActBegin);
    }
    if gameplay.seed() != rng.run_seed() {
        return Err(DirectorError::RngGameplaySeedMismatch {
            expected: rng.run_seed(),
            found: gameplay.seed(),
        });
    }
    if gameplay.state() != gameplay.seed() {
        return Err(DirectorError::NonFreshGameplayState {
            expected: gameplay.seed(),
            found: gameplay.state(),
        });
    }
    Ok(())
}

/// Gameplay stream state immediately after `Director::start_normal_act_i`'s construction:
/// a fresh run-seeded stream followed by `actBegan(5, None)` (0 gameplay draws after the
/// begin; the 20 pre-act constructor draws remain counted in the draw counter).
fn construction_base_state(run_seed: u32) -> Result<u32, DirectorError> {
    let mut fresh = RngStreams::new(run_seed).map_err(DirectorError::Rng)?;
    fresh
        .act_began(NORMAL_ACT_STREAM_ID, None)
        .map_err(DirectorError::Rng)?;
    Ok(fresh.snapshot(StreamId::Gameplay).state)
}

// ---------------------------------------------------------------------------
// Director state
// ---------------------------------------------------------------------------

fn ref_next_raw(state: &mut u32) -> u32 {
    let (next, raw) = mulberry32_step(*state);
    *state = next;
    raw
}

/// Insert one removed id into a sorted, merged, non-adjacent inclusive range ledger.
fn record_removed_range(
    name: &'static str,
    ranges: &mut Vec<RemovedRange>,
    id: u32,
) -> Result<(), DirectorError> {
    if id == 0 {
        return Err(InvalidDirectorState::RemovedRangeLedgerInvalid(name).into());
    }
    let mut start = id;
    let mut end = id;
    let mut index = 0usize;
    while index < ranges.len() {
        let range = ranges[index];
        if u64::from(range.end) + 1 < u64::from(start) {
            index += 1;
            continue;
        }
        if u64::from(end) + 1 < u64::from(range.start) {
            break;
        }
        start = start.min(range.start);
        end = end.max(range.end);
        ranges.remove(index);
    }
    if ranges.len() >= MAX_REMOVED_RANGE_ENTRIES {
        return Err(InvalidDirectorState::RemovedRangeLedgerInvalid(name).into());
    }
    ranges.insert(index, RemovedRange { start, end });
    Ok(())
}

fn validate_counter_consistency(
    name: &'static str,
    next: u64,
    allocated: u64,
    max_next: u64,
) -> Result<(), DirectorError> {
    if next == 0 || next > max_next {
        return Err(InvalidDirectorState::AllocationCounterMismatch(name).into());
    }
    if allocated > MAX_TRACKED_ALLOCATIONS {
        return Err(InvalidDirectorState::AllocationCounterMismatch(name).into());
    }
    if next != allocated + 1 {
        return Err(InvalidDirectorState::AllocationCounterMismatch(name).into());
    }
    Ok(())
}

fn validate_removed_ranges(
    name: &'static str,
    ranges: &[RemovedRange],
    allocated: u64,
) -> Result<(), DirectorError> {
    if ranges.len() > MAX_REMOVED_RANGE_ENTRIES {
        return Err(InvalidDirectorState::RemovedRangeLedgerInvalid(name).into());
    }
    let mut previous_end: u64 = 0;
    for range in ranges {
        if range.start == 0 || range.end < range.start {
            return Err(InvalidDirectorState::RemovedRangeLedgerInvalid(name).into());
        }
        let start = u64::from(range.start);
        let end = u64::from(range.end);
        if end > allocated {
            return Err(InvalidDirectorState::RemovedRangeLedgerInvalid(name).into());
        }
        // Maximal merged ranges: strictly after the previous range by at least a gap.
        if previous_end != 0 && start <= previous_end + 1 {
            return Err(InvalidDirectorState::RemovedRangeLedgerInvalid(name).into());
        }
        previous_end = end;
    }
    Ok(())
}

/// Verify live IDs (strictly increasing, sorted) plus merged removed ranges partition
/// exactly `1..=allocated` with no gap or overlap.
fn validate_id_partition(
    name: &'static str,
    allocated: u64,
    live_ids: &[u32],
    removed: &[RemovedRange],
) -> Result<(), DirectorError> {
    if allocated > MAX_TRACKED_ALLOCATIONS {
        return Err(InvalidDirectorState::AllocationCounterMismatch(name).into());
    }
    validate_removed_ranges(name, removed, allocated)?;
    let mut previous_live = 0u32;
    for &id in live_ids {
        if id == 0 || u64::from(id) > allocated || id <= previous_live {
            return Err(InvalidDirectorState::AllocationLedgerInvalid(name).into());
        }
        previous_live = id;
    }
    let mut live_index = 0usize;
    let mut range_index = 0usize;
    let mut expected: u64 = 1;
    loop {
        let next_live = live_ids.get(live_index).map(|id| u64::from(*id));
        let next_range = removed
            .get(range_index)
            .map(|range| (u64::from(range.start), u64::from(range.end)));
        match (next_live, next_range) {
            (None, None) => break,
            (Some(live), Some((range_start, range_end))) => {
                if live < range_start {
                    if live != expected {
                        return Err(InvalidDirectorState::AllocationLedgerInvalid(name).into());
                    }
                    expected += 1;
                    live_index += 1;
                } else {
                    if range_start != expected {
                        return Err(InvalidDirectorState::AllocationLedgerInvalid(name).into());
                    }
                    expected = range_end + 1;
                    range_index += 1;
                }
            }
            (Some(live), None) => {
                if live != expected {
                    return Err(InvalidDirectorState::AllocationLedgerInvalid(name).into());
                }
                expected += 1;
                live_index += 1;
            }
            (None, Some((range_start, range_end))) => {
                if range_start != expected {
                    return Err(InvalidDirectorState::AllocationLedgerInvalid(name).into());
                }
                expected = range_end + 1;
                range_index += 1;
            }
        }
    }
    if expected != allocated + 1 {
        return Err(InvalidDirectorState::AllocationLedgerInvalid(name).into());
    }
    Ok(())
}

#[derive(Copy, Clone)]
struct ExpectedInitialScenery {
    kind: SceneryKind,
    radius_raw: i32,
    angle_turn: Turn,
    skill_cooldown_draw: u32,
}

/// Independently replay the constructor's 20 gameplay property draws from `run_seed`.
fn expected_initial_scenery(run_seed: u32) -> Result<[ExpectedInitialScenery; 5], DirectorError> {
    let mut state = run_seed;
    let mut records = [ExpectedInitialScenery {
        kind: SceneryKind::Barrel,
        radius_raw: 0,
        angle_turn: Turn::ZERO,
        skill_cooldown_draw: 0,
    }; 5];
    for record in &mut records {
        let angle_raw = ref_next_raw(&mut state);
        let radius_draw = ref_next_raw(&mut state);
        let kind_raw = ref_next_raw(&mut state);
        let skill_cooldown_draw = ref_next_raw(&mut state);
        let radius_raw = INITIAL_PROP_RADIUS_BASE_UNITS * Q16_16_SCALE
            + scaled_fraction_raw(radius_draw, INITIAL_PROP_RADIUS_SPAN_UNITS)?;
        *record = ExpectedInitialScenery {
            kind: prop_kind_from_draw(kind_raw),
            radius_raw,
            angle_turn: turn_from_angle_draw(angle_raw),
            skill_cooldown_draw,
        };
    }
    Ok(records)
}

/// One planned monster from replaying a director step's draw sequence.
#[derive(Clone, Debug, PartialEq, Eq)]
struct PlannedMonster {
    pool_kind: EarlyMonsterKind,
    pack_index: usize,
    member_index: u16,
    party_index: Option<u16>,
    party_size: u16,
    position: WorldPoint,
    facing: UnitVector,
    skill_cooldown_draw: u32,
}

/// One planned pack from replaying a director step's draw sequence.
#[derive(Clone, Debug, PartialEq, Eq)]
struct PlannedPack {
    pool_kind: EarlyMonsterKind,
    anchor: WorldPoint,
    member_party_sizes: Vec<u16>,
}

/// One planned `placeProps` placement from replaying a director step's draw sequence.
#[derive(Clone, Debug, PartialEq, Eq)]
struct PlannedPlacement {
    kind: SceneryKind,
    position: WorldPoint,
    angle_turn: Turn,
    radius_raw: i32,
    skill_cooldown_draw: u32,
}

/// Result of replaying one director tick's RNG draws from a given start state.
#[derive(Clone, Debug, PartialEq, Eq)]
struct PlannedTick {
    monsters: Vec<PlannedMonster>,
    packs: Vec<PlannedPack>,
    placements: Vec<PlannedPlacement>,
    draw_delta: u64,
    end_state: u32,
    owed: u64,
    ranged_held_hit: bool,
}

struct ReplayRng {
    state: u32,
    draws: u64,
}

impl ReplayRng {
    fn next(&mut self) -> u32 {
        let (next, raw) = mulberry32_step(self.state);
        self.state = next;
        self.draws += 1;
        raw
    }
}

/// Replay one bounded director tick's draw sequence from `start_state`, mirroring the
/// source-ordered spawn loop and `placeProps` draws without mutating any world state.
///
/// Used by step-history validation so every committed tick's allocations, draw delta,
/// owed counter and held flag are independently re-derivable from the recorded RNG start.
/// Any unsupported encounter, geometry failure or bound overflow makes the history invalid.
fn plan_tick(
    start_state: u32,
    tick: u64,
    alive_before: u32,
    ranged_before: u32,
    scenery_live_before: u32,
    owed_before: u64,
    hero: WorldPoint,
) -> Result<PlannedTick, DirectorError> {
    if tick == 0 || tick > LAST_SUPPORTED_TICK {
        return Err(
            InvalidDirectorState::StepHistoryInvalid("tick outside supported range").into(),
        );
    }
    if alive_before > MAX_ENEMIES || ranged_before > alive_before {
        return Err(InvalidDirectorState::StepHistoryInvalid("alive/ranged range").into());
    }
    if scenery_live_before > PROP_CAP {
        return Err(InvalidDirectorState::StepHistoryInvalid("scenery live range").into());
    }
    let mut rng = ReplayRng {
        state: start_state,
        draws: 0,
    };
    let alive = i64::from(alive_before);
    let mut ranged = ranged_before;
    let minimum = normal_opening_floor_at_tick(tick);
    let ranged_cap = normal_opening_ranged_cap_at_tick(tick);

    let mut owed = owed_before;
    let mut batch: u32 = 0;
    // The batch/prop timer fires on ticks 1, 31, 61, ... (validated separately).
    if (tick - 1).is_multiple_of(PLACE_PROP_TICK_PERIOD) {
        let raw_batch = normal_opening_batch_at_tick(tick);
        if raw_batch > 0 {
            let paid = raw_batch.min(u32::try_from(owed).unwrap_or(u32::MAX));
            owed -= u64::from(paid);
            batch = raw_batch - paid;
        }
    }
    let mut spawns: i64 = (i64::from(minimum) - alive).clamp(0, i64::from(TOP_UP_PER_FRAME));
    spawns = (spawns + i64::from(batch)).min(i64::from(MAX_ENEMIES) - alive);
    let planned = spawns;

    let mut debt_total: u64 = 0;
    let mut monsters: Vec<PlannedMonster> = Vec::new();
    let mut packs: Vec<PlannedPack> = Vec::new();
    let mut ranged_held_hit = false;

    for _try in 0..TOP_UP_PER_FRAME {
        if spawns <= 0 {
            break;
        }
        let pick_raw = rng.next();
        let kind = blood_moor_pick(pick_raw);
        let facts = pool_facts(kind);
        if facts.from_afar && ranged >= ranged_cap {
            ranged_held_hit = true;
            continue;
        }
        if !facts.supported {
            return Err(DirectorError::Unsupported(
                UnsupportedEncounter::PoolMonster {
                    at_tick: tick,
                    kind,
                },
            ));
        }
        let angle_raw = rng.next();
        let turn = turn_from_angle_draw(angle_raw);
        let anchor = point_on_ring(hero, turn, FIELD_SPAWN_RADIUS_RAW)?;
        let group = roll_inclusive(rng.next(), facts.group[0], facts.group[1]);
        let minion_slots = facts.party[0].max(facts.party[1]) as usize;
        let minion_kinds = &facts.minions[..facts.minions.len().min(minion_slots)];
        let budget_at_call = spawns;
        let mut pack: Vec<Vec<EarlyMonsterKind>> = Vec::new();
        let mut pack_span: i64 = 0;
        for member in 0..group {
            if member > 0 && pack_span >= budget_at_call {
                break;
            }
            let party = if minion_kinds.is_empty() {
                Vec::new()
            } else {
                let size = roll_inclusive(rng.next(), facts.party[0], facts.party[1]);
                (0..size)
                    .map(|index| minion_kinds[index as usize % minion_kinds.len()])
                    .collect::<Vec<_>>()
            };
            pack_span += 1 + party.len() as i64;
            pack.push(party);
        }
        let size: i64 = pack.iter().map(|party| 1 + party.len() as i64).sum();
        let own: i64 = pack
            .iter()
            .map(|party| party.iter().filter(|k| **k == kind).count() as i64)
            .sum();
        let pack_debt = (size - budget_at_call).max(0).min(own);
        debt_total = debt_total
            .checked_add(pack_debt as u64)
            .ok_or(DirectorError::CounterOverflow("debt_total"))?;
        let pack_index = packs.len();
        let member_party_sizes: Vec<u16> = pack
            .iter()
            .map(|party| {
                u16::try_from(party.len()).map_err(|_| DirectorError::CounterOverflow("party_size"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        packs.push(PlannedPack {
            pool_kind: kind,
            anchor,
            member_party_sizes: member_party_sizes.clone(),
        });
        let mut came_count: i64 = 0;
        for (member_index, party) in pack.iter().enumerate() {
            let member_index_u16 = u16::try_from(member_index)
                .map_err(|_| DirectorError::CounterOverflow("member_index"))?;
            let party_size = member_party_sizes[member_index];
            if kind.supported_monster_kind().is_none() {
                return Err(DirectorError::Unsupported(
                    UnsupportedEncounter::PoolMonster {
                        at_tick: tick,
                        kind,
                    },
                ));
            }
            let member_x = rng.next();
            let member_y = rng.next();
            let member_skill = rng.next();
            let member_position = offset_point(anchor, member_x, member_y, false)?;
            monsters.push(PlannedMonster {
                pool_kind: kind,
                pack_index,
                member_index: member_index_u16,
                party_index: None,
                party_size,
                position: member_position,
                facing: UnitVector::from_turn(turn),
                skill_cooldown_draw: member_skill,
            });
            came_count += 1;
            for (party_index, follower) in party.iter().enumerate() {
                let party_index_u16 = u16::try_from(party_index)
                    .map_err(|_| DirectorError::CounterOverflow("party_index"))?;
                if follower.supported_monster_kind().is_none() {
                    return Err(DirectorError::Unsupported(
                        UnsupportedEncounter::PoolMonster {
                            at_tick: tick,
                            kind: *follower,
                        },
                    ));
                }
                let follower_x = rng.next();
                let follower_y = rng.next();
                let follower_skill = rng.next();
                let follower_position = offset_point(anchor, follower_x, follower_y, true)?;
                monsters.push(PlannedMonster {
                    pool_kind: *follower,
                    pack_index,
                    member_index: member_index_u16,
                    party_index: Some(party_index_u16),
                    party_size,
                    position: follower_position,
                    facing: UnitVector::from_turn(turn),
                    skill_cooldown_draw: follower_skill,
                });
                came_count += 1;
                if follower.from_afar() {
                    ranged = ranged.saturating_add(1);
                }
            }
            if kind.from_afar() {
                ranged = ranged.saturating_add(1);
            }
        }
        spawns -= came_count;
    }

    let overshoot = alive + (planned - spawns) - i64::from(minimum) - i64::from(batch);
    if overshoot > 0 {
        let repaid = debt_total.min(overshoot as u64);
        owed = owed
            .checked_add(repaid)
            .ok_or(DirectorError::CounterOverflow("owed"))?;
        if owed > MAX_OWED {
            return Err(DirectorError::CounterOverflow("owed_bound"));
        }
    }
    if let Some(event) = ACT_ONE_EVENTS.first()
        && u64::from(event.at_seconds) * TICKS_PER_SECOND as u64 <= tick
    {
        return Err(DirectorError::Unsupported(
            UnsupportedEncounter::ScheduledEvent {
                at_tick: tick,
                event: *event,
            },
        ));
    }

    let mut placements: Vec<PlannedPlacement> = Vec::new();
    if (tick - 1).is_multiple_of(PLACE_PROP_TICK_PERIOD) {
        let mut live = scenery_live_before;
        while live < PROP_CAP {
            let extra_raw = rng.next();
            let angle_raw = rng.next();
            let kind_raw = rng.next();
            let skill_cooldown_draw = rng.next();
            let turn = turn_from_angle_draw(angle_raw);
            let radius_raw = FIELD_SPAWN_RADIUS_RAW
                + scaled_fraction_raw(extra_raw, PLACE_PROP_EXTRA_SPAN_UNITS)?;
            let position = point_on_ring(hero, turn, radius_raw)?;
            placements.push(PlannedPlacement {
                kind: prop_kind_from_draw(kind_raw),
                position,
                angle_turn: turn,
                radius_raw,
                skill_cooldown_draw,
            });
            live += 1;
        }
    }

    let _ = rng.draws;
    Ok(PlannedTick {
        monsters,
        packs,
        placements,
        draw_delta: rng.draws,
        end_state: rng.state,
        owed,
        ranged_held_hit,
    })
}

/// One committed director-step record used to audit allocation and RNG provenance.
///
/// The gameplay RNG state is a pure function of the draw count from the fresh act begin,
/// so `start_draws`/`end_draws` fully identify the RNG interval of the step. Validation
/// replays every tick from `start_draws` and requires the exact allocation counts, draw
/// delta, owed counter and held flag recorded here, in addition to the draw chain between
/// consecutive ticks (`start_draws >= previous end_draws`, first tick start exactly `20`).
/// For that recorded history, fabricating a tick's allocations or lowering cumulative
/// monster/pack/scenery counters fails typed for every tick, not only tick 1, and live
/// counts are closed against the checkpoint's final live actor/scenery sets and the last
/// recorded live-after counts. A different draw interval whose RNG state/allocations form
/// another fully consistent reachable sequence is an accepted alternate world-draw
/// history (see the module-level "Scope of the director's history audit").
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StepRecord {
    /// 1-based director tick (`history[i].tick == i + 1`).
    pub tick: u64,
    /// Hero position supplied to this director phase (also anchors placement positions).
    pub hero_position: WorldPoint,
    /// Gameplay draw count when the director step started.
    pub start_draws: u64,
    /// Live ordinary actors before spawning.
    pub alive_before: u32,
    /// Ranged (`fromAfar`) live actors before spawning (always 0 for the supported roster).
    pub ranged_before: u32,
    /// Live breakable scenery records at this step's start (`5` at tick 1, exactly `10`
    /// at tick 2 because no tick-0/tick-1 removal is legal; later ticks may be lower after
    /// legal removals).
    pub scenery_live_before: u32,
    /// Gameplay draw count immediately after the director step finished.
    pub end_draws: u64,
    /// Cumulative monsters allocated after this step (never decremented).
    pub monster_allocated: u64,
    /// Cumulative packs allocated after this step (never decremented).
    pub pack_allocated: u64,
    /// Cumulative scenery ids allocated after this step (starts at the 5 initial props).
    pub scenery_allocated: u64,
    /// Persisted batch-debt counter after this step.
    pub owed: u64,
    /// Latched `rangedFull` hit flag after this step.
    pub ranged_held: bool,
}

/// Persistent pack-frame metadata allocated once per accepted `spawnPack` call.
///
/// The frame carries the pack anchor (the member-0 leader's `offscreenPoint`), group size
/// and each member's party size. Live actors reference the frame; removing a dead leader
/// keeps surviving party followers valid against the frame, while a pack with no live
/// actor is pruned. `pack_id` allocation stays monotonic and is never reused.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PackFrameRecord {
    /// Monotonic pack-frame id (`1..=u32::MAX`, never reused).
    pub pack_id: PackId,
    /// Member-0 leader pack anchor (`offscreenPoint(world, fieldAngle(world))`).
    pub anchor: WorldPoint,
    /// Source leader pool kind (`fallen1` or `zombie1`).
    pub pool_kind: EarlyMonsterKind,
    /// Tick the pack spawned (`1..=director ticks`).
    pub spawned_tick: u64,
    /// Party size (`0` when none) for each group member `0..len`.
    pub member_party_sizes: Vec<u16>,
}

/// Bounded Normal Act I Blood Moor director state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Director {
    schema: u32,
    profile: DirectorProfileId,
    act_index: u32,
    act_stream: u32,
    generation: u32,
    ticks: u64,
    phase: ActOnePhase,
    next_event_index: u32,
    batch_timer_ticks: u32,
    prop_timer_ticks: u32,
    next_monster_id: u64,
    next_pack_id: u64,
    next_scenery_id: u64,
    monster_allocated: u64,
    pack_allocated: u64,
    scenery_allocated: u64,
    owed: u64,
    ranged_held: bool,
    rng_binding: DirectorRngBinding,
    content: DirectorContent,
    initial_hero_position: WorldPoint,
    step_history: Vec<StepRecord>,
    packs: Vec<PackFrameRecord>,
    actors: Vec<FieldActorRecord>,
    scenery: Vec<ScenerySpawnRequest>,
    monster_removed: Vec<RemovedRange>,
    pack_removed: Vec<RemovedRange>,
    scenery_removed: Vec<RemovedRange>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDirector {
    schema: u32,
    profile: DirectorProfileId,
    act_index: u32,
    act_stream: u32,
    generation: u32,
    ticks: u64,
    phase: ActOnePhase,
    next_event_index: u32,
    batch_timer_ticks: u32,
    prop_timer_ticks: u32,
    next_monster_id: u64,
    next_pack_id: u64,
    next_scenery_id: u64,
    monster_allocated: u64,
    pack_allocated: u64,
    scenery_allocated: u64,
    owed: u64,
    ranged_held: bool,
    rng_binding: DirectorRngBinding,
    content: DirectorContent,
    packs: Vec<PackFrameRecord>,
    actors: Vec<FieldActorRecord>,
    scenery: Vec<ScenerySpawnRequest>,
    initial_hero_position: WorldPoint,
    step_history: Vec<StepRecord>,
    monster_removed: Vec<RemovedRange>,
    pack_removed: Vec<RemovedRange>,
    scenery_removed: Vec<RemovedRange>,
}

impl<'de> Deserialize<'de> for Director {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = RawDirector::deserialize(deserializer)?;
        let director = Director {
            schema: raw.schema,
            profile: raw.profile,
            act_index: raw.act_index,
            act_stream: raw.act_stream,
            generation: raw.generation,
            ticks: raw.ticks,
            phase: raw.phase,
            next_event_index: raw.next_event_index,
            batch_timer_ticks: raw.batch_timer_ticks,
            prop_timer_ticks: raw.prop_timer_ticks,
            next_monster_id: raw.next_monster_id,
            next_pack_id: raw.next_pack_id,
            next_scenery_id: raw.next_scenery_id,
            monster_allocated: raw.monster_allocated,
            pack_allocated: raw.pack_allocated,
            scenery_allocated: raw.scenery_allocated,
            owed: raw.owed,
            ranged_held: raw.ranged_held,
            rng_binding: raw.rng_binding,
            content: raw.content,
            initial_hero_position: raw.initial_hero_position,
            step_history: raw.step_history,
            packs: raw.packs,
            actors: raw.actors,
            scenery: raw.scenery,
            monster_removed: raw.monster_removed,
            pack_removed: raw.pack_removed,
            scenery_removed: raw.scenery_removed,
        };
        director.validate().map_err(D::Error::custom)?;
        Ok(director)
    }
}

/// Expected pack from a full step-history replay.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ExpectedPack {
    anchor: WorldPoint,
    pool_kind: EarlyMonsterKind,
    spawned_tick: u64,
    member_party_sizes: Vec<u16>,
}

/// Expected monster allocation from a full step-history replay.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ExpectedMonster {
    pool_kind: EarlyMonsterKind,
    pack_id: u32,
    member_index: u16,
    party_index: Option<u16>,
    spawned_tick: u64,
}

/// Expected placed scenery record from a full step-history replay.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ExpectedPlacement {
    spawned_tick: u64,
    placement: PlannedPlacement,
}

/// Replayed provenance for every allocation in `Director::step_history`.
///
/// Built fresh during `validate`; never serialized or stored. Live packs, actors and
/// placed scenery records are checked against it so ids/kind/membership/anchor/position
/// cannot be substituted independently of the audited step history.
#[derive(Default)]
struct ValidatedLedger {
    packs: BTreeMap<u32, ExpectedPack>,
    monsters: BTreeMap<u32, ExpectedMonster>,
    placements: BTreeMap<u32, ExpectedPlacement>,
}

impl Director {
    /// Construct a fresh bounded Normal Act I Blood Moor director and replay the source
    /// `Game.reset` constructor ordering on **fresh** `rng`:
    /// 1. five initial scenery placements (20 gameplay draws at the pre-act stream state);
    /// 2. `actBegan(5, None)` resetting the gameplay stream to the Act I stream.
    ///
    /// **Fresh precondition (checked before any mutation or draw):** the gameplay stream
    /// must have `0` draws, an empty act-begin map, and fresh seed/state (`seed ==
    /// run_seed == state`). Otherwise this returns
    /// [`DirectorError::PreexistingGameplayDraws`] (or [`DirectorError::PreexistingActBegin`],
    /// [`DirectorError::RngGameplaySeedMismatch`], [`DirectorError::NonFreshGameplayState`])
    /// with the complete `RngStreams` snapshot byte-for-byte unchanged and no director
    /// allocated. The unused `item_id` and `shattered_light` streams may carry their own
    /// states and are preserved bit-for-bit. Call this before the first opening-hand draw;
    /// restore saved runs through [`DirectorCheckpoint::into_parts_with_actors`], never by
    /// reconstructing.
    ///
    /// The five initial placements are persisted in the returned director (ids `1..=5`,
    /// tick `0`, origin [`SceneryOrigin::Initial`]) as well as returned in
    /// [`DirectorInit::initial_scenery`], so a tick-0 checkpoint keeps them.
    ///
    /// The whole operation is staged on a cloned RNG: any draw/act-began/geometry failure
    /// leaves `rng` unchanged. `content` must be validated from the accepted Normal rows;
    /// the stored binding is definition-level (the `MonsterDefinition` fields consumed by
    /// the bounded actors), not equality of raw row fields unused by `MonsterDefinition`.
    pub fn start_normal_act_i(
        content: &DirectorContent,
        rng: &mut RngStreams,
        hero_position: WorldPoint,
    ) -> Result<DirectorInit, DirectorError> {
        if content.profile() != DirectorProfileId::NormalAct1BloodMoor {
            return Err(DirectorError::InvalidContent(
                InvalidDirectorContent::MissingEncounterMonster(MONSTER_FALLEN1),
            ));
        }
        // Fresh precondition: read-only, before cloning/staging/drawing/mutating anything.
        verify_fresh_constructor_rng(rng)?;
        let mut staged_rng = rng.clone();
        let mut initial_scenery = Vec::with_capacity(INITIAL_PROPS as usize);
        for index in 0..INITIAL_PROPS {
            let angle_raw = draw_gameplay_raw(&mut staged_rng)?;
            let radius_draw = draw_gameplay_raw(&mut staged_rng)?;
            let kind_raw = draw_gameplay_raw(&mut staged_rng)?;
            let skill_cooldown_draw = draw_gameplay_raw(&mut staged_rng)?;
            let turn = turn_from_angle_draw(angle_raw);
            let radius_raw = INITIAL_PROP_RADIUS_BASE_UNITS * Q16_16_SCALE
                + scaled_fraction_raw(radius_draw, INITIAL_PROP_RADIUS_SPAN_UNITS)?;
            let position = point_on_ring(hero_position, turn, radius_raw)?;
            initial_scenery.push(ScenerySpawnRequest {
                scenery_id: SceneryId::new(index + 1),
                kind: prop_kind_from_draw(kind_raw),
                position,
                angle_turn: turn,
                radius_raw,
                skill_cooldown_draw,
                origin: SceneryOrigin::Initial,
                spawned_tick: 0,
            });
        }
        staged_rng
            .act_began(NORMAL_ACT_STREAM_ID, None)
            .map_err(DirectorError::Rng)?;
        let rng_binding = DirectorRngBinding::from_rng(&staged_rng)?;
        let director = Director {
            schema: DIRECTOR_SCHEMA_VERSION,
            profile: DirectorProfileId::NormalAct1BloodMoor,
            act_index: NORMAL_ACT_INDEX,
            act_stream: NORMAL_ACT_STREAM_ID,
            generation: INITIAL_DIRECTOR_GENERATION,
            ticks: 0,
            phase: ActOnePhase::BloodMoor,
            next_event_index: 0,
            batch_timer_ticks: 0,
            prop_timer_ticks: 0,
            next_monster_id: 1,
            next_pack_id: 1,
            next_scenery_id: u64::from(INITIAL_PROPS) + 1,
            monster_allocated: 0,
            pack_allocated: 0,
            scenery_allocated: u64::from(INITIAL_PROPS),
            owed: 0,
            ranged_held: false,
            rng_binding,
            content: content.clone(),
            initial_hero_position: hero_position,
            step_history: Vec::new(),
            packs: Vec::new(),
            actors: Vec::new(),
            scenery: initial_scenery.clone(),
            monster_removed: Vec::new(),
            pack_removed: Vec::new(),
            scenery_removed: Vec::new(),
        };
        director.validate()?;
        *rng = staged_rng;
        Ok(DirectorInit {
            director,
            initial_scenery,
        })
    }

    /// Validate every stored invariant (checkpoint tamper guard). This checks local
    /// structure (schema, tick/phase, timers, pinned content binding, cumulative allocation
    /// counters and removed-range ledgers, per-tick audited step history, replayed pack/
    /// actor/scenery provenance and persistent scenery tables). Cross-context checks against
    /// an exact `RngStreams` / `MonsterActor` snapshot happen in
    /// [`DirectorCheckpoint::new`]/[`DirectorCheckpoint::validate`].
    pub fn validate(&self) -> Result<(), DirectorError> {
        if self.schema != DIRECTOR_SCHEMA_VERSION {
            return Err(InvalidDirectorState::UnsupportedSchema(self.schema).into());
        }
        if self.profile != DirectorProfileId::NormalAct1BloodMoor {
            return Err(InvalidDirectorState::WrongActStream(self.act_stream).into());
        }
        if self.act_index != NORMAL_ACT_INDEX {
            return Err(InvalidDirectorState::WrongActIndex(self.act_index).into());
        }
        if self.act_stream != NORMAL_ACT_STREAM_ID {
            return Err(InvalidDirectorState::WrongActStream(self.act_stream).into());
        }
        if self.generation != INITIAL_DIRECTOR_GENERATION {
            return Err(InvalidDirectorState::WrongGeneration(self.generation).into());
        }
        if self.ticks > LAST_SUPPORTED_TICK {
            return Err(InvalidDirectorState::TickOutOfSupportedRange(self.ticks).into());
        }
        if self.phase != act_one_phase_at_tick(self.ticks) || self.phase != ActOnePhase::BloodMoor {
            return Err(InvalidDirectorState::PhaseMismatch.into());
        }
        if usize::try_from(self.next_event_index).map_or(true, |i| i >= ACT_ONE_EVENTS.len())
            || self.next_event_index != 0
        {
            return Err(InvalidDirectorState::EventCursorInvalid(self.next_event_index).into());
        }
        // Both source timers decrement at 30 Hz, fire at ticks 1, 31, 61, ... and reset
        // to one second: after tick t the remaining value is 30 - ((t - 1) % 30).
        let expected_timer = if self.ticks == 0 {
            0
        } else {
            TICKS_PER_SECOND - ((self.ticks - 1) % u64::from(TICKS_PER_SECOND)) as u32
        };
        if self.batch_timer_ticks != expected_timer {
            return Err(InvalidDirectorState::TimerMismatch("batch").into());
        }
        if self.prop_timer_ticks != expected_timer {
            return Err(InvalidDirectorState::TimerMismatch("prop").into());
        }
        if self.next_monster_id == 0 || self.next_monster_id > u64::from(u32::MAX) + 1 {
            return Err(
                InvalidDirectorState::MonsterIdCounterOutOfRange(self.next_monster_id).into(),
            );
        }
        if self.next_pack_id == 0 || self.next_pack_id > u64::from(u32::MAX) + 1 {
            return Err(InvalidDirectorState::PackIdCounterOutOfRange(self.next_pack_id).into());
        }
        if self.next_scenery_id < u64::from(INITIAL_PROPS) + 1
            || self.next_scenery_id > u64::from(u32::MAX) + 1
        {
            return Err(
                InvalidDirectorState::SceneryIdCounterOutOfRange(self.next_scenery_id).into(),
            );
        }
        validate_counter_consistency(
            "monster",
            self.next_monster_id,
            self.monster_allocated,
            u64::from(u32::MAX) + 1,
        )?;
        validate_counter_consistency(
            "pack",
            self.next_pack_id,
            self.pack_allocated,
            u64::from(u32::MAX) + 1,
        )?;
        validate_counter_consistency(
            "scenery",
            self.next_scenery_id,
            self.scenery_allocated,
            u64::from(u32::MAX) + 1,
        )?;
        if self.scenery_allocated < u64::from(INITIAL_PROPS) {
            return Err(InvalidDirectorState::AllocationCounterMismatch("scenery").into());
        }
        if self.owed > MAX_OWED {
            return Err(InvalidDirectorState::OwedOutOfRange(self.owed).into());
        }
        // Complete semantic content binding: stored definitions must be the pinned
        // accepted Normal definition fields, never a second forged self-consistent profile.
        if self.content != DirectorContent::canonical_pinned()? {
            return Err(InvalidDirectorState::ContentBindingMismatch.into());
        }
        self.rng_binding.validate_internal()?;
        let ledger = self.validate_step_history()?;
        self.validate_packs(&ledger)?;
        self.validate_actors(&ledger)?;
        self.validate_scenery(&ledger)?;
        Ok(())
    }

    /// Validate fresh tick-0 invariants and the full per-tick step history by replaying
    /// every committed tick from its recorded RNG start. Returns the replayed provenance
    /// ledger used to bind live packs/actors/placed scenery and cumulative counters.
    fn validate_step_history(&self) -> Result<ValidatedLedger, DirectorError> {
        let run_seed = self.rng_binding.run_seed;
        let base_state = construction_base_state(run_seed)?;
        let mut ledger = ValidatedLedger::default();
        if self.ticks == 0 {
            if !self.step_history.is_empty()
                || self.rng_binding.draws != INITIAL_CONSTRUCTION_DRAWS
                || self.rng_binding.state != base_state
            {
                return Err(
                    InvalidDirectorState::StepHistoryInvalid("fresh tick-0 RNG/history").into(),
                );
            }
            // Fresh tick-0 state has no step history behind it: the owed batch-debt counter
            // and the latched `rangedFull` flag must be their constructor values here, not
            // only rejected later by tick-1 replay.
            if self.owed != 0 || self.ranged_held {
                return Err(InvalidDirectorState::StepHistoryInvalid(
                    "fresh tick-0 owed must be 0 and ranged_held false",
                )
                .into());
            }
            let fresh_initial = self.scenery.len() == INITIAL_PROPS as usize
                && self.scenery.iter().enumerate().all(|(index, record)| {
                    record.scenery_id.get() == index as u32 + 1
                        && record.origin == SceneryOrigin::Initial
                        && record.spawned_tick == 0
                })
                && self.scenery_removed.is_empty()
                && self.scenery_allocated == u64::from(INITIAL_PROPS)
                && self.next_scenery_id == u64::from(INITIAL_PROPS) + 1;
            let fresh_monsters = self.actors.is_empty()
                && self.packs.is_empty()
                && self.monster_removed.is_empty()
                && self.pack_removed.is_empty()
                && self.monster_allocated == 0
                && self.pack_allocated == 0
                && self.next_monster_id == 1
                && self.next_pack_id == 1;
            if !fresh_initial || !fresh_monsters {
                return Err(InvalidDirectorState::InitialSceneryIncomplete.into());
            }
            return Ok(ledger);
        }
        if self.step_history.len() as u64 != self.ticks
            || self.step_history.len() > LAST_SUPPORTED_TICK as usize
        {
            return Err(InvalidDirectorState::StepHistoryInvalid(
                "history length must equal ticks",
            )
            .into());
        }
        let mut prev_monster = 0u64;
        let mut prev_pack = 0u64;
        let mut prev_scenery = u64::from(INITIAL_PROPS);
        let mut prev_end_draws = 0u64;
        let mut prev_end_state = base_state;
        let mut prev_owed = 0u64;
        let mut prev_held = false;
        let mut prev_live_after: u32 = 0;
        let mut prev_scenery_live_after: u32 = INITIAL_PROPS;
        let mut expected_tick = 1u64;
        // Lower bounds from the checkpoint's FINAL live sets: any actor/prop that is live
        // in the final state must already have been live at the start of every later tick
        // (ids are unique and never respawned; removed ids are disjoint from final live
        // ids by the partition check). This closes histories whose recorded live counts
        // undercount older survivors, which replay alone cannot see because replay only
        // checks allocations/draws for the recorded `alive_before`.
        let history_len = self.ticks as usize + 1;
        let mut final_actors_by_tick = vec![0u32; history_len];
        for actor in &self.actors {
            if actor.spawned_tick > self.ticks {
                return Err(InvalidDirectorState::StepHistoryInvalid(
                    "final live actor spawned beyond checkpoint ticks",
                )
                .into());
            }
            let slot = &mut final_actors_by_tick[actor.spawned_tick as usize];
            *slot = slot
                .checked_add(1)
                .ok_or(InvalidDirectorState::StepHistoryInvalid(
                    "final live actor count overflow",
                ))?;
        }
        let mut final_scenery_by_tick = vec![0u32; history_len];
        for record in &self.scenery {
            if record.spawned_tick > self.ticks {
                return Err(InvalidDirectorState::StepHistoryInvalid(
                    "final live scenery spawned beyond checkpoint ticks",
                )
                .into());
            }
            let slot = &mut final_scenery_by_tick[record.spawned_tick as usize];
            *slot = slot
                .checked_add(1)
                .ok_or(InvalidDirectorState::StepHistoryInvalid(
                    "final live scenery count overflow",
                ))?;
        }
        let mut required_alive_before: u32 = 0;
        let mut required_scenery_before: u32 = 0;
        for record in &self.step_history {
            if record.tick != expected_tick {
                return Err(InvalidDirectorState::StepHistoryInvalid(
                    "history ticks must be 1..=ticks in order",
                )
                .into());
            }
            let start_state = if expected_tick == 1 {
                if record.start_draws != INITIAL_CONSTRUCTION_DRAWS {
                    return Err(InvalidDirectorState::StepHistoryInvalid(
                        "tick 1 must start at 20 draws (director before opening-hand draws)",
                    )
                    .into());
                }
                base_state
            } else {
                if record.start_draws < prev_end_draws {
                    return Err(InvalidDirectorState::StepHistoryInvalid(
                        "draw count regressed between ticks",
                    )
                    .into());
                }
                if record.start_draws > self.rng_binding.draws {
                    return Err(InvalidDirectorState::StepHistoryInvalid(
                        "tick start draws exceed the bound RNG snapshot",
                    )
                    .into());
                }
                advance_gameplay_state(prev_end_state, record.start_draws - prev_end_draws)
            };
            // Final live actors/props spawned before this tick must have been present at
            // its start (the ids are never respawned and tombstones are disjoint). Accumulate
            // the tick `expected_tick - 1` final survivors before applying the bound.
            let previous_tick = (expected_tick - 1) as usize;
            required_alive_before = required_alive_before
                .checked_add(final_actors_by_tick[previous_tick])
                .ok_or(InvalidDirectorState::StepHistoryInvalid(
                    "surviving live actor lower bound overflow",
                ))?;
            required_scenery_before = required_scenery_before
                .checked_add(final_scenery_by_tick[previous_tick])
                .ok_or(InvalidDirectorState::StepHistoryInvalid(
                    "surviving live scenery lower bound overflow",
                ))?;
            if record.alive_before > prev_live_after || record.alive_before > MAX_ENEMIES {
                return Err(InvalidDirectorState::StepHistoryInvalid(
                    "alive_before exceeds live bound",
                )
                .into());
            }
            if record.alive_before < required_alive_before {
                return Err(InvalidDirectorState::StepHistoryInvalid(
                    "alive_before undercounts final live actors spawned on earlier ticks",
                )
                .into());
            }
            if record.ranged_before != 0 || record.ranged_before > record.alive_before {
                return Err(
                    InvalidDirectorState::StepHistoryInvalid("ranged_before must be zero").into(),
                );
            }
            if record.scenery_live_before > prev_scenery_live_after
                || record.scenery_live_before > PROP_CAP
            {
                return Err(InvalidDirectorState::StepHistoryInvalid(
                    "scenery_live_before exceeds prior live bound",
                )
                .into());
            }
            if record.scenery_live_before < required_scenery_before {
                return Err(InvalidDirectorState::StepHistoryInvalid(
                    "scenery_live_before undercounts final live scenery placed on earlier ticks",
                )
                .into());
            }
            if expected_tick == 1
                && (record.alive_before != 0
                    || record.ranged_before != 0
                    || record.scenery_live_before != INITIAL_PROPS)
            {
                return Err(InvalidDirectorState::StepHistoryInvalid(
                    "tick 1 must start from the fresh field and five initial props",
                )
                .into());
            }
            // Tick 1 deterministically fills the live props to `PROP_CAP` (ten: five
            // initial plus five tick-1 `placeProps`), and `remove_scenery` is rejected at
            // ticks 0 and 1, so every reachable history starts the tick-2 director phase
            // with exactly ten live props. Later ticks (>= 3) may start with fewer after
            // legal removals (bounded by the survivor/final-live checks above), but tick 2
            // itself can never start below ten.
            if expected_tick == 2 && record.scenery_live_before != PROP_CAP {
                return Err(InvalidDirectorState::StepHistoryInvalid(
                    "tick 2 must start with the deterministic ten live props (no pre-tick-2 removal)",
                )
                .into());
            }
            let replay = plan_tick(
                start_state,
                expected_tick,
                record.alive_before,
                record.ranged_before,
                record.scenery_live_before,
                prev_owed,
                record.hero_position,
            )
            .map_err(|_| {
                InvalidDirectorState::StepReplayMismatch("tick replay failed or unsupported")
            })?;
            let end_draws = record.start_draws.checked_add(replay.draw_delta).ok_or(
                InvalidDirectorState::StepReplayMismatch("draw count overflow"),
            )?;
            if end_draws != record.end_draws {
                return Err(InvalidDirectorState::StepReplayMismatch("draw delta mismatch").into());
            }
            let monster_after = prev_monster
                .checked_add(replay.monsters.len() as u64)
                .ok_or(InvalidDirectorState::StepReplayMismatch(
                    "monster count overflow",
                ))?;
            let pack_after = prev_pack.checked_add(replay.packs.len() as u64).ok_or(
                InvalidDirectorState::StepReplayMismatch("pack count overflow"),
            )?;
            let scenery_after = prev_scenery
                .checked_add(replay.placements.len() as u64)
                .ok_or(InvalidDirectorState::StepReplayMismatch(
                    "scenery count overflow",
                ))?;
            if record.monster_allocated != monster_after {
                return Err(
                    InvalidDirectorState::StepReplayMismatch("monster_allocated mismatch").into(),
                );
            }
            if record.pack_allocated != pack_after {
                return Err(
                    InvalidDirectorState::StepReplayMismatch("pack_allocated mismatch").into(),
                );
            }
            if record.scenery_allocated != scenery_after {
                return Err(
                    InvalidDirectorState::StepReplayMismatch("scenery_allocated mismatch").into(),
                );
            }
            if record.owed != replay.owed {
                return Err(InvalidDirectorState::StepReplayMismatch("owed mismatch").into());
            }
            let expected_held = prev_held || replay.ranged_held_hit;
            if record.ranged_held != expected_held {
                return Err(
                    InvalidDirectorState::StepReplayMismatch("ranged_held mismatch").into(),
                );
            }
            // Record replayed provenance for every allocation in this tick.
            let base_pack = u32::try_from(prev_pack)
                .map_err(|_| InvalidDirectorState::StepReplayMismatch("pack id overflow"))?;
            let base_monster = u32::try_from(prev_monster)
                .map_err(|_| InvalidDirectorState::StepReplayMismatch("monster id overflow"))?;
            let base_scenery = u32::try_from(prev_scenery)
                .map_err(|_| InvalidDirectorState::StepReplayMismatch("scenery id overflow"))?;
            for (index, pack) in replay.packs.iter().enumerate() {
                let id = base_pack
                    .checked_add(index as u32 + 1)
                    .ok_or(InvalidDirectorState::StepReplayMismatch("pack id overflow"))?;
                ledger.packs.insert(
                    id,
                    ExpectedPack {
                        anchor: pack.anchor,
                        pool_kind: pack.pool_kind,
                        spawned_tick: expected_tick,
                        member_party_sizes: pack.member_party_sizes.clone(),
                    },
                );
            }
            for (index, monster) in replay.monsters.iter().enumerate() {
                let id = base_monster.checked_add(index as u32 + 1).ok_or(
                    InvalidDirectorState::StepReplayMismatch("monster id overflow"),
                )?;
                let pack_id = base_pack
                    .checked_add(monster.pack_index as u32 + 1)
                    .ok_or(InvalidDirectorState::StepReplayMismatch("pack id overflow"))?;
                ledger.monsters.insert(
                    id,
                    ExpectedMonster {
                        pool_kind: monster.pool_kind,
                        pack_id,
                        member_index: monster.member_index,
                        party_index: monster.party_index,
                        spawned_tick: expected_tick,
                    },
                );
            }
            for (index, placement) in replay.placements.iter().enumerate() {
                let id = base_scenery.checked_add(index as u32 + 1).ok_or(
                    InvalidDirectorState::StepReplayMismatch("scenery id overflow"),
                )?;
                ledger.placements.insert(
                    id,
                    ExpectedPlacement {
                        spawned_tick: expected_tick,
                        placement: placement.clone(),
                    },
                );
            }
            prev_monster = record.monster_allocated;
            prev_pack = record.pack_allocated;
            prev_scenery = record.scenery_allocated;
            prev_end_draws = end_draws;
            prev_end_state = replay.end_state;
            prev_owed = record.owed;
            prev_held = record.ranged_held;
            prev_live_after = record
                .alive_before
                .checked_add(replay.monsters.len() as u32)
                .ok_or(InvalidDirectorState::StepReplayMismatch(
                    "live count overflow",
                ))?;
            prev_scenery_live_after = record
                .scenery_live_before
                .checked_add(replay.placements.len() as u32)
                .ok_or(InvalidDirectorState::StepHistoryInvalid(
                    "scenery live overflow",
                ))?;
            expected_tick += 1;
        }
        if expected_tick != self.ticks + 1 {
            return Err(InvalidDirectorState::StepHistoryInvalid("history tick count").into());
        }
        // At tick 1 the audited first-tick allocations are exact; after that counters may
        // only be advanced beyond the audited high-water (with matching tombstones in the
        // partition checks), never lowered relative to this recorded step history.
        if self.ticks == 1
            && (self.monster_allocated != prev_monster
                || self.pack_allocated != prev_pack
                || self.scenery_allocated != prev_scenery)
        {
            return Err(InvalidDirectorState::StepHistoryInvalid(
                "tick-1 cumulative counters must equal the audited first tick",
            )
            .into());
        }
        if self.monster_allocated < prev_monster
            || self.pack_allocated < prev_pack
            || self.scenery_allocated < prev_scenery
        {
            return Err(InvalidDirectorState::StepHistoryInvalid(
                "cumulative counters below audited step history",
            )
            .into());
        }
        if self.owed != prev_owed || self.ranged_held != prev_held {
            return Err(InvalidDirectorState::StepHistoryInvalid(
                "owed/ranged_held must equal last audited step",
            )
            .into());
        }
        if self.rng_binding.draws < prev_end_draws {
            return Err(InvalidDirectorState::StepHistoryInvalid(
                "RNG binding draws below last audited step end",
            )
            .into());
        }
        let trailing = self.rng_binding.draws - prev_end_draws;
        let expected_state = advance_gameplay_state(prev_end_state, trailing);
        if self.rng_binding.state != expected_state {
            return Err(InvalidDirectorState::StepReplayMismatch(
                "RNG binding state does not continue the audited step history",
            )
            .into());
        }
        // Age of the final live tables against the last recorded live-after counts: after
        // the last director tick only removals may occur before a quiescent checkpoint, so
        // final live actors/props can never exceed the last history's live-after counts.
        let final_actor_count = u32::try_from(self.actors.len())
            .map_err(|_| InvalidDirectorState::StepHistoryInvalid("final live actor count"))?;
        if final_actor_count > prev_live_after {
            return Err(InvalidDirectorState::StepHistoryInvalid(
                "final live actors exceed the last history live count",
            )
            .into());
        }
        let final_scenery_count = u32::try_from(self.scenery.len())
            .map_err(|_| InvalidDirectorState::StepHistoryInvalid("final live scenery count"))?;
        if final_scenery_count > prev_scenery_live_after {
            return Err(InvalidDirectorState::StepHistoryInvalid(
                "final live scenery exceeds the last history live count",
            )
            .into());
        }
        Ok(ledger)
    }

    fn validate_packs(&self, ledger: &ValidatedLedger) -> Result<(), DirectorError> {
        let live_ids: Vec<u32> = self.packs.iter().map(|frame| frame.pack_id.get()).collect();
        validate_id_partition("pack", self.pack_allocated, &live_ids, &self.pack_removed)?;
        let mut previous_pack_id = 0u32;
        for frame in &self.packs {
            let pack_id = frame.pack_id.get();
            if pack_id == 0 || u64::from(pack_id) >= self.next_pack_id {
                return Err(InvalidDirectorState::ActorPackIdInvalid(pack_id).into());
            }
            if pack_id <= previous_pack_id {
                return Err(InvalidDirectorState::PackStructureInvalid.into());
            }
            previous_pack_id = pack_id;
            let Some(expected) = ledger.packs.get(&pack_id) else {
                return Err(InvalidDirectorState::PackProvenanceMismatch(pack_id).into());
            };
            if frame.anchor != expected.anchor
                || frame.pool_kind != expected.pool_kind
                || frame.spawned_tick != expected.spawned_tick
                || frame.member_party_sizes != expected.member_party_sizes
            {
                return Err(InvalidDirectorState::PackProvenanceMismatch(pack_id).into());
            }
            let group_size = frame.member_party_sizes.len();
            if group_size == 0 || group_size > usize::from(MAX_PACK_MEMBERS) {
                return Err(InvalidDirectorState::PackStructureInvalid.into());
            }
            for size in &frame.member_party_sizes {
                if *size > MAX_PARTY_SIZE {
                    return Err(InvalidDirectorState::PartyFieldsOutOfRange.into());
                }
            }
            match frame.pool_kind {
                EarlyMonsterKind::Fallen1 => {
                    // Source FIELD_LONE: group [1,1], party [2,3], minions [fallen1].
                    if group_size != 1 || !(2..=3).contains(&frame.member_party_sizes[0]) {
                        return Err(InvalidDirectorState::PackStructureInvalid.into());
                    }
                }
                EarlyMonsterKind::Zombie1 => {
                    // Source group [1,2], no party.
                    if !(1..=2).contains(&group_size)
                        || frame.member_party_sizes.iter().any(|size| *size != 0)
                    {
                        return Err(InvalidDirectorState::PackStructureInvalid.into());
                    }
                }
                EarlyMonsterKind::FallenShaman1 | EarlyMonsterKind::QuillRat1 => {
                    return Err(InvalidDirectorState::ActorKindUnsupported.into());
                }
            }
        }
        Ok(())
    }

    fn validate_actors(&self, ledger: &ValidatedLedger) -> Result<(), DirectorError> {
        if self.actors.len() > MAX_DIRECTOR_ACTORS {
            return Err(InvalidDirectorState::ActorCountOutOfRange(self.actors.len()).into());
        }
        let live_ids: Vec<u32> = self
            .actors
            .iter()
            .map(|actor| actor.monster_id.get())
            .collect();
        validate_id_partition(
            "monster",
            self.monster_allocated,
            &live_ids,
            &self.monster_removed,
        )?;
        let mut previous_id = 0u32;
        let mut previous_pack_id = 0u32;
        let mut previous_member_key: (u16, u16) = (0, 0);
        let mut memberships = std::collections::BTreeSet::new();
        let mut referenced_packs = std::collections::BTreeSet::new();
        for actor in &self.actors {
            let id = actor.monster_id.get();
            if id == 0 || u64::from(id) >= self.next_monster_id {
                return Err(InvalidDirectorState::ActorIdInvalid(id).into());
            }
            if id <= previous_id {
                return Err(InvalidDirectorState::ActorOrderInvalid.into());
            }
            previous_id = id;
            if actor.pool_kind.supported_monster_kind().is_none() {
                return Err(InvalidDirectorState::ActorKindUnsupported.into());
            }
            let pack_id = actor.pack_id.get();
            if pack_id == 0 || u64::from(pack_id) >= self.next_pack_id {
                return Err(InvalidDirectorState::ActorPackIdInvalid(pack_id).into());
            }
            if pack_id < previous_pack_id {
                return Err(InvalidDirectorState::PackStructureInvalid.into());
            }
            // Canonical source creation order within a pack: by member index, then the
            // member itself (party None) before its followers party 0..n, strictly
            // increasing actor ids. A leader/follower role swap or reorder is rejected.
            let member_key = (
                actor.member_index,
                match actor.party_index {
                    None => 0,
                    Some(party_index) => party_index.saturating_add(1),
                },
            );
            if pack_id == previous_pack_id && member_key <= previous_member_key {
                return Err(InvalidDirectorState::PackStructureInvalid.into());
            }
            previous_member_key = member_key;
            previous_pack_id = pack_id;
            if actor.spawned_tick == 0 || actor.spawned_tick > self.ticks {
                return Err(InvalidDirectorState::ActorSpawnTickInvalid(actor.spawned_tick).into());
            }
            if actor.member_index >= MAX_PACK_MEMBERS {
                return Err(InvalidDirectorState::PartyFieldsOutOfRange.into());
            }
            if let Some(party_index) = actor.party_index
                && party_index >= MAX_PARTY_SIZE
            {
                return Err(InvalidDirectorState::PartyFieldsOutOfRange.into());
            }
            if actor.source_leader.is_some() {
                return Err(InvalidDirectorState::SourceLeaderInvalid.into());
            }
            let Some(expected) = ledger.monsters.get(&id) else {
                return Err(InvalidDirectorState::ActorProvenanceMismatch(id).into());
            };
            if actor.pool_kind != expected.pool_kind
                || actor.pack_id.get() != expected.pack_id
                || actor.member_index != expected.member_index
                || actor.party_index != expected.party_index
                || actor.spawned_tick != expected.spawned_tick
            {
                return Err(InvalidDirectorState::ActorProvenanceMismatch(id).into());
            }
            let Some(frame) = self.packs.iter().find(|f| f.pack_id == actor.pack_id) else {
                return Err(InvalidDirectorState::PackStructureInvalid.into());
            };
            referenced_packs.insert(frame.pack_id);
            if frame.pool_kind != actor.pool_kind || frame.spawned_tick != actor.spawned_tick {
                return Err(InvalidDirectorState::PackStructureInvalid.into());
            }
            let member_index = usize::from(actor.member_index);
            if member_index >= frame.member_party_sizes.len() {
                return Err(InvalidDirectorState::PackStructureInvalid.into());
            }
            let party_size = frame.member_party_sizes[member_index];
            if let Some(party_index) = actor.party_index {
                if party_index >= party_size {
                    return Err(InvalidDirectorState::PartySizeMismatch.into());
                }
                if frame.pool_kind != EarlyMonsterKind::Fallen1 {
                    return Err(InvalidDirectorState::PackStructureInvalid.into());
                }
            }
            if !memberships.insert((pack_id, actor.member_index, actor.party_index)) {
                return Err(InvalidDirectorState::ActorMembershipDuplicate.into());
            }
        }
        // Every persisted pack frame must be referenced by at least one live actor (the
        // director prunes a frame when its last actor is removed).
        if referenced_packs.len() != self.packs.len() {
            return Err(InvalidDirectorState::PackStructureInvalid.into());
        }
        Ok(())
    }

    fn validate_scenery(&self, ledger: &ValidatedLedger) -> Result<(), DirectorError> {
        if self.scenery.len() > PROP_CAP as usize {
            return Err(
                InvalidDirectorState::BreakablePropsOutOfRange(self.scenery.len() as u32).into(),
            );
        }
        let live_ids: Vec<u32> = self
            .scenery
            .iter()
            .map(|record| record.scenery_id.get())
            .collect();
        validate_id_partition(
            "scenery",
            self.scenery_allocated,
            &live_ids,
            &self.scenery_removed,
        )?;
        let expected_initial = expected_initial_scenery(self.rng_binding.run_seed)?;
        let mut initial_live = 0usize;
        let mut placed_live = 0usize;
        let mut previous_id = 0u32;
        for record in &self.scenery {
            let id = record.scenery_id.get();
            if id == 0 || u64::from(id) >= self.next_scenery_id {
                return Err(InvalidDirectorState::SceneryIdInvalid(id).into());
            }
            if id <= previous_id {
                return Err(InvalidDirectorState::SceneryOrderInvalid.into());
            }
            previous_id = id;
            let is_initial_id = id <= INITIAL_PROPS;
            match (record.origin, is_initial_id) {
                (SceneryOrigin::Initial, true) => {
                    initial_live += 1;
                    if record.spawned_tick != 0 {
                        return Err(
                            InvalidDirectorState::SceneryTickInvalid(record.spawned_tick).into(),
                        );
                    }
                    if !(INITIAL_PROP_RADIUS_MIN_RAW..=INITIAL_PROP_RADIUS_MAX_RAW)
                        .contains(&record.radius_raw)
                    {
                        return Err(InvalidDirectorState::SceneryRadiusOutOfRange(
                            record.radius_raw,
                        )
                        .into());
                    }
                    // Exact constructor provenance: deterministic draw for this id from
                    // the bound run seed plus the persisted construction hero origin.
                    let expected = expected_initial[(id - 1) as usize];
                    if record.kind != expected.kind
                        || record.radius_raw != expected.radius_raw
                        || record.angle_turn != expected.angle_turn
                        || record.skill_cooldown_draw != expected.skill_cooldown_draw
                    {
                        return Err(InvalidDirectorState::InitialSceneryContentMismatch(id).into());
                    }
                    let magnitude =
                        WorldCoord::from_raw(record.radius_raw).map_err(DirectorError::Geometry)?;
                    let radial = UnitVector::from_turn(record.angle_turn)
                        .scaled(magnitude)
                        .map_err(DirectorError::Geometry)?;
                    let origin = record
                        .position
                        .checked_sub_vector(radial)
                        .map_err(DirectorError::Geometry)?;
                    if origin != self.initial_hero_position {
                        return Err(InvalidDirectorState::InitialSceneryContentMismatch(id).into());
                    }
                }
                (SceneryOrigin::PlaceProps, false) => {
                    placed_live += 1;
                    let Some(expected) = ledger.placements.get(&id) else {
                        return Err(InvalidDirectorState::SceneryProvenanceMismatch(id).into());
                    };
                    if record.spawned_tick != expected.spawned_tick
                        || record.spawned_tick == 0
                        || record.spawned_tick > self.ticks
                        || record.kind != expected.placement.kind
                        || record.position != expected.placement.position
                        || record.angle_turn != expected.placement.angle_turn
                        || record.radius_raw != expected.placement.radius_raw
                        || record.skill_cooldown_draw != expected.placement.skill_cooldown_draw
                    {
                        return Err(InvalidDirectorState::SceneryProvenanceMismatch(id).into());
                    }
                    if !(record.spawned_tick - 1).is_multiple_of(PLACE_PROP_TICK_PERIOD) {
                        return Err(
                            InvalidDirectorState::SceneryTickInvalid(record.spawned_tick).into(),
                        );
                    }
                }
                _ => return Err(InvalidDirectorState::SceneryOriginInvalid.into()),
            }
        }
        if self.ticks == 1 {
            // The first tick is fully deterministic from the fresh seed: exactly the five
            // initial props plus five tick-1 placements (ids 1..=10), no removals and no
            // later allocation may appear in a tick-1 checkpoint.
            if !self.scenery_removed.is_empty()
                || self.scenery_allocated != MIN_SCENERY_ALLOCATED_AFTER_FIRST_TICK
                || self.next_scenery_id != MIN_SCENERY_ALLOCATED_AFTER_FIRST_TICK + 1
                || self.scenery.len() != INITIAL_PROPS as usize + 5
                || initial_live != INITIAL_PROPS as usize
                || placed_live != 5
            {
                return Err(InvalidDirectorState::TickOneSceneryIncomplete.into());
            }
        }
        Ok(())
    }

    /// Current committed director tick (`0` before the first step; max `1649`).
    pub const fn ticks(&self) -> u64 {
        self.ticks
    }

    /// Current derived-and-checked phase (always [`ActOnePhase::BloodMoor`] in this window).
    pub const fn phase(&self) -> ActOnePhase {
        self.phase
    }

    /// Profile identity.
    pub const fn profile(&self) -> DirectorProfileId {
        self.profile
    }

    /// Positive generation id.
    pub const fn generation(&self) -> u32 {
        self.generation
    }

    /// Next monotonic `MonsterId` high-water value (`1..=2^32`; `2^32` means exhausted).
    pub const fn next_monster_id(&self) -> u64 {
        self.next_monster_id
    }

    /// Next monotonic `PackId` high-water value (`1..=2^32`; `2^32` means exhausted).
    pub const fn next_pack_id(&self) -> u64 {
        self.next_pack_id
    }

    /// Next monotonic `SceneryId` high-water value (`6..=2^32`; `2^32` means exhausted).
    pub const fn next_scenery_id(&self) -> u64 {
        self.next_scenery_id
    }

    /// Persisted batch-debt counter.
    pub const fn owed(&self) -> u64 {
        self.owed
    }

    /// Persisted live breakable scenery count (`5` after construction, `10` after tick 1
    /// unless removed; this is `scenery().len()`).
    pub fn breakable_props_alive(&self) -> u32 {
        self.scenery.len() as u32
    }

    /// Whether any ranged pick has been held (`rangedFull`); source latches this flag.
    pub const fn ranged_held(&self) -> bool {
        self.ranged_held
    }

    /// Persisted RNG fingerprint binding.
    pub const fn rng_binding(&self) -> &DirectorRngBinding {
        &self.rng_binding
    }

    /// Bound run seed.
    pub const fn run_seed(&self) -> u32 {
        self.rng_binding.run_seed
    }

    /// Last bound gameplay state.
    pub const fn rng_state(&self) -> u32 {
        self.rng_binding.state
    }

    /// Last bound gameplay draw count.
    pub const fn rng_draws(&self) -> u64 {
        self.rng_binding.draws
    }

    /// Live ordinary field actors in stable id order.
    pub fn actors(&self) -> &[FieldActorRecord] {
        &self.actors
    }

    /// Persisted pack frames in monotonic pack-id order.
    pub fn packs(&self) -> &[PackFrameRecord] {
        &self.packs
    }

    /// Persisted live scenery records in monotonic scenery-id order.
    pub fn scenery(&self) -> &[ScenerySpawnRequest] {
        &self.scenery
    }

    /// Pinned content binding used to validate every authoritative actor definition.
    pub const fn content(&self) -> &DirectorContent {
        &self.content
    }

    /// Hero position used by the fresh constructor when placing the initial scenery.
    pub const fn initial_hero_position(&self) -> WorldPoint {
        self.initial_hero_position
    }

    /// Per-tick committed step history (empty at tick 0, one record per committed tick).
    pub fn step_history(&self) -> &[StepRecord] {
        &self.step_history
    }

    /// Cumulative MonsterIds ever allocated (never decremented by removals).
    pub const fn monster_allocated(&self) -> u64 {
        self.monster_allocated
    }

    /// Cumulative pack frames ever allocated (never decremented by removals).
    pub const fn pack_allocated(&self) -> u64 {
        self.pack_allocated
    }

    /// Cumulative SceneryIds ever allocated, including the five initial constructor props
    /// (never decremented by removals).
    pub const fn scenery_allocated(&self) -> u64 {
        self.scenery_allocated
    }

    /// Merged removed-MonsterId ranges (provenance ledger independent of live actors).
    pub fn removed_monster_ranges(&self) -> &[RemovedRange] {
        &self.monster_removed
    }

    /// Merged removed-PackId ranges.
    pub fn removed_pack_ranges(&self) -> &[RemovedRange] {
        &self.pack_removed
    }

    /// Merged removed-SceneryId ranges.
    pub fn removed_scenery_ranges(&self) -> &[RemovedRange] {
        &self.scenery_removed
    }

    /// Count of live ordinary field actors.
    pub fn alive_count(&self) -> u32 {
        u32::try_from(self.actors.len()).unwrap_or(u32::MAX)
    }

    /// Count of live ordinary actors classified `fromAfar` (always 0 for the supported
    /// playable roster, which consists only of `fallen1` and `zombie1`).
    pub fn ranged_count(&self) -> u32 {
        self.actors
            .iter()
            .filter(|actor| actor.pool_kind.from_afar())
            .count() as u32
    }

    /// Report a dead/despawned actor so the next tick's field count frees room for top-up.
    /// Removal is compaction only: `MonsterId` allocation high-water and cumulative totals
    /// stay monotonic and the removed id is recorded in the independent removed-range
    /// ledger (no reuse). The pack frame is pruned only when its last live actor is
    /// removed (surviving followers stay valid) and that pack id is then tombstoned.
    pub fn remove_actor(&mut self, id: MonsterId) -> Result<FieldActorRecord, DirectorError> {
        // Validate persistent history/invariants before any real scene change.
        self.validate()?;
        let mut staged = self.clone();
        let index = staged
            .actors
            .binary_search_by_key(&id, |actor| actor.monster_id)
            .map_err(|_| DirectorError::UnknownFieldActor(id))?;
        let removed = staged.actors.remove(index);
        record_removed_range("monster", &mut staged.monster_removed, id.get())?;
        let pack_still_live = staged
            .actors
            .iter()
            .any(|actor| actor.pack_id == removed.pack_id);
        if !pack_still_live {
            let before = staged.packs.len();
            staged
                .packs
                .retain(|frame| frame.pack_id != removed.pack_id);
            if staged.packs.len() == before {
                return Err(InvalidDirectorState::AllocationLedgerInvalid("pack").into());
            }
            record_removed_range("pack", &mut staged.pack_removed, removed.pack_id.get())?;
        }
        staged.validate()?;
        *self = staged;
        Ok(removed)
    }

    /// Report a broken/despawned scenery prop so a later `placeProps` second can place a
    /// replacement (monotonic `SceneryId` and cumulative totals never decrease or reuse;
    /// the removed id is recorded in the independent removed-range ledger).
    ///
    /// Prop destruction is only modeled from tick 2 onward: at tick 0 and tick 1 the
    /// deterministic constructor/tick-1 scenery (ids 1..=10) must remain intact, so this
    /// returns a typed `InvalidState` error and leaves the director unchanged there.
    /// At ticks >= 2 removal/replacement at the next `placeProps` second is supported.
    pub fn remove_scenery(&mut self, id: SceneryId) -> Result<ScenerySpawnRequest, DirectorError> {
        // Validate persistent history/invariants before any real scene change.
        self.validate()?;
        let mut staged = self.clone();
        let index = staged
            .scenery
            .binary_search_by_key(&id, |record| record.scenery_id)
            .map_err(|_| DirectorError::UnknownScenery(id))?;
        let removed = staged.scenery.remove(index);
        record_removed_range("scenery", &mut staged.scenery_removed, id.get())?;
        staged.validate()?;
        *self = staged;
        Ok(removed)
    }

    /// Controlled actor-view sync without drawing: verify the authoritative live actor list
    /// is exactly the director's live set (ids/kinds, 1:1, sorted, all targetable), then
    /// update every record's current `position`/`facing`. Legal movement is accepted; dead
    /// actors must be removed with [`Director::remove_actor`] first. Staged/atomic.
    pub fn sync_actors(&mut self, actors: &[MonsterActor]) -> Result<(), DirectorError> {
        let mut staged = self.clone();
        staged.sync_actors_inner(actors)?;
        staged.validate()?;
        *self = staged;
        Ok(())
    }

    /// Controlled quiescent-phase context sync: verify RNG lineage, refresh the persisted
    /// RNG fingerprint to the exact supplied snapshot, and sync the authoritative actor
    /// view (positions/facings). Must be called before [`DirectorCheckpoint::new`] when
    /// other world systems drew RNG or moved actors since the last director phase; never
    /// draws or mutates `rng`/actors. Staged/atomic.
    pub fn sync_quiescent_context(
        &mut self,
        rng: &RngStreams,
        actors: &[MonsterActor],
    ) -> Result<(), DirectorError> {
        let mut staged = self.clone();
        staged.verify_rng_lineage(rng)?;
        staged.sync_actors_inner(actors)?;
        staged.rng_binding = DirectorRngBinding::from_rng(rng)?;
        staged.validate()?;
        *self = staged;
        Ok(())
    }

    fn sync_actors_inner(&mut self, actors: &[MonsterActor]) -> Result<(), DirectorError> {
        let mut previous_id = 0u32;
        for actor in actors {
            let id = actor.identity();
            if id.get() <= previous_id {
                return Err(DirectorError::ActorOrderMismatch);
            }
            previous_id = id.get();
            if !actor.is_targetable() {
                return Err(DirectorError::DeadFieldActor(id));
            }
            actor.validate().map_err(DirectorError::Monster)?;
        }
        if actors.len() != self.actors.len() {
            // Distinguish missing/extra for a clearer typed error.
            for record in &self.actors {
                if !actors.iter().any(|a| a.identity() == record.monster_id) {
                    return Err(DirectorError::MissingFieldActor(record.monster_id));
                }
            }
            return Err(DirectorError::ActorSetMismatch);
        }
        for (record, actor) in self.actors.iter_mut().zip(actors.iter()) {
            if actor.identity() != record.monster_id {
                // Exact ordered identity comparison; check both set directions.
                if !actors.iter().any(|a| a.identity() == record.monster_id) {
                    return Err(DirectorError::MissingFieldActor(record.monster_id));
                }
                return Err(DirectorError::ActorSetMismatch);
            }
            let Some(kind) = record.pool_kind.supported_monster_kind() else {
                return Err(InvalidDirectorState::ActorKindUnsupported.into());
            };
            if actor.definition().kind() != kind {
                return Err(DirectorError::ActorKindMismatch {
                    actor: record.monster_id,
                });
            }
            if actor.definition() != self.content.definition(kind) {
                return Err(DirectorError::ActorDefinitionMismatch {
                    actor: record.monster_id,
                });
            }
            record.position = actor.position();
            record.facing = actor.facing();
        }
        Ok(())
    }

    fn verify_actor_context(&self, actors: &[MonsterActor]) -> Result<(), DirectorError> {
        if actors.len() != self.actors.len() {
            for record in &self.actors {
                if !actors.iter().any(|a| a.identity() == record.monster_id) {
                    return Err(DirectorError::MissingFieldActor(record.monster_id));
                }
            }
            return Err(DirectorError::ActorSetMismatch);
        }
        let mut previous_id = 0u32;
        for (record, actor) in self.actors.iter().zip(actors.iter()) {
            let id = actor.identity();
            if id.get() <= previous_id {
                return Err(DirectorError::ActorOrderMismatch);
            }
            previous_id = id.get();
            if id != record.monster_id {
                if !actors.iter().any(|a| a.identity() == record.monster_id) {
                    return Err(DirectorError::MissingFieldActor(record.monster_id));
                }
                return Err(DirectorError::ActorSetMismatch);
            }
            actor.validate().map_err(DirectorError::Monster)?;
            if !actor.is_targetable() {
                return Err(DirectorError::DeadFieldActor(id));
            }
            let Some(kind) = record.pool_kind.supported_monster_kind() else {
                return Err(InvalidDirectorState::ActorKindUnsupported.into());
            };
            if actor.definition().kind() != kind {
                return Err(DirectorError::ActorKindMismatch { actor: id });
            }
            if actor.definition() != self.content.definition(kind) {
                return Err(DirectorError::ActorDefinitionMismatch { actor: id });
            }
            if actor.position() != record.position {
                return Err(DirectorError::ActorPositionMismatch { actor: id });
            }
            if actor.facing() != record.facing {
                return Err(DirectorError::ActorFacingMismatch { actor: id });
            }
        }
        Ok(())
    }

    /// Verify that `rng` is a valid successor of the bound gameplay snapshot:
    /// same run/gameplay seed, a single fresh Normal Act I begin, non-regressed draws,
    /// bounded delta, and exact state derived from the bound state through `delta` draws.
    fn verify_rng_lineage(&self, rng: &RngStreams) -> Result<(), DirectorError> {
        rng.validate_saved().map_err(DirectorError::Rng)?;
        self.verify_rng_identity(rng)?;
        let snapshot = rng.snapshot(StreamId::Gameplay);
        if snapshot.draws < self.rng_binding.draws {
            return Err(DirectorError::RngDrawsRegressed {
                bound: self.rng_binding.draws,
                found: snapshot.draws,
            });
        }
        let delta = snapshot.draws - self.rng_binding.draws;
        if delta > MAX_BIND_DRAW_DELTA {
            return Err(DirectorError::RngFingerprintDeltaTooLarge { delta });
        }
        let expected = advance_gameplay_state(self.rng_binding.state, delta);
        if snapshot.state != expected {
            return Err(DirectorError::RngFingerprintMismatch {
                expected,
                found: snapshot.state,
            });
        }
        Ok(())
    }

    /// Verify the exact checkpoint binding: RNG stream snapshot equals the persisted
    /// binding, and the gameplay state is reachable from the pinned construction base
    /// (`run_seed`, `actBegan(5)` and `draws - 20` source draws, bounded by
    /// [`MAX_TOTAL_BOUND_DRAWS`]).
    fn verify_rng_checkpoint(&self, rng: &RngStreams) -> Result<(), DirectorError> {
        rng.validate_saved().map_err(DirectorError::Rng)?;
        self.verify_rng_identity(rng)?;
        let snapshot = rng.snapshot(StreamId::Gameplay);
        if snapshot.draws != self.rng_binding.draws {
            return Err(DirectorError::RngDrawsMismatch {
                bound: self.rng_binding.draws,
                found: snapshot.draws,
            });
        }
        if snapshot.state != self.rng_binding.state {
            return Err(DirectorError::RngFingerprintMismatch {
                expected: self.rng_binding.state,
                found: snapshot.state,
            });
        }
        let extra = snapshot
            .draws
            .checked_sub(INITIAL_CONSTRUCTION_DRAWS)
            .ok_or(DirectorError::RngDrawsRegressed {
                bound: INITIAL_CONSTRUCTION_DRAWS,
                found: snapshot.draws,
            })?;
        if extra > MAX_TOTAL_BOUND_DRAWS {
            return Err(DirectorError::RngTotalDrawsTooLarge {
                total: snapshot.draws,
            });
        }
        let base = construction_base_state(self.rng_binding.run_seed)?;
        let expected = advance_gameplay_state(base, extra);
        if snapshot.state != expected {
            return Err(DirectorError::RngFingerprintMismatch {
                expected,
                found: snapshot.state,
            });
        }
        Ok(())
    }

    fn verify_rng_identity(&self, rng: &RngStreams) -> Result<(), DirectorError> {
        if rng.run_seed() != self.rng_binding.run_seed {
            return Err(DirectorError::RngRunSeedMismatch {
                expected: self.rng_binding.run_seed,
                found: rng.run_seed(),
            });
        }
        let gameplay_seed = rng.gameplay().seed();
        if gameplay_seed != self.rng_binding.gameplay_seed
            || gameplay_seed != self.rng_binding.run_seed
        {
            return Err(DirectorError::RngGameplaySeedMismatch {
                expected: self.rng_binding.run_seed,
                found: gameplay_seed,
            });
        }
        let begun = rng.gameplay().act_begins();
        if begun.len() != 1 || begun.get(&NORMAL_ACT_STREAM_ID) != Some(&1) {
            return Err(DirectorError::RngActBeganMismatch);
        }
        Ok(())
    }

    /// Advance exactly one fixed 30 Hz director tick. The supplied RNG must be a valid
    /// successor of the last bound snapshot (bounded draw/state lineage); it is not
    /// mutated on failure. The caller may have drawn other gameplay RNG between steps;
    /// the binding is refreshed to the post-step snapshot. Failure (unsupported encounter,
    /// RNG cap/lineage, geometry/ID bounds) commits neither director nor RNG mutation.
    pub fn step(
        &mut self,
        input: DirectorInput,
        rng: &mut RngStreams,
    ) -> Result<DirectorStepOutcome, DirectorError> {
        self.verify_rng_lineage(rng)?;
        let mut staged = self.clone();
        let mut staged_rng = rng.clone();
        let outcome = staged.step_inner(input, &mut staged_rng)?;
        staged.rng_binding = DirectorRngBinding::from_rng(&staged_rng)?;
        staged.validate()?;
        *self = staged;
        *rng = staged_rng;
        Ok(outcome)
    }

    fn step_inner(
        &mut self,
        input: DirectorInput,
        rng: &mut RngStreams,
    ) -> Result<DirectorStepOutcome, DirectorError> {
        let tick = self
            .ticks
            .checked_add(1)
            .ok_or(DirectorError::CounterOverflow("director_tick"))?;
        let phase = act_one_phase_at_tick(tick);
        if phase != ActOnePhase::BloodMoor {
            return Err(DirectorError::Unsupported(
                UnsupportedEncounter::ScheduledEvent {
                    at_tick: tick,
                    event: ACT_ONE_EVENTS[self.next_event_index as usize],
                },
            ));
        }
        self.ticks = tick;
        self.phase = phase;

        let start_draws = rng.snapshot(StreamId::Gameplay).draws;
        let monster_allocated_start = self.monster_allocated;
        let pack_allocated_start = self.pack_allocated;
        let scenery_allocated_start = self.scenery_allocated;
        let prev_audited_monster = self
            .step_history
            .last()
            .map(|record| record.monster_allocated)
            .unwrap_or(0);
        let prev_audited_pack = self
            .step_history
            .last()
            .map(|record| record.pack_allocated)
            .unwrap_or(0);
        let prev_audited_scenery = self
            .step_history
            .last()
            .map(|record| record.scenery_allocated)
            .unwrap_or(u64::from(INITIAL_PROPS));
        let scenery_live_before = u32::try_from(self.scenery.len())
            .map_err(|_| DirectorError::CounterOverflow("scenery_live_before"))?;
        let hero = input.hero_position;
        let alive: i64 = i64::from(self.alive_count());
        let ranged = self.ranged_count();
        let minimum = normal_opening_floor_at_tick(tick);
        let ranged_cap = normal_opening_ranged_cap_at_tick(tick);

        let mut spawns: i64 = (i64::from(minimum) - alive).clamp(0, i64::from(TOP_UP_PER_FRAME));

        // Batch timer (exact 30-tick cadence; initial 0 fires tick 1).
        let mut batch: u32 = 0;
        if self.batch_timer_ticks <= 1 {
            self.batch_timer_ticks = TICKS_PER_SECOND;
            batch = normal_opening_batch_at_tick(tick);
            let paid = batch.min(u32::try_from(self.owed).unwrap_or(u32::MAX));
            self.owed -= u64::from(paid);
            batch -= paid;
        } else {
            self.batch_timer_ticks -= 1;
        }

        spawns = (spawns + i64::from(batch)).min(i64::from(MAX_ENEMIES) - alive);
        let planned = spawns;
        let planned_u32 =
            u32::try_from(planned).map_err(|_| DirectorError::CounterOverflow("planned_spawns"))?;

        let mut debt_total: u64 = 0;
        let mut spawn_requests: Vec<SpawnRequest> = Vec::new();
        let ranged_before = ranged;
        let mut ranged = ranged;
        let players_at_spawn = normal_players_at_tick(tick);

        for _try in 0..TOP_UP_PER_FRAME {
            if spawns <= 0 {
                break;
            }
            let pick_raw = draw_gameplay_raw(rng)?;
            let kind = blood_moor_pick(pick_raw);
            let facts = pool_facts(kind);
            if facts.from_afar && ranged >= ranged_cap {
                self.ranged_held = true;
                continue;
            }
            if !facts.supported {
                return Err(DirectorError::Unsupported(
                    UnsupportedEncounter::PoolMonster {
                        at_tick: tick,
                        kind,
                    },
                ));
            }
            // Accepted pack: fieldAngle draw, pack anchor, group/party rolls, then each
            // spawned member's 2 position draws + 1 spawnEnemy skillCooldown draw.
            let angle_raw = draw_gameplay_raw(rng)?;
            let turn = turn_from_angle_draw(angle_raw);
            let anchor = point_on_ring(hero, turn, FIELD_SPAWN_RADIUS_RAW)?;

            let group = roll_inclusive(draw_gameplay_raw(rng)?, facts.group[0], facts.group[1]);
            let minion_slots = facts.party[0].max(facts.party[1]) as usize;
            let minion_kinds = &facts.minions[..facts.minions.len().min(minion_slots)];

            let budget_at_call = spawns;
            let mut pack: Vec<Vec<EarlyMonsterKind>> = Vec::new();
            let mut pack_span: i64 = 0;
            for member in 0..group {
                if member > 0 && pack_span >= budget_at_call {
                    break;
                }
                let party = if minion_kinds.is_empty() {
                    Vec::new()
                } else {
                    let size =
                        roll_inclusive(draw_gameplay_raw(rng)?, facts.party[0], facts.party[1]);
                    (0..size)
                        .map(|index| minion_kinds[index as usize % minion_kinds.len()])
                        .collect::<Vec<_>>()
                };
                pack_span += 1 + party.len() as i64;
                pack.push(party);
            }

            // packDebt(type, pack, budget): only same-kind followers are paid back.
            let size: i64 = pack.iter().map(|party| 1 + party.len() as i64).sum();
            let own: i64 = pack
                .iter()
                .map(|party| party.iter().filter(|k| **k == kind).count() as i64)
                .sum();
            let pack_debt = (size - budget_at_call).max(0).min(own);
            debt_total = debt_total
                .checked_add(pack_debt as u64)
                .ok_or(DirectorError::CounterOverflow("debt_total"))?;

            let pack_id = self.allocate_pack_id()?;
            let member_party_sizes: Vec<u16> = pack
                .iter()
                .map(|party| {
                    u16::try_from(party.len())
                        .map_err(|_| DirectorError::CounterOverflow("party_size"))
                })
                .collect::<Result<Vec<_>, _>>()?;
            // Persist the pack frame before actor records.
            self.packs.push(PackFrameRecord {
                pack_id,
                anchor,
                pool_kind: kind,
                spawned_tick: tick,
                member_party_sizes: member_party_sizes.clone(),
            });
            let mut came_count: i64 = 0;
            for (member_index, party) in pack.iter().enumerate() {
                let member_index_u16 = u16::try_from(member_index)
                    .map_err(|_| DirectorError::CounterOverflow("member_index"))?;
                let party_size = member_party_sizes[member_index];
                let member_monster_kind =
                    kind.supported_monster_kind()
                        .ok_or(DirectorError::Unsupported(
                            UnsupportedEncounter::PoolMonster {
                                at_tick: tick,
                                kind,
                            },
                        ))?;
                // Group member.
                let member_x = draw_gameplay_raw(rng)?;
                let member_y = draw_gameplay_raw(rng)?;
                let member_skill_draw = draw_gameplay_raw(rng)?;
                let member_position = offset_point(anchor, member_x, member_y, false)?;
                let member_id = self.allocate_monster_id()?;
                push_spawn_and_actor(
                    self,
                    &mut spawn_requests,
                    SpawnSpec {
                        monster_id: member_id,
                        pool_kind: kind,
                        kind: member_monster_kind,
                        position: member_position,
                        facing: UnitVector::from_turn(turn),
                        pack_id,
                        anchor,
                        member_index: member_index_u16,
                        party_index: None,
                        party_size,
                        source_leader: None,
                        players_at_spawn,
                        skill_cooldown_draw: member_skill_draw,
                        spawned_tick: tick,
                    },
                )?;
                came_count += 1;
                for (party_index, follower) in party.iter().enumerate() {
                    let party_index_u16 = u16::try_from(party_index)
                        .map_err(|_| DirectorError::CounterOverflow("party_index"))?;
                    let follower_x = draw_gameplay_raw(rng)?;
                    let follower_y = draw_gameplay_raw(rng)?;
                    let follower_skill_draw = draw_gameplay_raw(rng)?;
                    let follower_position = offset_point(anchor, follower_x, follower_y, true)?;
                    let follower_monster_kind =
                        follower
                            .supported_monster_kind()
                            .ok_or(DirectorError::Unsupported(
                                UnsupportedEncounter::PoolMonster {
                                    at_tick: tick,
                                    kind: *follower,
                                },
                            ))?;
                    let follower_id = self.allocate_monster_id()?;
                    push_spawn_and_actor(
                        self,
                        &mut spawn_requests,
                        SpawnSpec {
                            monster_id: follower_id,
                            pool_kind: *follower,
                            kind: follower_monster_kind,
                            position: follower_position,
                            facing: UnitVector::from_turn(turn),
                            pack_id,
                            anchor,
                            member_index: member_index_u16,
                            party_index: Some(party_index_u16),
                            party_size,
                            source_leader: None,
                            players_at_spawn,
                            skill_cooldown_draw: follower_skill_draw,
                            spawned_tick: tick,
                        },
                    )?;
                    came_count += 1;
                    if follower.from_afar() {
                        ranged = ranged.saturating_add(1);
                    }
                }
                if kind.from_afar() {
                    ranged = ranged.saturating_add(1);
                }
            }
            spawns -= came_count;
        }

        // Owed batch debt: source `else this.owed += min(this.debt, max(0, alive + planned
        // - spawns - minimum - batch))` (non-waving path).
        let overshoot = alive + (planned - spawns) - i64::from(minimum) - i64::from(batch);
        if overshoot > 0 {
            let repaid = debt_total.min(overshoot as u64);
            self.owed = self
                .owed
                .checked_add(repaid)
                .ok_or(DirectorError::CounterOverflow("owed"))?;
            if self.owed > MAX_OWED {
                return Err(DirectorError::CounterOverflow("owed_bound"));
            }
        }

        // Scheduled events (source `while next < events.length && events[next].at <=
        // actTime)`). The first due event is unsupported: rollback by returning Err.
        if let Some(event) = ACT_ONE_EVENTS.get(self.next_event_index as usize)
            && u64::from(event.at_seconds) * TICKS_PER_SECOND as u64 <= tick
        {
            return Err(DirectorError::Unsupported(
                UnsupportedEncounter::ScheduledEvent {
                    at_tick: tick,
                    event: *event,
                },
            ));
        }

        // placeProps: source `propTimer -= dt; if (<= 0) { propTimer = 1; placeProps }`.
        // The third argument `40 + simRandom()*300` is the entire `offscreenPoint` extra
        // margin; `FIELD_SPAWN_RADIUS_RAW` already contains the default 40-unit margin.
        let mut scenery: Vec<ScenerySpawnRequest> = Vec::new();
        if self.prop_timer_ticks <= 1 {
            self.prop_timer_ticks = TICKS_PER_SECOND;
            while self.scenery.len() < PROP_CAP as usize {
                // Argument evaluation order: `40 + simRandom()*300` first, then the default
                // `angle = simRandom()*2π` parameter, then `randomProp()`, then `spawnEnemy`'s
                // `skillCooldown` draw.
                let extra_raw = draw_gameplay_raw(rng)?;
                let angle_raw = draw_gameplay_raw(rng)?;
                let kind_raw = draw_gameplay_raw(rng)?;
                let skill_cooldown_draw = draw_gameplay_raw(rng)?;
                let turn = turn_from_angle_draw(angle_raw);
                let radius_raw = FIELD_SPAWN_RADIUS_RAW
                    + scaled_fraction_raw(extra_raw, PLACE_PROP_EXTRA_SPAN_UNITS)?;
                let position = point_on_ring(hero, turn, radius_raw)?;
                let scenery_id = self.allocate_scenery_id()?;
                let record = ScenerySpawnRequest {
                    scenery_id,
                    kind: prop_kind_from_draw(kind_raw),
                    position,
                    angle_turn: turn,
                    radius_raw,
                    skill_cooldown_draw,
                    origin: SceneryOrigin::PlaceProps,
                    spawned_tick: tick,
                };
                self.scenery.push(record.clone());
                scenery.push(record);
            }
        } else {
            self.prop_timer_ticks -= 1;
        }

        let end_draws = rng.snapshot(StreamId::Gameplay).draws;
        self.step_history.push(StepRecord {
            tick,
            hero_position: hero,
            start_draws,
            alive_before: alive as u32,
            ranged_before,
            scenery_live_before,
            end_draws,
            monster_allocated: prev_audited_monster
                + (self.monster_allocated - monster_allocated_start),
            pack_allocated: prev_audited_pack + (self.pack_allocated - pack_allocated_start),
            scenery_allocated: prev_audited_scenery
                + (self.scenery_allocated - scenery_allocated_start),
            owed: self.owed,
            ranged_held: self.ranged_held,
        });
        let alive_after = self.alive_count();
        Ok(DirectorStepOutcome {
            tick,
            alive_before: alive as u32,
            ranged_before,
            minimum,
            ranged_cap,
            batch,
            planned: planned_u32,
            remaining_budget: i32::try_from(spawns)
                .map_err(|_| DirectorError::CounterOverflow("remaining_spawns"))?,
            spawns: spawn_requests,
            scenery,
            alive_after,
            owed: self.owed,
        })
    }

    fn allocate_monster_id(&mut self) -> Result<MonsterId, DirectorError> {
        if self.next_monster_id > u64::from(u32::MAX) {
            return Err(DirectorError::MonsterIdentityExhausted);
        }
        let id = MonsterId::new(self.next_monster_id as u32);
        self.next_monster_id += 1;
        self.monster_allocated += 1;
        Ok(id)
    }

    fn allocate_pack_id(&mut self) -> Result<PackId, DirectorError> {
        if self.next_pack_id > u64::from(u32::MAX) {
            return Err(DirectorError::PackIdentityExhausted);
        }
        let id = PackId::new(self.next_pack_id as u32);
        self.next_pack_id += 1;
        self.pack_allocated += 1;
        Ok(id)
    }

    fn allocate_scenery_id(&mut self) -> Result<SceneryId, DirectorError> {
        if self.next_scenery_id > u64::from(u32::MAX) {
            return Err(DirectorError::SceneryIdentityExhausted);
        }
        let id = SceneryId::new(self.next_scenery_id as u32);
        self.next_scenery_id += 1;
        self.scenery_allocated += 1;
        Ok(id)
    }
}

impl DirectorRngBinding {
    fn from_rng(rng: &RngStreams) -> Result<Self, DirectorError> {
        rng.validate_saved().map_err(DirectorError::Rng)?;
        let snapshot = rng.snapshot(StreamId::Gameplay);
        let begun = rng.gameplay().act_begins();
        if begun.len() != 1 || begun.get(&NORMAL_ACT_STREAM_ID) != Some(&1) {
            return Err(DirectorError::RngActBeganMismatch);
        }
        if rng.gameplay().seed() != rng.run_seed() {
            return Err(DirectorError::RngGameplaySeedMismatch {
                expected: rng.run_seed(),
                found: rng.gameplay().seed(),
            });
        }
        if snapshot.draws < INITIAL_CONSTRUCTION_DRAWS {
            return Err(DirectorError::RngDrawsRegressed {
                bound: INITIAL_CONSTRUCTION_DRAWS,
                found: snapshot.draws,
            });
        }
        Ok(Self {
            run_seed: rng.run_seed(),
            gameplay_seed: rng.gameplay().seed(),
            act_began: 1,
            state: snapshot.state,
            draws: snapshot.draws,
        })
    }

    fn validate_internal(&self) -> Result<(), DirectorError> {
        if self.gameplay_seed != self.run_seed {
            return Err(InvalidDirectorState::RngBindingInvalid("gameplay seed").into());
        }
        if self.act_began != 1 {
            return Err(InvalidDirectorState::RngBindingInvalid("act_began").into());
        }
        if self.draws < INITIAL_CONSTRUCTION_DRAWS {
            return Err(InvalidDirectorState::RngBindingInvalid("draws").into());
        }
        if self.draws > crate::ids::MAX_SAFE_INTEGER {
            return Err(InvalidDirectorState::RngBindingInvalid("draws bound").into());
        }
        if self.draws - INITIAL_CONSTRUCTION_DRAWS > MAX_TOTAL_BOUND_DRAWS {
            return Err(InvalidDirectorState::RngBindingInvalid("total draws").into());
        }
        Ok(())
    }
}

struct SpawnSpec {
    monster_id: MonsterId,
    pool_kind: EarlyMonsterKind,
    kind: MonsterKind,
    position: WorldPoint,
    facing: UnitVector,
    pack_id: PackId,
    anchor: WorldPoint,
    member_index: u16,
    party_index: Option<u16>,
    party_size: u16,
    source_leader: Option<MonsterId>,
    players_at_spawn: u32,
    skill_cooldown_draw: u32,
    spawned_tick: u64,
}

fn push_spawn_and_actor(
    director: &mut Director,
    requests: &mut Vec<SpawnRequest>,
    spec: SpawnSpec,
) -> Result<(), DirectorError> {
    if director.actors.len() >= MAX_DIRECTOR_ACTORS {
        return Err(DirectorError::CounterOverflow("field_actor_capacity"));
    }
    director.actors.push(FieldActorRecord {
        monster_id: spec.monster_id,
        pool_kind: spec.pool_kind,
        pack_id: spec.pack_id,
        member_index: spec.member_index,
        party_index: spec.party_index,
        source_leader: spec.source_leader,
        spawned_tick: spec.spawned_tick,
        position: spec.position,
        facing: spec.facing,
    });
    requests.push(SpawnRequest {
        monster_id: spec.monster_id,
        kind: spec.kind,
        position: spec.position,
        facing: spec.facing,
        pack: PackMembership {
            pack_id: spec.pack_id,
            anchor: spec.anchor,
            member_index: spec.member_index,
            party_index: spec.party_index,
            party_size: spec.party_size,
            source_leader: spec.source_leader,
        },
        players_at_spawn: spec.players_at_spawn,
        skill_cooldown_draw: spec.skill_cooldown_draw,
    });
    Ok(())
}

fn offset_point(
    anchor: WorldPoint,
    x_raw: u32,
    y_raw: u32,
    party: bool,
) -> Result<WorldPoint, DirectorError> {
    let (x_width, y_width) = if party {
        (PARTY_OFFSET_X_UNITS, PARTY_OFFSET_Y_UNITS)
    } else {
        (MEMBER_OFFSET_X_UNITS, MEMBER_OFFSET_Y_UNITS)
    };
    let dx = centered_offset_raw(x_raw, x_width)?;
    let dy = centered_offset_raw(y_raw, y_width)?;
    let vector = WorldVector {
        dx: WorldCoord::from_raw(dx).map_err(DirectorError::Geometry)?,
        dy: WorldCoord::from_raw(dy).map_err(DirectorError::Geometry)?,
    };
    anchor
        .checked_add_vector(vector)
        .map_err(DirectorError::Geometry)
}

/// Strict checkpoint envelope (schema 4): director state (including pinned content binding,
/// audited per-tick step history, cumulative allocation counters and merged removed-range
/// ledgers), the exact
/// `RngStreams` snapshot and the authoritative live `MonsterActor` snapshot.
///
/// The parent must sync the director with the world context
/// ([`Director::sync_quiescent_context`]) before creating a checkpoint when other systems
/// drew RNG or moved actors. `new` and deserialization require the director, RNG and
/// authoritative actor snapshot to be mutually consistent (1:1 ids/kinds, full
/// `MonsterActor::definition()` equal to the pinned content definition, live state, current
/// positions/facings, exact fingerprint, valid audited step history, allocation ledgers
/// and tick-0/tick-1 provenance) and reject any mismatch typed. The director never
/// rerolls, reseeds, regenerates scenery or reuses IDs on resume; stale schema 1/2/3
/// checkpoints fail typed with `UnsupportedSchema`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DirectorCheckpoint {
    schema_version: u32,
    director: Director,
    rng: RngStreams,
    actors: Vec<MonsterActor>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDirectorCheckpoint {
    schema_version: u32,
    director: Director,
    rng: RngStreams,
    actors: Vec<MonsterActor>,
}

impl<'de> Deserialize<'de> for DirectorCheckpoint {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = RawDirectorCheckpoint::deserialize(deserializer)?;
        if raw.schema_version != DIRECTOR_CHECKPOINT_SCHEMA {
            return Err(D::Error::custom(format!(
                "unsupported director checkpoint schema {}",
                raw.schema_version
            )));
        }
        let checkpoint = Self {
            schema_version: raw.schema_version,
            director: raw.director,
            rng: raw.rng,
            actors: raw.actors,
        };
        checkpoint.validate().map_err(D::Error::custom)?;
        Ok(checkpoint)
    }
}

impl DirectorCheckpoint {
    /// Validate and create a checkpoint from a director already synced to the supplied
    /// RNG and authoritative live actor context. Mismatched seeds/fingerprints, unsynced
    /// or moved actor positions, dead actors, missing/extra actors and invalid pack
    /// structure are rejected typed.
    pub fn new(
        director: Director,
        rng: RngStreams,
        actors: &[MonsterActor],
    ) -> Result<Self, DirectorError> {
        let checkpoint = Self {
            schema_version: DIRECTOR_CHECKPOINT_SCHEMA,
            director,
            rng,
            actors: actors.to_vec(),
        };
        checkpoint.validate()?;
        Ok(checkpoint)
    }

    /// Validate schema, director invariants, RNG stream integrity/fingerprint and the
    /// authoritative actor snapshot 1:1 against the director.
    pub fn validate(&self) -> Result<(), DirectorError> {
        if self.schema_version != DIRECTOR_CHECKPOINT_SCHEMA {
            return Err(InvalidDirectorState::UnsupportedSchema(self.schema_version).into());
        }
        self.director.validate()?;
        self.rng.validate_saved().map_err(DirectorError::Rng)?;
        self.director.verify_rng_checkpoint(&self.rng)?;
        self.director.verify_actor_context(&self.actors)
    }

    /// Verify this checkpoint against the caller's live world RNG and authoritative actor
    /// snapshot before installing/resuming. Both must equal the checkpoint's bound
    /// context exactly.
    pub fn validate_against(
        &self,
        rng: &RngStreams,
        actors: &[MonsterActor],
    ) -> Result<(), DirectorError> {
        self.validate()?;
        if self.rng != *rng {
            return Err(DirectorError::RngStreamsMismatch);
        }
        self.director.verify_rng_checkpoint(rng)?;
        self.director.verify_actor_context(actors)?;
        if self.actors.as_slice() != actors {
            return Err(DirectorError::ActorSetMismatch);
        }
        Ok(())
    }

    /// Borrow the director.
    pub const fn director(&self) -> &Director {
        &self.director
    }

    /// Borrow the gameplay RNG streams snapshot.
    pub const fn rng(&self) -> &RngStreams {
        &self.rng
    }

    /// Borrow the authoritative actor snapshot bound to this checkpoint.
    pub fn actors(&self) -> &[MonsterActor] {
        &self.actors
    }

    /// Split into director, RNG and authoritative actor snapshot ownership. This is the
    /// only restore/destructuring form for saved worlds: it preserves the exact
    /// `MonsterActor` snapshot (health, animation clocks, cooldowns, chill, positions,
    /// facings). There is deliberately no actor-dropping `into_parts`.
    pub fn into_parts_with_actors(self) -> (Director, RngStreams, Vec<MonsterActor>) {
        (self.director, self.rng, self.actors)
    }
}
