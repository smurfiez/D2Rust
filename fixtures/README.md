# Semantic fixtures and content inputs

Fixtures carry inputs and expected player-visible/mechanic outcomes for a
specific reference or D2Rust version. They are not legacy JS replay files and
do not compare JavaScript checksum bytes. Schema, tools and repeatable commands
are documented in [docs/CONTENT-IMPORT.md](../docs/CONTENT-IMPORT.md) and
[tools/behavior-reference/README.md](../tools/behavior-reference/README.md).

Fixtures never prove simulation behavior by themselves. They are `draft`
typed expectations for the future `d2s-sim`/`d2s-client-api`/Bevy owners; no
sim/content implementation or gate acceptance is claimed here.

## Committed fixtures

- [semantic/barbarian-fresh-start.fixture.json](semantic/barbarian-fresh-start.fixture.json)
  — draft `d2rust.semantic-fixture/1` fixture asserting only wiki-evidenced
  Barbarian fresh-start facts (30/20/25/10 attributes, max life 110, first hand
  of 3 cards one per tree, no learned skills initially). Its class-scoped
  records carry `class_id: barbarian`; `run.first_hand` and
  `run.initial_skills` are class-generic (no `class_id`). Positive
  `contains` (`run.first_hand` object subset) and `count_equals`
  (`player.learned_skills` count 0) outcomes reuse the same proven facts
  without fabricating RNG. Mana, starter weapon id, exact offered cards/RNG,
  per-class run records and Diablo II `itemstats.json` skill metadata are
  explicitly not asserted.
- [semantic/sorceress-timing-boundaries.fixture.json](semantic/sorceress-timing-boundaries.fixture.json)
  — draft Gate 1 Sorceress opening + fixed-tick timing fixture. Initial state
  asserts the wiki-evidenced Sorceress attributes `10/25/10/35`, max life `80`,
  no learned skill and the evidenced opening triple `Fire Bolt`, `Charged
  Bolt`, `Ice Bolt` (level-1 damaging skill of the Fire/Lightning/Cold trees,
  one per tree). Timing outcomes assert the pinned 30 Hz tick rule (30 direct
  ticks = 1 second, not 60 Hz), source-pack step order (first hand offered at
  the end of step 1; the `select.card` command targeted at tick 2 is applied
  before step 2 and observed at post-step boundary 2), pause/`levelUp`
  `NoAdvance` states that do not advance elapsed ticks or RNG draws, and
  positive `contains`/`count_equals` operators. All tick/seq/count values are
  exact safe integers.
- [content/barbarian-fresh-start.input.json](content/barbarian-fresh-start.input.json)
  — normalization input selecting the three pinned semantic wiki pages
  (game build `20261224.1`, commit `b9cdbd537`; desktop app release
  `2026.1224.1`) and the four typed records (generic run records take no args).
- [content/sorceress-fresh-start.input.json](content/sorceress-fresh-start.input.json)
  — normalization input for the Sorceress base attributes/starting life plus
  the same class-generic first-hand/initial-skill records; it produces the
  manifest content hash bound by the Sorceress fixture.
- [content/local-stock-probe.input.json](content/local-stock-probe.input.json)
  — read-only build-stamp probe for local stock tables, never required by the
  semantic fixture commands below. The stale `2026.1217.1` app release maps to
  game build `20261217.1` and reports `build_match: false`; a current
  `2026.1224.1` stamp maps to `20261224.1` and reports `build_match: true`.
  Stock numbers are never imported as current content.

Generated normalized manifests are written only to ignored
`artifacts/content/` and are not committed. Hashes:

- Barbarian manifest content hash (4 records):
  `e406c6ca4d02184802e4895c6439dbace1af39886cbf88e66fbadf9e260ce8d6`
- Sorceress manifest content hash (4 records):
  `30d3416968f34e0befb565146c8762aa918f0bbe81f4bc64c71cfd774fe73893`

## Exact normalization and verification commands

Run from the repository root. The default local stock tables are stale and are
not read, required or copied by any fixture command; no media bytes are
committed.

```bash
# 1. Real normalization from the read-only reference root.
D2S_REFERENCE_ROOT=/Users/smurf/games \
node tools/content-import/normalize-content.mjs \
  --input fixtures/content/barbarian-fresh-start.input.json \
  --out artifacts/content/barbarian-fresh-start.content.json

D2S_REFERENCE_ROOT=/Users/smurf/games \
node tools/content-import/normalize-content.mjs \
  --input fixtures/content/sorceress-fresh-start.input.json \
  --out artifacts/content/sorceress-fresh-start.content.json

# 2. Full reference verification: evidence files/hashes/bytes/quotes + strict
#    content manifest structure + source bytes/hashes against the reference
#    root + content hash + record hashes.
D2S_REFERENCE_ROOT=/Users/smurf/games \
node tools/behavior-reference/validate-fixtures.mjs \
  --fixture fixtures/semantic/barbarian-fresh-start.fixture.json \
  --content artifacts/content/barbarian-fresh-start.content.json

D2S_REFERENCE_ROOT=/Users/smurf/games \
node tools/behavior-reference/validate-fixtures.mjs \
  --fixture fixtures/semantic/sorceress-timing-boundaries.fixture.json \
  --content artifacts/content/sorceress-fresh-start.content.json

# 3. Explicitly UNVERIFIED modes (never reported as full):
#    schema-only: format checks only; evidence and content hash unverified.
node tools/behavior-reference/validate-fixtures.mjs \
  --fixture fixtures/semantic/sorceress-timing-boundaries.fixture.json \
  --schema-only
#    schema-only+content-hash: format + manifest self-hash only; no reference reads.
node tools/behavior-reference/validate-fixtures.mjs \
  --fixture fixtures/semantic/sorceress-timing-boundaries.fixture.json \
  --content artifacts/content/sorceress-fresh-start.content.json \
  --schema-only
#    unverified-content: evidence verified, content manifest intentionally skipped.
node tools/behavior-reference/validate-fixtures.mjs \
  --fixture fixtures/semantic/sorceress-timing-boundaries.fixture.json \
  --reference-root /Users/smurf/games --allow-unverified-content

# 4. Unit + regression tests. With D2S_REFERENCE_ROOT set, the committed
#    fixture integration tests also normalize and fully verify both fixtures;
#    without it those machine-reference tests skip explicitly.
D2S_REFERENCE_ROOT=/Users/smurf/games \
node --test tools/behavior-reference/test tools/content-import/test

# 5. Repository asset policy and its tests from repo root.
node --test tools/asset-check/check-assets.test.mjs
node tools/asset-check/check-assets.mjs
```

## Timing provenance and operator semantics

The timing constants (`TICK = 1/30`, `MAX_FRAME = 1/5`) come from the pinned
source pack `/src/game/config.ts` recorded in `docs/DETERMINISM.md` and
`docs/INTERFACES.md`. That `.ts` module lives inside the replay-kit archive
whose extension is excluded by the evidence path policy, so the fixture binds
the rule to the exact pinned build/kit and documents it here instead of adding
a fake evidence entry or weakening evidence validation. Wiki evidence entries
cover the Sorceress attributes/life, first-card rule, opening skill pages,
level-up pause/clock-still sentences and the Esc-menu pause sentence.

Outcome operators (existing schema, no new format invented):

- `equals`: any stat/visible JSON value (non-integer stats remain allowed).
- `contains`: positive membership expectation for a collection/string target;
  the value must be a non-null, non-empty scalar or object/array member
  expectation (rejects `null`, empty string/array/object, non-finite numbers).
  For an array target it means the element is present (e.g. a card name); for
  an object target it means the listed key/value subset is present; for a
  string target it means substring containment.
- `count_equals`: exact non-negative safe-integer count (rejects fractional,
  negative, non-number and unsafe values).

The `expected_outcomes` array order is the fixture's canonical observation
ordering. Outcome surfaces are interleaved in fixture order; there is no global
grouping of all `visible` outcomes before all `mechanic` outcomes (for example,
the Sorceress fixture lists `sorceress.attributes.visible` followed by
`sorceress.max_life.mechanic` and other typed mechanic/visible entries before
timeline boundaries in tick order: `tick_1` offer, `tick_2` command, `tick_30`
second boundary, paused/levelUp no-advance). Future `d2s-sim` owners should map
dotted `target` paths to authoritative read-only projections and
`surface: "visible"` expectations to `d2s-client-api` projections; Bevy tests
consume `d2s-client-api`/classic-assets only and never inspect mutable `Game`
state directly.

## Remaining fixtures needed

- Host fixed-accumulator/catch-up equivalence (`MAX_FRAME` stalls, jitter,
  pause/carry reset) and timer/cooldown phase/overshoot ordering.
- Concrete seeded RNG vectors and named-stream draw counts (once implemented
  from evidenced mulberry32 rules; no seeds are fabricated here).
- Named draw/stream isolation (`item.ids`, special-purpose and cosmetic
  isolation), keyframe/delta recovery, save/resume/version mismatch and
  Act I/Sorceress 0:00–2:00 gameplay checkpoints.
- Further classes, monsters, items, damage/resistance and UI command fixtures
  for later gates; nothing outside scope is claimed by these drafts.
