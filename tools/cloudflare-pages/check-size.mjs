#!/usr/bin/env node
// Fail-closed static-asset budget checker for the Cloudflare Pages output
// directory produced by `tools/cloudflare-pages/build.sh`.
//
// This tool is intentionally dependency-free (Node built-ins only). It never
// executes, imports or JavaScript-evaluates anything inside the scanned root.
// It reads every regular file under `--root` recursively, fails on symlinks,
// non-regular entries and unreadable files, enforces an immutable hard
// per-file cap of 25 MiB (26,214,400 uncompressed on-disk bytes) and a
// 20,000-file deployment count gate, and validates that the required static
// entry points actually exist, are non-empty and have matching content
// (HTML -> ./d2s_web.js, JS glue -> matching *_bg.wasm, real wasm magic).
//
// There is deliberately no environment override, no ignore list, no
// compression-ratio accounting and no "best effort" mode. `--warn-bytes` can
// only lower an advisory warning threshold below the hard cap; it cannot raise
// or bypass the cap. A failure exits non-zero with a typed error code naming
// the relative file and its exact byte count where one exists.
//
// Usage:
//   node tools/cloudflare-pages/check-size.mjs --root <dir>
//        [--json <report.json>] [--warn-bytes <n>]
//        [--wasm-opt-version <diagnostic version string>]
//
// Exit codes: 0 = every check passed; 1 = scan/budget/entry violation;
// 2 = invalid arguments, unsafe/missing root or unwritable report path.

import { createHash, randomBytes } from 'node:crypto';
import {
  constants as fsConstants,
  closeSync,
  fstatSync,
  lstatSync,
  openSync,
  readSync,
  readdirSync,
  realpathSync,
  renameSync,
  statSync,
  unlinkSync,
  writeFileSync,
} from 'node:fs';
import { basename, dirname, isAbsolute, join, relative, resolve, sep } from 'node:path';
import { fileURLToPath } from 'node:url';

/** Hard uncompressed per-file limit: 25 MiB. Never configurable by env or CLI. */
export const HARD_CAP_BYTES = 25 * 1024 * 1024; // 26_214_400
/** Cloudflare Pages per-deployment file-count limit. Never configurable. */
export const MAX_FILE_COUNT = 20_000;
/** Report schema identifier. */
export const REPORT_SCHEMA = 'd2s-cloudflare-pages-size-report-v1';
/** Fixed static entry points required in the output directory. */
export const REQUIRED_ENTRIES = Object.freeze({
  html: 'index.html',
  js: 'd2s_web.js',
  wasm: 'd2s_web_bg.wasm',
});

const MAX_DEPTH = 64;
const READ_CHUNK_BYTES = 1024 * 1024;
const WASM_HEADER = Buffer.from([0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00]);
const SLASH = Buffer.from('/');
const DOT = Buffer.from('.');
const DOTDOT = Buffer.from('..');
const WASM_OPT_VERSION_PATTERN = /^[A-Za-z0-9 .()_+:-]{1,96}$/;
const utf8Fatal = new TextDecoder('utf-8', { fatal: true });

/** Typed failure for argument/path problems (exit code 2). */
export class CheckError extends Error {
  constructor(code, message) {
    super(message);
    this.name = 'CheckError';
    this.code = code;
  }
}

/** Makes a relative filename safe for one-line human output (no raw controls). */
export function safeDisplay(value) {
  const quoted = JSON.stringify(value);
  return quoted.replace(/[^\x20-\x7e]/g, (ch) => {
    const cp = ch.codePointAt(0);
    return `\\u${cp.toString(16).padStart(4, '0')}`;
  });
}

function fsFailureCode(error) {
  return error && typeof error === 'object' && typeof error.code === 'string'
    ? error.code
    : 'IO error';
}

function parseNonNegativeInteger(text, flag) {
  if (!/^\d+$/.test(text)) {
    throw new CheckError('ERR_ARGS', `${flag} requires a non-negative base-10 integer`);
  }
  const value = Number(text);
  if (!Number.isSafeInteger(value)) {
    throw new CheckError('ERR_ARGS', `${flag} is out of range`);
  }
  return value;
}

/**
 * Parses CLI arguments. Unknown flags, duplicate flags, missing values and
 * positional arguments are rejected; there is no `=` form and no `--root`
 * default so an invocation cannot silently scan an unintended directory.
 */
export function parseCliArgs(argv) {
  const values = { root: null, json: null, warnBytes: null, wasmOptVersion: null };
  const seen = new Set();
  const flags = new Map([
    ['--root', 'root'],
    ['--json', 'json'],
    ['--warn-bytes', 'warnBytes'],
    ['--wasm-opt-version', 'wasmOptVersion'],
  ]);
  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index];
    const key = flags.get(arg);
    if (key === undefined) {
      throw new CheckError(
        'ERR_ARGS',
        `unknown or positional argument ${safeDisplay(String(arg))}; usage: --root <dir> [--json <report.json>] [--warn-bytes <n>] [--wasm-opt-version <text>]`,
      );
    }
    if (seen.has(key)) {
      throw new CheckError('ERR_ARGS', `duplicate argument ${arg}`);
    }
    seen.add(key);
    const next = argv[index + 1];
    if (next === undefined || next === '' || next.startsWith('--')) {
      throw new CheckError('ERR_ARGS', `${arg} requires a value`);
    }
    index += 1;
    if (key === 'warnBytes') {
      const value = parseNonNegativeInteger(next, arg);
      if (value > HARD_CAP_BYTES) {
        throw new CheckError(
          'ERR_ARGS',
          `${arg} must not exceed the immutable hard cap of ${HARD_CAP_BYTES} bytes`,
        );
      }
      values.warnBytes = value;
    } else if (key === 'wasmOptVersion') {
      if (!WASM_OPT_VERSION_PATTERN.test(next)) {
        throw new CheckError(
          'ERR_ARGS',
          `${arg} must be a short printable diagnostic version string without paths`,
        );
      }
      values.wasmOptVersion = next;
    } else {
      values[key] = next;
    }
  }
  if (values.root === null) {
    throw new CheckError('ERR_ARGS', '--root <dir> is required');
  }
  return values;
}

/**
 * Validates the scanned root: it must exist, be a real directory (not a
 * symlink itself) and must not resolve to a filesystem root. The returned
 * `real` path has ancestor symlinks resolved (for example /tmp on macOS) and
 * is used for all containment decisions.
 */
export function validateRoot(rootArg, cwd) {
  if (typeof rootArg !== 'string' || rootArg.length === 0 || rootArg.includes('\0')) {
    throw new CheckError('ERR_ROOT_MISSING', '--root requires a non-empty directory path');
  }
  const resolved = resolve(cwd, rootArg);
  let info;
  try {
    info = lstatSync(resolved);
  } catch {
    throw new CheckError('ERR_ROOT_MISSING', '--root directory does not exist or cannot be inspected');
  }
  if (info.isSymbolicLink()) {
    throw new CheckError('ERR_ROOT_SYMLINK', '--root must not be a symbolic link');
  }
  if (!info.isDirectory()) {
    throw new CheckError('ERR_ROOT_NOT_DIR', '--root must be a regular directory');
  }
  let real;
  try {
    real = realpathSync(resolved);
  } catch {
    throw new CheckError('ERR_ROOT_MISSING', '--root directory could not be resolved');
  }
  let realInfo;
  try {
    realInfo = statSync(real);
  } catch {
    throw new CheckError('ERR_ROOT_MISSING', '--root directory could not be inspected');
  }
  if (!realInfo.isDirectory()) {
    throw new CheckError('ERR_ROOT_NOT_DIR', '--root must resolve to a regular directory');
  }
  const rootOfFs = resolve(real, sep);
  if (real === rootOfFs || resolve(real, '..') === real) {
    throw new CheckError('ERR_ROOT_UNSAFE', '--root must not be a filesystem root');
  }
  return { resolved, real };
}

/**
 * Encodes a relative path built from raw directory-entry bytes into a safe
 * JSON/human record string. Valid UTF-8 segments are kept; segments that are
 * not valid UTF-8 are rendered byte-wise as `\xNN` escapes and flagged.
 */
function formatRelativePath(relBuf) {
  let out = '';
  let nonUtf8 = false;
  let start = 0;
  for (let index = 0; index <= relBuf.length; index += 1) {
    if (index === relBuf.length || relBuf[index] === 0x2f) {
      const segment = relBuf.subarray(start, index);
      try {
        out += utf8Fatal.decode(segment);
      } catch {
        nonUtf8 = true;
        for (const byte of segment) {
          if (byte >= 0x20 && byte <= 0x7e && byte !== 0x5c) {
            out += String.fromCharCode(byte);
          } else {
            out += `\\x${byte.toString(16).padStart(2, '0')}`;
          }
        }
      }
      if (index < relBuf.length) out += '/';
      start = index + 1;
    }
  }
  return { relativePath: out, nonUtf8 };
}

function isWasmRelativePath(relBuf) {
  if (relBuf.length < 5) return false;
  const tail = relBuf.subarray(relBuf.length - 5);
  return tail.equals(Buffer.from('.wasm'));
}

/**
 * Reads and hashes one regular file from an open `O_NOFOLLOW` descriptor.
 * The recorded byte count comes from reading the bytes that were hashed and
 * is cross-checked against `fstat`; the hard cap is checked first so an
 * oversized (possibly sparse) file is never read or hashed.
 */
function measureRegularFile(absBuf, relativePath, nonUtf8, lstatSize, wantText, isWasm) {
  const entry = {
    relativePath,
    bytes: lstatSize,
    sha256: null,
    nonUtf8,
    isWasm,
    textContent: null,
    wasmHead: null,
  };
  const violations = [];
  let fd;
  try {
    const flags = fsConstants.O_RDONLY | (fsConstants.O_NOFOLLOW ?? 0);
    fd = openSync(absBuf, flags);
  } catch (error) {
    violations.push({
      code: 'ERR_UNREADABLE_FILE',
      relativePath,
      bytes: lstatSize,
      message: `file could not be opened for reading (${fsFailureCode(error)})`,
    });
    return { entry, violations };
  }
  try {
    let fdInfo;
    try {
      fdInfo = fstatSync(fd);
    } catch (error) {
      violations.push({
        code: 'ERR_UNREADABLE_FILE',
        relativePath,
        bytes: lstatSize,
        message: `file metadata could not be read from the open descriptor (${fsFailureCode(error)})`,
      });
      return { entry, violations };
    }
    if (!fdInfo.isFile()) {
      violations.push({
        code: 'ERR_NON_REGULAR',
        relativePath,
        bytes: lstatSize,
        message: 'entry is not a regular file',
      });
      return { entry, violations };
    }
    const size = fdInfo.size;
    entry.bytes = size;
    if (size > HARD_CAP_BYTES) {
      violations.push({
        code: 'ERR_FILE_TOO_LARGE',
        relativePath,
        bytes: size,
        message: `uncompressed file is ${size} bytes, exceeding the ${HARD_CAP_BYTES}-byte per-file limit by ${size - HARD_CAP_BYTES} bytes`,
      });
      return { entry, violations };
    }
    const hash = createHash('sha256');
    const buffer = Buffer.allocUnsafe(READ_CHUNK_BYTES);
    const chunks = [];
    let prefix = Buffer.alloc(0);
    let total = 0;
    let readFailed = false;
    try {
      for (;;) {
        const count = readSync(fd, buffer, 0, buffer.length, null);
        if (count === 0) break;
        total += count;
        if (total > HARD_CAP_BYTES) {
          violations.push({
            code: 'ERR_FILE_TOO_LARGE',
            relativePath,
            bytes: total,
            message: `file grew beyond the ${HARD_CAP_BYTES}-byte per-file limit while being read`,
          });
          readFailed = true;
          break;
        }
        const slice = Buffer.from(buffer.subarray(0, count));
        hash.update(slice);
        if (isWasm && prefix.length < WASM_HEADER.length) {
          const need = WASM_HEADER.length - prefix.length;
          prefix = Buffer.concat([prefix, slice.subarray(0, Math.min(need, slice.length))]);
        }
        if (wantText) chunks.push(slice);
      }
    } catch (error) {
      violations.push({
        code: 'ERR_UNREADABLE_FILE',
        relativePath,
        bytes: total,
        message: `file could not be read (${fsFailureCode(error)})`,
      });
      readFailed = true;
    }
    if (!readFailed && total !== size) {
      violations.push({
        code: 'ERR_FILE_CHANGED',
        relativePath,
        bytes: total,
        message: `file size changed while being measured (expected ${size} bytes, read ${total})`,
      });
      readFailed = true;
    }
    if (readFailed) {
      entry.bytes = total;
      entry.sha256 = null;
      return { entry, violations };
    }
    entry.bytes = total;
    entry.sha256 = hash.digest('hex');
    if (wantText) entry.textContent = Buffer.concat(chunks);
    if (isWasm) entry.wasmHead = prefix;
    return { entry, violations };
  } finally {
    try {
      closeSync(fd);
    } catch {
      // Closing a descriptor that was already invalidated cannot change the scan.
    }
  }
}

function violationSort(left, right) {
  const a = left.relativePath ?? '';
  const b = right.relativePath ?? '';
  if (a !== b) return a < b ? -1 : 1;
  if (left.code !== right.code) return left.code < right.code ? -1 : 1;
  return 0;
}

/**
 * Scans a root directory fail-closed and returns the complete report object
 * plus violations. Exported for tests; the CLI wrapper is below.
 */
export function checkStaticDirectory(rootInfo, options = {}) {
  const { warnBytes = null, wasmOptVersion = null } = options;
  const rootReal = rootInfo.real;
  const filesInternal = [];
  const violations = [];
  const warnings = [];
  const seenDirectoryKeys = new Set();
  let aborted = false;
  let nonUtf8FileNameCount = 0;

  const addViolation = (violation) => {
    violations.push(violation);
  };

  const stack = [
    { absBuf: Buffer.from(rootReal, 'utf8'), relBuf: Buffer.alloc(0), depth: 0 },
  ];

  while (stack.length > 0 && !aborted) {
    const dir = stack.pop();
    let dirents;
    try {
      dirents = readdirSync(dir.absBuf, { withFileTypes: true, encoding: 'buffer' });
    } catch (error) {
      const formatted = dir.relBuf.length === 0 ? { relativePath: '.', nonUtf8: false } : formatRelativePath(dir.relBuf);
      addViolation({
        code: 'ERR_UNREADABLE_DIR',
        relativePath: formatted.relativePath,
        bytes: null,
        message: `directory could not be read (${fsFailureCode(error)})`,
      });
      continue;
    }
    // Deterministic order independent of filesystem enumeration order.
    dirents.sort((left, right) => Buffer.compare(left.name, right.name));
    const childDirs = [];
    for (const dirent of dirents) {
      if (aborted) break;
      const nameBuf = dirent.name;
      if (!Buffer.isBuffer(nameBuf)) {
        addViolation({
          code: 'ERR_UNSAFE_NAME',
          relativePath: null,
          bytes: null,
          message: 'filesystem returned a non-binary directory-entry name',
        });
        continue;
      }
      const relBuf = dir.relBuf.length === 0
        ? nameBuf
        : Buffer.concat([dir.relBuf, SLASH, nameBuf]);
      const nameIsUnsafe =
        nameBuf.length === 0 ||
        nameBuf.includes(0x00) ||
        nameBuf.includes(0x2f) ||
        nameBuf.includes(0x5c) ||
        nameBuf.equals(DOT) ||
        nameBuf.equals(DOTDOT);
      if (nameIsUnsafe) {
        const formatted = formatRelativePath(relBuf);
        addViolation({
          code: 'ERR_UNSAFE_NAME',
          relativePath: formatted.relativePath,
          bytes: null,
          message: 'directory-entry name contains a path separator, NUL or dot-segment',
        });
        continue;
      }
      const absBuf = Buffer.concat([dir.absBuf, Buffer.from(sep, 'utf8'), nameBuf]);
      const formatted = formatRelativePath(relBuf);
      if (formatted.nonUtf8) nonUtf8FileNameCount += 1;

      let info;
      try {
        info = lstatSync(absBuf);
      } catch (error) {
        addViolation({
          code: 'ERR_UNREADABLE_ENTRY',
          relativePath: formatted.relativePath,
          bytes: null,
          message: `entry metadata could not be read (${fsFailureCode(error)})`,
        });
        continue;
      }
      if (dirent.isSymbolicLink() || info.isSymbolicLink()) {
        addViolation({
          code: 'ERR_SYMLINK',
          relativePath: formatted.relativePath,
          bytes: null,
          message: 'symbolic links are not followed and are not allowed in the static output',
        });
        continue;
      }
      if (info.isDirectory()) {
        if (dirent.isSymbolicLink()) {
          // Already handled above; kept for clarity.
          continue;
        }
        if (dir.depth + 1 > MAX_DEPTH) {
          addViolation({
            code: 'ERR_DIR_DEPTH',
            relativePath: formatted.relativePath,
            bytes: null,
            message: `directory nesting exceeds the ${MAX_DEPTH}-level limit`,
          });
          continue;
        }
        // Guard against cycles through hard-linked directory structures that
        // are not symlinks (some platforms); track (dev, ino).
        const key = `${info.dev}:${info.ino}`;
        if (seenDirectoryKeys.has(key)) {
          addViolation({
            code: 'ERR_DIR_CYCLE',
            relativePath: formatted.relativePath,
            bytes: null,
            message: 'directory cycle detected',
          });
          continue;
        }
        seenDirectoryKeys.add(key);
        childDirs.push({ absBuf, relBuf, depth: dir.depth + 1 });
        continue;
      }
      if (!info.isFile()) {
        addViolation({
          code: 'ERR_NON_REGULAR',
          relativePath: formatted.relativePath,
          bytes: info.size,
          message: 'entry is not a regular file or directory (FIFO, socket or device)',
        });
        continue;
      }
      if (filesInternal.length >= MAX_FILE_COUNT) {
        addViolation({
          code: 'ERR_TOO_MANY_FILES',
          relativePath: formatted.relativePath,
          bytes: info.size,
          message: `more than ${MAX_FILE_COUNT} regular files found; enumeration stopped`,
        });
        aborted = true;
        break;
      }
      const isTopLevel = dir.relBuf.length === 0;
      const nameString = nameBuf.toString('latin1');
      const wantText =
        isTopLevel && (nameString === REQUIRED_ENTRIES.html || nameString === REQUIRED_ENTRIES.js);
      const isWasm = isWasmRelativePath(relBuf);
      const { entry, violations: fileViolations } = measureRegularFile(
        absBuf,
        formatted.relativePath,
        formatted.nonUtf8,
        info.size,
        wantText,
        isWasm,
      );
      filesInternal.push(entry);
      for (const violation of fileViolations) addViolation(violation);
      if (warnBytes !== null && entry.bytes > warnBytes) {
        warnings.push({
          code: 'WARN_FILE_OVER_WARN_THRESHOLD',
          relativePath: entry.relativePath,
          bytes: entry.bytes,
          message: `file is ${entry.bytes} bytes, above the advisory ${warnBytes}-byte warning threshold (hard cap ${HARD_CAP_BYTES} is unchanged)`,
        });
      }
    }
    // Push child directories in reverse sorted order so the LIFO stack visits
    // them in ascending name order.
    if (!aborted) {
      for (let index = childDirs.length - 1; index >= 0; index -= 1) {
        stack.push(childDirs[index]);
      }
    }
  }

  filesInternal.sort((left, right) => {
    if (left.relativePath !== right.relativePath) {
      return left.relativePath < right.relativePath ? -1 : 1;
    }
    return left.nonUtf8 === right.nonUtf8 ? 0 : left.nonUtf8 ? 1 : -1;
  });

  const byPath = new Map(filesInternal.map((file) => [file.relativePath, file]));

  // Validate real WebAssembly headers on every `.wasm` file (including any
  // future split static modules): magic + version must be present.
  for (const file of filesInternal) {
    if (!file.isWasm) continue;
    if (file.sha256 === null) continue; // unreadable/oversized already failed
    if (file.bytes === 0) {
      if (file.relativePath !== REQUIRED_ENTRIES.wasm) {
        addViolation({
          code: 'ERR_INVALID_WASM',
          relativePath: file.relativePath,
          bytes: 0,
          message: 'wasm file is empty and lacks a WebAssembly header',
        });
      }
      continue;
    }
    const head = file.wasmHead;
    if (
      head === null ||
      head.length < WASM_HEADER.length ||
      !head.equals(WASM_HEADER)
    ) {
      addViolation({
        code: 'ERR_INVALID_WASM',
        relativePath: file.relativePath,
        bytes: file.bytes,
        message: 'wasm file does not start with WebAssembly magic and version (00 61 73 6d 01 00 00 00)',
      });
    }
  }

  const requireEntry = (name, role) => {
    const file = byPath.get(name);
    if (file === undefined) {
      addViolation({
        code: 'ERR_MISSING_ENTRY',
        relativePath: name,
        bytes: null,
        message: `required ${role} entry point is missing`,
      });
      return null;
    }
    if (file.sha256 === null) return null; // read/oversize violation already recorded
    if (file.bytes === 0) {
      addViolation({
        code: 'ERR_EMPTY_ENTRY',
        relativePath: name,
        bytes: 0,
        message: `required ${role} entry point is empty`,
      });
      return null;
    }
    return file;
  };

  const html = requireEntry(REQUIRED_ENTRIES.html, 'HTML');
  if (html !== null && html.bytes > 0) {
    const text = html.textContent ? html.textContent.toString('utf8') : '';
    if (!text.includes('./d2s_web.js')) {
      addViolation({
        code: 'ERR_HTML_JS_REF',
        relativePath: html.relativePath,
        bytes: html.bytes,
        message: 'HTML entry does not reference the normal static glue path ./d2s_web.js',
      });
    }
  }

  const js = requireEntry(REQUIRED_ENTRIES.js, 'JavaScript');
  if (js !== null && js.bytes > 0) {
    const text = js.textContent ? js.textContent.toString('utf8') : '';
    const referenced = new Set();
    const referencePattern = /([A-Za-z0-9_.-]+_bg\.wasm)/g;
    for (const match of text.matchAll(referencePattern)) {
      referenced.add(match[1]);
    }
    if (referenced.size === 0) {
      addViolation({
        code: 'ERR_JS_WASM_REF',
        relativePath: js.relativePath,
        bytes: js.bytes,
        message: 'JavaScript glue does not reference a matching *_bg.wasm module',
      });
    }
    for (const wasmName of [...referenced].sort()) {
      const target = byPath.get(wasmName);
      if (target === undefined) {
        addViolation({
          code: 'ERR_JS_WASM_REF_MISSING',
          relativePath: wasmName,
          bytes: null,
          message: `JavaScript glue references ${wasmName}, but that static module is absent from the output root`,
        });
      } else if (target.sha256 !== null && target.bytes === 0) {
        addViolation({
          code: 'ERR_EMPTY_ENTRY',
          relativePath: wasmName,
          bytes: 0,
          message: 'JavaScript glue references an empty wasm module',
        });
      }
    }
  }

  requireEntry(REQUIRED_ENTRIES.wasm, 'WASM');

  violations.sort(violationSort);
  warnings.sort(violationSort);

  const files = filesInternal.map((file) => ({
    relativePath: file.relativePath,
    bytes: file.bytes,
    sha256: file.sha256,
  }));
  const totalBytes = files.reduce((sum, file) => sum + file.bytes, 0);
  let largestFile = null;
  for (const file of files) {
    if (largestFile === null || file.bytes > largestFile.bytes) {
      largestFile = { relativePath: file.relativePath, bytes: file.bytes };
    }
  }
  const withinLimit = violations.length === 0 && !aborted;
  const report = {
    schema: REPORT_SCHEMA,
    limitBytes: HARD_CAP_BYTES,
    maxFileCount: MAX_FILE_COUNT,
    budgetBasis: 'uncompressed_file_bytes',
    withinLimit,
    fileCount: files.length,
    nonUtf8FileNameCount,
    totalBytes,
    largestFile,
    files,
    entryPoints: { ...REQUIRED_ENTRIES },
    wasmOptVersion: wasmOptVersion ?? null,
    violations: violations.map((violation) => ({ ...violation })),
    warnings: warnings.map((warning) => ({ ...warning })),
  };
  return { report, violations, warnings, withinLimit };
}

/**
 * Atomically writes the JSON report outside the scanned root. Rejects paths
 * inside the root, existing symlinks/directories and missing parent
 * directories; never creates parent directories and never writes anywhere
 * but the explicit `--json` destination.
 */
export function writeJsonReport(jsonArg, cwd, rootReal, report) {
  const realTarget = checkJsonDestination(jsonArg, cwd, rootReal);
  const tempName = `.${basename(realTarget)}.tmp-${process.pid}-${randomBytes(6).toString('hex')}`;
  const tempPath = join(dirname(realTarget), tempName);
  try {
    writeFileSync(tempPath, `${JSON.stringify(report, null, 2)}\n`, { flag: 'wx', mode: 0o644 });
    renameSync(tempPath, realTarget);
  } catch {
    try {
      unlinkSync(tempPath);
    } catch {
      // Best effort cleanup of our own temporary file only.
    }
    throw new CheckError('ERR_JSON_PATH', '--json report could not be written atomically');
  }
}

function printHumanListing(report) {
  const lines = [];
  lines.push('cloudflare-pages static asset size check');
  lines.push(
    `limit: ${report.limitBytes} bytes per file (uncompressed on-disk bytes); max files: ${report.maxFileCount}`,
  );
  lines.push(`fileCount: ${report.fileCount} totalBytes: ${report.totalBytes}`);
  for (const file of report.files) {
    const hash = file.sha256 === null ? 'unavailable' : file.sha256;
    lines.push(`  ${safeDisplay(file.relativePath)} ${file.bytes} bytes sha256=${hash}`);
  }
  if (report.largestFile === null) {
    lines.push('largest: none');
  } else {
    const headroom = report.limitBytes - report.largestFile.bytes;
    lines.push(
      `largest: ${safeDisplay(report.largestFile.relativePath)} ${report.largestFile.bytes} bytes (headroom ${headroom} bytes)`,
    );
  }
  if (report.wasmOptVersion !== null) {
    lines.push(`wasmOptVersion: ${report.wasmOptVersion}`);
  }
  lines.push(`withinLimit: ${report.withinLimit}`);
  process.stdout.write(`${lines.join('\n')}\n`);
}

function printViolations(stream, label, items) {
  for (const item of items) {
    const location = item.relativePath === null ? '- ' : safeDisplay(item.relativePath);
    const bytes = item.bytes === null || item.bytes === undefined ? 'n/a' : String(item.bytes);
    const code = item.code ?? item.code;
    stream.write(`check-size: ${label} [${code}] ${location} bytes=${bytes}: ${item.message}\n`);
  }
}

/** CLI entrypoint. Returns the process exit code. */
export function main(argv, options = {}) {
  const cwd = options.cwd ?? process.cwd();
  let args;
  try {
    args = parseCliArgs(argv);
  } catch (error) {
    process.stderr.write(`check-size: [${error.code ?? 'ERR_ARGS'}] ${error.message}\n`);
    return 2;
  }
  let rootInfo;
  try {
    rootInfo = validateRoot(args.root, cwd);
  } catch (error) {
    process.stderr.write(`check-size: [${error.code ?? 'ERR_ROOT'}] ${error.message}\n`);
    return 2;
  }
  if (args.json !== null) {
    // Validate the report path before the scan so an unsafe destination fails
    // fast and writes nothing (the scan itself never writes).
    try {
      checkJsonDestination(args.json, cwd, rootInfo.real);
    } catch (error) {
      process.stderr.write(`check-size: [${error.code ?? 'ERR_JSON_PATH'}] ${error.message}\n`);
      return 2;
    }
  }
  const result = checkStaticDirectory(rootInfo, {
    warnBytes: args.warnBytes,
    wasmOptVersion: args.wasmOptVersion,
  });
  printHumanListing(result.report);
  if (result.warnings.length > 0) {
    printViolations(process.stderr, 'warning', result.warnings);
  }
  if (result.violations.length > 0) {
    printViolations(process.stderr, 'violation', result.violations);
  }
  if (args.json !== null) {
    try {
      // Re-check the path (target could have changed between precheck and write).
      writeJsonReport(args.json, cwd, rootInfo.real, result.report);
    } catch (error) {
      process.stderr.write(`check-size: [${error.code ?? 'ERR_JSON_PATH'}] ${error.message}\n`);
      return 2;
    }
  }
  return result.withinLimit ? 0 : 1;
}

/** Read-only validation of a prospective JSON destination; writes nothing. */
function checkJsonDestination(jsonArg, cwd, rootReal) {
  if (
    typeof jsonArg !== 'string' ||
    jsonArg.length === 0 ||
    jsonArg.includes('\0') ||
    jsonArg.endsWith('/') ||
    jsonArg.endsWith('\\')
  ) {
    throw new CheckError('ERR_JSON_PATH', '--json requires a file path outside the scanned root');
  }
  const targetRaw = resolve(cwd, jsonArg);
  const base = basename(targetRaw);
  if (base === '' || base === '.' || base === '..') {
    throw new CheckError('ERR_JSON_PATH', '--json requires a concrete report filename');
  }
  const parentRaw = dirname(targetRaw);
  let parentInfo;
  try {
    parentInfo = statSync(parentRaw);
  } catch {
    throw new CheckError('ERR_JSON_PATH', '--json parent directory does not exist');
  }
  if (!parentInfo.isDirectory()) {
    throw new CheckError('ERR_JSON_PATH', '--json parent is not a directory');
  }
  let parentReal;
  try {
    parentReal = realpathSync(parentRaw);
  } catch {
    throw new CheckError('ERR_JSON_PATH', '--json parent directory could not be resolved');
  }
  const realTarget = join(parentReal, base);
  const relToRoot = relative(rootReal, realTarget);
  const insideRoot =
    relToRoot === '' ||
    (!isAbsolute(relToRoot) && relToRoot !== '..' && !relToRoot.startsWith(`..${sep}`));
  if (insideRoot) {
    throw new CheckError(
      'ERR_JSON_PATH',
      '--json report path must be outside the scanned root (a report inside the root would alter the inventory)',
    );
  }
  try {
    const existing = lstatSync(realTarget);
    if (existing.isSymbolicLink() || !existing.isFile()) {
      throw new CheckError('ERR_JSON_PATH', '--json target must not be a symlink or non-regular entry');
    }
  } catch (error) {
    if (error instanceof CheckError) throw error;
    if (!(error && typeof error === 'object' && error.code === 'ENOENT')) {
      throw new CheckError('ERR_JSON_PATH', '--json target could not be inspected');
    }
  }
  return realTarget;
}


function invokedDirectly() {
  try {
    const entry = process.argv[1];
    if (!entry) return false;
    const self = realpathSync(fileURLToPath(import.meta.url));
    const invoked = realpathSync(resolve(entry));
    return self === invoked;
  } catch {
    return false;
  }
}

if (invokedDirectly()) {
  process.exitCode = main(process.argv.slice(2));
}
