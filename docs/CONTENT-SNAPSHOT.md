# First-Slice reference content snapshot

## Current local artifact

The inspected offline import produced a bounded reference snapshot for the Sorceress / Normal Act I first checkpoint (0:00–2:00). It is an extraction aid for local Reads only, not a committed D2Rust content pack.

- Ignored snapshot directory: `.local/imports/reference-probe/first-slice-sorceress-a1-0-2m/`.
- Provenance: `.local/imports/reference-probe/first-slice-sorceress-a1-0-2m.provenance.json`.
- Run status: `.local/imports/reference-probe/first-slice-sorceress-a1-0-2m.status.json`.
- Previous independently verified `Items` probe remains under the same ignored root.

The extraction used the pinned application's unmodified worker through a reviewed local wrapper. It took 564.3 seconds and completed normally. Source installs, prior data packs and reference repositories were checked for writes after extraction and had none. No browser/live game was run and no tracked file was created. On-disk snapshot size is about 752 MB, including 15,034 files/entries. Most of that content is local media, not data for public packages.

## Three distinct build concepts

Do not conflate these identifiers when evaluating content provenance:

| Concept | Pinned value |
|---|---|
| Desktop application release | `2026.1224.1` |
| D2 Survivors behavior build | `20261224.1` |
| Behavior source commit | `b9cdbd537` |

The source app `Info.plist` matches the first two. Its `app.asar` SHA-256 is `4eeb4f0fbee7c4fdf9f5d94f333b56c24bc0ba207e82564773c020e064479e82`. The worker SHA-256 is `c257bd93235878da42e7486e144794879b6e84dcb5d551c2b50fa191cee96dfa`, and `extract-parts.json` SHA-256 is `1b069ce53c0cccdf1d48c5243e3ae599364664e8a51111ddf301931c580a0596`.

The prior stock profiles stamped `2026.1217.1` did not match the current desktop application release. That stamp is also a different namespace from `20261224.1` behavior builds; validators must compare or explicitly map both namespaces, not assume a real app update never matches.

## Extract order and use

The inspected ordered run was: `Items → Monsters → Units → Missiles → Heroes → Gear → Interface → Scenery → Title and menus → Warlock`. Dependencies were checked before execution:

- `Units` and `Missiles` need the prior monster outputs.
- `Warlock` reads class/UI/missile/item/item-stat/frontend manifests and must run last after those inputs and their referenced media exist.
- `Scenery` is needed for Blood Moor/Cold Plains chest, scenery-prop and shrine tables, not optional decoration alone.

Individual raw JSON SHA-256 values and per-file media-tree hashes are recorded in the local provenance artifact above. Do not use `extract-parts.json` fingerprints as proof that output JSON hashes were validated; those were independently calculated.

Examples of supported import research in this snapshot include:

- Blood Moor and Cold Plains area/monster references and difficulty level metadata.
- Early monster/hero/missile definitions and sprite render timing metadata.
- Scenery/chest/preset and nine shrine definitions with duration/arg/rarity fields.
- Sorceress class render group, 38 modes and the `gear/sorceress.json` attachment manifest.
- Opening magic-missile frame metadata for `firebolt`, `chargedbolt` and `icebolt`.

`itemstats.json`'s `skills` rows remain Diablo II metadata, **not D2 Survivors skill, evolution or card definitions**. Do not feed them into Survivors skill rules. Survivors-specific behavior still comes from the pinned game/modules/semantic fixtures.

## Comparison and media policy

The fourteen checked output JSONs were byte-identical to the D2R profile except `frontend.json`, where local `D2_AUDIO=wav` deliberately changes audio file references from `.m4a` to `.wav`. This is intentional and not proof of gratuitous drift or media byte identity. Fresh PNG output differs in compressed encoding, so binary media trees are independently hashed rather than claimed identical to older profiles.

All generated media stays under ignored `.local/` paths. Only metadata and permitted numeric/statistical semantic input may be considered for typed import. Nothing in the ignored snapshot is to be copied into commits, generated public distributables or private-server uploads without separate rights review.

No monolithic pack was created. The following remain excluded from this probe: Floor tiles, Sounds and music, Automap, Town, Hirelings and Weather. Required gameplay handling must either obtain the missing data explicitly or fail at a defined boundary; omission must not silently change the current run.

## Execution controls

The wrapper used `D2_AUDIO=wav`, no worker fan-out and one lane, disabled network/fetch and unknown child process calls, required a fresh output directory under `.local/imports/reference-probe`, and imposed a 900-second bound. Any other extraction invocation requires the same trusted-output containment, install/source immutability checks and explicit independent hashing; it must not fall back to shelling out an uninspected monolithic script.
