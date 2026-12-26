# Coverage ledger

Status values are `unimplemented`, `in-progress`, `implemented`, `validated`, or `intentionally-unsupported`. A worker may propose a status, but only integration can accept it.

| Surface | Status | Evidence/remaining work |
|---|---|---|
| Workspace/toolchain | in-progress | Gate 0 native/WASM shell and baseline tests |
| Typed content | implemented | `bdee9bde`: four validated record types with class/generic scope, build namespaces, canonical numeric/Node-compatible serialization and strict source/policy validation; 25 tests and real pinned manifest/hash parity. Filesystem/HTML importer and broader skill/item/content tables remain pending |
| Typed model/state | in-progress | IDs, canonical commands, saves, dedup ledger and allocator restoration; reviews/corrections in progress |
| Deterministic simulation | unimplemented | Gate 1 clock/RNG/order, later all mechanics |
| Client snapshot/delta API | unimplemented | Gate 1 contracts and throughput |
| Classic asset loading | implemented | `20cc4a36`: real guarded local reads/provenance, grid/packed geometry and indexed 1/2/4/8-bit PNG to RGBA8; 47 debug/release tests plus a bounded real snapshot with 306 flat missile records and 4 decoded pages. RGB8 frontend inputs, web async loading and gear loadout/tint/composition remain future work |
| Native Bevy app | implemented | Gate 0 renderer probe builds/runs on Apple Metal; duplicate-shell consolidation moves to Gate 1 |
| Web Bevy app | validated | Gate 0 probe loaded and rendered the expected square in Chromium/WebGL2 on Apple ANGLE/Metal; this is not browser/platform coverage generally |
| Offline vertical slice | unimplemented | Gate 2 selected class/act |
| Full classes/items/modes | unimplemented | Gate 3 |
| Full Classic UI/platforms | unimplemented | Gate 4 |
| New-engine replay | unimplemented | Gate 5; no legacy compatibility claim |
| Optional D2R presentation | intentionally-unsupported | Optional Gate 6; never Classic blocker |

No full behavior, platform or replay acceptance is claimed at this stage.
