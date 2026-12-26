# Coverage ledger

Status values are `unimplemented`, `in-progress`, `implemented`, `validated`, or `intentionally-unsupported`. A worker may propose a status, but only integration can accept it.

| Surface | Status | Evidence/remaining work |
|---|---|---|
| Workspace/toolchain | in-progress | Gate 0 native/WASM shell and baseline tests |
| Normal Act-I actor content | implemented | `4e347031`: hash-bound Normal `fallen1` and `zombie1` rows plus 38 hero animation modes, exact fractional radius/damage/timings and stationary behavior. 103 content tests per profile with real snapshot and kit sources (35 unit + 18 encounter + 22 legacy + 28 Sorceress). Content hash `cba947c1c9299ca839cdf888438cd57b9ed02ecc2ad2687aea37a79bbc0d0a63`, record hash `22a18790940df446175a46008cd9e292f8725ca59c6436f9e063f4ced18582ae`. Verified normal-only actor data, not director/gameplay coverage |
| Typed content | implemented | `bbf0efc`: four foundation records plus typed Sorceress mana/opening skills; maintained bounded HTML5 extraction with source/hash/build checks, duplicate-attribute rejection and visibility checks for all evidence anchors. 35 unit + 22 legacy + 28 Sorceress tests per profile plus 47 Node tests, real-source fixtures and preserved canonical hashes. Combat execution, remaining skills/items and gameplay wiring remain |
| Typed model/state | implemented | Canonical IDs, commands, save header/pending queues, admission dedup and allocator restoration; 55 tests (34 canonical + 21 bounded Q16.16 geometry tests). Controllers and full authoritative resume semantics remain under integration; exhausted sequence snapshots are explicitly unsupported |
| Deterministic simulation | in-progress | `d6ced236`: canonical model/types, real Sorceress opening facts, checked RNG/timer/tick bounds, source-tested saves and UI revisions; 98 unit tests + doctest, native/WASM execution and actual client-API HUD checks. Ordinary combat positions/animation, class skills, enemy/content systems and complete encounter remain |
| Client snapshot/delta API | implemented | `4bf91602`: session/generation-safe keyframes, single `EntityUpdate`, transactional publication, complete resume/cadence/slot validation, immutable buffers and explicit unsupported outcomes; 67 tests and hostile restore probes. Verified sealed-frame adapter now maps validated protocol frames into Bevy with schema conversion and bounded recovery (`85e2097`/`b52782e`); host GameView wiring, real sprite resolution and throughput measurement remain |
| Classic asset loading | implemented | `c380045`: guarded native reads plus a pure sealed `MemoryClassicPack`; manifest hashes, bounded staging and typed failures; 56 unit + 18 gear + 11 memory tests and two real opt-ins (87 per profile). Local/memory frame parity and WASM compilation validated. Additional class profiles, blend/shadow passes, S3, full items and actual browser bootstrap remain |
| Native Bevy app | validated | `4985e1b7`: actual Metal Classic scene at 800x600 with 289 terrain cells, layered Sorceress and Fallen plus guarded screenshot output (`.local/artifacts/classic-probe.png`); shared builder retains probe and WebGL2 profile. Game-state projection, movement/skills/UI and Windows/Linux/browser acceptance remain |
| Web Bevy app | in-progress | Actual bounded Classic scene rendered in Chromium/WebGL2 on Apple ANGLE/Metal with 16 verified pack files and 291 sprites/289 terrain cells. Independent reviewers rejected premature readiness marking, metadata/path disclosure and unbounded JavaScript runtime errors; corrected startup and diagnostics are under review. No game-complete or multi-browser acceptance |
| Web local pack/provenance transport | validated | `2221cab`: explicit `/pack/` and single-file `/pack-provenance.json` opt-ins, canonical-file/symlink/real-MIME checks, NFKC-aware reserved-route denial and default-off behavior; 79 host/security tests plus fast-CLI stream-drain regression coverage; exact real snapshot asset bytes through the CLI. Sealed memory reader integrated at `c380045`; browser asset bootstrap is separately in progress |
| Offline vertical slice | unimplemented | Gate 2 selected class/act |
| Full classes/items/modes | unimplemented | Gate 3 |
| Full Classic UI/platforms | unimplemented | Gate 4 |
| New-engine replay | unimplemented | Gate 5; no legacy compatibility claim |
| Optional D2R presentation | intentionally-unsupported | Optional Gate 6; never Classic blocker |

No full behavior, platform or replay acceptance is claimed at this stage.
