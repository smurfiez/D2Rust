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
# From repo root: schema + evidence hash/bytes/quote + content hash binding
D2S_REFERENCE_ROOT=/Users/smurf/games \
node tools/behavior-reference/validate-fixtures.mjs \
  --fixture fixtures/semantic/barbarian-fresh-start.fixture.json \
  --content artifacts/content/barbarian-fresh-start.content.json

# Format-only validation without reference files:
node tools/behavior-reference/validate-fixtures.mjs \
  --fixture fixtures/semantic/barbarian-fresh-start.fixture.json --schema-only

node --test tools/behavior-reference/test
```

The fixture covers reference build/content provenance, initial state, named
seed streams, ordered typed command steps, expected visible/mechanic outcomes,
evidence path+hash+claim (with optional quote) and explicit `not_asserted`
boundaries. It rejects legacy JS world hashes, media metadata, embedded bytes
and machine-specific paths, and never compares legacy replay verdicts.
