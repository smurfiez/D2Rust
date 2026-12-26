# Semantic fixtures and content inputs

Fixtures carry inputs and expected player-visible/mechanic outcomes for a
specific reference or D2Rust version. They are not legacy JS replay files and
do not compare JavaScript checksum bytes. Schema, tools and repeatable commands
are documented in [docs/CONTENT-IMPORT.md](../docs/CONTENT-IMPORT.md).

## Committed Gate 0 draft

- [semantic/barbarian-fresh-start.fixture.json](semantic/barbarian-fresh-start.fixture.json)
  — draft `d2rust.semantic-fixture/1` fixture asserting only wiki-evidenced
  Barbarian fresh-start facts (30/20/25/10 attributes, max life 110, first hand
  of 3 cards one per tree, no learned skills initially). Its class-scoped
  records carry `class_id: barbarian`; `run.first_hand` and
  `run.initial_skills` are class-generic (no `class_id`). Mana, starter weapon
  id, exact offered cards/RNG, per-class run records and Diablo II
  `itemstats.json` skill metadata are explicitly not asserted.
- [content/barbarian-fresh-start.input.json](content/barbarian-fresh-start.input.json)
  — normalization input selecting the three pinned semantic wiki pages
  (game build `20261224.1`, commit `b9cdbd537`; desktop app release
  `2026.1224.1`) and the four typed records (generic run records take no args).
- [content/local-stock-probe.input.json](content/local-stock-probe.input.json)
  — read-only build-stamp probe for local stock tables. The stale
  `2026.1217.1` app release maps to game build `20261217.1` and reports
  `build_match: false`; a current `2026.1224.1` stamp maps to `20261224.1` and
  reports `build_match: true`. Stock numbers are never imported as current
  content.

Generated normalized manifests are written only to ignored
`artifacts/content/` and are not committed; the four-record content hash is
`e406c6ca4d02184802e4895c6439dbace1af39886cbf88e66fbadf9e260ce8d6`. Validate
with:

```bash
D2S_REFERENCE_ROOT=/Users/smurf/games \
node tools/content-import/normalize-content.mjs \
  --input fixtures/content/barbarian-fresh-start.input.json \
  --out artifacts/content/barbarian-fresh-start.content.json

D2S_REFERENCE_ROOT=/Users/smurf/games \
node tools/behavior-reference/validate-fixtures.mjs \
  --fixture fixtures/semantic/barbarian-fresh-start.fixture.json \
  --content artifacts/content/barbarian-fresh-start.content.json
```
