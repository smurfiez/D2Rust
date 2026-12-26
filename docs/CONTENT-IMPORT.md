# Permitted content import and semantic fixtures (Gate 0)

Status: **Gate 0 draft foundation**. This document describes the local
permitted-content normalizer, the semantic-fixture schema/validator and the
first evidenced Barbarian fresh-start fixture. It is not a claim of complete
content coverage, simulation behavior or platform acceptance.

## Reference pin

All imported content is bound to the Gate 0 build pin from
[BUILD-PIN.md](BUILD-PIN.md):

| Field | Pinned value |
|---|---|
| Product | D2 Survivors (not Diablo II or D2R mechanics) |
| Build | `20261224.1` |
| Commit | `b9cdbd537` |
| Replay-kit ID | `20261224.1-b9cdbd537-2cb7169d4143` |
| Kit SHA-256 | `2cb7169d4143b226bd4b7f2990aecbb0a39fbad4cf5343d2d342413217ac7b98` |

Moving to another build is an explicit migration: update the pin, source
hashes, normalized manifest and fixtures together.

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
the embedded build/commit stamp on every run, setting `build_match` per source
and failing with `BUILD_MISMATCH` when build-identical input is required.

## Verified Barbarian fresh-start facts

The draft fixture and normalized records assert only these wiki-verified facts:

- Base attributes: Strength 30, Dexterity 20, Vitality 25, Energy 10.
- Maximum life at level 1: 110.
- First hand: 3 cards, one per class tree.
- Initial learned skills: none (`learned_skill_count: 0`).

Explicitly **not asserted** (listed in the fixture's `not_asserted`):

- Mana at level 1 (present in the wiki table, outside this fixture's scope).
- A specific starter weapon item ID.
- The exact offered starter cards, random per-tree choice, or RNG seed/draws.
- Skill rules from `itemstats.json`. Its `skills` section is Diablo II
  metadata, **not** Survivors skill rules; it is never used to derive skill
  level caps or effects.
- Legacy JavaScript world hashes or replay verdicts; D2Rust fixtures never use
  them.

## Local stock tables are not current authoritative content

The default local stock tables under the user's
`Library/Application Support/D2 Survivors/d2/` are stamped by
`desktop-stamp.json` with `"app": "2026.1217.1"`, which does **not** match the
pinned build `20261224.1`. The tools therefore:

- Report `build_match: false` for that stamp in a source report
  (`d2rust.source-report/1`) and never copy stock-table numbers into normalized
  content.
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

# 2. Validate the draft fixture (schema, evidence hash/bytes/quote and content binding).
node tools/behavior-reference/validate-fixtures.mjs \
  --fixture fixtures/semantic/barbarian-fresh-start.fixture.json \
  --content artifacts/content/barbarian-fresh-start.content.json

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

# 5. Repository asset policy from repo root.
node tools/asset-check/check-assets.mjs
```

Equivalent flags: `--reference-root` overrides `D2S_REFERENCE_ROOT`;
`--stock-root` overrides `D2S_STOCK_ROOT`. Output is refused unless `--out`
resolves to a `.json` file under this repository's `artifacts/` directory; the
tool never writes elsewhere and never prints manifest content to stdout.

## Content normalization contract

Input spec schema: `d2rust.content-input/1` (for example
[fixtures/content/barbarian-fresh-start.input.json](../fixtures/content/barbarian-fresh-start.input.json)).

- `reference` must equal the pinned `product/build/commit/kit_id/kit_sha256`.
- `mode` is `normalize` or `source-report`.
- `require_build_match` is a boolean; `normalize` mode always refuses records
  sourced from non-build-matching inputs.
- `sources[]` are `wiki-html` (`.html`/`.htm`, shell/asset bytes rejected) or
  `stock-table` (only `desktop-stamp.json`, report-only). Each source declares
  `sha256` and byte count, re-verified from the reference/stock root.
- `records[]` declare typed record `id`/`type`, an approved extractor, exact
  source refs and extractor args. IDs and types use stable dotted lowercase
  identifiers.

Current extractors (narrow, layout-checked, fail-explicit):

| Extractor | Output type | Sources | Extracted fields |
|---|---|---|---|
| `wiki.class_table.attributes` | `class.base_attributes` | `wiki-html` ×1 | `class_id`, `strength`, `dexterity`, `vitality`, `energy` |
| `wiki.class_table.starting_life` | `class.starting_life` | `wiki-html` ×1 | `class_id`, `max_life` (life at level 1 only) |
| `wiki.run.first_hand` | `run.first_hand` | `wiki-html` ×2 | `class_id`, `hand_size`, `one_per_tree`, `tree_count` |
| `wiki.run.initial_skills` | `run.initial_skills` | `wiki-html` ×2 | `class_id`, `learned_skill_count` |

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

## Semantic fixture schema and validator

Schema ID: `d2rust.semantic-fixture/1`; statuses: `draft`, `proposed`,
`accepted`, `superseded` (only integration accepts gate status). The
documentation JSON Schema lives at
[tools/behavior-reference/schema/semantic-fixture.schema.json](../tools/behavior-reference/schema/semantic-fixture.schema.json);
the validator is authoritative.

Required fixture sections:

- `reference`: exact pinned build/kit provenance.
- `content`: `{schema: "d2rust.content/1", content_hash, record_ids}` bound to
  the normalized manifest; `--content` verifies record hashes, portable content
  hash and record IDs.
- `initial_state`: evidenced starting state (JSON object).
- `seed_streams`: non-empty named streams; each has `name`, `seed`
  (non-negative integer or `null` if unasserted) and `draws_asserted`. A null
  seed cannot assert draws; names are unique.
- `commands`: ordered typed command steps (`seq` contiguous from 0, `tick`
  non-negative and non-decreasing, dotted `type`, object `payload`). Empty for
  the fresh-start state before any player command.
- `expected_outcomes`: non-empty list with typed `id`, `surface`
  (`visible`/`mechanic`), dotted `target`, `op`
  (`equals`/`contains`/`count_equals`), `value`, optional evidence ID refs.
- `evidence`: non-empty list of `{id, path, sha256, bytes?, claim, quote?}`.
  `path` is a portable relative URI. With a reference root the validator checks
  file bytes, SHA-256 and (when present) that the normalized quote appears in
  the page.
- `not_asserted`: non-empty list of `{topic, reason}` boundaries.

The validator rejects legacy JS world-hash/replay fields, media metadata
fields, embedded base64/data URIs, unapproved `bytes` fields, and
machine-specific/absolute paths.

## First committed draft fixture

- Input spec:
  [fixtures/content/barbarian-fresh-start.input.json](../fixtures/content/barbarian-fresh-start.input.json)
- Normalized artifact (generated, ignored):
  `artifacts/content/barbarian-fresh-start.content.json`
- Draft fixture:
  [fixtures/semantic/barbarian-fresh-start.fixture.json](../fixtures/semantic/barbarian-fresh-start.fixture.json)
- Portable content hash of the four normalized records:
  `7ed3e275ac8cdd15383e164211f5dd1d421e191df8790ad06f01bac4d1a0b4ee`
- Local stock probe input (report-only; expected `build_match=false`):
  [fixtures/content/local-stock-probe.input.json](../fixtures/content/local-stock-probe.input.json)

## Negative coverage in unit tests

`node --test tools/content-import/test tools/behavior-reference/test` covers:

- Canonical JSON ordering/hash determinism and non-JSON rejection.
- Source hash and byte-size changes; output-not-written on failure.
- Malformed input specs (JSON, schema, mode, fields, duplicate/missing refs).
- Record ID/type/extractor mismatch and malformed extractor output.
- Provenance pin mismatch, missing build stamp, build mismatch and
  `--require-build-match` refusal.
- Stock-table report `build_match=false`, `itemstats.json` rejection and
  refusal to derive records from stock tables.
- Asset-policy rejection: media extensions/directories, absolute/machine
  paths, base64/data URIs, embedded `bytes`, binary signatures and legacy world
  hash fields.
- Output path boundary (must be explicit `.json` under `artifacts/`).
- Malformed fixtures: schema/status/reference/content, seed streams, command
  ordering/types, visible/mechanic outcomes, evidence path/hash/bytes/quote,
  not-asserted rules, media/legacy fields and tampered content manifests.
- Actual normalization and validation success runs, including a synthetic
  self-contained reference root and an optional real-reference integration test
  when `D2S_REFERENCE_ROOT` is set.

## Residual limitations and next steps

- Gate 0 only: there is no simulator, content crate or accepted gate status
  yet. The fixture is `draft` and awaits integration/independent review.
- Only the three pinned wiki pages and the Barbarian fresh-start facts are
  extracted. Other classes, skills, items, monsters, acts and modes need their
  own evidenced extractors/fixtures in later gates.
- Extractors intentionally fail on wiki layout/rule-sentence changes rather
  than guessing.
- Local stock tables are inspected only for their build stamp; they are not
  imported and do not override the pinned semantic sources.
- No visual/audio/model/media metadata or bytes are imported, and no legacy
  JavaScript world hashes or replay compatibility are claimed.
