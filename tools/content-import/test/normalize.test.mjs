import test from 'node:test';
import assert from 'node:assert/strict';
import { existsSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { normalizeContent } from '../lib/normalize.mjs';
import { canonicalize } from '../lib/canonical-json.mjs';
import { computeContentHash, recordHash } from '../lib/content-hash.mjs';
import {
  REFERENCE_APP_RELEASE,
  REFERENCE_PIN,
  appReleaseToGameBuild,
  gameBuildToAppRelease,
} from '../lib/pin.mjs';
import { sha256Hex } from '../lib/hash.mjs';
import {
  canonicalSources,
  cleanupDir,
  defaultRecordSpecs,
  makeArtifactsOutPath,
  makeInputSpec,
  sourceSpec,
  stockProbeSource,
  tempDir,
  writeJson,
  writeSyntheticReference,
} from './helpers.mjs';

async function setup(t, options = {}) {
  const refRoot = tempDir('d2rust-ref-');
  const inputDir = tempDir('d2rust-input-');
  const out = makeArtifactsOutPath('content.json');
  const sources = writeSyntheticReference(refRoot, options.pages);
  const inputPath = join(inputDir, 'input.json');
  const cleanup = () => {
    cleanupDir(refRoot);
    cleanupDir(inputDir);
    out.cleanup();
  };
  t.after(cleanup);
  return { refRoot, inputDir, inputPath, out, sources, cleanup };
}

async function stockSetup(t, appValue) {
  const stockRoot = tempDir('d2rust-stock-');
  const inputDir = tempDir('d2rust-input-');
  const out = makeArtifactsOutPath('sources.json');
  t.after(() => {
    cleanupDir(stockRoot);
    cleanupDir(inputDir);
    out.cleanup();
  });
  const stamp = { app: appValue, installDir: '/Users/example/private/install', at: '2026-12-17T00:00:00Z' };
  const stampPath = join(stockRoot, 'desktop-stamp.json');
  writeFileSync(stampPath, JSON.stringify(stamp), 'utf8');
  const stampBuffer = Buffer.from(JSON.stringify(stamp), 'utf8');
  const inputPath = join(inputDir, 'probe.json');
  writeJson(inputPath, makeInputSpec(
    [stockProbeSource(stampPath, sha256Hex(stampBuffer), stampBuffer.length)],
    { mode: 'source-report', records: [], requireBuildMatch: false },
  ));
  return { stockRoot, inputDir, out, inputPath, stamp };
}

test('normalizes the four Gate 0 barbarian records from verified build-pinned wiki sources', async (t) => {
  const { refRoot, inputPath, out, sources } = await setup(t);
  writeJson(inputPath, makeInputSpec(canonicalSources(sources)));
  const { manifest, outPath } = await normalizeContent({
    inputPath,
    outPath: out.outPath,
    referenceRoot: refRoot,
  });

  assert.equal(outPath, out.outPath);
  assert.equal(manifest.schema, 'd2rust.content/1');
  assert.deepEqual(manifest.reference, REFERENCE_PIN);
  assert.deepEqual(manifest.sources.map((s) => s.id), ['wiki.a-run', 'wiki.attributes', 'wiki.skill-systems']);
  for (const source of manifest.sources) {
    assert.equal(source.kind, 'wiki-html');
    assert.equal(source.build_match, true);
    assert.deepEqual(source.build, {
      namespace: 'game_build',
      version: REFERENCE_PIN.build,
      game_build: REFERENCE_PIN.build,
      commit: REFERENCE_PIN.commit,
      match: true,
    });
    assert.equal(source.uri.startsWith('d2-survivors-web/'), true);
    assert.equal(source.uri.includes(refRoot), false);
    assert.equal(source.uri.includes('/Users/'), false);
  }

  const byId = new Map(manifest.records.map((record) => [record.id, record]));
  assert.deepEqual([...byId.keys()].sort(), [
    'barbarian.base_attributes',
    'barbarian.starting_life',
    'run.first_hand',
    'run.initial_skills',
  ]);
  assert.deepEqual(byId.get('barbarian.base_attributes').data, {
    class_id: 'barbarian',
    strength: 30,
    dexterity: 20,
    vitality: 25,
    energy: 10,
  });
  assert.deepEqual(byId.get('barbarian.starting_life').data, {
    class_id: 'barbarian',
    max_life: 110,
  });
  // Generic run records: no class_id pretending per-class evidence.
  assert.deepEqual(byId.get('run.first_hand').data, {
    hand_size: 3,
    one_per_tree: true,
    tree_count: 3,
  });
  assert.deepEqual(byId.get('run.initial_skills').data, {
    learned_skill_count: 0,
  });
  for (const recordId of ['run.first_hand', 'run.initial_skills']) {
    assert.equal(Object.hasOwn(byId.get(recordId).data, 'class_id'), false);
  }
  for (const record of manifest.records) {
    assert.equal(record.record_hash, recordHash(record));
    assert.match(record.record_hash, /^[0-9a-f]{64}$/);
  }
  assert.equal(manifest.content_hash, computeContentHash(manifest));

  const written = readFileSync(outPath, 'utf8');
  assert.equal(written, `${canonicalize(manifest)}\n`);
  assert.equal(written.includes(refRoot), false);
  assert.equal(/"generated_at"|"timestamp"/.test(written), false);
});

test('canonical output is deterministic across reference roots, input ordering, and reruns', async (t) => {
  const a = await setup(t);
  const b = await setup(t);
  writeJson(a.inputPath, makeInputSpec(canonicalSources(a.sources)));
  const reorderedSpec = makeInputSpec(
    [sourceSpec('wiki.attributes', a.sources.attributes),
      sourceSpec('wiki.a-run', a.sources.aRun),
      sourceSpec('wiki.skill-systems', a.sources.skillSystems)],
    { records: [...defaultRecordSpecs()].reverse() },
  );
  const bInput = join(b.inputDir, 'input.json');
  writeJson(bInput, reorderedSpec);

  const first = await normalizeContent({ inputPath: a.inputPath, outPath: a.out.outPath, referenceRoot: a.refRoot });
  const again = await normalizeContent({ inputPath: a.inputPath, outPath: join(a.out.dir, 'again.json'), referenceRoot: a.refRoot });
  const otherRoot = await normalizeContent({ inputPath: bInput, outPath: b.out.outPath, referenceRoot: b.refRoot });

  assert.equal(first.manifest.content_hash, again.manifest.content_hash);
  assert.equal(first.manifest.content_hash, otherRoot.manifest.content_hash);
  assert.equal(readFileSync(first.outPath, 'utf8'), readFileSync(again.outPath, 'utf8'));
  assert.equal(readFileSync(first.outPath, 'utf8'), readFileSync(otherRoot.outPath, 'utf8'));
});

test('reordering input records, sources and source_refs keeps canonical records and hashes stable', async (t) => {
  const { refRoot, inputDir, out, sources } = await setup(t);
  const specA = makeInputSpec(canonicalSources(sources));
  const reorderedRecords = [...defaultRecordSpecs()].reverse().map((record) => ({ ...record }));
  // Reverse source_refs order inside both generic records as well.
  for (const record of reorderedRecords) {
    if (record.id === 'run.first_hand' || record.id === 'run.initial_skills') {
      record.sources = [...record.sources].reverse();
    }
  }
  const specB = makeInputSpec(
    [sourceSpec('wiki.skill-systems', sources.skillSystems),
      sourceSpec('wiki.attributes', sources.attributes),
      sourceSpec('wiki.a-run', sources.aRun)],
    { records: reorderedRecords },
  );
  const inputA = join(inputDir, 'a.json');
  const inputB = join(inputDir, 'b.json');
  writeJson(inputA, specA);
  writeJson(inputB, specB);
  const resultA = await normalizeContent({ inputPath: inputA, outPath: join(out.dir, 'a.json'), referenceRoot: refRoot });
  const resultB = await normalizeContent({ inputPath: inputB, outPath: out.outPath, referenceRoot: refRoot });
  assert.equal(resultA.manifest.content_hash, resultB.manifest.content_hash);
  assert.deepEqual(resultA.manifest.records, resultB.manifest.records);
  assert.deepEqual(resultA.manifest.sources, resultB.manifest.sources);
  assert.deepEqual(
    resultA.manifest.records.map((record) => record.record_hash),
    resultB.manifest.records.map((record) => record.record_hash),
  );
});

test('run.first_hand and run.initial_skills are class-generic records that reject class_id args', async (t) => {
  const { refRoot, inputPath, out, sources } = await setup(t);
  const records = defaultRecordSpecs();
  const generic = records.filter((record) => record.id === 'run.first_hand' || record.id === 'run.initial_skills');
  for (const record of generic) {
    record.args = { class_id: 'barbarian' };
  }
  writeJson(inputPath, makeInputSpec(canonicalSources(sources), {
    records: generic,
  }));
  await assert.rejects(
    normalizeContent({ inputPath, outPath: out.outPath, referenceRoot: refRoot }),
    (error) => {
      assert.equal(error.code, 'EXTRACTOR_ARGS_INVALID');
      assert.match(error.message, /class-generic extractor takes no args/);
      return true;
    },
  );
  assert.equal(existsSync(out.outPath), false);
});

test('app release and game build namespaces map explicitly and stay pinned', () => {
  assert.equal(gameBuildToAppRelease('20261224.1'), '2026.1224.1');
  assert.equal(appReleaseToGameBuild('2026.1224.1'), '20261224.1');
  assert.equal(gameBuildToAppRelease(REFERENCE_PIN.build), REFERENCE_APP_RELEASE);
  assert.equal(appReleaseToGameBuild(REFERENCE_APP_RELEASE), REFERENCE_PIN.build);
  assert.equal(gameBuildToAppRelease('20261224.1x'), null);
  assert.equal(appReleaseToGameBuild('20261224.1'), null);
});

test('local stock tables report build_match=false for the stale 2026.1217.1 app release and never import', async (t) => {
  const { stockRoot, out, inputPath } = await stockSetup(t, '2026.1217.1');
  const { manifest } = await normalizeContent({
    inputPath,
    outPath: out.outPath,
    stockRoot,
  });
  assert.equal(manifest.schema, 'd2rust.source-report/1');
  assert.equal(manifest.reference_app_release, '2026.1224.1');
  assert.equal(manifest.any_build_mismatch, true);
  assert.equal(manifest.sources.length, 1);
  assert.equal(manifest.sources[0].kind, 'stock-table');
  assert.equal(manifest.sources[0].uri, 'desktop-stamp.json');
  assert.equal(manifest.sources[0].build_match, false);
  // App release namespace is mapped to a game build, never compared raw.
  assert.deepEqual(manifest.sources[0].build, {
    namespace: 'app_release',
    version: '2026.1217.1',
    game_build: '20261217.1',
    commit: null,
    match: false,
  });
  const written = readFileSync(out.outPath, 'utf8');
  assert.equal(written.includes('/Users/example'), false);
  assert.equal(written.includes('installDir'), false);
  assert.equal(written.includes('2026-12-17'), false);

  // A second probe that explicitly requires build-identical input must fail clearly and write nothing.
  const requiredOut = join(out.dir, 'required.json');
  await assert.rejects(
    normalizeContent({
      inputPath,
      outPath: requiredOut,
      stockRoot,
      requireBuildMatch: true,
    }),
    (error) => {
      assert.equal(error.code, 'BUILD_MISMATCH');
      assert.match(error.message, /build-identical input required/);
      assert.match(error.message, /game build 20261224\.1 \/ app release 2026\.1224\.1/);
      assert.match(error.message, /app release 2026\.1217\.1 \(maps to game build 20261217\.1\)/);
      return true;
    },
  );
  assert.equal(existsSync(requiredOut), false);
});

test('local stock tables report build_match=true for the current 2026.1224.1 app release', async (t) => {
  const { stockRoot, out, inputPath } = await stockSetup(t, '2026.1224.1');
  const { manifest } = await normalizeContent({
    inputPath,
    outPath: out.outPath,
    stockRoot,
    requireBuildMatch: true,
  });
  assert.equal(manifest.schema, 'd2rust.source-report/1');
  assert.equal(manifest.any_build_mismatch, false);
  assert.equal(manifest.sources[0].build_match, true);
  assert.deepEqual(manifest.sources[0].build, {
    namespace: 'app_release',
    version: '2026.1224.1',
    game_build: '20261224.1',
    commit: null,
    match: true,
  });
});

test('stock stamps in the wrong release namespace or another patch release stay rejected', async (t) => {
  const wrongNamespace = await stockSetup(t, '20261224.1');
  await assert.rejects(
    normalizeContent({
      inputPath: wrongNamespace.inputPath,
      outPath: wrongNamespace.out.outPath,
      stockRoot: wrongNamespace.stockRoot,
    }),
    (error) => {
      assert.equal(error.code, 'STAMP_INVALID');
      assert.match(error.message, /not a recognisable app release/);
      return true;
    },
  );
  assert.equal(existsSync(wrongNamespace.out.outPath), false);

  const otherPatch = await stockSetup(t, '2026.1224.2');
  const { manifest } = await normalizeContent({
    inputPath: otherPatch.inputPath,
    outPath: otherPatch.out.outPath,
    stockRoot: otherPatch.stockRoot,
  });
  assert.equal(manifest.any_build_mismatch, true);
  assert.equal(manifest.sources[0].build_match, false);
  assert.equal(manifest.sources[0].build.game_build, '20261224.2');
});

test('wiki sources with a different embedded build pin report build_match=false', async (t) => {
  const { refRoot, inputDir, out, sources } = await setup(t, {
    pages: syntheticPagesFor('20261217.1', 'deadbee'),
  });
  const inputPath = join(inputDir, 'report.json');
  writeJson(inputPath, makeInputSpec(canonicalSources(sources), {
    mode: 'source-report',
    records: [],
    requireBuildMatch: false,
  }));
  const { manifest } = await normalizeContent({ inputPath, outPath: out.outPath, referenceRoot: refRoot });
  assert.equal(manifest.schema, 'd2rust.source-report/1');
  assert.equal(manifest.reference_app_release, '2026.1224.1');
  assert.equal(manifest.any_build_mismatch, true);
  for (const source of manifest.sources) {
    assert.equal(source.build_match, false);
    assert.deepEqual(source.build, {
      namespace: 'game_build',
      version: '20261217.1',
      game_build: '20261217.1',
      commit: 'deadbee',
      match: false,
    });
  }
});

test('normalize mode refuses non-build-matching sources even when require_build_match is false', async (t) => {
  const { refRoot, inputDir, out, sources } = await setup(t, {
    pages: syntheticPagesFor('20261217.1', 'deadbee'),
  });
  const inputPath = join(inputDir, 'mismatch.json');
  writeJson(inputPath, makeInputSpec(
    [sourceSpec('wiki.attributes', sources.attributes)],
    {
      records: [defaultRecordSpecs()[0]],
      requireBuildMatch: false,
    },
  ));
  await assert.rejects(
    normalizeContent({ inputPath, outPath: out.outPath, referenceRoot: refRoot }),
    (error) => {
      assert.equal(error.code, 'BUILD_MISMATCH');
      assert.match(error.message, /non-build-identical/);
      return true;
    },
  );
  assert.equal(existsSync(out.outPath), false);
});

function syntheticPagesFor(build, commit) {
  return {
    'd2-survivors-web/extracted/desktop/dist/web/wiki/attributes/index.html': `
<!doctype html><html><body><article>
<section id="classes"><div><table><thead><tr>
<th><span data-in="en">Class</span></th><th><span data-in="en">Strength</span></th>
<th><span data-in="en">Dexterity</span></th><th><span data-in="en">Vitality</span></th>
<th><span data-in="en">Energy</span></th><th><span data-in="en">AUTO STATS at first</span></th>
</tr></thead><tbody><tr><td><span data-in="en">Barbarian</span></td><td>30</td><td>20</td><td>25</td><td>10</td><td><span data-in="en">Strength</span></td></tr></tbody></table></div>
<div><table><thead><tr><th><span data-in="en">Class</span></th><th><span data-in="en">Life at level 1</span></th></tr></thead>
<tbody><tr><td><span data-in="en">Barbarian</span></td><td>110</td></tr></tbody></table></div>
</section>
<p class="wiki-build quiet"><span data-in="en">From the game’s code as of build</span> ${build} ·${commit}.</p>
</article></body></html>`,
    'd2-survivors-web/extracted/desktop/dist/web/wiki/skill-systems/index.html': `
<!doctype html><html><body><article><section id="first-card"><ul><li>
<span data-in="en">A new run starts with no skill, as a Diablo II character starts with no skill point spent. Its first card comes at once: one card for each of your class’s three trees.</span>
</li></ul></section>
<p class="wiki-build quiet"><span data-in="en">From the game’s code as of build</span> ${build} ·${commit}.</p>
</article></body></html>`,
    'd2-survivors-web/extracted/desktop/dist/web/wiki/a-run/index.html': `
<!doctype html><html><body><article><section id="level-ups"><ul><li>
<span data-in="en">A new hero’s first run starts at level 1 with no skill, only Diablo II’s Attack with your class’s starting weapon, which takes no slot. Your first card comes at once: one first skill of each tree.</span>
</li></ul></section>
<p class="wiki-build quiet"><span data-in="en">From the game’s code as of build</span> ${build} ·${commit}.</p>
</article></body></html>`,
  };
}
