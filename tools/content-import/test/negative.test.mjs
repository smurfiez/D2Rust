import test from 'node:test';
import assert from 'node:assert/strict';
import {
  existsSync, readFileSync, rmdirSync, rmSync, writeFileSync,
} from 'node:fs';
import { join } from 'node:path';
import { normalizeContent } from '../lib/normalize.mjs';
import { sha256Hex } from '../lib/hash.mjs';
import { REFERENCE_PIN } from '../lib/pin.mjs';
import { ARTIFACTS_DIR_REAL, resolveOutputPath } from '../lib/paths.mjs';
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

async function expectCode(promise, code, pattern = null) {
  await assert.rejects(promise, (error) => {
    assert.equal(error.code, code, `expected ${code}, got ${error.code}: ${error.message}`);
    if (pattern) assert.match(error.message, pattern);
    return true;
  });
}

async function setup(t) {
  const refRoot = tempDir('d2rust-ref-');
  const inputDir = tempDir('d2rust-input-');
  const out = makeArtifactsOutPath('negative.json');
  const sources = writeSyntheticReference(refRoot);
  const inputPath = join(inputDir, 'input.json');
  const writeSpec = (spec) => writeJson(inputPath, spec);
  t.after(() => {
    cleanupDir(refRoot);
    cleanupDir(inputDir);
    out.cleanup();
  });
  return { refRoot, inputDir, inputPath, out, sources, writeSpec };
}

async function withoutEnv(name, fn) {
  const previous = process.env[name];
  delete process.env[name];
  try {
    return await fn();
  } finally {
    if (previous !== undefined) process.env[name] = previous;
  }
}

test('source hash and byte-size changes are rejected and write no output', async (t) => {
  const { refRoot, inputPath, out, sources, writeSpec } = await setup(t);
  const spec = makeInputSpec(canonicalSources(sources));
  writeSpec(spec);
  // Mutate the reference file after the input spec recorded its hash/bytes.
  writeFileSync(sources.attributes.filePath, sources.attributes.html.replace('>30<', '>31<'), 'utf8');
  await expectCode(
    normalizeContent({ inputPath, outPath: out.outPath, referenceRoot: refRoot }),
    'SOURCE_HASH_MISMATCH',
    /expected sha256/,
  );
  assert.equal(existsSync(out.outPath), false);

  // Restore the file; mutate the declared byte count.
  writeFileSync(sources.attributes.filePath, sources.attributes.html, 'utf8');
  spec.sources[0].bytes += 1;
  writeSpec(spec);
  await expectCode(
    normalizeContent({ inputPath, outPath: out.outPath, referenceRoot: refRoot }),
    'SOURCE_SIZE_MISMATCH',
    /expected \d+ bytes/,
  );
  assert.equal(existsSync(out.outPath), false);

  // Restore bytes; mutate the declared hash.
  spec.sources[0].bytes -= 1;
  spec.sources[0].sha256 = '0'.repeat(64);
  writeSpec(spec);
  await expectCode(
    normalizeContent({ inputPath, outPath: out.outPath, referenceRoot: refRoot }),
    'SOURCE_HASH_MISMATCH',
  );
  assert.equal(existsSync(out.outPath), false);
});

test('record id/type/extractor/source validation rejects malformed or mis-typed records', async (t) => {
  const { refRoot, inputPath, out, sources, writeSpec } = await setup(t);
  const base = () => makeInputSpec(canonicalSources(sources));

  let spec = base();
  spec.records[0].type = 'run.first_hand';
  writeSpec(spec);
  await expectCode(
    normalizeContent({ inputPath, outPath: out.outPath, referenceRoot: refRoot }),
    'RECORD_TYPE_MISMATCH',
    /does not match extractor/,
  );

  spec = base();
  spec.records[0].id = 'Barbarian Base';
  writeSpec(spec);
  await expectCode(
    normalizeContent({ inputPath, outPath: out.outPath, referenceRoot: refRoot }),
    'RECORD_ID_INVALID',
  );

  spec = base();
  spec.records[0].type = 'Class Base';
  writeSpec(spec);
  await expectCode(
    normalizeContent({ inputPath, outPath: out.outPath, referenceRoot: refRoot }),
    'RECORD_TYPE_INVALID',
  );

  spec = base();
  spec.records[0].extractor = 'wiki.unknown';
  writeSpec(spec);
  await expectCode(
    normalizeContent({ inputPath, outPath: out.outPath, referenceRoot: refRoot }),
    'EXTRACTOR_UNSUPPORTED',
  );

  spec = base();
  spec.records[1].id = spec.records[0].id;
  writeSpec(spec);
  await expectCode(
    normalizeContent({ inputPath, outPath: out.outPath, referenceRoot: refRoot }),
    'RECORD_ID_DUPLICATE',
  );

  spec = base();
  spec.records[0].sources = ['wiki.attributes', 'wiki.a-run'];
  writeSpec(spec);
  await expectCode(
    normalizeContent({ inputPath, outPath: out.outPath, referenceRoot: refRoot }),
    'RECORD_SOURCES_INVALID',
  );

  spec = base();
  spec.records[0].sources = ['wiki.missing'];
  writeSpec(spec);
  await expectCode(
    normalizeContent({ inputPath, outPath: out.outPath, referenceRoot: refRoot }),
    'RECORD_SOURCE_MISSING',
  );

  spec = base();
  spec.records[0].args = { class_id: 'barbarian', extra: 1 };
  writeSpec(spec);
  await expectCode(
    normalizeContent({ inputPath, outPath: out.outPath, referenceRoot: refRoot }),
    'EXTRACTOR_ARGS_INVALID',
  );

  spec = base();
  spec.sources.push(sourceSpec('wiki.attributes', sources.attributes));
  writeSpec(spec);
  await expectCode(
    normalizeContent({ inputPath, outPath: out.outPath, referenceRoot: refRoot }),
    'SOURCE_ID_DUPLICATE',
  );

  spec = base();
  spec.sources.push({
    id: 'wiki.extra',
    kind: 'wiki-html',
    uri: 'd2-survivors-web/extracted/desktop/dist/web/wiki/extra/index.html',
    sha256: sources.attributes.sha256,
    bytes: sources.attributes.bytes,
  });
  writeSpec(spec);
  await expectCode(
    normalizeContent({ inputPath, outPath: out.outPath, referenceRoot: refRoot }),
    'SOURCE_NOT_FOUND',
  );

  spec = base();
  const extraDir = tempDir('d2rust-extra-');
  t.after(() => cleanupDir(extraDir));
  const extraSource = writeSyntheticReference(extraDir);
  spec.sources.push(sourceSpec('wiki.extra', extraSource.aRun));
  writeSpec(spec);
  await expectCode(
    normalizeContent({ inputPath, outPath: out.outPath, referenceRoot: refRoot }),
    'SOURCE_UNUSED',
  );
});

test('malformed input specs fail with explicit codes', async (t) => {
  const { refRoot, inputDir, inputPath, out, sources, writeSpec } = await setup(t);

  await expectCode(
    normalizeContent({ inputPath: join(inputDir, 'missing.json'), outPath: out.outPath, referenceRoot: refRoot }),
    'INPUT_NOT_READABLE',
  );
  writeFileSync(inputPath, '{not json', 'utf8');
  await expectCode(
    normalizeContent({ inputPath, outPath: out.outPath, referenceRoot: refRoot }),
    'INPUT_JSON_INVALID',
  );

  let spec = makeInputSpec(canonicalSources(sources));
  spec.schema = 'd2rust.content-input/999';
  writeSpec(spec);
  await expectCode(
    normalizeContent({ inputPath, outPath: out.outPath, referenceRoot: refRoot }),
    'INPUT_SCHEMA_UNSUPPORTED',
  );

  spec = makeInputSpec(canonicalSources(sources));
  spec.mode = 'export';
  writeSpec(spec);
  await expectCode(
    normalizeContent({ inputPath, outPath: out.outPath, referenceRoot: refRoot }),
    'INPUT_MODE_INVALID',
  );

  spec = makeInputSpec(canonicalSources(sources), { records: [] });
  writeSpec(spec);
  await expectCode(
    normalizeContent({ inputPath, outPath: out.outPath, referenceRoot: refRoot }),
    'RECORDS_REQUIRED',
  );

  spec = makeInputSpec(canonicalSources(sources), { mode: 'source-report' });
  writeSpec(spec);
  await expectCode(
    normalizeContent({ inputPath, outPath: out.outPath, referenceRoot: refRoot }),
    'RECORDS_NOT_ALLOWED',
  );

  spec = makeInputSpec(canonicalSources(sources));
  spec.require_build_match = 'yes';
  writeSpec(spec);
  await expectCode(
    normalizeContent({ inputPath, outPath: out.outPath, referenceRoot: refRoot }),
    'FIELD_INVALID',
  );

  spec = makeInputSpec(canonicalSources(sources));
  spec.extra = true;
  writeSpec(spec);
  await expectCode(
    normalizeContent({ inputPath, outPath: out.outPath, referenceRoot: refRoot }),
    'FIELD_UNKNOWN',
  );

  spec = makeInputSpec(canonicalSources(sources));
  spec.description = '';
  writeSpec(spec);
  await expectCode(
    normalizeContent({ inputPath, outPath: out.outPath, referenceRoot: refRoot }),
    'FIELD_INVALID',
  );

  spec = makeInputSpec(canonicalSources(sources));
  spec.sources[0].kind = 'asset-bundle';
  writeSpec(spec);
  await expectCode(
    normalizeContent({ inputPath, outPath: out.outPath, referenceRoot: refRoot }),
    'SOURCE_KIND_UNSUPPORTED',
  );
});

test('provenance and build-match failures are explicit', async (t) => {
  const { refRoot, inputPath, out, sources, writeSpec } = await setup(t);
  const spec = makeInputSpec(canonicalSources(sources));
  spec.reference = { ...REFERENCE_PIN, build: '20991231.1' };
  writeSpec(spec);
  await expectCode(
    normalizeContent({ inputPath, outPath: out.outPath, referenceRoot: refRoot }),
    'REFERENCE_PIN_MISMATCH',
    /build/,
  );

  const specExtra = makeInputSpec(canonicalSources(sources));
  specExtra.reference = { ...REFERENCE_PIN, extra: 'nope' };
  writeSpec(specExtra);
  await expectCode(
    normalizeContent({ inputPath, outPath: out.outPath, referenceRoot: refRoot }),
    'REFERENCE_PIN_INVALID',
  );

  const refNoRoot = tempDir('d2rust-noroot-');
  t.after(() => cleanupDir(refNoRoot));
  const noFooterUri = 'd2-survivors-web/extracted/desktop/dist/web/wiki/attributes/index.html';
  const noFooterPath = join(refNoRoot, ...noFooterUri.split('/'));
  const { mkdirSync } = await import('node:fs');
  mkdirSync(join(noFooterPath, '..'), { recursive: true });
  const html = sources.attributes.html.replace(/<p class="wiki-build[\s\S]*?<\/p>/, '');
  writeFileSync(noFooterPath, html, 'utf8');
  const htmlBuffer = Buffer.from(html, 'utf8');
  writeJson(inputPath, makeInputSpec([
    {
      id: 'wiki.attributes',
      kind: 'wiki-html',
      uri: noFooterUri,
      sha256: sha256Hex(htmlBuffer),
      bytes: htmlBuffer.length,
    },
  ], { records: [defaultRecordSpecs()[0]] }));
  await expectCode(
    normalizeContent({ inputPath, outPath: out.outPath, referenceRoot: refNoRoot }),
    'BUILD_MISMATCH',
    /unknown version/,
  );

  await withoutEnv('D2S_REFERENCE_ROOT', async () => {
    writeSpec(makeInputSpec(canonicalSources(sources)));
    await expectCode(
      normalizeContent({ inputPath, outPath: out.outPath, referenceRoot: null }),
      'REFERENCE_ROOT_MISSING',
    );
  });
});

test('asset/media/path/embedded-bytes policy rejects unapproved content', async (t) => {
  const { refRoot, inputPath, out, sources, writeSpec } = await setup(t);

  let spec = makeInputSpec(canonicalSources(sources));
  spec.sources[0].uri = 'd2-survivors-web/sprites/barbarian.png';
  writeSpec(spec);
  await expectCode(
    normalizeContent({ inputPath, outPath: out.outPath, referenceRoot: refRoot }),
    'MEDIA_METADATA_REJECTED',
  );

  spec = makeInputSpec(canonicalSources(sources));
  spec.sources[0].uri = 'd2-survivors-web/sprites/attributes.html';
  writeSpec(spec);
  await expectCode(
    normalizeContent({ inputPath, outPath: out.outPath, referenceRoot: refRoot }),
    'MEDIA_PATH_REJECTED',
  );

  spec = makeInputSpec(canonicalSources(sources));
  spec.sources[0].uri = '/Users/example/games/file.html';
  writeSpec(spec);
  await expectCode(
    normalizeContent({ inputPath, outPath: out.outPath, referenceRoot: refRoot }),
    'MACHINE_SPECIFIC_PATH',
  );

  spec = makeInputSpec(canonicalSources(sources));
  spec.sources[0].uri = '../escape.html';
  writeSpec(spec);
  await expectCode(
    normalizeContent({ inputPath, outPath: out.outPath, referenceRoot: refRoot }),
    'PATH_INVALID',
  );

  spec = makeInputSpec(canonicalSources(sources));
  spec.description = 'Loaded from /Users/example/private/content';
  writeSpec(spec);
  await expectCode(
    normalizeContent({ inputPath, outPath: out.outPath, referenceRoot: refRoot }),
    'MACHINE_SPECIFIC_PATH',
  );

  spec = makeInputSpec(canonicalSources(sources));
  spec.description = 'embedded data:image/png;base64,AAAA';
  writeSpec(spec);
  await expectCode(
    normalizeContent({ inputPath, outPath: out.outPath, referenceRoot: refRoot }),
    'EMBEDDED_MEDIA_REJECTED',
  );

  spec = makeInputSpec(canonicalSources(sources));
  spec.description = 'A'.repeat(300);
  writeSpec(spec);
  await expectCode(
    normalizeContent({ inputPath, outPath: out.outPath, referenceRoot: refRoot }),
    'EMBEDDED_BINARY_REJECTED',
  );

  spec = makeInputSpec(canonicalSources(sources));
  spec.description = 'audio/soundtrack.m4a';
  writeSpec(spec);
  await expectCode(
    normalizeContent({ inputPath, outPath: out.outPath, referenceRoot: refRoot }),
    'MEDIA_METADATA_REJECTED',
  );

  spec = makeInputSpec(canonicalSources(sources));
  spec.media = { paths: [] };
  writeSpec(spec);
  await expectCode(
    normalizeContent({ inputPath, outPath: out.outPath, referenceRoot: refRoot }),
    'MEDIA_METADATA_REJECTED',
  );

  spec = makeInputSpec(canonicalSources(sources));
  spec.records[0].args = { class_id: 'barbarian', bytes: 123 };
  writeSpec(spec);
  await expectCode(
    normalizeContent({ inputPath, outPath: out.outPath, referenceRoot: refRoot }),
    'EMBEDDED_BYTES_REJECTED',
  );

  spec = makeInputSpec(canonicalSources(sources));
  spec.sources[0].world_hash = 'deadbeef';
  writeSpec(spec);
  await expectCode(
    normalizeContent({ inputPath, outPath: out.outPath, referenceRoot: refRoot }),
    'LEGACY_WORLD_HASH_FORBIDDEN',
  );

  // Binary bytes hidden behind an allowed .html extension are rejected after hash verification.
  const binRoot = tempDir('d2rust-bin-');
  t.after(() => cleanupDir(binRoot));
  const binRel = 'd2-survivors-web/extracted/desktop/dist/web/wiki/attributes/index.html';
  const binPath = join(binRoot, ...binRel.split('/'));
  const { mkdirSync } = await import('node:fs');
  mkdirSync(join(binPath, '..'), { recursive: true });
  const pngBytes = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x01]);
  writeFileSync(binPath, pngBytes);
  writeSpec(makeInputSpec([
    {
      id: 'wiki.attributes',
      kind: 'wiki-html',
      uri: binRel,
      sha256: sha256Hex(pngBytes),
      bytes: pngBytes.length,
    },
  ], { records: [defaultRecordSpecs()[0]] }));
  await expectCode(
    normalizeContent({ inputPath, outPath: out.outPath, referenceRoot: binRoot }),
    'BINARY_SOURCE_REJECTED',
  );
});

test('stock-table metadata restrictions and missing root fail clearly', async (t) => {
  const { refRoot, inputPath, out, writeSpec } = await setup(t);
  const stockRoot = tempDir('d2rust-stock-');
  t.after(() => cleanupDir(stockRoot));
  const itemstatsPath = join(stockRoot, 'itemstats.json');
  writeFileSync(itemstatsPath, '{"skills":{}}', 'utf8');
  const itemstatsBuf = readFileSync(itemstatsPath);
  let spec = makeInputSpec([
    {
      id: 'stock.local',
      kind: 'stock-table',
      stamp_uri: 'itemstats.json',
      sha256: sha256Hex(itemstatsBuf),
      bytes: itemstatsBuf.length,
    },
  ], { mode: 'source-report', records: [], requireBuildMatch: false });
  writeSpec(spec);
  await expectCode(
    normalizeContent({ inputPath, outPath: out.outPath, stockRoot }),
    'UNAPPROVED_STOCK_METADATA',
    /Diablo II metadata/,
  );

  const stamp = { app: '2026.1217.1' };
  const stampBuf = Buffer.from(JSON.stringify(stamp), 'utf8');
  writeFileSync(join(stockRoot, 'desktop-stamp.json'), stampBuf);
  spec = makeInputSpec([
    stockProbeSource(join(stockRoot, 'desktop-stamp.json'), sha256Hex(stampBuf), stampBuf.length),
  ], {
    records: [{
      id: 'stock.base_attributes',
      type: 'class.base_attributes',
      extractor: 'wiki.class_table.attributes',
      sources: ['stock.local'],
      args: { class_id: 'barbarian' },
    }],
    requireBuildMatch: false,
  });
  // A record cannot be derived from a stock-table source even when mismatch is allowed.
  writeSpec(spec);
  await expectCode(
    normalizeContent({ inputPath, outPath: out.outPath, stockRoot, referenceRoot: refRoot }),
    'SOURCE_NOT_AUTHORITATIVE',
  );

  await withoutEnv('D2S_STOCK_ROOT', async () => {
    writeSpec(makeInputSpec([
      stockProbeSource(join(stockRoot, 'desktop-stamp.json'), sha256Hex(stampBuf), stampBuf.length),
    ], { mode: 'source-report', records: [], requireBuildMatch: false }));
    await expectCode(
      normalizeContent({ inputPath, outPath: out.outPath, stockRoot: null }),
      'STOCK_ROOT_MISSING',
    );
  });
});

test('extractor failures are explicit for unsupported layouts and missing evidence sentences', async (t) => {
  const { refRoot, inputPath, out, writeSpec } = await setup(t);
  const badRoot = tempDir('d2rust-bad-');
  t.after(() => cleanupDir(badRoot));
  const rel = 'd2-survivors-web/extracted/desktop/dist/web/wiki/attributes/index.html';
  const pagePath = join(badRoot, ...rel.split('/'));
  const { mkdirSync } = await import('node:fs');
  mkdirSync(join(pagePath, '..'), { recursive: true });

  const footer = '<p class="wiki-build quiet"><span data-in="en">From the game’s code as of build</span> 20261224.1 ·b9cdbd537.</p>';
  let html = `<!doctype html><html><body><article>${footer}</article></body></html>`;
  writeFileSync(pagePath, html, 'utf8');
  let buf = Buffer.from(html, 'utf8');
  writeSpec(makeInputSpec([
    { id: 'wiki.attributes', kind: 'wiki-html', uri: rel, sha256: sha256Hex(buf), bytes: buf.length },
  ], { records: [defaultRecordSpecs()[0]] }));
  await expectCode(
    normalizeContent({ inputPath, outPath: out.outPath, referenceRoot: badRoot }),
    'WIKI_SECTION_NOT_FOUND',
  );

  html = `<!doctype html><html><body><article><section id="classes"><table><thead><tr>
<th><span data-in="en">Class</span></th><th><span data-in="en">Strength</span></th><th><span data-in="en">Dexterity</span></th>
<th><span data-in="en">Vitality</span></th><th><span data-in="en">Energy</span></th><th><span data-in="en">AUTO STATS at first</span></th>
</tr></thead><tbody><tr><td><span data-in="en">Barbarian</span></td><td>N/A</td><td>20</td><td>25</td><td>10</td><td>x</td></tr></tbody></table></section>${footer}</article></body></html>`;
  writeFileSync(pagePath, html, 'utf8');
  buf = Buffer.from(html, 'utf8');
  writeSpec(makeInputSpec([
    { id: 'wiki.attributes', kind: 'wiki-html', uri: rel, sha256: sha256Hex(buf), bytes: buf.length },
  ], { records: [defaultRecordSpecs()[0]] }));
  await expectCode(
    normalizeContent({ inputPath, outPath: out.outPath, referenceRoot: badRoot }),
    'EXTRACTOR_VALUE_NOT_INTEGER',
  );

  html = `<!doctype html><html><body><article><section id="classes"><table><thead><tr>
<th><span data-in="en">Class</span></th><th><span data-in="en">Strength</span></th><th><span data-in="en">Dexterity</span></th>
<th><span data-in="en">Vitality</span></th><th><span data-in="en">Energy</span></th><th><span data-in="en">AUTO STATS at first</span></th>
</tr></thead><tbody><tr><td><span data-in="en">Amazon</span></td><td>20</td><td>25</td><td>20</td><td>15</td><td>x</td></tr></tbody></table></section>${footer}</article></body></html>`;
  writeFileSync(pagePath, html, 'utf8');
  buf = Buffer.from(html, 'utf8');
  writeSpec(makeInputSpec([
    { id: 'wiki.attributes', kind: 'wiki-html', uri: rel, sha256: sha256Hex(buf), bytes: buf.length },
  ], { records: [defaultRecordSpecs()[0]] }));
  await expectCode(
    normalizeContent({ inputPath, outPath: out.outPath, referenceRoot: badRoot }),
    'EXTRACTOR_ROW_NOT_FOUND',
  );

  // Missing first-card rule sentence in a combined two-page run record.
  const { sources, refRoot: goodRoot } = await setup(t);
  const noSentence = sources.skillSystems.html.replace(/A new run starts with no skill[^<]*/, 'Removed sentence.');
  writeFileSync(sources.skillSystems.filePath, noSentence, 'utf8');
  const noSentenceBuf = Buffer.from(noSentence, 'utf8');
  const records = [defaultRecordSpecs()[2]];
  writeSpec(makeInputSpec([
    {
      id: 'wiki.skill-systems',
      kind: 'wiki-html',
      uri: sources.skillSystems.uri,
      sha256: sha256Hex(noSentenceBuf),
      bytes: noSentenceBuf.length,
    },
    sourceSpec('wiki.a-run', sources.aRun),
  ], { records }));
  await expectCode(
    normalizeContent({ inputPath, outPath: out.outPath, referenceRoot: goodRoot }),
    'EXTRACTOR_CLAIM_NOT_FOUND',
  );
});

test('source bytes must be exact safe integers', async (t) => {
  const { refRoot, inputPath, out, sources, writeSpec } = await setup(t);
  const spec = makeInputSpec(canonicalSources(sources));
  spec.sources[0].bytes = Number.MAX_SAFE_INTEGER + 1;
  writeSpec(spec);
  await expectCode(
    normalizeContent({ inputPath, outPath: out.outPath, referenceRoot: refRoot }),
    'FIELD_INVALID',
    /safe/,
  );
  assert.equal(existsSync(out.outPath), false);
});

test('output must be an explicit .json path under ignored artifacts/', async (t) => {
  const { refRoot, inputPath, out, sources, writeSpec } = await setup(t);
  writeSpec(makeInputSpec(canonicalSources(sources)));
  for (const badOut of [
    'fixtures/out.json',
    '/tmp/d2rust-out.json',
    'artifacts/../outside.json',
    'artifacts\\..\\outside.json',
    '..\\artifacts\\x.json',
    './artifacts/x.json',
    'artifacts//x.json',
    'artifacts/./x.json',
    'artifacts/content/../x.json',
    'artifacts\\content\\..\\x.json',
    'artifacts\\content\\..\\..\\outside.json',
    'foo/artifacts/x.json',
    'C:\\artifacts\\x.json',
    '\\\\server\\share\\x.json',
  ]) {
    await expectCode(
      normalizeContent({ inputPath, outPath: badOut, referenceRoot: refRoot }),
      'OUTPUT_OUTSIDE_ARTIFACTS',
    );
  }
  await expectCode(
    normalizeContent({ inputPath, outPath: join(out.dir, 'plain.txt'), referenceRoot: refRoot }),
    'OUTPUT_EXTENSION',
  );
  assert.equal(existsSync('fixtures/out.json'), false);
});

test('nested Windows-separated artifacts paths normalize after root confinement', async (t) => {
  const { refRoot, inputPath, sources, writeSpec } = await setup(t);
  writeSpec(makeInputSpec(canonicalSources(sources)));
  const name = `d2rust-win-${process.pid}-${Date.now()}.json`;
  const expected = join(ARTIFACTS_DIR_REAL, 'content', name);
  t.after(() => {
    rmSync(expected, { force: true });
    try {
      rmdirSync(join(ARTIFACTS_DIR_REAL, 'content'));
    } catch {
      // Directory not empty (generated artifacts present); leave it.
    }
  });
  assert.equal(resolveOutputPath(`artifacts\\content\\${name}`), expected);
  assert.equal(resolveOutputPath(`artifacts/content\\${name}`), expected);
  const { outPath } = await normalizeContent({
    inputPath,
    outPath: `artifacts\\content\\${name}`,
    referenceRoot: refRoot,
  });
  assert.equal(outPath, expected);
  assert.equal(existsSync(expected), true);
  JSON.parse(readFileSync(expected, 'utf8'));
});
