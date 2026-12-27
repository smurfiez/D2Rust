// Targeted tests for tools/cloudflare-pages/build.sh.
//
// These tests never compile Rust and never touch the real repository output
// directories: each case builds an isolated temporary fake repository that
// contains a copy of build.sh + check-size.mjs, the tracked index.html and
// executable fake cargo / wasm-bindgen / wasm-opt Node scripts. Only owned
// mkdtemp directories are created and removed.

import test from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import {
  chmodSync,
  copyFileSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const HERE = dirname(fileURLToPath(import.meta.url));
const REAL_REPO = resolve(HERE, '..', '..');
const REAL_BUILD = join(HERE, 'build.sh');
const REAL_CHECK = join(HERE, 'check-size.mjs');
const REAL_INDEX = join(REAL_REPO, 'apps', 'd2s-web', 'web', 'index.html');
const SKIP = process.platform === 'win32';
const WASM_MAGIC = [0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00];

const FAKE_CARGO = `#!/usr/bin/env node
const fs = require('node:fs');
const path = require('node:path');
const args = process.argv.slice(2);
if (args.includes('--version')) {
  process.stdout.write('cargo 1.99.1-fake\\n');
  process.exit(0);
}
if (process.env.FAKE_CARGO_MARKER) {
  fs.writeFileSync(process.env.FAKE_CARGO_MARKER, 'cargo-invoked\\n');
}
if (process.env.FAKE_CARGO_FAIL) {
  process.stderr.write('fake cargo build failure\\n');
  process.exit(9);
}
const releaseDir = path.join(process.cwd(), 'target', 'wasm32-unknown-unknown', 'release');
fs.mkdirSync(releaseDir, { recursive: true });
const raw = Buffer.alloc(96);
Buffer.from([0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00]).copy(raw);
fs.writeFileSync(path.join(releaseDir, 'd2s_web.wasm'), raw);
`;

const FAKE_BINDGEN = `#!/usr/bin/env node
const fs = require('node:fs');
const path = require('node:path');
const args = process.argv.slice(2);
if (args.includes('--version')) {
  process.stdout.write((process.env.FAKE_BINDGEN_VERSION || 'wasm-bindgen 0.2.130') + '\\n');
  process.exit(0);
}
const valueOf = (flag) => args[args.indexOf(flag) + 1];
const outDir = valueOf('--out-dir');
const outName = valueOf('--out-name');
fs.mkdirSync(outDir, { recursive: true });
if (!process.env.FAKE_BINDGEN_SKIP_WASM) {
  const wasm = Buffer.alloc(64);
  Buffer.from([0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00]).copy(wasm);
  fs.writeFileSync(path.join(outDir, outName + '_bg.wasm'), wasm);
}
fs.writeFileSync(
  path.join(outDir, outName + '.js'),
  'const wasmUrl = new URL("' + outName + '_bg.wasm", import.meta.url);\\nexport default wasmUrl;\\n',
);
fs.writeFileSync(
  path.join(outDir, outName + '.d.ts'),
  'export default function init(): Promise<void>;\\n',
);
fs.writeFileSync(path.join(outDir, outName + '_bg.wasm.d.ts'), 'export {};\\n');
if (process.env.FAKE_BINDGEN_EXTRA) {
  fs.writeFileSync(path.join(outDir, process.env.FAKE_BINDGEN_EXTRA), 'unexpected');
}
`;

const FAKE_WASM_OPT = `#!/usr/bin/env node
const fs = require('node:fs');
const args = process.argv.slice(2);
if (args.includes('--version')) {
  process.stdout.write((process.env.FAKE_WASM_OPT_VERSION || 'wasm-opt version 133 (version_133)') + '\\n');
  process.exit(0);
}
if (process.env.FAKE_OPT_FAIL) {
  process.stderr.write('fake wasm-opt failure\\n');
  process.exit(7);
}
const input = args[args.indexOf('-Oz') + 1];
const output = args[args.indexOf('-o') + 1];
if (!input || !output) {
  process.stderr.write('fake wasm-opt missing -Oz/-o arguments\\n');
  process.exit(8);
}
const magic = Buffer.from([0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00]);
if (process.env.FAKE_OPT_SPARSE_BYTES) {
  const fd = fs.openSync(output, 'w');
  fs.writeSync(fd, magic);
  fs.ftruncateSync(fd, Number(process.env.FAKE_OPT_SPARSE_BYTES));
  fs.closeSync(fd);
} else {
  const size = Number(process.env.FAKE_OPT_SIZE || '32');
  const out = Buffer.alloc(size);
  magic.copy(out);
  fs.writeFileSync(output, out);
}
`;

function tempDir(t, prefix) {
  const dir = mkdtempSync(join(tmpdir(), `d2s-cf-build-${prefix}-`));
  t.after(() => {
    rmSync(dir, { recursive: true, force: true });
  });
  return dir;
}

function sha256File(path) {
  return createHash('sha256').update(readFileSync(path)).digest('hex');
}

function makeFakeRepo(t, prefix) {
  const root = tempDir(t, prefix);
  const repo = join(root, 'repo');
  const toolsDir = join(repo, 'tools', 'cloudflare-pages');
  mkdirSync(toolsDir, { recursive: true });
  mkdirSync(join(repo, 'apps', 'd2s-web', 'web'), { recursive: true });
  copyFileSync(REAL_BUILD, join(toolsDir, 'build.sh'));
  copyFileSync(REAL_CHECK, join(toolsDir, 'check-size.mjs'));
  chmodSync(join(toolsDir, 'build.sh'), 0o755);
  writeFileSync(join(repo, 'Cargo.toml'), '# fake repo root for build.sh tests\n');
  copyFileSync(REAL_INDEX, join(repo, 'apps', 'd2s-web', 'web', 'index.html'));

  const fakeBin = join(root, 'fake-bin');
  mkdirSync(fakeBin);
  const scripts = { cargo: FAKE_CARGO, 'wasm-bindgen': FAKE_BINDGEN, 'wasm-opt': FAKE_WASM_OPT };
  for (const [name, content] of Object.entries(scripts)) {
    const path = join(fakeBin, name);
    writeFileSync(path, content);
    chmodSync(path, 0o755);
  }
  const elsewhere = join(root, 'elsewhere');
  mkdirSync(elsewhere);
  const env = {
    ...process.env,
    PATH: `${fakeBin}:${process.env.PATH ?? ''}`,
    D2S_WASM_OPT: join(fakeBin, 'wasm-opt'),
  };
  for (const key of [
    'FAKE_CARGO_MARKER',
    'FAKE_CARGO_FAIL',
    'FAKE_BINDGEN_VERSION',
    'FAKE_BINDGEN_SKIP_WASM',
    'FAKE_BINDGEN_EXTRA',
    'FAKE_WASM_OPT_VERSION',
    'FAKE_OPT_FAIL',
    'FAKE_OPT_SIZE',
    'FAKE_OPT_SPARSE_BYTES',
  ]) {
    delete env[key];
  }
  return {
    root,
    repo,
    fakeBin,
    elsewhere,
    env,
    script: join(toolsDir, 'build.sh'),
    pages: join(repo, 'artifacts', 'pages'),
    artifacts: join(repo, 'artifacts'),
    report: join(repo, 'artifacts', 'cloudflare-pages-size-report.json'),
  };
}

function runBuild(ctx, args = [], options = {}) {
  return spawnSync(ctx.script, args, {
    cwd: options.cwd ?? ctx.repo,
    encoding: 'utf8',
    env: { ...ctx.env, ...(options.env ?? {}) },
    timeout: 60_000,
    maxBuffer: 8 * 1024 * 1024,
  });
}

function listStageDirs(artifacts) {
  if (!existsSync(artifacts)) return [];
  return readdirSync(artifacts).filter((name) => name.startsWith('.pages-stage.'));
}

function snapshotPages(pages) {
  const snapshot = {};
  if (!existsSync(pages)) return snapshot;
  for (const name of readdirSync(pages).sort()) {
    snapshot[name] = sha256File(join(pages, name));
  }
  return snapshot;
}

function writeFakeOptimizer(filePath, version = 'wasm-opt version 133 (version_133)') {
  const script = `#!/usr/bin/env node
const args = process.argv.slice(2);
if (args.includes('--version')) {
  process.stdout.write(${JSON.stringify(version)} + '\\n');
  process.exit(0);
}
process.stderr.write('fake external optimizer should only be version-checked\\n');
process.exit(9);
`;
  writeFileSync(filePath, script);
  chmodSync(filePath, 0o755);
}

test('rejects arguments, symlinked output roots and never purges outside targets', { skip: SKIP }, (t) => {
  const ctx = makeFakeRepo(t, 'safety');

  const argResult = runBuild(ctx, ['--root', '/tmp/elsewhere']);
  assert.equal(argResult.status, 2);
  assert.match(argResult.stderr, /usage error/);
  assert.equal(existsSync(ctx.artifacts), false);

  // artifacts itself is a symlink to an outside directory.
  const symlinkRoot = makeFakeRepo(t, 'artifacts-symlink');
  const outsideArtifacts = join(symlinkRoot.root, 'outside-artifacts');
  mkdirSync(outsideArtifacts);
  writeFileSync(join(outsideArtifacts, 'keep.txt'), 'outside-keep');
  symlinkSync(outsideArtifacts, symlinkRoot.artifacts);
  const symlinkResult = runBuild(symlinkRoot);
  assert.equal(symlinkResult.status, 1);
  assert.match(symlinkResult.stderr, /refusing symlink at artifacts/);
  assert.deepEqual(readdirSync(outsideArtifacts), ['keep.txt']);
  assert.equal(readFileSync(join(outsideArtifacts, 'keep.txt'), 'utf8'), 'outside-keep');

  // artifacts/pages is a symlink to an outside directory.
  const pagesRoot = makeFakeRepo(t, 'pages-symlink');
  mkdirSync(pagesRoot.artifacts);
  const outsidePages = join(pagesRoot.root, 'outside-pages');
  mkdirSync(outsidePages);
  writeFileSync(join(outsidePages, 'keep.txt'), 'outside-pages-keep');
  symlinkSync(outsidePages, pagesRoot.pages);
  const pagesResult = runBuild(pagesRoot);
  assert.equal(pagesResult.status, 1);
  assert.match(pagesResult.stderr, /refusing symlink at artifacts\/pages/);
  assert.deepEqual(readdirSync(outsidePages), ['keep.txt']);
  assert.equal(readFileSync(join(outsidePages, 'keep.txt'), 'utf8'), 'outside-pages-keep');
  assert.deepEqual(listStageDirs(pagesRoot.artifacts), []);
});

test('missing, empty or mismatched pinned tools fail before compiling or writing', { skip: SKIP }, (t) => {
  const ctx = makeFakeRepo(t, 'tools');
  const marker = join(ctx.root, 'cargo-was-invoked');

  const missingOpt = runBuild(ctx, [], {
    env: { D2S_WASM_OPT: join(ctx.root, 'no-such-wasm-opt'), FAKE_CARGO_MARKER: marker },
  });
  assert.equal(missingOpt.status, 1);
  assert.match(missingOpt.stderr, /wasm-opt candidate from D2S_WASM_OPT is missing/);
  assert.equal(existsSync(marker), false);
  assert.equal(existsSync(ctx.artifacts), false);

  const emptyOpt = runBuild(ctx, [], { env: { D2S_WASM_OPT: '', FAKE_CARGO_MARKER: marker } });
  assert.equal(emptyOpt.status, 1);
  assert.match(emptyOpt.stderr, /D2S_WASM_OPT is set but empty/);
  assert.equal(existsSync(marker), false);
  assert.equal(existsSync(ctx.artifacts), false);

  const wrongOpt = runBuild(ctx, [], {
    env: {
      D2S_WASM_OPT: join(ctx.fakeBin, 'wasm-opt'),
      FAKE_WASM_OPT_VERSION: 'wasm-opt version 132 (version_132)',
      FAKE_CARGO_MARKER: marker,
    },
  });
  assert.equal(wrongOpt.status, 1);
  assert.match(wrongOpt.stderr, /wasm-opt version mismatch/);
  assert.match(wrongOpt.stderr, /wasm-opt version 133 \(version_133\)/);
  assert.equal(existsSync(marker), false);
  assert.equal(existsSync(ctx.artifacts), false);

  const wrongBindgen = runBuild(ctx, [], {
    env: {
      FAKE_BINDGEN_VERSION: 'wasm-bindgen 0.2.129',
      FAKE_CARGO_MARKER: marker,
    },
  });
  assert.equal(wrongBindgen.status, 1);
  assert.match(wrongBindgen.stderr, /wasm-bindgen version mismatch/);
  assert.equal(existsSync(marker), false);
  assert.equal(existsSync(ctx.artifacts), false);

  // Workspace-local candidate with wrong version must NOT fall back to PATH.
  const localRoot = makeFakeRepo(t, 'local-precedence');
  const localBinDir = join(localRoot.repo, 'target', 'tooling', 'wasm-opt', 'bin');
  mkdirSync(localBinDir, { recursive: true });
  writeFakeOptimizer(join(localBinDir, 'wasm-opt'), 'wasm-opt version 132 (version_132)');
  const localEnv = { ...localRoot.env, FAKE_CARGO_MARKER: marker };
  delete localEnv.D2S_WASM_OPT;
  const localResult = spawnSync(localRoot.script, [], {
    cwd: localRoot.repo,
    encoding: 'utf8',
    env: localEnv,
    timeout: 60_000,
  });
  assert.equal(localResult.status, 1);
  assert.match(localResult.stderr, /wasm-opt version mismatch from workspace-local/);
  assert.equal(existsSync(marker), false);
  assert.equal(existsSync(localRoot.artifacts), false);
});

test('successful fake build publishes only static files atomically and meets the gate', { skip: SKIP }, (t) => {
  const ctx = makeFakeRepo(t, 'success');
  const first = runBuild(ctx, [], {
    cwd: ctx.elsewhere,
    env: { FAKE_OPT_SIZE: '32' },
  });
  assert.equal(first.status, 0, `${first.stdout}\n${first.stderr}`);
  assert.match(first.stdout, /wasm-opt -Oz: before=64 bytes after=32 bytes delta=32 bytes/);
  assert.match(first.stdout, /per-file 25 MiB gate passed on uncompressed bytes/);
  assert.match(first.stdout, /no deployment, account or Cloudflare configuration/);

  assert.deepEqual(readdirSync(ctx.artifacts).sort(), [
    'cloudflare-pages-size-report.json',
    'pages',
  ]);
  assert.deepEqual(readdirSync(ctx.pages).sort(), [
    'd2s_web.d.ts',
    'd2s_web.js',
    'd2s_web_bg.wasm',
    'd2s_web_bg.wasm.d.ts',
    'index.html',
  ]);
  assert.equal(
    readFileSync(join(ctx.pages, 'index.html'), 'utf8'),
    readFileSync(REAL_INDEX, 'utf8'),
  );
  const optimized = readFileSync(join(ctx.pages, 'd2s_web_bg.wasm'));
  assert.equal(optimized.length, 32);
  assert.deepEqual([...optimized.subarray(0, 8)], WASM_MAGIC);
  assert.equal(existsSync(join(ctx.pages, '__blocked.html')), false);
  assert.deepEqual(listStageDirs(ctx.artifacts), []);

  const report = JSON.parse(readFileSync(ctx.report, 'utf8'));
  assert.equal(report.withinLimit, true);
  assert.equal(report.limitBytes, 26_214_400);
  assert.equal(report.maxFileCount, 20_000);
  assert.equal(report.wasmOptVersion, 'wasm-opt version 133 (version_133)');
  assert.equal(report.fileCount, 5);
  for (const entry of report.files) {
    const filePath = join(ctx.pages, entry.relativePath);
    assert.equal(entry.bytes, readFileSync(filePath).length);
    assert.equal(entry.sha256, sha256File(filePath));
  }
  const rawReport = readFileSync(ctx.report, 'utf8');
  assert.ok(!rawReport.includes(ctx.root));
  assert.ok(!rawReport.includes(REAL_REPO));
  assert.deepEqual(readdirSync(ctx.elsewhere), []);

  // Second build replaces individual published files atomically; no stale
  // temporary or stage entries remain and hashes follow the new output.
  const second = runBuild(ctx, [], { env: { FAKE_OPT_SIZE: '40' } });
  assert.equal(second.status, 0, `${second.stdout}\n${second.stderr}`);
  assert.match(second.stdout, /before=64 bytes after=40 bytes/);
  assert.equal(readFileSync(join(ctx.pages, 'd2s_web_bg.wasm')).length, 40);
  assert.deepEqual(listStageDirs(ctx.artifacts), []);
  assert.deepEqual(readdirSync(ctx.pages).sort(), [
    'd2s_web.d.ts',
    'd2s_web.js',
    'd2s_web_bg.wasm',
    'd2s_web_bg.wasm.d.ts',
    'index.html',
  ]);
  const secondReport = JSON.parse(readFileSync(ctx.report, 'utf8'));
  assert.equal(
    secondReport.files.find((f) => f.relativePath === 'd2s_web_bg.wasm').bytes,
    40,
  );
  assert.equal(
    secondReport.files.find((f) => f.relativePath === 'd2s_web_bg.wasm').sha256,
    sha256File(join(ctx.pages, 'd2s_web_bg.wasm')),
  );
});

test('unexpected, non-regular or symlinked entries in artifacts/pages fail without deletion', { skip: SKIP }, (t) => {
  const ctx = makeFakeRepo(t, 'stale');
  const first = runBuild(ctx);
  assert.equal(first.status, 0, first.stderr);
  const marker = join(ctx.root, 'cargo-was-invoked');
  const before = snapshotPages(ctx.pages);

  const stale = join(ctx.pages, 'keep-me.txt');
  writeFileSync(stale, 'do-not-delete');
  const staleResult = runBuild(ctx, [], { env: { FAKE_CARGO_MARKER: marker } });
  assert.equal(staleResult.status, 1);
  assert.match(staleResult.stderr, /refusing to purge unexpected existing entry in artifacts\/pages/);
  assert.equal(readFileSync(stale, 'utf8'), 'do-not-delete');
  assert.equal(existsSync(marker), false);
  const afterStale = snapshotPages(ctx.pages);
  delete afterStale['keep-me.txt'];
  assert.deepEqual(afterStale, before);

  rmSync(stale);
  const outsideDir = join(ctx.root, 'outside-file');
  mkdirSync(outsideDir);
  writeFileSync(join(outsideDir, 'target.txt'), 'outside-target');
  const linkPath = join(ctx.pages, 'index.html');
  rmSync(linkPath);
  symlinkSync(join(outsideDir, 'target.txt'), linkPath);
  const linkResult = runBuild(ctx, [], { env: { FAKE_CARGO_MARKER: marker } });
  assert.equal(linkResult.status, 1);
  assert.match(linkResult.stderr, /refusing to replace non-regular existing entry in artifacts\/pages/);
  assert.equal(existsSync(marker), false);
  assert.equal(readFileSync(join(outsideDir, 'target.txt'), 'utf8'), 'outside-target');
  assert.equal(existsSync(ctx.pages), true);
});

test('compiler, optimizer and over-cap failures leave published output untouched', { skip: SKIP }, (t) => {
  const ctx = makeFakeRepo(t, 'failures');
  const first = runBuild(ctx);
  assert.equal(first.status, 0, first.stderr);
  const beforePages = snapshotPages(ctx.pages);
  const beforeReport = readFileSync(ctx.report, 'utf8');

  const cargoFail = runBuild(ctx, [], { env: { FAKE_CARGO_FAIL: '1' } });
  assert.equal(cargoFail.status, 1);
  assert.match(cargoFail.stderr, /cargo build -p d2s-web --target wasm32-unknown-unknown --release --locked failed/);
  assert.deepEqual(snapshotPages(ctx.pages), beforePages);
  assert.deepEqual(listStageDirs(ctx.artifacts), []);

  const optFail = runBuild(ctx, [], { env: { FAKE_OPT_FAIL: '1' } });
  assert.equal(optFail.status, 1);
  assert.match(optFail.stderr, /wasm-opt -Oz failed; refusing to publish an unoptimized bundle/);
  assert.deepEqual(snapshotPages(ctx.pages), beforePages);
  assert.deepEqual(listStageDirs(ctx.artifacts), []);
  // Published wasm is still the previous optimized size, never raw 64 bytes.
  assert.equal(readFileSync(join(ctx.pages, 'd2s_web_bg.wasm')).length, 32);

  const bindgenSkipWasm = runBuild(ctx, [], { env: { FAKE_BINDGEN_SKIP_WASM: '1' } });
  assert.equal(bindgenSkipWasm.status, 1);
  assert.match(bindgenSkipWasm.stderr, /did not produce d2s_web_bg\.wasm/);
  assert.deepEqual(snapshotPages(ctx.pages), beforePages);
  assert.deepEqual(listStageDirs(ctx.artifacts), []);

  const extraFile = runBuild(ctx, [], { env: { FAKE_BINDGEN_EXTRA: 'unexpected.bin' } });
  assert.equal(extraFile.status, 1);
  assert.match(extraFile.stderr, /staged output contains an unexpected file: unexpected\.bin/);
  assert.deepEqual(snapshotPages(ctx.pages), beforePages);
  assert.deepEqual(listStageDirs(ctx.artifacts), []);

  const overCap = runBuild(ctx, [], {
    env: { FAKE_OPT_SPARSE_BYTES: String(26_214_400 + 1) },
  });
  assert.equal(overCap.status, 1);
  assert.match(overCap.stderr, /\[ERR_FILE_TOO_LARGE\] "d2s_web_bg\.wasm" bytes=26214401/);
  assert.match(overCap.stderr, /artifacts\/pages was not modified/);
  assert.deepEqual(snapshotPages(ctx.pages), beforePages);
  assert.deepEqual(listStageDirs(ctx.artifacts), []);
  assert.equal(readFileSync(ctx.report, 'utf8'), beforeReport);
});

test('paths with spaces and shell metacharacters are passed as arguments, not eval', { skip: SKIP }, (t) => {
  const ctx = makeFakeRepo(t, 'metachar');
  const weirdDir = join(ctx.root, 'opt ; $(touch SHOULD_NOT_EXIST) `echo no`');
  mkdirSync(weirdDir);
  const weirdOpt = join(weirdDir, 'wasm-opt');
  copyFileSync(join(ctx.fakeBin, 'wasm-opt'), weirdOpt);
  chmodSync(weirdOpt, 0o755);
  const result = runBuild(ctx, [], { env: { D2S_WASM_OPT: weirdOpt } });
  assert.equal(result.status, 0, `${result.stdout}\n${result.stderr}`);
  assert.equal(existsSync(join(ctx.repo, 'SHOULD_NOT_EXIST')), false);
  assert.equal(existsSync(join(ctx.elsewhere, 'SHOULD_NOT_EXIST')), false);
  assert.equal(existsSync(join(ctx.root, 'SHOULD_NOT_EXIST')), false);
  assert.equal(readFileSync(join(ctx.pages, 'd2s_web_bg.wasm')).length, 32);
});
