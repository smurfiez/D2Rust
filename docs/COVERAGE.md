# Coverage ledger

Status values are `unimplemented`, `in-progress`, `implemented`, `validated`, or `intentionally-unsupported`. A worker may propose a status, but only integration can accept it.

| Surface | Status | Evidence/remaining work |
|---|---|---|
| Workspace/toolchain | in-progress | Gate 0 native/WASM shell and baseline tests |
| Typed content | implemented | `5a65ad8a`: four verified record types plus a bounded native Rust importer, real wiki source/byte/hash/type validation, class/generic binding, canonical numeric serialization and exclusive artifact output; 25 unit + 22 integration tests, 47 Node tests and byte-identical Rust/Node manifests. Broader skill/item tables and gameplay wiring remain |
| Typed model/state | implemented | Canonical IDs, commands, save header/pending queues, admission dedup and allocator restoration; 34 tests. Controllers and full authoritative resume semantics remain under integration; exhausted sequence snapshots are explicitly unsupported |
| Deterministic simulation | in-progress | `d6ced236`: canonical model/types, real Sorceress opening facts, checked RNG/timer/tick bounds, source-tested saves and UI revisions; 98 unit tests + doctest, native/WASM execution and actual client-API HUD checks. Ordinary combat positions/animation, class skills, enemy/content systems and complete encounter remain |
| Client snapshot/delta API | implemented | `4bf91602`: session/generation-safe keyframes, single `EntityUpdate`, transactional publication, complete resume/cadence/slot validation, immutable buffers and explicit unsupported outcomes; 67 tests and hostile restore probes. Verified sealed-frame adapter now maps validated protocol frames into Bevy with schema conversion and bounded recovery (`85e2097`/`b52782e`); host GameView wiring, real sprite resolution and throughput measurement remain |
| Classic asset loading | implemented | `5099c1a4`: guarded reads/provenance and PNG/gear parsing/composition; 49 unit + 18 synthetic tests plus real asset opt-ins, including a verified 54×72 Sorceress frame (1,132 opaque pixels). Bounded Sorceress loadouts/tints and actual one-hand/shield/bow cases pass. Additional class profiles, blend/shadow passes, S3, RGB8 frontends, web transport, full items and scene wiring remain |
| Native Bevy app | validated | `4985e1b7`: actual Metal Classic scene at 800x600 with 289 terrain cells, layered Sorceress and Fallen plus guarded screenshot output (`.local/artifacts/classic-probe.png`); shared builder retains probe and WebGL2 profile. Game-state projection, movement/skills/UI and Windows/Linux/browser acceptance remain |
| Web Bevy app | validated | Shared Bevy app ran in Chromium/WebGL2 on Apple ANGLE/Metal (`artifacts/gate1/browser.png`); secure `/pack/` mount served a real Classic manifest with correct MIME. Not a game-complete or multi-browser validation |
| Web local pack/provenance transport | validated | `2221cab`: explicit `/pack/` and single-file `/pack-provenance.json` opt-ins, canonical-file/symlink/real-MIME checks, NFKC-aware reserved-route denial and default-off behavior; 78 host/security tests plus exact real snapshot asset bytes through the CLI. Browser fetch, sealed memory reader and actual Classic WASM scene remain |
| Offline vertical slice | unimplemented | Gate 2 selected class/act |
| Full classes/items/modes | unimplemented | Gate 3 |
| Full Classic UI/platforms | unimplemented | Gate 4 |
| New-engine replay | unimplemented | Gate 5; no legacy compatibility claim |
| Optional D2R presentation | intentionally-unsupported | Optional Gate 6; never Classic blocker |

No full behavior, platform or replay acceptance is claimed at this stage.
