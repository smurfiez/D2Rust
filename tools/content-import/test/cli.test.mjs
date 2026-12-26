import test from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { existsSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { REFERENCE_PIN } from '../lib/pin.mjs';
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
