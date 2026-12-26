import test from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import {
  existsSync, readFileSync, rmdirSync, rmSync,
} from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { REFERENCE_PIN } from '../lib/pin.mjs';
import { ARTIFACTS_DIR_REAL } from '../lib/paths.mjs';
import {
  canonicalSources,
  cleanupDir,
  defaultRecordSpecs,
  makeArtifactsOutPath,
  makeInputSpec,
  tempDir,
  writeJson,
  writeSyntheticReference,
} from './helpers.mjs';

const CLI = fileURLToPath(new URL('../normalize-content.mjs', import.meta.url));
const NODE = process.execPath;

test('CLI normalizes with D2S_REFERENCE_ROOT, keeps stdout empty and writes only --out', (t) => {
  const refRoot = tempDir('d2rust-cli-ref-');
  const inputDir = tempDir('d2rust-cli-input-');
  const out = makeArtifactsOutPath('cli-content.json');
  t.after(() => {
    cleanupDir(refRoot);
    cleanupDir(inputDir);
    out.cleanup();
  });
  const sources = writeSyntheticReference(refRoot);
  const inputPath = join(inputDir, 'input.json');
  writeJson(inputPath, makeInputSpec(canonicalSources(sources)));
  const result = spawnSync(NODE, [CLI, '--input', inputPath, '--out', out.outPath], {
    env: { ...process.env, D2S_REFERENCE_ROOT: refRoot },
    encoding: 'utf8',
  });
  assert.equal(result.status, 0, result.stderr);
  assert.equal(result.stdout, '');
  assert.match(result.stderr, /records=4 content_hash=[0-9a-f]{64}/);
  const manifest = JSON.parse(readFileSync(out.outPath, 'utf8'));
  assert.equal(manifest.schema, 'd2rust.content/1');
  assert.equal(manifest.reference.build, REFERENCE_PIN.build);
});

test('CLI failure exits non-zero, reports the error code and writes no output', (t) => {
  const refRoot = tempDir('d2rust-cli-ref-');
  const inputDir = tempDir('d2rust-cli-input-');
  const out = makeArtifactsOutPath('should-not-exist.json');
  t.after(() => {
    cleanupDir(refRoot);
    cleanupDir(inputDir);
    out.cleanup();
  });
  const sources = writeSyntheticReference(refRoot);
  const spec = makeInputSpec(canonicalSources(sources));
  spec.sources[0].sha256 = '0'.repeat(64);
  const inputPath = join(inputDir, 'bad-input.json');
  writeJson(inputPath, spec);
  const result = spawnSync(NODE, [CLI, '--input', inputPath, '--out', out.outPath], {
    env: { ...process.env, D2S_REFERENCE_ROOT: refRoot },
    encoding: 'utf8',
  });
  assert.equal(result.status, 1);
  assert.match(result.stderr, /content-import: SOURCE_HASH_MISMATCH:/);
  assert.equal(existsSync(out.outPath), false);

  const outside = spawnSync(NODE, [CLI, '--input', inputPath, '--out', 'fixtures/nope.json'], {
    env: { ...process.env, D2S_REFERENCE_ROOT: refRoot },
    encoding: 'utf8',
  });
  assert.equal(outside.status, 1);
  assert.match(outside.stderr, /OUTPUT_OUTSIDE_ARTIFACTS/);
  assert.equal(existsSync('fixtures/nope.json'), false);
});

test('CLI requires explicit --input and --out', () => {
  const result = spawnSync(NODE, [CLI], { encoding: 'utf8' });
  assert.equal(result.status, 1);
  assert.match(result.stderr, /--input/);
  const help = execFileSync(NODE, [CLI, '--help'], { encoding: 'utf8' });
  assert.match(help, /--out artifacts/);
});


test('CLI accepts nested Windows-separated artifacts output paths and rejects traversal alternates', (t) => {
  const refRoot = tempDir('d2rust-cli-ref-');
  const inputDir = tempDir('d2rust-cli-input-');
  t.after(() => {
    cleanupDir(refRoot);
    cleanupDir(inputDir);
  });
  const sources = writeSyntheticReference(refRoot);
  const inputPath = join(inputDir, 'input.json');
  writeJson(inputPath, makeInputSpec(canonicalSources(sources)));
  const name = `d2rust-cli-win-${process.pid}-${Date.now()}.json`;
  const expected = join(ARTIFACTS_DIR_REAL, 'content', name);
  t.after(() => {
    rmSync(expected, { force: true });
    try {
      rmdirSync(join(ARTIFACTS_DIR_REAL, 'content'));
    } catch {
      // Keep non-empty generated directories.
    }
  });
  const winArg = `artifacts\\content\\${name}`;
  const result = spawnSync(NODE, [CLI, '--input', inputPath, '--out', winArg], {
    env: { ...process.env, D2S_REFERENCE_ROOT: refRoot },
    encoding: 'utf8',
  });
  assert.equal(result.status, 0, result.stderr);
  assert.equal(existsSync(expected), true);
  assert.equal(JSON.parse(readFileSync(expected, 'utf8')).schema, 'd2rust.content/1');

  for (const badOut of [
    'artifacts\\content\\..\\escape.json',
    '..\\artifacts\\escape.json',
    'artifacts\\content\\..\\..\\escape.json',
  ]) {
    const rejected = spawnSync(NODE, [CLI, '--input', inputPath, '--out', badOut], {
      env: { ...process.env, D2S_REFERENCE_ROOT: refRoot },
      encoding: 'utf8',
    });
    assert.equal(rejected.status, 1, badOut);
    assert.match(rejected.stderr, /OUTPUT_OUTSIDE_ARTIFACTS/);
  }
});
