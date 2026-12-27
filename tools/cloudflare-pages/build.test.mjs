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
  cpSync,
  existsSync,
  lstatSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  renameSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { publishBundle } from './publish.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const REAL_REPO = resolve(HERE, '..', '..');
const REAL_BUILD = join(HERE, 'build.sh');
const REAL_CHECK = join(HERE, 'check-size.mjs');
const REAL_PUBLISH = join(HERE, 'publish.mjs');
const REAL_FSDIRFD = join(HERE, 'fsdirfd.mjs');
const REAL_BROKER = join(HERE, 'fsbroker.py');
const REAL_PARSERS = join(HERE, 'parsers.mjs');
const REAL_PARSER_PREFLIGHT = join(HERE, 'parser-preflight.mjs');
const REAL_NODE_MODULES = join(HERE, 'node_modules');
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
  copyFileSync(REAL_PUBLISH, join(toolsDir, 'publish.mjs'));
  copyFileSync(REAL_FSDIRFD, join(toolsDir, 'fsdirfd.mjs'));
  copyFileSync(REAL_BROKER, join(toolsDir, 'fsbroker.py'));
  copyFileSync(REAL_PARSERS, join(toolsDir, 'parsers.mjs'));
  copyFileSync(REAL_PARSER_PREFLIGHT, join(toolsDir, 'parser-preflight.mjs'));
  cpSync(REAL_NODE_MODULES, join(toolsDir, 'node_modules'), { recursive: true });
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
  // Direct in-process publishBundle() calls resolve the pinned toolchain from
  // the fake repository's raw cargo wasm plus the same fake bindgen.
  const rawDir = join(repo, 'target', 'wasm32-unknown-unknown', 'release');
  mkdirSync(rawDir, { recursive: true });
  const rawFixture = Buffer.alloc(96);
  for (let index = 0; index < WASM_MAGIC.length; index += 1) rawFixture[index] = WASM_MAGIC[index];
  writeFileSync(join(rawDir, 'd2s_web.wasm'), rawFixture);
  const previousBindgenEnv = process.env.D2S_BINDGEN;
  const previousRawEnv = process.env.D2S_RAW_WASM;
  process.env.D2S_BINDGEN = join(fakeBin, 'wasm-bindgen');
  delete process.env.D2S_RAW_WASM;
  t.after(() => {
    if (previousBindgenEnv === undefined) delete process.env.D2S_BINDGEN;
    else process.env.D2S_BINDGEN = previousBindgenEnv;
    if (previousRawEnv === undefined) delete process.env.D2S_RAW_WASM;
    else process.env.D2S_RAW_WASM = previousRawEnv;
  });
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


function makeManualStage(ctx, { size = 32, name = '.pages-stage.manual', html = null } = {}) {
  mkdirSync(ctx.artifacts, { recursive: true });
  const stage = join(ctx.artifacts, name);
  mkdirSync(stage);
  writeFileSync(
    join(stage, 'index.html'),
    html === null ? readFileSync(REAL_INDEX) : Buffer.from(html),
  );
  writeFileSync(
    join(stage, 'd2s_web.js'),
    'const wasmUrl = new URL("d2s_web_bg.wasm", import.meta.url);\nexport default wasmUrl;\n',
  );
  const wasm = Buffer.alloc(size);
  for (let index = 0; index < WASM_MAGIC.length; index += 1) wasm[index] = WASM_MAGIC[index];
  writeFileSync(join(stage, 'd2s_web_bg.wasm'), wasm);
  writeFileSync(join(stage, 'd2s_web.d.ts'), 'export default function init(): Promise<void>;\n');
  writeFileSync(join(stage, 'd2s_web_bg.wasm.d.ts'), 'export {};\n');
  return stage;
}

function artifactsEntries(ctx) {
  if (!existsSync(ctx.artifacts)) return [];
  return readdirSync(ctx.artifacts).sort();
}

function ownedLeftovers(ctx) {
  return artifactsEntries(ctx).filter(
    (name) =>
      name.startsWith('.pages-prev.') ||
      name.startsWith('.pages-rollback.') ||
      name.startsWith('.pages-report.') ||
      name.startsWith('.pages-report-prev.'),
  );
}

function makePriorPublication(t, prefix) {
  const ctx = makeFakeRepo(t, prefix);
  const stage = makeManualStage(ctx, { size: 32, name: '.pages-stage.initial' });
  publishBundle({
    repoRoot: ctx.repo,
    stageDir: stage,
    wasmOptVersion: 'wasm-opt version 133 (version_133)',
  });
  return ctx;
}

test('publishBundle swaps the complete static directory and removes owned backups', { skip: SKIP }, (t) => {
  const ctx = makeFakeRepo(t, 'whole-bundle');
  const stage1 = makeManualStage(ctx, { size: 32, name: '.pages-stage.first' });
  const first = publishBundle({
    repoRoot: ctx.repo,
    stageDir: stage1,
    wasmOptVersion: 'wasm-opt version 133 (version_133)',
  });
  assert.equal(first.report.withinLimit, true);
  assert.equal(first.report.traversalMode !== undefined, true);
  const inodeBefore = lstatSync(ctx.pages).ino;
  assert.deepEqual(artifactsEntries(ctx), ['cloudflare-pages-size-report.json', 'pages']);
  assert.deepEqual(readdirSync(ctx.pages).sort(), [
    'd2s_web.d.ts',
    'd2s_web.js',
    'd2s_web_bg.wasm',
    'd2s_web_bg.wasm.d.ts',
    'index.html',
  ]);

  // Second staged bundle intentionally omits the optional .d.ts files: a
  // whole-directory replacement must remove them instead of merging per-file.
  const stage2 = join(ctx.artifacts, '.pages-stage.second');
  mkdirSync(stage2);
  writeFileSync(join(stage2, 'index.html'), readFileSync(REAL_INDEX));
  writeFileSync(
    join(stage2, 'd2s_web.js'),
    'const wasmUrl = new URL("d2s_web_bg.wasm", import.meta.url);\nexport default wasmUrl;\n',
  );
  const wasm2 = Buffer.alloc(40);
  for (let index = 0; index < WASM_MAGIC.length; index += 1) wasm2[index] = WASM_MAGIC[index];
  writeFileSync(join(stage2, 'd2s_web_bg.wasm'), wasm2);
  const second = publishBundle({
    repoRoot: ctx.repo,
    stageDir: stage2,
    wasmOptVersion: 'wasm-opt version 133 (version_133)',
  });
  assert.equal(second.report.withinLimit, true);
  const inodeAfter = lstatSync(ctx.pages).ino;
  assert.notEqual(inodeAfter, inodeBefore, 'pages directory should be replaced as a whole');
  assert.deepEqual(readdirSync(ctx.pages).sort(), ['d2s_web.js', 'd2s_web_bg.wasm', 'index.html']);
  assert.deepEqual(ownedLeftovers(ctx), []);
  const report = JSON.parse(readFileSync(ctx.report, 'utf8'));
  assert.equal(report.fileCount, 3);
  assert.equal(
    report.files.find((entry) => entry.relativePath === 'd2s_web_bg.wasm').sha256,
    sha256File(join(ctx.pages, 'd2s_web_bg.wasm')),
  );
});

test('report symlink for a changed new bundle fails before publication and preserves old assets/report target', { skip: SKIP }, (t) => {
  const ctx = makeFakeRepo(t, 'report-symlink');
  const first = runBuild(ctx); // fake wasm size default 32
  assert.equal(first.status, 0, `${first.stdout}\n${first.stderr}`);
  const oldPages = snapshotPages(ctx.pages);
  const outsideDir = join(ctx.root, 'outside-report');
  mkdirSync(outsideDir);
  const outsideTarget = join(outsideDir, 'old-report-target.json');
  writeFileSync(outsideTarget, '{"outside":"untouched"}\n');
  rmSync(ctx.report);
  symlinkSync(outsideTarget, ctx.report);

  const second = runBuild(ctx, [], { env: { FAKE_OPT_SIZE: '40' } });
  assert.equal(second.status, 1);
  assert.match(second.stderr, /\[ERR_JSON_PATH\]/);
  assert.deepEqual(snapshotPages(ctx.pages), oldPages);
  assert.equal(readFileSync(outsideTarget, 'utf8'), '{"outside":"untouched"}\n');
  assert.equal(lstatSync(ctx.report).isSymbolicLink(), true);
  assert.equal(existsSync(join(ctx.pages, 'd2s_web.d.ts')), true);
  assert.ok(!artifactsEntries(ctx).some((name) => name.startsWith('.pages-')));
  assert.deepEqual(readdirSync(outsideDir), ['old-report-target.json']);
});

test('report path as a directory fails before publication and preserves old assets', { skip: SKIP }, (t) => {
  const ctx = makeFakeRepo(t, 'report-dir');
  const first = runBuild(ctx);
  assert.equal(first.status, 0, first.stderr);
  const oldPages = snapshotPages(ctx.pages);
  rmSync(ctx.report);
  mkdirSync(ctx.report);
  writeFileSync(join(ctx.report, 'keep.txt'), 'keep');
  const second = runBuild(ctx, [], { env: { FAKE_OPT_SIZE: '40' } });
  assert.equal(second.status, 1);
  assert.match(second.stderr, /\[ERR_JSON_PATH\]/);
  assert.deepEqual(snapshotPages(ctx.pages), oldPages);
  assert.equal(readFileSync(join(ctx.report, 'keep.txt'), 'utf8'), 'keep');
  assert.ok(!artifactsEntries(ctx).some((name) => name.startsWith('.pages-')));
});

test('missing prior bundle with a report symlink fails without leaving partial assets', { skip: SKIP }, (t) => {
  const ctx = makeFakeRepo(t, 'missing-prior');
  mkdirSync(ctx.artifacts);
  const outsideDir = join(ctx.root, 'outside-report');
  mkdirSync(outsideDir);
  const outsideTarget = join(outsideDir, 'outside.json');
  writeFileSync(outsideTarget, '{"outside":"untouched"}\n');
  symlinkSync(outsideTarget, ctx.report);
  const result = runBuild(ctx);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /\[ERR_JSON_PATH\]/);
  assert.equal(existsSync(ctx.pages), false);
  assert.equal(readFileSync(outsideTarget, 'utf8'), '{"outside":"untouched"}\n');
  assert.equal(lstatSync(ctx.report).isSymbolicLink(), true);
  assert.deepEqual(artifactsEntries(ctx), ['cloudflare-pages-size-report.json']);
});

test('publishBundle rolls back pages and report on every injected late failure', { skip: SKIP }, (t) => {
  const cases = [
    { name: 'fail-before-new-pages-rename', hooks: () => ({ failNewPagesRename: true }) },
    { name: 'throw-after-pages-swap', hooks: () => ({ afterPagesSwap: () => { throw new Error('injected after pages swap'); } }) },
    { name: 'throw-before-report-rename', hooks: () => ({ beforeReportRename: () => { throw new Error('injected before report rename'); } }) },
    { name: 'fail-report-rename', hooks: () => ({ failReportRename: true }) },
    { name: 'throw-after-report-rename', hooks: () => ({ afterReportRename: () => { throw new Error('injected after report rename'); } }) },
  ];
  for (const testCase of cases) {
    const ctx = makePriorPublication(t, `rollback-${testCase.name}`);
    const oldPages = snapshotPages(ctx.pages);
    const oldReportText = readFileSync(ctx.report, 'utf8');
    const oldReportHash = sha256File(ctx.report);
    const stage = makeManualStage(ctx, { size: 48, name: '.pages-stage.new' });

    assert.throws(
      () =>
        publishBundle({
          repoRoot: ctx.repo,
          stageDir: stage,
          wasmOptVersion: 'wasm-opt version 133 (version_133)',
          hooks: testCase.hooks(),
        }),
      /injected|failed|preparing/,
      testCase.name,
    );

    assert.deepEqual(snapshotPages(ctx.pages), oldPages, `${testCase.name}: old pages must be restored byte-for-byte`);
    assert.equal(readFileSync(ctx.report, 'utf8'), oldReportText, `${testCase.name}: old report must be restored`);
    assert.equal(sha256File(ctx.report), oldReportHash, testCase.name);
    assert.deepEqual(ownedLeftovers(ctx), [], `${testCase.name}: owned temp/backup paths must be cleaned`);
    // The failed new bundle is restored to its stage path for the build trap
    // to remove, never left mixed into artifacts/pages.
    assert.equal(existsSync(stage), true, `${testCase.name}: stage restored for cleanup`);
    assert.equal(readFileSync(join(stage, 'd2s_web_bg.wasm')).length, 48);
    // Cleanup owned stage between cases.
    rmSync(stage, { recursive: true, force: true });
  }
});

test('publishBundle restores old report and pages when a hook makes the report target a symlink late', { skip: SKIP }, (t) => {
  const ctx = makePriorPublication(t, 'late-report-symlink');
  const oldPages = snapshotPages(ctx.pages);
  const outsideDir = join(ctx.root, 'late-outside');
  mkdirSync(outsideDir);
  const outsideTarget = join(outsideDir, 'target.json');
  writeFileSync(outsideTarget, '{"outside":"untouched"}\n');
  const stage = makeManualStage(ctx, { size: 48, name: '.pages-stage.late-report' });
  let oldReportText = null;
  const oldReportIno = lstatSync(ctx.report, { bigint: true }).ino;
  const originalBeforeReportRename = () => {
    // The hook replaces the report path with a symlink after the early
    // prechecks; publishBundle must reject before installing, roll back pages
    // and restore the guarded original report inode at the report path.
    oldReportText = readFileSync(ctx.report, 'utf8');
    rmSync(ctx.report);
    symlinkSync(outsideTarget, ctx.report);
  };
  assert.throws(
    () =>
      publishBundle({
        repoRoot: ctx.repo,
        stageDir: stage,
        wasmOptVersion: 'wasm-opt version 133 (version_133)',
        hooks: { beforeReportRename: originalBeforeReportRename },
      }),
    /must not be a symlink or non-regular entry/,
  );
  assert.ok(oldReportText !== null);
  assert.deepEqual(snapshotPages(ctx.pages), oldPages);
  assert.equal(readFileSync(outsideTarget, 'utf8'), '{"outside":"untouched"}\n');
  const restored = lstatSync(ctx.report, { bigint: true });
  assert.equal(restored.isSymbolicLink(), false);
  assert.equal(restored.isFile(), true);
  assert.equal(restored.ino, oldReportIno, 'guarded previous report inode must be restored');
  assert.equal(readFileSync(ctx.report, 'utf8'), oldReportText);
  assert.deepEqual(ownedLeftovers(ctx), []);
  rmSync(stage, { recursive: true, force: true });
});

test('publishBundle final-gate failure on a mutated published bundle rolls back to old pages and report', { skip: SKIP }, (t) => {
  const ctx = makePriorPublication(t, 'final-gate-rollback');
  const oldPages = snapshotPages(ctx.pages);
  const oldReportText = readFileSync(ctx.report, 'utf8');
  const stage = makeManualStage(ctx, { size: 48, name: '.pages-stage.mutated' });
  assert.throws(
    () =>
      publishBundle({
        repoRoot: ctx.repo,
        stageDir: stage,
        wasmOptVersion: 'wasm-opt version 133 (version_133)',
        hooks: {
          afterPagesSwap: () => {
            // Tamper with the just-published bundle before the final gate.
            writeFileSync(join(ctx.pages, 'd2s_web.js'), Buffer.from('broken()'));
          },
        },
      }),
    /ERR_PUBLISH_FINAL_GATE|failed the per-file budget\/entry gate/,
  );
  assert.deepEqual(snapshotPages(ctx.pages), oldPages);
  assert.equal(readFileSync(ctx.report, 'utf8'), oldReportText);
  assert.deepEqual(ownedLeftovers(ctx), []);
  // The failed staged bundle (including the tampered file) was moved back to
  // the stage path, not merged into the restored old publication.
  assert.equal(readFileSync(join(stage, 'd2s_web.js'), 'utf8'), 'broken()');
  rmSync(stage, { recursive: true, force: true });
});

test('missing prior bundle rolls back to absence when a late report error occurs', { skip: SKIP }, (t) => {
  const ctx = makeFakeRepo(t, 'missing-rollback');
  const stage = makeManualStage(ctx, { size: 32, name: '.pages-stage.first' });
  assert.throws(
    () =>
      publishBundle({
        repoRoot: ctx.repo,
        stageDir: stage,
        wasmOptVersion: 'wasm-opt version 133 (version_133)',
        hooks: { afterReportRename: () => { throw new Error('injected after report rename'); } },
      }),
    /injected after report rename/,
  );
  assert.equal(existsSync(ctx.pages), false);
  assert.equal(existsSync(ctx.report), false);
  assert.deepEqual(artifactsEntries(ctx), ['.pages-stage.first']);
  assert.equal(existsSync(stage), true);
  rmSync(stage, { recursive: true, force: true });
  assert.deepEqual(artifactsEntries(ctx), []);
});

test('existing pages with no prior report roll back to pages-only state on late failure', { skip: SKIP }, (t) => {
  const ctx = makePriorPublication(t, 'pages-no-report');
  rmSync(ctx.report);
  const oldPages = snapshotPages(ctx.pages);
  assert.deepEqual(artifactsEntries(ctx), ['pages']);
  const stage = makeManualStage(ctx, { size: 48, name: '.pages-stage.reportless' });
  assert.throws(
    () =>
      publishBundle({
        repoRoot: ctx.repo,
        stageDir: stage,
        wasmOptVersion: 'wasm-opt version 133 (version_133)',
        hooks: { afterReportRename: () => { throw new Error('injected late failure'); } },
      }),
    /injected late failure/,
  );
  assert.deepEqual(snapshotPages(ctx.pages), oldPages);
  assert.equal(existsSync(ctx.report), false);
  assert.deepEqual(artifactsEntries(ctx), ['.pages-stage.reportless', 'pages']);
  rmSync(stage, { recursive: true, force: true });
});

test('publishBundle refuses a symlinked stage path without touching the prior publication', { skip: SKIP }, (t) => {
  const ctx = makePriorPublication(t, 'stage-symlink');
  const oldPages = snapshotPages(ctx.pages);
  const oldReport = readFileSync(ctx.report, 'utf8');
  const outsideStage = join(ctx.root, 'outside-stage');
  const realStage = makeManualStage(ctx, { size: 48, name: '.pages-stage.real' });
  renameSync(realStage, outsideStage);
  const linkStage = join(ctx.artifacts, '.pages-stage.link');
  symlinkSync(outsideStage, linkStage);
  assert.throws(
    () =>
      publishBundle({
        repoRoot: ctx.repo,
        stageDir: linkStage,
        wasmOptVersion: 'wasm-opt version 133 (version_133)',
      }),
    /ERR_PUBLISH_PATH|stage|staged/,
  );
  assert.deepEqual(snapshotPages(ctx.pages), oldPages);
  assert.equal(readFileSync(ctx.report, 'utf8'), oldReport);
  assert.deepEqual(ownedLeftovers(ctx), []);
  assert.equal(lstatSync(linkStage).isSymbolicLink(), true);
});


test('symlink planted at artifacts/pages after backup is moved is unlinked and old pages restored', { skip: SKIP }, (t) => {
  const ctx = makePriorPublication(t, 'pages-leaf-symlink');
  const oldPages = snapshotPages(ctx.pages);
  const oldReportText = readFileSync(ctx.report, 'utf8');
  const oldReportIno = lstatSync(ctx.report, { bigint: true }).ino;
  const outsideDir = join(ctx.root, 'outside-pages-target');
  mkdirSync(outsideDir);
  writeFileSync(join(outsideDir, 'outside-only.txt'), 'outside-untouched');
  const stage = makeManualStage(ctx, { size: 48, name: '.pages-stage.leaf-swap' });
  let planted = false;
  assert.throws(
    () =>
      publishBundle({
        repoRoot: ctx.repo,
        stageDir: stage,
        wasmOptVersion: 'wasm-opt version 133 (version_133)',
        hooks: {
          beforeNewPagesRename: () => {
            planted = true;
            symlinkSync(outsideDir, ctx.pages);
          },
        },
      }),
    /unexpectedly occupied|ERR_PUBLISH_TARGET/,
  );
  assert.equal(planted, true);
  assert.deepEqual(snapshotPages(ctx.pages), oldPages);
  assert.equal(readFileSync(ctx.report, 'utf8'), oldReportText);
  assert.equal(lstatSync(ctx.report, { bigint: true }).ino, oldReportIno);
  assert.deepEqual(readdirSync(outsideDir), ['outside-only.txt']);
  assert.equal(readFileSync(join(outsideDir, 'outside-only.txt'), 'utf8'), 'outside-untouched');
  assert.deepEqual(ownedLeftovers(ctx), [], 'no stranded pages backup or temp files');
  assert.equal(existsSync(stage), true);
  assert.equal(readFileSync(join(stage, 'd2s_web_bg.wasm')).length, 48);
  rmSync(stage, { recursive: true, force: true });
});

test('real directory planted at artifacts/pages after backup is quarantined and old pages restored', { skip: SKIP }, (t) => {
  const ctx = makePriorPublication(t, 'pages-leaf-dir');
  const oldPages = snapshotPages(ctx.pages);
  const oldReportText = readFileSync(ctx.report, 'utf8');
  const stage = makeManualStage(ctx, { size: 48, name: '.pages-stage.dir-swap' });
  assert.throws(
    () =>
      publishBundle({
        repoRoot: ctx.repo,
        stageDir: stage,
        wasmOptVersion: 'wasm-opt version 133 (version_133)',
        hooks: {
          beforeNewPagesRename: () => {
            mkdirSync(ctx.pages);
            writeFileSync(join(ctx.pages, 'unrelated.txt'), 'unrelated');
          },
        },
      }),
    /ERR_PUBLISH_TARGET|unexpectedly occupied/,
  );
  assert.deepEqual(snapshotPages(ctx.pages), oldPages);
  assert.equal(readFileSync(ctx.report, 'utf8'), oldReportText);
  const quarantined = readdirSync(ctx.artifacts).filter((name) => name.startsWith('.pages-quarantine.'));
  assert.equal(quarantined.length, 1);
  assert.equal(readFileSync(join(ctx.artifacts, quarantined[0], 'unrelated.txt'), 'utf8'), 'unrelated');
  assert.ok(!readdirSync(ctx.artifacts).some((name) => name.startsWith('.pages-prev.')));
  assert.ok(!readdirSync(ctx.artifacts).some((name) => name.startsWith('.pages-report')));
  rmSync(join(ctx.artifacts, quarantined[0]), { recursive: true, force: true });
  rmSync(stage, { recursive: true, force: true });
});

test('redirecting artifacts parent path to an outside symlink before pages swap fails with no outside writes', { skip: SKIP }, (t) => {
  const ctx = makePriorPublication(t, 'parent-redirect');
  const oldPages = snapshotPages(ctx.pages);
  const oldReportText = readFileSync(ctx.report, 'utf8');
  const away = join(ctx.root, 'artifacts-moved-away');
  const outsideDir = join(ctx.root, 'outside-artifacts-target');
  mkdirSync(outsideDir);
  writeFileSync(join(outsideDir, 'outside-only.txt'), 'outside-untouched');
  const stage = makeManualStage(ctx, { size: 48, name: '.pages-stage.parent-swap' });
  const origCwd = process.cwd();
  assert.throws(
    () =>
      publishBundle({
        repoRoot: ctx.repo,
        stageDir: stage,
        wasmOptVersion: 'wasm-opt version 133 (version_133)',
        hooks: {
          beforePagesSwap: () => {
            renameSync(ctx.artifacts, away);
            symlinkSync(outsideDir, ctx.artifacts);
          },
        },
      }),
    /ERR_PUBLISH_PATH|redirected|replaced/,
  );
  assert.equal(process.cwd(), origCwd, 'publishBundle must restore the process cwd');
  // Outside tree must contain no writes, temp files, backups, reports or pages.
  assert.deepEqual(readdirSync(outsideDir), ['outside-only.txt']);
  assert.equal(readFileSync(join(outsideDir, 'outside-only.txt'), 'utf8'), 'outside-untouched');
  // The pinned original artifacts directory (now at the hook's renamed path)
  // still holds the untouched prior publication and report, with no leftovers.
  assert.deepEqual(snapshotPages(join(away, 'pages')), oldPages);
  assert.equal(readFileSync(join(away, 'cloudflare-pages-size-report.json'), 'utf8'), oldReportText);
  const awayEntries = readdirSync(away).sort();
  // Only the test-owned staged bundle plus the untouched prior publication and
  // report remain; publishBundle wrote no backups/temps into either tree.
  assert.deepEqual(awayEntries, ['.pages-stage.parent-swap', 'cloudflare-pages-size-report.json', 'pages']);
  assert.equal(existsSync(join(ctx.artifacts, 'pages')), false);
});

test('replacing the previous report with a different regular file before report rename is rejected and restores the guarded original', { skip: SKIP }, (t) => {
  const ctx = makePriorPublication(t, 'report-hijack-regular');
  const oldPages = snapshotPages(ctx.pages);
  const oldReportText = readFileSync(ctx.report, 'utf8');
  const oldReportInfo = lstatSync(ctx.report, { bigint: true });
  const stage = makeManualStage(ctx, { size: 48, name: '.pages-stage.report-hijack' });
  assert.throws(
    () =>
      publishBundle({
        repoRoot: ctx.repo,
        stageDir: stage,
        wasmOptVersion: 'wasm-opt version 133 (version_133)',
        hooks: {
          beforeReportRename: () => {
            rmSync(ctx.report);
            writeFileSync(ctx.report, '{"hijacked":true}\n');
          },
        },
      }),
    /ERR_JSON_PATH|identity changed/,
  );
  assert.deepEqual(snapshotPages(ctx.pages), oldPages);
  const restored = lstatSync(ctx.report, { bigint: true });
  assert.equal(restored.isFile(), true);
  assert.equal(restored.isSymbolicLink(), false);
  assert.equal(restored.ino, oldReportInfo.ino, 'original previous-report inode must be restored');
  assert.equal(readFileSync(ctx.report, 'utf8'), oldReportText);
  const quarantined = readdirSync(ctx.artifacts).filter((name) => name.startsWith('.pages-quarantine.'));
  assert.equal(quarantined.length, 1);
  assert.equal(readFileSync(join(ctx.artifacts, quarantined[0]), 'utf8'), '{"hijacked":true}\n');
  assert.ok(!readdirSync(ctx.artifacts).some((name) => name.startsWith('.pages-report')));
  assert.ok(!readdirSync(ctx.artifacts).some((name) => name.startsWith('.pages-prev.')));
  rmSync(join(ctx.artifacts, quarantined[0]), { force: true });
  rmSync(stage, { recursive: true, force: true });
});


test('missing prior bundle with a symlink planted at pages rolls back to absence without touching outside target', { skip: SKIP }, (t) => {
  const ctx = makeFakeRepo(t, 'missing-prior-leaf');
  mkdirSync(ctx.artifacts);
  const outsideDir = join(ctx.root, 'outside-pages-target');
  mkdirSync(outsideDir);
  writeFileSync(join(outsideDir, 'outside-only.txt'), 'outside-untouched');
  const stage = makeManualStage(ctx, { size: 32, name: '.pages-stage.first-leaf' });
  assert.throws(
    () =>
      publishBundle({
        repoRoot: ctx.repo,
        stageDir: stage,
        wasmOptVersion: 'wasm-opt version 133 (version_133)',
        hooks: { beforeNewPagesRename: () => { symlinkSync(outsideDir, ctx.pages); } },
      }),
    /ERR_PUBLISH_TARGET|unexpectedly occupied/,
  );
  assert.equal(existsSync(ctx.pages), false);
  assert.equal(existsSync(ctx.report), false);
  assert.deepEqual(readdirSync(outsideDir), ['outside-only.txt']);
  assert.equal(readFileSync(join(outsideDir, 'outside-only.txt'), 'utf8'), 'outside-untouched');
  assert.deepEqual(readdirSync(ctx.artifacts), ['.pages-stage.first-leaf']);
  rmSync(stage, { recursive: true, force: true });
});

test('redirecting artifacts parent path after pages swap fails and rolls back under pinned cwd with no outside writes', { skip: SKIP }, (t) => {
  const ctx = makePriorPublication(t, 'parent-redirect-late');
  const oldPages = snapshotPages(ctx.pages);
  const oldReportText = readFileSync(ctx.report, 'utf8');
  const away = join(ctx.root, 'artifacts-moved-after-swap');
  const outsideDir = join(ctx.root, 'outside-artifacts-late');
  mkdirSync(outsideDir);
  writeFileSync(join(outsideDir, 'outside-only.txt'), 'outside-untouched');
  const stage = makeManualStage(ctx, { size: 48, name: '.pages-stage.parent-late' });
  assert.throws(
    () =>
      publishBundle({
        repoRoot: ctx.repo,
        stageDir: stage,
        wasmOptVersion: 'wasm-opt version 133 (version_133)',
        hooks: {
          afterPagesSwap: () => {
            renameSync(ctx.artifacts, away);
            symlinkSync(outsideDir, ctx.artifacts);
          },
        },
      }),
    /ERR_PUBLISH_PATH|redirected|replaced/,
  );
  assert.deepEqual(readdirSync(outsideDir), ['outside-only.txt']);
  assert.equal(readFileSync(join(outsideDir, 'outside-only.txt'), 'utf8'), 'outside-untouched');
  // Rollback ran relative to the pinned artifacts cwd (now at `away`):
  // previous pages/report restored and the failed stage restored for cleanup.
  assert.deepEqual(snapshotPages(join(away, 'pages')), oldPages);
  assert.equal(readFileSync(join(away, 'cloudflare-pages-size-report.json'), 'utf8'), oldReportText);
  assert.deepEqual(readdirSync(away).sort(), ['.pages-stage.parent-late', 'cloudflare-pages-size-report.json', 'pages']);
  assert.equal(readFileSync(join(away, '.pages-stage.parent-late', 'd2s_web_bg.wasm')).length, 48);
});


test('pages moved aside and symlinked to an outside valid bundle before report rename fails and restores old publication', { skip: SKIP }, (t) => {
  const ctx = makePriorPublication(t, 'pages-outside-bundle');
  const oldPages = snapshotPages(ctx.pages);
  const oldReportText = readFileSync(ctx.report, 'utf8');
  const oldReportInfo = lstatSync(ctx.report, { bigint: true });
  const outsideBundle = join(ctx.root, 'outside-valid-bundle');
  // Valid static bundle with a DIFFERENT wasm hash.
  mkdirSync(outsideBundle);
  writeFileSync(join(outsideBundle, 'index.html'), readFileSync(REAL_INDEX));
  writeFileSync(
    join(outsideBundle, 'd2s_web.js'),
    'const wasmUrl = new URL("d2s_web_bg.wasm", import.meta.url);\nexport default wasmUrl;\n',
  );
  const outsideWasm = Buffer.alloc(56, 0x22);
  for (let i = 0; i < WASM_MAGIC.length; i += 1) outsideWasm[i] = WASM_MAGIC[i];
  writeFileSync(join(outsideBundle, 'd2s_web_bg.wasm'), outsideWasm);
  const outsideBefore = {};
  for (const name of readdirSync(outsideBundle)) {
    outsideBefore[name] = sha256File(join(outsideBundle, name));
  }
  const stage = makeManualStage(ctx, { size: 48, name: '.pages-stage.outside-late' });
  const movedNewBundle = join(ctx.root, 'new-bundle-moved-by-hook');
  assert.throws(
    () =>
      publishBundle({
        repoRoot: ctx.repo,
        stageDir: stage,
        wasmOptVersion: 'wasm-opt version 133 (version_133)',
        hooks: {
          beforeReportRename: () => {
            renameSync(ctx.pages, movedNewBundle);
            symlinkSync(outsideBundle, ctx.pages);
          },
        },
      }),
    /ERR_PUBLISH_TARGET|replaced or moved|replaced during publication/,
  );
  // Prior pages/report restored byte-for-byte at their original inodes.
  assert.deepEqual(snapshotPages(ctx.pages), oldPages);
  assert.equal(lstatSync(ctx.pages).isSymbolicLink(), false);
  const restoredReport = lstatSync(ctx.report, { bigint: true });
  assert.equal(restoredReport.ino, oldReportInfo.ino);
  assert.equal(readFileSync(ctx.report, 'utf8'), oldReportText);
  // Outside valid bundle is untouched; its distinct wasm hash never replaced
  // the published report (no success with mismatched report hashes).
  const outsideAfter = {};
  for (const name of readdirSync(outsideBundle)) {
    outsideAfter[name] = sha256File(join(outsideBundle, name));
  }
  assert.deepEqual(outsideAfter, outsideBefore);
  const reportText = readFileSync(ctx.report, 'utf8');
  assert.ok(!reportText.includes(sha256File(join(outsideBundle, 'd2s_web_bg.wasm'))));
  // Hook moved the new bundle aside; it is left where the hook moved it, not
  // mixed into restored pages.
  assert.equal(existsSync(movedNewBundle), true);
  assert.deepEqual(ownedLeftovers(ctx), []);
  rmSync(stage, { recursive: true, force: true });
  rmSync(movedNewBundle, { recursive: true, force: true });
});

test('pages replaced with a real outside valid bundle before report rename fails without success or mixed report', { skip: SKIP }, (t) => {
  const ctx = makePriorPublication(t, 'pages-outside-real-bundle');
  const oldPages = snapshotPages(ctx.pages);
  const oldReportText = readFileSync(ctx.report, 'utf8');
  const outsideBundle = join(ctx.root, 'outside-valid-real-bundle');
  mkdirSync(outsideBundle);
  writeFileSync(join(outsideBundle, 'index.html'), readFileSync(REAL_INDEX));
  writeFileSync(
    join(outsideBundle, 'd2s_web.js'),
    'const wasmUrl = new URL("d2s_web_bg.wasm", import.meta.url);\nexport default wasmUrl;\n',
  );
  const outsideWasm = Buffer.alloc(60, 0x33);
  for (let i = 0; i < WASM_MAGIC.length; i += 1) outsideWasm[i] = WASM_MAGIC[i];
  writeFileSync(join(outsideBundle, 'd2s_web_bg.wasm'), outsideWasm);
  const outsideHash = sha256File(join(outsideBundle, 'd2s_web_bg.wasm'));
  const stage = makeManualStage(ctx, { size: 48, name: '.pages-stage.outside-real' });
  const movedNewBundle = join(ctx.root, 'new-bundle-moved-by-hook-real');
  assert.throws(
    () =>
      publishBundle({
        repoRoot: ctx.repo,
        stageDir: stage,
        wasmOptVersion: 'wasm-opt version 133 (version_133)',
        hooks: {
          beforeReportRename: () => {
            renameSync(ctx.pages, movedNewBundle);
            renameSync(outsideBundle, ctx.pages);
          },
        },
      }),
    /ERR_PUBLISH_TARGET|replaced or moved|replaced during publication/,
  );
  assert.deepEqual(snapshotPages(ctx.pages), oldPages);
  assert.equal(readFileSync(ctx.report, 'utf8'), oldReportText);
  assert.ok(!readFileSync(ctx.report, 'utf8').includes(outsideHash));
  // The hook moved the outside bundle into artifacts/pages; rollback
  // quarantined that unknown directory safely (not deleted) so its content is
  // recoverable, and old pages are restored.
  const quarantined = readdirSync(ctx.artifacts).filter((name) => name.startsWith('.pages-quarantine.'));
  assert.equal(quarantined.length, 1);
  assert.equal(sha256File(join(ctx.artifacts, quarantined[0], 'd2s_web_bg.wasm')), outsideHash);
  rmSync(join(ctx.artifacts, quarantined[0]), { recursive: true, force: true });
  rmSync(stage, { recursive: true, force: true });
  rmSync(movedNewBundle, { recursive: true, force: true });
});

test('redirecting artifacts parent path before report rename fails with no outside writes and rolls back under pinned dir', { skip: SKIP }, (t) => {
  const ctx = makePriorPublication(t, 'parent-redirect-report');
  const oldPages = snapshotPages(ctx.pages);
  const oldReportText = readFileSync(ctx.report, 'utf8');
  const away = join(ctx.root, 'artifacts-moved-before-report');
  const outsideDir = join(ctx.root, 'outside-parent-report');
  mkdirSync(outsideDir);
  writeFileSync(join(outsideDir, 'outside-only.txt'), 'outside-untouched');
  const stage = makeManualStage(ctx, { size: 48, name: '.pages-stage.parent-report' });
  assert.throws(
    () =>
      publishBundle({
        repoRoot: ctx.repo,
        stageDir: stage,
        wasmOptVersion: 'wasm-opt version 133 (version_133)',
        hooks: {
          beforeReportRename: () => {
            renameSync(ctx.artifacts, away);
            symlinkSync(outsideDir, ctx.artifacts);
          },
        },
      }),
    /ERR_PUBLISH_PATH|redirected|replaced/,
  );
  assert.deepEqual(readdirSync(outsideDir), ['outside-only.txt']);
  assert.equal(readFileSync(join(outsideDir, 'outside-only.txt'), 'utf8'), 'outside-untouched');
  assert.deepEqual(snapshotPages(join(away, 'pages')), oldPages);
  assert.equal(readFileSync(join(away, 'cloudflare-pages-size-report.json'), 'utf8'), oldReportText);
  assert.deepEqual(readdirSync(away).sort(), ['.pages-stage.parent-report', 'cloudflare-pages-size-report.json', 'pages']);
  assert.equal(existsSync(join(ctx.artifacts, 'pages')), false);
});

test('late report symlink after report rename is rejected without reading outside target and old report restored', { skip: SKIP }, (t) => {
  const ctx = makePriorPublication(t, 'late-report-symlink-after');
  const oldPages = snapshotPages(ctx.pages);
  const oldReportText = readFileSync(ctx.report, 'utf8');
  const oldReportInfo = lstatSync(ctx.report, { bigint: true });
  const outsideDir = join(ctx.root, 'outside-late-report');
  mkdirSync(outsideDir);
  const outsideTarget = join(outsideDir, 'outside-secret.json');
  writeFileSync(outsideTarget, 'OUTSIDE-SECRET-REPORT-CONTENT');
  const outsideBefore = sha256File(outsideTarget);
  const stage = makeManualStage(ctx, { size: 48, name: '.pages-stage.late-after-report' });
  assert.throws(
    () =>
      publishBundle({
        repoRoot: ctx.repo,
        stageDir: stage,
        wasmOptVersion: 'wasm-opt version 133 (version_133)',
        hooks: {
          afterReportRename: () => {
            rmSync(ctx.report);
            symlinkSync(outsideTarget, ctx.report);
          },
        },
      }),
    /ERR_PUBLISH_REPORT|replaced|changed|record/,
  );
  assert.deepEqual(snapshotPages(ctx.pages), oldPages);
  const restored = lstatSync(ctx.report, { bigint: true });
  assert.equal(restored.isSymbolicLink(), false);
  assert.equal(restored.isFile(), true);
  assert.equal(restored.ino, oldReportInfo.ino);
  assert.equal(readFileSync(ctx.report, 'utf8'), oldReportText);
  assert.equal(sha256File(outsideTarget), outsideBefore);
  assert.equal(readFileSync(outsideTarget, 'utf8'), 'OUTSIDE-SECRET-REPORT-CONTENT');
  assert.deepEqual(ownedLeftovers(ctx), []);
  assert.equal(existsSync(stage), true);
  rmSync(stage, { recursive: true, force: true });
});

test('previous report mode 0600 is preserved on rollback while a successful new report is mode 0644', { skip: SKIP }, (t) => {
  const ctx = makePriorPublication(t, 'report-mode');
  chmodSync(ctx.report, 0o600);
  const oldReportInfo = lstatSync(ctx.report, { bigint: true });
  const oldReportText = readFileSync(ctx.report, 'utf8');
  const oldPages = snapshotPages(ctx.pages);
  const failingStage = makeManualStage(ctx, { size: 48, name: '.pages-stage.mode-fail' });
  assert.throws(
    () =>
      publishBundle({
        repoRoot: ctx.repo,
        stageDir: failingStage,
        wasmOptVersion: 'wasm-opt version 133 (version_133)',
        hooks: {
          beforeReportRename: () => {
            rmSync(ctx.report);
            writeFileSync(ctx.report, '{"hijacked":true}\n');
            chmodSync(ctx.report, 0o644);
          },
        },
      }),
    /ERR_JSON_PATH|identity changed/,
  );
  assert.equal(lstatSync(ctx.report, { bigint: true }).ino, oldReportInfo.ino);
  assert.equal(lstatSync(ctx.report).mode & 0o777, 0o600);
  assert.equal(readFileSync(ctx.report, 'utf8'), oldReportText);
  assert.deepEqual(snapshotPages(ctx.pages), oldPages);
  const quarantined = readdirSync(ctx.artifacts).filter((name) => name.startsWith('.pages-quarantine.'));
  assert.equal(quarantined.length, 1);
  rmSync(join(ctx.artifacts, quarantined[0]), { force: true });
  rmSync(failingStage, { recursive: true, force: true });

  const okStage = makeManualStage(ctx, { size: 48, name: '.pages-stage.mode-ok' });
  const ok = publishBundle({
    repoRoot: ctx.repo,
    stageDir: okStage,
    wasmOptVersion: 'wasm-opt version 133 (version_133)',
  });
  assert.equal(ok.report.withinLimit, true);
  assert.equal(lstatSync(ctx.report).mode & 0o777, 0o644);
  assert.deepEqual(ownedLeftovers(ctx), []);
});


test('missing Python or failed dir_fd preflight fails build.sh before compiling', { skip: SKIP }, (t) => {
  const ctx = makeFakeRepo(t, 'python-preflight');
  const marker = join(ctx.root, 'cargo-was-invoked');
  const falsePython = runBuild(ctx, [], {
    env: { D2S_PYTHON: '/usr/bin/false', FAKE_CARGO_MARKER: marker },
  });
  assert.equal(falsePython.status, 1);
  assert.match(falsePython.stderr, /Python dir_fd preflight failed/);
  assert.equal(existsSync(marker), false);
  assert.equal(existsSync(ctx.artifacts), false);

  const missingPython = runBuild(ctx, [], {
    env: { D2S_PYTHON: '/definitely/no/such/python', FAKE_CARGO_MARKER: marker },
  });
  assert.equal(missingPython.status, 1);
  assert.match(missingPython.stderr, /Python 3 with stdlib dir_fd support is required/);
  assert.equal(existsSync(marker), false);
  assert.equal(existsSync(ctx.artifacts), false);
});


test('publishBundle refuses an external staged bundle path with a matching basename', { skip: SKIP }, (t) => {
  const ctx = makePriorPublication(t, 'external-stage');
  const oldPages = snapshotPages(ctx.pages);
  const oldReport = readFileSync(ctx.report, 'utf8');
  const externalParent = join(ctx.root, 'elsewhere');
  mkdirSync(externalParent, { recursive: true });
  const externalStage = makeManualStage({ ...ctx, artifacts: externalParent }, {
    size: 48,
    name: '.pages-stage.external',
  });
  // Also place a same-named directory inside artifacts; the external path must
  // still be rejected and must never select the artifacts entry by basename.
  const internalDecoy = join(ctx.artifacts, '.pages-stage.external');
  mkdirSync(internalDecoy);
  writeFileSync(join(internalDecoy, 'index.html'), readFileSync(REAL_INDEX));
  writeFileSync(
    join(internalDecoy, 'd2s_web.js'),
    'const wasmUrl = new URL("d2s_web_bg.wasm", import.meta.url);\nexport default wasmUrl;\n',
  );
  const wasm = Buffer.alloc(40);
  for (let i = 0; i < WASM_MAGIC.length; i += 1) wasm[i] = WASM_MAGIC[i];
  writeFileSync(join(internalDecoy, 'd2s_web_bg.wasm'), wasm);
  assert.throws(
    () =>
      publishBundle({
        repoRoot: ctx.repo,
        stageDir: externalStage,
        wasmOptVersion: 'wasm-opt version 133 (version_133)',
      }),
    /ERR_PUBLISH_PATH|directly inside the validated repository artifacts/,
  );
  assert.deepEqual(snapshotPages(ctx.pages), oldPages);
  assert.equal(readFileSync(ctx.report, 'utf8'), oldReport);
  assert.equal(readdirSync(externalParent).includes('pages'), false);
  assert.deepEqual(ownedLeftovers(ctx), []);
  rmSync(externalStage, { recursive: true, force: true });
  rmSync(internalDecoy, { recursive: true, force: true });
});

test('redirecting a repository ancestor directory to an outside symlink before pages swap fails with no outside writes', { skip: SKIP }, (t) => {
  const ctx = makePriorPublication(t, 'ancestor-redirect');
  const oldPages = snapshotPages(ctx.pages);
  const oldReport = readFileSync(ctx.report, 'utf8');
  const repoMoved = join(ctx.root, 'repo-moved-ancestor');
  const outsideDir = join(ctx.root, 'outside-ancestor');
  mkdirSync(outsideDir);
  writeFileSync(join(outsideDir, 'outside-only.txt'), 'outside-untouched');
  const stage = makeManualStage(ctx, { size: 48, name: '.pages-stage.ancestor' });
  assert.throws(
    () =>
      publishBundle({
        repoRoot: ctx.repo,
        stageDir: stage,
        wasmOptVersion: 'wasm-opt version 133 (version_133)',
        hooks: {
          beforePagesSwap: () => {
            renameSync(ctx.repo, repoMoved);
            symlinkSync(repoMoved, ctx.repo);
          },
        },
      }),
    /ERR_PUBLISH_PATH|ancestor|replaced or redirected/,
  );
  assert.deepEqual(readdirSync(outsideDir), ['outside-only.txt']);
  assert.equal(readFileSync(join(outsideDir, 'outside-only.txt'), 'utf8'), 'outside-untouched');
  // Original pinned artifacts tree (now at the moved repository path) keeps
  // the prior publication/report/stage untouched; rollback ran under pinned fd.
  assert.deepEqual(snapshotPages(join(repoMoved, 'artifacts', 'pages')), oldPages);
  assert.equal(
    readFileSync(join(repoMoved, 'artifacts', 'cloudflare-pages-size-report.json'), 'utf8'),
    oldReport,
  );
  assert.deepEqual(
    readdirSync(join(repoMoved, 'artifacts')).sort(),
    ['.pages-stage.ancestor', 'cloudflare-pages-size-report.json', 'pages'],
  );
  assert.equal(lstatSync(ctx.repo).isSymbolicLink(), true);
  rmSync(join(repoMoved, 'artifacts', '.pages-stage.ancestor'), { recursive: true, force: true });
});

test('missing or mismatched pinned parser dependencies fail build.sh before compiling', { skip: SKIP }, (t) => {
  const ctx = makeFakeRepo(t, 'parser-preflight');
  const marker = join(ctx.root, 'cargo-was-invoked');
  rmSync(join(ctx.repo, 'tools', 'cloudflare-pages', 'node_modules'), { recursive: true, force: true });
  const missing = runBuild(ctx, [], { env: { FAKE_CARGO_MARKER: marker } });
  assert.equal(missing.status, 1);
  assert.match(missing.stderr, /pinned parser preflight failed/);
  assert.equal(existsSync(marker), false);
  assert.equal(existsSync(ctx.artifacts), false);

  const wrong = makeFakeRepo(t, 'parser-preflight-wrong');
  const pkgPath = join(wrong.repo, 'tools', 'cloudflare-pages', 'node_modules', 'acorn', 'package.json');
  const pkg = JSON.parse(readFileSync(pkgPath, 'utf8'));
  pkg.version = '8.0.0';
  writeFileSync(pkgPath, JSON.stringify(pkg));
  const mismatch = runBuild(wrong, [], { env: { FAKE_CARGO_MARKER: marker } });
  assert.equal(mismatch.status, 1);
  assert.match(mismatch.stderr, /pinned parser preflight failed/);
  assert.equal(existsSync(marker), false);
  assert.equal(existsSync(wrong.artifacts), false);
});
