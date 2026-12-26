# Behavior reference

Reference tooling captures current-game semantic behavior for typed Rust tests.
It is not a legacy replay migration framework. Fixtures compare explicit game
rules and outcomes rather than JavaScript world hashes or legacy verdict bytes.

## Gate 0 semantic fixture schema/validator

- Validator CLI: [validate-fixtures.mjs](validate-fixtures.mjs)
- Library: [lib/validate-fixture.mjs](lib/validate-fixture.mjs)
- Documentation JSON Schema: [schema/semantic-fixture.schema.json](schema/semantic-fixture.schema.json)
- Fixture schema ID: `d2rust.semantic-fixture/1`
- Draft fixture: [fixtures/semantic/barbarian-fresh-start.fixture.json](../../fixtures/semantic/barbarian-fresh-start.fixture.json)
- Contract and commands: [docs/CONTENT-IMPORT.md](../../docs/CONTENT-IMPORT.md)
- Tests: [test/](test/)

```bash
# From repo root: full verification (evidence + strict manifest + source files)
D2S_REFERENCE_ROOT=/Users/smurf/games \
node tools/behavior-reference/validate-fixtures.mjs \
  --fixture fixtures/semantic/barbarian-fresh-start.fixture.json \
  --content artifacts/content/barbarian-fresh-start.content.json

# Explicit format-only validation (unverified evidence and content):
node tools/behavior-reference/validate-fixtures.mjs \
  --fixture fixtures/semantic/barbarian-fresh-start.fixture.json --schema-only

# Explicit evidence-only validation (content manifest skipped):
node tools/behavior-reference/validate-fixtures.mjs \
  --fixture fixtures/semantic/barbarian-fresh-start.fixture.json \
  --reference-root /Users/smurf/games --allow-unverified-content

node --test tools/behavior-reference/test
```

Verification modes are explicit in every result and CLI line (`full`,
`schema-only`, `schema-only+content-hash`, `unverified-content`). Non-schema
validation requires both a reference root and a real `--content` manifest;
omitting `--content` fails with `CONTENT_MANIFEST_REQUIRED` unless
`--allow-unverified-content` is passed explicitly.

The fixture covers reference build/content provenance, initial state, named
seed streams, ordered typed command steps, expected visible/mechanic outcomes,
evidence path+hash+claim (with optional quote) and explicit `not_asserted`
boundaries. RNG seeds, command `seq`/`tick` and byte counts require exact safe
integers (`Number.MAX_SAFE_INTEGER` accepted; above-safe/fractional/negative
rejected separately); legitimate non-integer stat values remain allowed.
Strict manifest validation rejects unknown keys, unhashed `media`/`raw_bytes`/
`local_path` fields, malformed nulls (as `FixtureValidationError`, never raw
`TypeError`), portable-URI violations and modified source URIs whose bytes or
hashes do not match the reference root. Legacy JS world hashes and media are
never accepted.
