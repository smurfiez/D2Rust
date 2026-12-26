# Permitted content import and semantic fixtures (Gate 0)

Status: **Gate 0 draft foundation**. This document describes the local
permitted-content normalizer, the semantic-fixture schema/validator and the
first evidenced Barbarian fresh-start fixture. It is not a claim of complete
content coverage, simulation behavior or platform acceptance, and it does not
claim integration or dual-review acceptance.

## Reference pin and app-release mapping

All imported content is bound to the Gate 0 build pin from
[BUILD-PIN.md](BUILD-PIN.md):

| Field | Pinned value |
|---|---|
| Product | D2 Survivors (not Diablo II or D2R mechanics) |
| Game build | `20261224.1` |
| Commit | `b9cdbd537` |
| Replay-kit ID | `20261224.1-b9cdbd537-2cb7169d4143` |
| Kit SHA-256 | `2cb7169d4143b226bd4b7f2990aecbb0a39fbad4cf5343d2d342413217ac7b98` |
| Desktop app release | `2026.1224.1` |

The game build and desktop app release are **separate namespaces**:

- Game builds (wiki footers, `REFERENCE_PIN.build`) use `YYYYMMDD.N`, e.g.
  `20261224.1`.
- Local Electron `desktop-stamp.json` `"app"` stamps use `YYYY.MMDD.N`, e.g.
  `2026.1224.1`. They are never compared raw to a game build; the tools map
  `2026.1224.1 ↔ 20261224.1` before deciding `build_match`. A stamp in the
  wrong namespace (e.g. `"app": "20261224.1"`) fails explicitly
  (`STAMP_INVALID`) instead of accidentally matching.

This app-release/game-build distinction matches the integrated first-slice
snapshot provenance in [CONTENT-SNAPSHOT.md](CONTENT-SNAPSHOT.md): validators
compare or explicitly map both namespaces rather than assuming a real app
update can never match the pinned build.

Moving to another build is an explicit migration: update the pin, app-release
mapping, source hashes, normalized manifest and fixtures together.

## Verified build-pin semantic sources

The normalization input reads only these read-only semantic wiki pages from the
reference root (`D2S_REFERENCE_ROOT` or `--reference-root`). Paths in specs and
manifests are portable relative URIs, never machine-specific absolute paths:

| Source ID | Relative URI | SHA-256 | Bytes |
|---|---|---|---|
| `wiki.attributes` | `d2-survivors-web/extracted/desktop/dist/web/wiki/attributes/index.html` | `363331ae49aa848e967d9ed50fd3657a1e1237ab51386beb88527e66dfffc9db` | 84299 |
| `wiki.skill-systems` | `d2-survivors-web/extracted/desktop/dist/web/wiki/skill-systems/index.html` | `8df149d59cd756bded1d17cce9cddb66d28b968318934f32ce692350163d725f` | 135161 |
| `wiki.a-run` | `d2-survivors-web/extracted/desktop/dist/web/wiki/a-run/index.html` | `29c84faf7e165821693a2d44105e51e2e1140bb1737ade0c5837c7749cd657d6` | 171457 |

These hashes, byte sizes and the embedded page build stamp
`20261224.1 ·b9cdbd537` were verified directly against the local read-only
reference checkout. The normalizer re-verifies declared byte size, SHA-256 and
the embedded build/commit stamp on every run. Each source records explicit
build metadata: wiki sources use namespace `game_build` (`version`,
`game_build`, `commit`, `match`); stock stamps use namespace `app_release`
(`version` = app release, `game_build` = mapped build, `match`). It sets
`build_match` per source and fails with `BUILD_MISMATCH` when build-identical
input is required.

## Verified Barbarian fresh-start facts

The draft fixture and normalized records assert only these wiki-verified facts:

- Base attributes: Strength 30, Dexterity 20, Vitality 25, Energy 10.
- Maximum life at level 1: 110.
- First hand: 3 cards, one per class tree.
- Initial learned skills: none (`learned_skill_count: 0`).

`run.first_hand` and `run.initial_skills` are **class-generic evidence**:
their wiki rules are not per-class, so those records and input args carry no
`class_id`. Only the class scoped `barbarian.base_attributes` and
`barbarian.starting_life` records carry `class_id: "barbarian"`. The Barbarian
class id remains container-level fixture context. Passing `class_id` args to a
class-generic extractor fails explicitly (`EXTRACTOR_ARGS_INVALID`).

Explicitly **not asserted** (listed in the fixture's `not_asserted`):

- Mana at level 1 (present in the wiki table, outside this fixture's scope).
- A specific starter weapon item ID.
- The exact offered starter cards, random per-tree choice, or RNG seed/draws.
- Per-class run records derived from class-generic evidence.
- Skill rules from `itemstats.json`. Its `skills` section is Diablo II
  metadata, **not** Survivors skill rules; it is never used to derive skill
  level caps or effects.
- Legacy JavaScript world hashes or replay verdicts; D2Rust fixtures never use
  them.

## Local stock tables and app-release matching

The default local stock tables under the user's
`Library/Application Support/D2 Survivors/d2/` are stamped by
`desktop-stamp.json` with `"app": "2026.1217.1"`. That app release maps to
game build `20261217.1`, which does **not** match the pinned `20261224.1`.
The tools therefore:

- Report `build_match: false` (with mapped `game_build`) for that stale stamp
  in a source report (`d2rust.source-report/1`, including
  `reference_app_release: "2026.1224.1"`), and never copy stock-table numbers
  into normalized content.
- Report `build_match: true` for a current stamp `"app": "2026.1224.1"` (maps
  to pinned game build `20261224.1`); positive-match behavior is unit-tested
  without weakening the anti-stale rules. A different patch release
  (`2026.1224.2`) maps to `20261224.2` and stays `build_match: false`.
- Reject non-matching-namespace stamps such as `"app": "20261224.1"`
  (`STAMP_INVALID`).
- Refuse to derive typed records from a `stock-table` source
  (`SOURCE_NOT_AUTHORITATIVE`).
- Reject stock metadata other than `desktop-stamp.json`, including
  `itemstats.json` (`UNAPPROVED_STOCK_METADATA`).
- Fail clearly with `BUILD_MISMATCH` when `require_build_match` is true or
  `--require-build-match` is passed, writing no output.

Only the read-only `app` stamp is read for the report; fields such as the
machine-local `installDir` or timestamps are never copied into output.

## Repeatable local commands

Run from the repository root. Generated artifacts go only to the gitignored
`artifacts/` directory and stay uncommitted.

```bash
# 1. Normalize the verified Barbarian input spec from the local reference root.
export D2S_REFERENCE_ROOT=/Users/smurf/games
node tools/content-import/normalize-content.mjs \
  --input fixtures/content/barbarian-fresh-start.input.json \
  --out artifacts/content/barbarian-fresh-start.content.json

# 2. Validate the draft fixture: full verification requires BOTH a reference
#    root and --content (evidence files/quotes + manifest structure, content
#    hash, record hashes and manifest source bytes/hashes).
node tools/behavior-reference/validate-fixtures.mjs \
  --fixture fixtures/semantic/barbarian-fresh-start.fixture.json \
  --content artifacts/content/barbarian-fresh-start.content.json

# 2b. Explicit format-only validation (unverified evidence and content):
node tools/behavior-reference/validate-fixtures.mjs \
  --fixture fixtures/semantic/barbarian-fresh-start.fixture.json \
  --schema-only

# 2c. Explicit evidence-only validation (content manifest deliberately skipped):
node tools/behavior-reference/validate-fixtures.mjs \
  --fixture fixtures/semantic/barbarian-fresh-start.fixture.json \
  --allow-unverified-content

# 3. Inspect the local stock-table stamp (expected build_match=false, report only).
D2S_STOCK_ROOT="/Users/smurf/Library/Application Support/D2 Survivors/d2" \
node tools/content-import/normalize-content.mjs \
  --input fixtures/content/local-stock-probe.input.json \
  --out artifacts/content/local-stock-sources.json

# 3b. Requiring build-identical input must fail clearly and write no file.
D2S_STOCK_ROOT="/Users/smurf/Library/Application Support/D2 Survivors/d2" \
node tools/content-import/normalize-content.mjs \
  --input fixtures/content/local-stock-probe.input.json \
  --out artifacts/content/local-stock-sources-required.json \
  --require-build-match

# 4. Unit tests (schema-only checks run anywhere; set D2S_REFERENCE_ROOT to also
#    run the real-reference integration test).
node --test tools/content-import/test tools/behavior-reference/test

# 5. Repository asset policy and its tests from repo root.
node --test tools/asset-check/check-assets.test.mjs
node tools/asset-check/check-assets.mjs
```

Equivalent flags: `--reference-root` overrides `D2S_REFERENCE_ROOT`;
`--stock-root` overrides `D2S_STOCK_ROOT`. Output is refused unless `--out`
resolves to a `.json` file under this repository's real `artifacts/`
directory; the tool never writes elsewhere and never prints manifest content
to stdout.

### Output path portability

Nested output paths such as `artifacts/content/x.json` (and Windows-produced
`artifacts\content\x.json`) normalize to the portable relative form for
validation. Confinement is proved on the resolved absolute path **before**
Windows separator normalization is used for portable validation: traversal
(`..`), `.`/empty segments, drive/UNC/absolute alternates, non-`artifacts/`
paths, non-`.json` files and reconstructed-path mismatches are rejected
(`OUTPUT_OUTSIDE_ARTIFACTS` / `OUTPUT_EXTENSION`). The portable relative path
must address the exact same file as the resolved candidate.

### Exact safe-integer fields

Identity/counter fields require exact safe integers (`Number.isSafeInteger`):
RNG `seed`, command `seq`/`tick`, source/evidence byte counts and other
counter fields. `Number.MAX_SAFE_INTEGER` is accepted; values above it (e.g.
`Number.MAX_SAFE_INTEGER + 1`, where unequal literals alias in JS numbers),
fractional values and negative values are rejected with separate codes
(`SEED_UNSAFE_INTEGER` / `INTEGER_UNSAFE`, `SEED_INVALID` / `FIELD_INVALID`).
Legitimate non-integer stat values in `expected_outcomes` remain allowed.

## Content normalization contract

Input spec schema: `d2rust.content-input/1` (for example
[fixtures/content/barbarian-fresh-start.input.json](../fixtures/content/barbarian-fresh-start.input.json)).

- `reference` must equal the pinned `product/build/commit/kit_id/kit_sha256`.
- `mode` is `normalize` or `source-report`.
- `require_build_match` is a boolean; `normalize` mode always refuses records
  sourced from non-build-matching inputs.
- `sources[]` are `wiki-html` (`.html`/`.htm`, shell/asset bytes rejected) or
  `stock-table` (only `desktop-stamp.json`, report-only). Each source declares
  `sha256` and safe-integer byte count, re-verified from the reference/stock
  root.
- `records[]` declare typed record `id`/`type`, an approved extractor, exact
  source refs and extractor args. IDs and types use stable dotted lowercase
  identifiers. Class-generic run records take no args.

Current extractors (narrow, layout-checked, fail-explicit):

| Extractor | Output type | Args | Sources | Extracted fields |
|---|---|---|---|---|
| `wiki.class_table.attributes` | `class.base_attributes` | `class_id` | `wiki-html` ×1 | `class_id`, `strength`, `dexterity`, `vitality`, `energy` |
| `wiki.class_table.starting_life` | `class.starting_life` | `class_id` | `wiki-html` ×1 | `class_id`, `max_life` (life at level 1 only) |
| `wiki.run.first_hand` | `run.first_hand` | none (class-generic) | `wiki-html` ×2 | `hand_size`, `one_per_tree`, `tree_count` |
| `wiki.run.initial_skills` | `run.initial_skills` | none (class-generic) | `wiki-html` ×2 | `learned_skill_count` |

### Canonical JSON and hashes

Canonical JSON uses sorted object keys (UTF-16 code-unit order), original array
order, no insignificant whitespace and strict JSON values. Output files are
canonical JSON plus a trailing newline.

- `record_hash = sha256(canonical_json({id, type, source_refs, data}))`
- `content_hash = sha256(canonical_json({reference, sources, records}))` where
  - `sources` are sorted by `id` and include only
    `{id, kind, sha256, bytes, build, build_match}` (relative URIs are
    deliberately excluded);
  - `records` are sorted by `id` and include
    `{id, type, source_refs (sorted), data, record_hash}`.

No timestamps and no source paths enter `content_hash`; relocating the
reference root or reordering input arrays produces identical output and hash.
Because unhashed manifest fields exist by design (e.g. `sources[].uri`), the
validator independently enforces exact manifest structure, field allow-lists,
portable source-URI policy and reference-root source bytes/hashes rather than
trusting the hash alone.

## Semantic fixture schema and validator

Schema ID: `d2rust.semantic-fixture/1`; statuses: `draft`, `proposed`,
`accepted`, `superseded` (only integration accepts gate status). The
documentation JSON Schema lives at
[tools/behavior-reference/schema/semantic-fixture.schema.json](../tools/behavior-reference/schema/semantic-fixture.schema.json);
the validator is authoritative.

Required fixture sections:

- `reference`: exact pinned build/kit provenance.
- `content`: `{schema: "d2rust.content/1", content_hash, record_ids}` bound to
  the normalized manifest.
- `initial_state`: evidenced starting state (JSON object).
- `seed_streams`: non-empty named streams; each has `name`, `seed` (exact safe
  non-negative integer or `null` if unasserted) and `draws_asserted`. A null
  seed cannot assert draws; names are unique.
- `commands`: ordered typed command steps (`seq` contiguous from 0, `tick`
  exact safe non-negative and non-decreasing, dotted `type`, object `payload`).
  Empty for the fresh-start state before any player command.
- `expected_outcomes`: non-empty list with typed `id`, `surface`
  (`visible`/`mechanic`), dotted `target`, `op`
  (`equals`/`contains`/`count_equals`), `value`, optional evidence ID refs.
  Values may be legitimate non-integer stats.
- `evidence`: non-empty list of `{id, path, sha256, bytes?, claim, quote?}`.
  `path` is a portable relative URI. With a reference root the validator checks
  file bytes, SHA-256 and (when present) that the normalized quote appears in
  the page.
- `not_asserted`: non-empty list of `{topic, reason}` boundaries.

### Verification modes and messages

Every result carries an explicit `verification` mode, and the CLI never prints a
verified claim for something it did not verify:

| Mode | Invocation | Checks | CLI line |
|---|---|---|---|
| `full` | reference root + `--content` | evidence files/hashes/bytes/quotes; strict manifest structure/allow-list/URI policy; content hash; record hashes; manifest source bytes/hashes against reference root | `fixture VERIFIED (full) OK: ... evidence=4/4 content=<hash> sources=verified` |
| `schema-only` | `--schema-only` | fixture format only; evidence and content unverified | `fixture SCHEMA-ONLY OK: ... evidence=0/4 (unverified) content=<hash> (unverified)` |
| `schema-only+content-hash` | `--schema-only --content` | fixture format + manifest self-consistency only (no reference file reads) | `fixture SCHEMA-ONLY+CONTENT-HASH OK: ... (manifest self-hash verified; evidence/src not verified)` |
| `unverified-content` | `--allow-unverified-content` without `--content` | evidence verified; content manifest explicitly skipped | `fixture UNVERIFIED-CONTENT OK: ... (unverified; --allow-unverified-content)` |

Without `--schema-only`, both a reference root and a real `--content`
manifest are required; omitting `--content` fails with
`CONTENT_MANIFEST_REQUIRED` unless `--allow-unverified-content` is passed
explicitly. `--schema-only` and `--allow-unverified-content` are mutually
exclusive.

Strict manifest validation: exact top-level/source/record/build keys (no
unknown keys); no unhashed `media`, `raw_bytes`, `local_path` or similar
fields; every source/record string is policy-scanned; source URIs must be
portable relative `.html`/`.htm` paths under the reference root and must match
their declared bytes/hash there; `sources[null]` and other malformed structures
throw `FixtureValidationError` (never raw `TypeError`). Fixture, manifest,
evidence, outcome and policy failures all raise `FixtureValidationError`.

The validator also rejects legacy JS world-hash/replay fields, media metadata
fields, embedded base64/data URIs, unapproved `bytes` fields, binary
signatures and machine-specific/absolute paths.

## First committed draft fixture

- Input spec:
  [fixtures/content/barbarian-fresh-start.input.json](../fixtures/content/barbarian-fresh-start.input.json)
- Normalized artifact (generated, ignored):
  `artifacts/content/barbarian-fresh-start.content.json`
- Draft fixture:
  [fixtures/semantic/barbarian-fresh-start.fixture.json](../fixtures/semantic/barbarian-fresh-start.fixture.json)
- Portable content hash of the four normalized records (generic run records):
  `e406c6ca4d02184802e4895c6439dbace1af39886cbf88e66fbadf9e260ce8d6`
- Local stock probe input (report-only; expected `build_match=false`):
  [fixtures/content/local-stock-probe.input.json](../fixtures/content/local-stock-probe.input.json)

## Negative and regression coverage in unit tests

`node --test tools/content-import/test tools/behavior-reference/test` covers:

- Canonical JSON ordering/hash determinism and non-JSON rejection.
- Source hash and byte-size changes; output-not-written on failure; safe
  integer byte counts.
- Malformed input specs (JSON, schema, mode, fields, duplicate/missing refs).
- Record ID/type/extractor mismatch, malformed extractor output and generic
  run records rejecting `class_id` args.
- Provenance pin mismatch, missing build stamp, build mismatch and
  `--require-build-match` refusal.
- App-release/game-build namespace mapping: stale `2026.1217.1` →
  `build_match=false`, current `2026.1224.1` → `build_match=true`, wrong
  namespace `20261224.1` rejected, other patch release `2026.1224.2` stays
  false, `itemstats.json` rejection and refusal to derive records from stock
  tables.
- Asset-policy rejection: media extensions/directories, absolute/machine
  paths, base64/data URIs, embedded `bytes`, binary signatures and legacy world
  hash fields.
- Output path boundary and Windows separator normalization after confinement:
  nested `artifacts\content\x.json` normalizes; traversal, drive/UNC,
  `.`/`..`/empty segments and non-artifacts alternates are rejected.
- Malformed fixtures: schema/status/reference/content, seed streams, command
  ordering/types, visible/mechanic outcomes, evidence path/hash/bytes/quote,
  not-asserted rules, media/legacy fields.
- Strict manifest tampering: unknown/unhashed `media`/`raw_bytes`/`local_path`
  fields, nulls (no raw TypeError), modified `sources.uri` (machine/media/
  traversal/missing/hash-mismatched), build/order/hash/record mutations.
- Exact safe-integer identity fields: `MAX_SAFE_INTEGER` accepted; above-safe,
  fractional, negative and non-numeric forms rejected separately; non-integer
  stat values remain accepted.
- Verification mode semantics: full, missing `--content`, explicit
  `--allow-unverified-content`, schema-only and schema-only+content-hash
  library and CLI messages/statuses.
- Actual normalization and validation success runs, including a synthetic
  self-contained reference root and an optional real-reference integration test
  when `D2S_REFERENCE_ROOT` is set.

## Residual limitations and next steps

- Gate 0 only: content registration exists in the workspace skeleton, but
  there is no simulator behavior or accepted gate status yet. The fixture is
  `draft` and requires both independent reviews again after these fixes.
- Only the three pinned wiki pages and the Barbarian fresh-start facts are
  extracted. Other classes, skills, items, monsters, acts and modes need their
  own evidenced extractors/fixtures in later gates.
- Extractors intentionally fail on wiki layout/rule-sentence changes rather
  than guessing.
- Local stock tables are inspected only for their build stamp; they are not
  imported and do not override the pinned semantic sources. No build-matched
  local stock snapshot was available for this pass, so the current-release
  `build_match=true` path is verified by unit tests only.
- No visual/audio/model/media metadata or bytes are imported, and no legacy
  JavaScript world hashes or replay compatibility are claimed.
