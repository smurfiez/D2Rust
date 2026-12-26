# Determinism contract

## Reference-tick contract

The pinned `/src/game/config.ts` defines `TICK = 1/30` (30 Hz). The authoritative replay calls `game.update(TICK)` directly, proving the authoritative clock is fixed-tick rather than frame-render cadence. D2Rust uses that gameplay tick duration; it is not an arbitrary 60 Hz choice.

- Gameplay steps receive exactly one tick index and ordered commands, never a variable frame delta.
- Hosts own frame accumulation. Incoming frame time is capped at 0.2 s before calculating complete 30 Hz ticks, preserving the reference `MAX_FRAME = 1/5` host cap.
- A hosted frame stops producing catch-up ticks as soon as simulation leaves `Playing` (pause/level-up/menu/death). Non-playing time and catch-up carry are discarded rather than needing a later burst; interpolation resets on resume.
- Authoritative time storage is a monotonically increasing tick index plus any documented integer time-unit representation chosen per mechanic. Do not accumulate `f64 += 1/30` or let Bevy `FixedUpdate` own system order.
- Timestamped scheduling is evaluated at tick and system-phase boundaries. Same-tick due timers use stable FIFO ordering; new timers/enqueues during a timer phase wait for the appropriate later phase.
- Existing `TickTypes` expose rational tick duration only as metadata for presentation/tests. Typed simulation systems act directly on ticks, not on rendering interpolation or frame-alpha.

## RNG evidence

`/src/game/simRandom.ts` uses wrapping 32-bit mulberry32 generation and murmur3 fmix32-style seed mixing. Item/special purpose streams use separate salts; cosmetic RNG is explicitly separate and outside authoritative state. Implement and test those rules directly from evidence rather than importing serialized JS or replay state. The derivative act-seed transform and draw-order assumptions are versioned game rules, not emergent global RNG shortcuts.

## Compatibility boundary

D2Rust must reproduce D2 Survivors mechanics, not emulate its JavaScript runtime. Legacy JS world hashes and replay compatibility are out of scope. New D2Rust recordings and verdicts will be versioned separately from legacy replay data after the core is stable.

## Authoritative execution

- One fixed tick type and explicit ordered update pipeline.
- Input commands sorted by explicit tick, sequence and stable command identity.
- Every RNG stream is seeded and named. Stream selection and draw count are part of behavior tests.
- Gameplay system execution is deterministic; do not enable schedule parallelism while observable order is unsettled.
- Iteration over authoritative state follows stable typed ordering. Never rely on unordered map/set iteration or memory addresses.
- No wall-clock reads, browser timing, renderer state, Bevy entity identity or thread scheduling may affect gameplay.
- Serialization formats and save schemas carry independent versions and migrations.
- Missing behavior fails with an explicit unsupported outcome; it must not silently approximate a mechanic.

## Numeric policy

Arithmetic precision is selected and tested per mechanic. This is not a legacy-JavaScript f64 emulation project. Any change of type, rounding mode or evaluation order on an implemented rule requires a semantic fixture and review. Platform- or toolchain-dependent transcendental functions require owned deterministic behavior before they enter authoritative state transitions.

## Presentation boundary

Simulation exposes stable presentation IDs and semantic events through `d2s-client-api`. Native and web clients must derive equivalent authoritative output from identical commands even if minor pure-presentation interpolation differs. Cosmetic randomness, particles, animation blending and GPU handles remain outside the simulation.

## Recording readiness

The command path is established before replay work. Later recordings contain a D2Rust build/content version, seed, initial save and **tick-plus-sequence addressed commands**, never wall-clock timestamps. New checkpoints are deterministic D2Rust state hashes, not JavaScript world hashes.
