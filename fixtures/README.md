# Semantic fixtures and content inputs

Fixtures carry inputs and expected player-visible/mechanic outcomes for a
specific reference or D2Rust version. They are not legacy JS replay files and
do not compare JavaScript checksum bytes. Schema, tools and repeatable commands
are documented in [docs/CONTENT-IMPORT.md](../docs/CONTENT-IMPORT.md).

## Committed Gate 0 draft

- [semantic/barbarian-fresh-start.fixture.json](semantic/barbarian-fresh-start.fixture.json)
  — draft `d2rust.semantic-fixture/1` fixture asserting only wiki-evidenced
  Barbarian fresh-start facts (30/20/25/10 attributes, max life 110, first hand
  of 3 cards one per tree, no learned skills initially). Mana, starter weapon
  id, exact offered cards/RNG and Diablo II `itemstats.json` skill metadata are
  explicitly not asserted.
- [content/barbarian-fresh-start.input.json](content/barbarian-fresh-start.input.json)
  — normalization input selecting the three pinned semantic wiki pages
  (build `20261224.1`, commit `b9cdbd537`) and the four typed records.
- [content/local-stock-probe.input.json](content/local-stock-probe.input.json)
  — read-only build-stamp probe for local stock tables. It reports
  `build_match: false` against the `2026.1217.1` local stamp and never imports
  stock numbers as current content.

Generated normalized manifests are written only to ignored
`artifacts/content/` and are not committed. Validate with:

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
