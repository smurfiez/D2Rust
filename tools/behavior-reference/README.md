# Behavior reference

Reference tooling captures current-game semantic behavior for typed Rust tests.
It is not a legacy replay migration framework. Fixtures compare explicit game
rules and outcomes rather than JavaScript world hashes or legacy verdict bytes.

## Gate 1 semantic fixture schema/validator scaffolding

- Validator CLI: [validate-fixtures.mjs](validate-fixtures.mjs)
- Library: [lib/validate-fixture.mjs](lib/validate-fixture.mjs)
- Documentation JSON Schema: [schema/semantic-fixture.schema.json](schema/semantic-fixture.schema.json)
- Fixture schema ID: `d2rust.semantic-fixture/1`
- Committed fixtures: [fixtures/semantic/](../../fixtures/semantic/)
- Contract and commands: [docs/CONTENT-IMPORT.md](../../docs/CONTENT-IMPORT.md)
- Tests: [test/](test/)

Fixtures are typed, evidenced expectations for future real Rust
implementations; they do not themselves prove simulation behavior, platform
acceptance or replay compatibility. They are `draft` until integration
accepts a gate status.

### Operators, enums and value semantics

The validator is authoritative and exports its typed enums/keys; the
documentation JSON Schema and the docs are kept in parity by tests:

- Statuses: `draft`, `proposed`, `accepted`, `superseded`.
- Surfaces: `visible`, `mechanic`.
- Operators: `equals`, `contains`, `count_equals`.
- Verification modes: `full`, `unverified-content`, `schema-only`,
  `schema-only+content-hash`.

Operator value semantics:

- `equals`: any stat/visible JSON value; non-integer stats stay allowed.
- `contains`: positive membership — the value must be a non-null, non-empty
  scalar or object/array member expectation; `null`, empty string/array/object
  and non-finite numbers fail with `OUTCOME_CONTAINS_VALUE_INVALID`. Array
  targets check element presence, object targets check key/value subset
  presence, string targets check substring presence.
- `count_equals`: exact non-negative safe integer (`Number.MAX_SAFE_INTEGER`
  accepted; unsafe aliases fail `INTEGER_UNSAFE`; fractional/negative/wrong
  type fail `OUTCOME_COUNT_INVALID`).

Positive tests cover both operators on synthetic fixtures and on the actual
committed Barbarian/Sorceress fixtures; negative tests cover the value-shape
semantics, not merely enum labels. Schema parity tests assert enum, key
allow-list and operator-constraint parity between the authoritative validator,
`semantic-fixture.schema.json` and the documentation.

### Verification modes

Verification modes are explicit in every result and CLI line (`full`,
`schema-only`, `schema-only+content-hash`, `unverified-content`):

- `full` — reference root **and** `--content` manifest: evidence
  files/hashes/bytes/quotes, strict manifest structure/allowed keys/URI policy,
  manifest source bytes/hashes against the reference root, content hash and
  record hashes are all verified.
- `schema-only` — format checks only; evidence and content hash are
  **unverified**.
- `schema-only+content-hash` — format checks + manifest self-consistency only;
  reference evidence/sources are not verified.
- `unverified-content` — evidence verified, content manifest deliberately
  skipped via explicit `--allow-unverified-content`.

Omitting `--content` without `--allow-unverified-content` fails
`CONTENT_MANIFEST_REQUIRED`. `--schema-only` and `--allow-unverified-content`
are mutually exclusive. The validator never prints a verified claim for
something it did not verify.

### Commands

```bash
# From repo root: real normalization then full reference verification.
D2S_REFERENCE_ROOT=/Users/smurf/games \
node tools/content-import/normalize-content.mjs \
  --input fixtures/content/barbarian-fresh-start.input.json \
  --out artifacts/content/barbarian-fresh-start.content.json

D2S_REFERENCE_ROOT=/Users/smurf/games \
node tools/content-import/normalize-content.mjs \
  --input fixtures/content/sorceress-fresh-start.input.json \
  --out artifacts/content/sorceress-fresh-start.content.json

D2S_REFERENCE_ROOT=/Users/smurf/games \
node tools/behavior-reference/validate-fixtures.mjs \
  --fixture fixtures/semantic/barbarian-fresh-start.fixture.json \
  --content artifacts/content/barbarian-fresh-start.content.json

D2S_REFERENCE_ROOT=/Users/smurf/games \
node tools/behavior-reference/validate-fixtures.mjs \
  --fixture fixtures/semantic/sorceress-timing-boundaries.fixture.json \
  --content artifacts/content/sorceress-fresh-start.content.json

# Explicitly unverified format-only or content-skipped modes:
node tools/behavior-reference/validate-fixtures.mjs \
  --fixture fixtures/semantic/barbarian-fresh-start.fixture.json --schema-only

node tools/behavior-reference/validate-fixtures.mjs \
  --fixture fixtures/semantic/barbarian-fresh-start.fixture.json \
  --reference-root /Users/smurf/games --allow-unverified-content

# Tests (committed real-reference positive tests run when D2S_REFERENCE_ROOT is set):
D2S_REFERENCE_ROOT=/Users/smurf/games \
node --test tools/behavior-reference/test tools/content-import/test
```

No default stale stock-table read is required or performed by these fixture
commands, and no copyrighted media is committed.

## Hierarchy for future sim/Bevy owners

- `d2s-sim` is the authoritative consumer of semantic fixture initial states,
  commands (`target_tick` before the matching step, post-step observation),
  named streams and typed `mechanic` outcomes. Implement real behavior from
  current evidence; if behavior is unimplemented, fail explicitly rather than
  guessing.
- `d2s-client-api` owns read-only projections and maps fixture `visible`
  outcomes onto UI/presentation snapshots. It never mutates simulation state.
- `d2s-bevy` consumes `d2s-client-api` projections and classic asset adapters
  only. It must not inspect mutable authoritative state or use fixtures as a
  JS-runtime emulation path.
- Fixtures cover current-game semantic behavior, not legacy JS replay worlds,
  hashes or verdict bytes. Remaining fixture needs are listed in
  [fixtures/README.md](../../fixtures/README.md).
