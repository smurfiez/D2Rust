# Content import

Local Node builtin-ESM tools normalize permitted semantic content from
build-pinned references into canonical JSON with source provenance, typed
record IDs, per-record hashes and a portable content hash. No third-party
dependencies, no media/asset bytes, and no legacy JS replay/world-hash
compatibility.

- CLI: [normalize-content.mjs](normalize-content.mjs)
- Library: [lib/](lib/)
- Input specs: [fixtures/content/](../../fixtures/content/)
- Full contract and repeatable commands: [docs/CONTENT-IMPORT.md](../../docs/CONTENT-IMPORT.md)
- Tests: [test/](test/)

```bash
# From repo root (output is only allowed under ignored artifacts/)
D2S_REFERENCE_ROOT=/Users/smurf/games \
node tools/content-import/normalize-content.mjs \
  --input fixtures/content/barbarian-fresh-start.input.json \
  --out artifacts/content/barbarian-fresh-start.content.json

node --test tools/content-import/test
```

Key guarantees:

- Source byte sizes, SHA-256 hashes and embedded wiki build pins are verified
  on every run; mismatches fail explicitly (`SOURCE_HASH_MISMATCH`,
  `SOURCE_SIZE_MISMATCH`, `BUILD_MISMATCH`).
- Sources are `wiki-html` semantic pages or `stock-table` build-stamp probes
  only. Local stock tables stamped `2026.1217.1` report `build_match=false`
  against the `20261224.1` pin and are never imported as current content;
  `--require-build-match` fails clearly and writes nothing.
- `itemstats.json`/Diablo II metadata is rejected as a stock source and is not
  used for Survivors skill rules.
- Manifests contain relative source URIs only, no machine paths/timestamps, and
  `content_hash` excludes source paths while covering the reference pin,
  source content hashes/build flags and canonical typed records.
- Media paths/bytes, embedded base64/data URIs, unapproved `bytes` fields,
  legacy world-hash fields and machine-specific paths are rejected.

Generated manifests are written only via explicit `--out` under the gitignored
`artifacts/` directory and are not committed.
