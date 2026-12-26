# Coverage ledger

Status values are `unimplemented`, `in-progress`, `implemented`, `validated`, or `intentionally-unsupported`. A worker may propose a status, but only integration can accept it.

| Surface | Status | Evidence/remaining work |
|---|---|---|
| Workspace/toolchain | in-progress | Gate 0 native/WASM shell and baseline tests |
| Typed model/content | unimplemented | Gate 1 interfaces |
| Deterministic simulation | unimplemented | Gate 1 clock/RNG/order, later all mechanics |
| Client snapshot/delta API | unimplemented | Gate 1 contracts and throughput |
| Classic asset loading | unimplemented | Gate 1 local classic atlas/probe |
| Native Bevy app | unimplemented | Gate 1 scene |
| Web Bevy app | unimplemented | Gate 1 WASM scene |
| Offline vertical slice | unimplemented | Gate 2 selected class/act |
| Full classes/items/modes | unimplemented | Gate 3 |
| Full Classic UI/platforms | unimplemented | Gate 4 |
| New-engine replay | unimplemented | Gate 5; no legacy compatibility claim |
| Optional D2R presentation | intentionally-unsupported | Optional Gate 6; never Classic blocker |

No full behavior, platform or replay acceptance is claimed at this stage.
