# Determinism contract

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

The command path is established before replay work. Later recordings contain a D2Rust build/content version, seed, initial save and timestamped commands. New checkpoints are deterministic D2Rust state hashes, not JavaScript world hashes.
