#!/usr/bin/env node
// Fail-closed static-asset budget checker for the Cloudflare Pages output
// directory produced by `tools/cloudflare-pages/build.sh`.
//
// This tool is intentionally dependency-free (Node built-ins only). It never
// executes, imports or JavaScript-evaluates anything inside the scanned root.
// It reads every regular file under `--root` recursively, fails on symlinks,
// non-regular entries and unreadable files, enforces an immutable hard
// per-file cap of 25 MiB (26,214,400 uncompressed on-disk bytes) and a
// 20,000-file deployment count gate, and validates the executable static entry
// references (HTML module import -> ./d2s_web.js, JS module URL -> root
// d2s_web_bg.wasm, real wasm magic) with a small bounded tokenizer.
//
// There is deliberately no environment override, no ignore list, no
// compression-ratio accounting and no "best effort" mode. `--warn-bytes` can
// only lower an advisory warning threshold below the hard cap; it cannot raise
// or bypass the cap. A failure exits non-zero with a typed error code naming
// the relative file and its exact byte count where one exists.
//
// Traversal integrity:
//   - The root directory is opened with O_RDONLY|O_DIRECTORY|O_NOFOLLOW and its
//     fstat identity (dev:ino) is compared with the identity recorded by
//     validateRoot. The original root path is revalidated before scanning and
//     again after scanning; any replacement (including by a symlink) fails.
//   - Directory-relative descriptor paths are used when the runtime supports
//     them: `/proc/self/fd/<fd>` (Linux) or `/dev/fd/<fd>` is probed by
//     comparing its stat identity with the opened fd and listing it. Where the
//     probe succeeds every directory read/lstat/open is performed through that
//     descriptor path with O_NOFOLLOW on the final component. Where it fails
//     (observed on macOS/Darwin, where neither /proc/self/fd nor /dev/fd
//     supports subpath directory operations) the walker revalidates the
//     dev:ino identity of every directory path before and after listing and
//     at entry time, rejects symlinks at every component it visits, and
//     revalidates the root identity at the end.
//   - Every regular file is opened with O_NOFOLLOW, its fstat identity is
//     compared with the lstat identity, and fstat (identity, size, mtimeNs,
//     ctimeNs) is checked again after hashing; an observed change discards the
//     hash and fails. See README "Concurrency and traversal assumptions" for
//     the residual limits that remain without snapshot/lock filesystem
//     primitives.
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
/** Exact executable HTML module reference accepted for the glue entry. */
export const REQUIRED_GLUE_SPECIFIER = './d2s_web.js';

const MAX_DEPTH = 64;
const MAX_TOKEN_DEPTH = 64;
const READ_CHUNK_BYTES = 1024 * 1024;
const WASM_HEADER = Buffer.from([0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00]);
const SLASH = Buffer.from('/');
const DOT = Buffer.from('.');
const DOTDOT = Buffer.from('..');
const WASM_OPT_VERSION_PATTERN = /^[A-Za-z0-9 .()_+:-]{1,96}$/;
const utf8Fatal = new TextDecoder('utf-8', { fatal: true });
const DIR_OPEN_FLAGS =
  fsConstants.O_RDONLY | (fsConstants.O_DIRECTORY ?? 0) | (fsConstants.O_NOFOLLOW ?? 0);
const FILE_OPEN_FLAGS = fsConstants.O_RDONLY | (fsConstants.O_NOFOLLOW ?? 0);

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

function statIdentity(info) {
  return `${info.dev}:${info.ino}`;
}

function sizeToNumber(bigSize) {
  try {
    return Number(bigSize);
  } catch {
    return 0;
  }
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
 * symlink itself), must not resolve to a filesystem root, and records its
 * device:inode identity. The returned `real` path has ancestor symlinks
 * resolved (for example /tmp on macOS) and is revalidated again by
 * `checkStaticDirectory` before and after scanning.
 */
export function validateRoot(rootArg, cwd) {
  if (typeof rootArg !== 'string' || rootArg.length === 0 || rootArg.includes('\0')) {
    throw new CheckError('ERR_ROOT_MISSING', '--root requires a non-empty directory path');
  }
  const resolved = resolve(cwd, rootArg);
  let info;
  try {
    info = lstatSync(resolved, { bigint: true });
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
    realInfo = lstatSync(real, { bigint: true });
  } catch {
    throw new CheckError('ERR_ROOT_MISSING', '--root directory could not be inspected');
  }
  if (realInfo.isSymbolicLink() || !realInfo.isDirectory()) {
    throw new CheckError('ERR_ROOT_NOT_DIR', '--root must resolve to a regular directory');
  }
  const rootOfFs = resolve(real, sep);
  if (real === rootOfFs || resolve(real, '..') === real) {
    throw new CheckError('ERR_ROOT_UNSAFE', '--root must not be a filesystem root');
  }
  return { resolved, real, identity: statIdentity(realInfo) };
}

/**
 * Validates a single relative root name against the CURRENT process working
 * directory (used by publish.mjs after it pins cwd to the opened artifacts
 * directory). The path must be one safe segment (no separators, NUL, dot
 * segments), exist as a real directory (not a symlink) and carry its
 * device:inode identity. All later traversal uses this relative name so Node
 * resolves it against the pinned kernel cwd rather than a swappable parent
 * pathname.
 */
export function validateRelativeRoot(relativePath) {
  if (
    typeof relativePath !== 'string' ||
    relativePath.length === 0 ||
    relativePath.includes('\0') ||
    relativePath.includes('/') ||
    relativePath.includes('\\') ||
    relativePath === '.' ||
    relativePath === '..'
  ) {
    throw new CheckError('ERR_ROOT', 'relative root must be a single safe directory name');
  }
  let info;
  try {
    info = lstatSync(relativePath, { bigint: true });
  } catch {
    throw new CheckError('ERR_ROOT_MISSING', 'relative root directory does not exist or cannot be inspected');
  }
  if (info.isSymbolicLink()) {
    throw new CheckError('ERR_ROOT_SYMLINK', 'relative root must not be a symbolic link');
  }
  if (!info.isDirectory()) {
    throw new CheckError('ERR_ROOT_NOT_DIR', 'relative root must be a regular directory');
  }
  return { resolved: relativePath, real: relativePath, identity: statIdentity(info) };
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
 *
 * The descriptor identity is compared with the lstat identity observed in the
 * directory listing, and after hashing the descriptor is fstat'ed again
 * (dev/ino/size/mtimeNs/ctimeNs). A same-size in-place mutation observed
 * between those checkpoints discards the hash and fails closed.
 */
function measureRegularFile(
  pathBuf,
  relativePath,
  nonUtf8,
  expectedIdentity,
  lstatSizeBig,
  wantText,
  isWasm,
  hooks,
) {
  const initialSize = sizeToNumber(lstatSizeBig);
  const entry = {
    relativePath,
    bytes: initialSize,
    sha256: null,
    nonUtf8,
    isWasm,
    textContent: null,
    wasmHead: null,
  };
  const violations = [];
  let fd;
  try {
    fd = openSync(pathBuf, FILE_OPEN_FLAGS);
  } catch (error) {
    violations.push({
      code: 'ERR_UNREADABLE_FILE',
      relativePath,
      bytes: initialSize,
      message: `file could not be opened for reading (${fsFailureCode(error)})`,
    });
    return { entry, violations };
  }
  try {
    let fdInfo;
    try {
      fdInfo = fstatSync(fd, { bigint: true });
    } catch (error) {
      violations.push({
        code: 'ERR_UNREADABLE_FILE',
        relativePath,
        bytes: initialSize,
        message: `file metadata could not be read from the open descriptor (${fsFailureCode(error)})`,
      });
      return { entry, violations };
    }
    if (!fdInfo.isFile()) {
      violations.push({
        code: 'ERR_NON_REGULAR',
        relativePath,
        bytes: initialSize,
        message: 'entry is not a regular file',
      });
      return { entry, violations };
    }
    const sizeBig = fdInfo.size;
    const size = sizeToNumber(sizeBig);
    entry.bytes = size;
    if (statIdentity(fdInfo) !== expectedIdentity) {
      violations.push({
        code: 'ERR_FILE_CHANGED',
        relativePath,
        bytes: size,
        message: 'opened file identity does not match the directory entry identity',
      });
      return { entry, violations };
    }
    if (sizeBig > BigInt(HARD_CAP_BYTES)) {
      violations.push({
        code: 'ERR_FILE_TOO_LARGE',
        relativePath,
        bytes: size,
        message: `uncompressed file is ${size} bytes, exceeding the ${HARD_CAP_BYTES}-byte per-file limit by ${size - HARD_CAP_BYTES} bytes`,
      });
      return { entry, violations };
    }
    const beforeSnapshot = fileSnapshot(fdInfo);
    if (typeof hooks.onBeforeFileRead === 'function') {
      hooks.onBeforeFileRead({ relativePath });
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
    if (!readFailed && typeof hooks.onAfterFileRead === 'function') {
      hooks.onAfterFileRead({ relativePath });
    }
    let afterInfo = null;
    if (!readFailed) {
      try {
        afterInfo = fstatSync(fd, { bigint: true });
      } catch (error) {
        violations.push({
          code: 'ERR_FILE_CHANGED',
          relativePath,
          bytes: total,
          message: `file metadata could not be re-read after hashing (${fsFailureCode(error)})`,
        });
        readFailed = true;
      }
    }
    if (!readFailed && fileSnapshot(afterInfo) !== beforeSnapshot) {
      violations.push({
        code: 'ERR_FILE_CHANGED',
        relativePath,
        bytes: total,
        message:
          'file changed while being read/hashed (descriptor size, mtime, ctime or identity changed)',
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
      entry.textContent = null;
      entry.wasmHead = null;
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

function fileSnapshot(info) {
  return [
    statIdentity(info),
    info.size.toString(),
    info.mtimeNs.toString(),
    info.ctimeNs.toString(),
  ].join('|');
}

function violationSort(left, right) {
  const a = left.relativePath ?? '';
  const b = right.relativePath ?? '';
  if (a !== b) return a < b ? -1 : 1;
  if (left.code !== right.code) return left.code < right.code ? -1 : 1;
  return 0;
}

// ---------------------------------------------------------------------------
// Bounded static JS tokenizer and entry-reference validation.
//
// This is NOT a JavaScript interpreter or HTML parser. It tokenizes comments,
// string/template literals, regex literals, identifiers and punctuation so
// that entry references are extracted from executable code rather than from
// substring matches (comments or unrelated strings). It never evaluates code.
// ---------------------------------------------------------------------------

const REGEX_PREFIX_KEYWORDS = new Set([
  'return', 'throw', 'case', 'delete', 'void', 'typeof', 'instanceof', 'in',
  'of', 'new', 'yield', 'await', 'else', 'do', 'try', 'finally',
]);
const ALLOWED_SCRIPT_TYPES = new Set([
  '', 'module', 'text/javascript', 'application/javascript', 'text/ecmascript',
  'application/ecmascript',
]);
const SCRIPT_TAG_PATTERN = /<script\b([^>]*)>([\s\S]*?)<\/script\s*>/gi;
const STATIC_BASE_URL = 'https://d2s.invalid/d2s_web.js';

function tokenizeJs(source) {
  const tokens = [];
  let i = 0;
  let prev = null;
  let malformed = false;
  let tokenDepth = 0;
  let suppressEmit = 0;

  const emit = (token) => {
    if (suppressEmit === 0) tokens.push(token);
    prev = token;
    return token;
  };

  const regexAllowed = () => {
    if (prev === null) return true;
    if (prev.type === 'ident') return REGEX_PREFIX_KEYWORDS.has(prev.value);
    if (prev.type === 'punct') return !(prev.value === ')' || prev.value === ']' || prev.value === '}');
    return false;
  };

  const readEscape = () => {
    // source[i] === '\\'
    if (i + 1 >= source.length) {
      malformed = true;
      i = source.length;
      return '';
    }
    const esc = source[i + 1];
    i += 2;
    switch (esc) {
      case 'n': return '\n';
      case 'r': return '\r';
      case 't': return '\t';
      case 'b': return '\b';
      case 'f': return '\f';
      case 'v': return '\v';
      case '0': return '\0';
      case 'x': {
        const hex = source.slice(i, i + 2);
        if (/^[0-9a-fA-F]{2}$/.test(hex)) {
          i += 2;
          return String.fromCharCode(parseInt(hex, 16));
        }
        return 'x';
      }
      case 'u': {
        if (source[i] === '{') {
          const close = source.indexOf('}', i + 1);
          if (close > i + 1) {
            const hex = source.slice(i + 1, close);
            if (/^[0-9a-fA-F]{1,6}$/.test(hex)) {
              const value = parseInt(hex, 16);
              if (value <= 0x10ffff) {
                i = close + 1;
                return String.fromCodePoint(value);
              }
            }
          }
          return 'u';
        }
        const hex = source.slice(i, i + 4);
        if (/^[0-9a-fA-F]{4}$/.test(hex)) {
          i += 4;
          return String.fromCharCode(parseInt(hex, 16));
        }
        return 'u';
      }
      case '\r':
        if (source[i] === '\n') i += 1;
        return '';
      case '\n':
        return '';
      default:
        return esc;
    }
  };

  const skipSpaceComments = () => {
    while (i < source.length) {
      const ch = source[i];
      if (/\s/.test(ch)) {
        i += 1;
        continue;
      }
      if (ch === '/' && source[i + 1] === '/') {
        i += 2;
        while (i < source.length && source[i] !== '\n' && source[i] !== '\r') i += 1;
        continue;
      }
      if (ch === '/' && source[i + 1] === '*') {
        const end = source.indexOf('*/', i + 2);
        if (end === -1) {
          malformed = true;
          i = source.length;
          return;
        }
        i = end + 2;
        continue;
      }
      break;
    }
  };

  const scanBracedExpression = () => {
    if (tokenDepth >= MAX_TOKEN_DEPTH) {
      malformed = true;
      return false;
    }
    tokenDepth += 1;
    suppressEmit += 1;
    let depth = 1;
    try {
      while (i < source.length) {
        skipSpaceComments();
        if (i >= source.length) return false;
        const ch = source[i];
        if (ch === '}') {
          i += 1;
          depth -= 1;
          if (depth === 0) return true;
          emit({ type: 'punct', value: '}' });
          continue;
        }
        if (ch === '{') {
          i += 1;
          depth += 1;
          emit({ type: 'punct', value: '{' });
          continue;
        }
        scanOneToken();
        if (malformed) return false;
      }
      return false;
    } finally {
      suppressEmit -= 1;
      tokenDepth -= 1;
    }
  };

  const scanTemplate = () => {
    // source[i] === '`'
    i += 1;
    let text = '';
    let dynamic = false;
    while (i < source.length) {
      const ch = source[i];
      if (ch === '`') {
        i += 1;
        return { text, dynamic };
      }
      if (ch === '\\') {
        text += readEscape();
        continue;
      }
      if (ch === '$' && source[i + 1] === '{') {
        dynamic = true;
        i += 2;
        if (!scanBracedExpression()) {
          malformed = true;
          return { text, dynamic };
        }
        continue;
      }
      text += ch;
      i += 1;
    }
    malformed = true;
    return { text, dynamic };
  };

  const scanString = (quote) => {
    i += 1;
    let value = '';
    let terminated = false;
    while (i < source.length) {
      const ch = source[i];
      if (ch === quote) {
        i += 1;
        terminated = true;
        break;
      }
      if (ch === '\\') {
        value += readEscape();
        continue;
      }
      if (ch === '\n' || ch === '\r') break;
      value += ch;
      i += 1;
    }
    if (!terminated) {
      malformed = true;
      return null;
    }
    return value;
  };

  const scanRegex = () => {
    i += 1;
    let inClass = false;
    let terminated = false;
    while (i < source.length) {
      const ch = source[i];
      if (ch === '\\') {
        if (i + 1 >= source.length) break;
        i += 2;
        continue;
      }
      if (ch === '\n' || ch === '\r') break;
      if (ch === '[') inClass = true;
      else if (ch === ']') inClass = false;
      else if (ch === '/' && !inClass) {
        i += 1;
        terminated = true;
        break;
      }
      i += 1;
    }
    if (!terminated) {
      malformed = true;
      return;
    }
    while (i < source.length && /[A-Za-z]/.test(source[i])) i += 1;
    emit({ type: 'regex' });
  };

  function scanOneToken() {
    skipSpaceComments();
    if (i >= source.length || malformed) return false;
    const ch = source[i];
    if (ch === '\'' || ch === '"') {
      const value = scanString(ch);
      if (value !== null) emit({ type: 'string', value });
      return true;
    }
    if (ch === '`') {
      const result = scanTemplate();
      emit(
        result.dynamic
          ? { type: 'template-dynamic', value: result.text }
          : { type: 'template', value: result.text },
      );
      return true;
    }
    if (ch === '/') {
      const next = source[i + 1];
      if (next === '/') {
        skipSpaceComments();
        return true;
      }
      if (next === '*') {
        skipSpaceComments();
        return true;
      }
      if (regexAllowed()) {
        scanRegex();
        return true;
      }
      if (next === '=') {
        i += 2;
        emit({ type: 'punct', value: '/=' });
      } else {
        i += 1;
        emit({ type: 'punct', value: '/' });
      }
      return true;
    }
    if (/[A-Za-z_$]/.test(ch)) {
      let end = i + 1;
      while (end < source.length && /[A-Za-z0-9_$]/.test(source[end])) end += 1;
      const word = source.slice(i, end);
      i = end;
      emit({ type: 'ident', value: word });
      return true;
    }
    if (/[0-9]/.test(ch) || (ch === '.' && /[0-9]/.test(source[i + 1] ?? ''))) {
      let end = i + 1;
      while (end < source.length && /[0-9A-Za-z_.]/.test(source[end])) end += 1;
      i = end;
      emit({ type: 'number' });
      return true;
    }
    i += 1;
    emit({ type: 'punct', value: ch });
    return true;
  }

  while (i < source.length && !malformed) {
    if (!scanOneToken()) break;
  }
  return { tokens, malformed };
}

function collectModuleSpecifiers(tokens) {
  const specifiers = [];
  const problems = [];
  for (let index = 0; index < tokens.length; index += 1) {
    const token = tokens[index];
    if (token.type === 'ident' && token.value === 'import') {
      const previous = tokens[index - 1];
      if (previous && previous.type === 'punct' && previous.value === '.') continue;
      const next = tokens[index + 1];
      if (!next) continue;
      if (next.type === 'punct' && next.value === '.') continue; // import.meta
      if (next.type === 'punct' && next.value === '(') {
        const arg = tokens[index + 2];
        const after = tokens[index + 3];
        if (
          arg &&
          arg.type === 'string' &&
          after &&
          after.type === 'punct' &&
          (after.value === ')' || after.value === ',')
        ) {
          specifiers.push({ specifier: arg.value, kind: 'dynamic', index });
        } else {
          problems.push(
            'dynamic import() argument is not a static string literal; entry reference cannot be verified',
          );
        }
        continue;
      }
      if (next.type === 'string') {
        specifiers.push({ specifier: next.value, kind: 'side-effect', index });
        continue;
      }
      for (let cursor = index + 1; cursor < tokens.length && cursor < index + 200; cursor += 1) {
        const item = tokens[cursor];
        if (item.type === 'punct' && (item.value === ';' || item.value === '(')) break;
        if (
          item.type === 'ident' &&
          item.value === 'from' &&
          tokens[cursor + 1] &&
          tokens[cursor + 1].type === 'string'
        ) {
          specifiers.push({ specifier: tokens[cursor + 1].value, kind: 'static', index });
          break;
        }
      }
      continue;
    }
    if (token.type === 'ident' && token.value === 'export') {
      const next = tokens[index + 1];
      if (!next) continue;
      if (
        next.type === 'ident' &&
        ['default', 'const', 'let', 'var', 'function', 'class', 'async'].includes(next.value)
      ) {
        continue;
      }
      for (let cursor = index + 1; cursor < tokens.length && cursor < index + 200; cursor += 1) {
        const item = tokens[cursor];
        if (item.type === 'punct' && item.value === ';') break;
        if (
          item.type === 'ident' &&
          item.value === 'from' &&
          tokens[cursor + 1] &&
          tokens[cursor + 1].type === 'string'
        ) {
          specifiers.push({ specifier: tokens[cursor + 1].value, kind: 'export-from', index });
          break;
        }
        if (
          item.type === 'ident' &&
          (item.value === 'export' || item.value === 'import') &&
          cursor !== index
        ) {
          break;
        }
      }
    }
  }
  return { specifiers, problems };
}

function getHtmlAttr(attrs, name) {
  const pattern = new RegExp(
    `(?:^|\\s)${name}\\s*=\\s*(?:"([^"]*)"|'([^']*)'|([^\\s"'=<>` + '`' + `]+))`,
    'i',
  );
  const match = pattern.exec(attrs);
  if (match === null) return null;
  return match[1] ?? match[2] ?? match[3] ?? '';
}

/**
 * Bounded validation of the page HTML entry:
 *   - HTML comments are removed before looking for executable script elements;
 *   - every `<script>` element must have an allowed JS type and an `src` that
 *     is either absent or exactly `./d2s_web.js`;
 *   - executable inline scripts are tokenized (comments, strings, templates
 *     and regex literals are distinguished), and every module load specifier
 *     (static import, side-effect import, export-from, dynamic import with a
 *     literal) must be exactly `./d2s_web.js`; non-literal dynamic imports are
 *     rejected as unverifiable;
 *   - at least one executable entry reference to `./d2s_web.js` is required.
 * A `./d2s_web.js` occurrence that exists only in an HTML/JS comment or in an
 * unrelated string is not an executable reference and fails.
 */
function validateHtmlEntry(text) {
  const violations = [];
  const withoutComments = text.replace(/<!--[\s\S]*?-->/g, '');
  const scriptTagCount = (withoutComments.match(/<script\b/gi) ?? []).length;
  const matches = [...withoutComments.matchAll(SCRIPT_TAG_PATTERN)];
  if (scriptTagCount !== matches.length) {
    violations.push({
      code: 'ERR_HTML_JS_REF',
      message: 'HTML contains an unclosed or malformed <script> element',
    });
    return { violations };
  }
  let entryReferences = 0;
  for (const match of matches) {
    const attrs = match[1];
    const body = match[2];
    const src = getHtmlAttr(attrs, 'src');
    const type = (getHtmlAttr(attrs, 'type') ?? '').trim().toLowerCase();
    if (!ALLOWED_SCRIPT_TYPES.has(type)) {
      violations.push({
        code: 'ERR_HTML_JS_REF',
        message: `HTML script has unsupported type ${safeDisplay(type)}; only executable JavaScript/module scripts are allowed`,
      });
      continue;
    }
    if (src !== null) {
      if (src === REQUIRED_GLUE_SPECIFIER) {
        entryReferences += 1;
      } else {
        violations.push({
          code: 'ERR_HTML_JS_REF',
          message: `HTML script src ${safeDisplay(src)} is not the required static glue path ${REQUIRED_GLUE_SPECIFIER}`,
        });
      }
      continue;
    }
    if (body.trim() === '') continue;
    const { tokens, malformed } = tokenizeJs(body);
    if (malformed) {
      violations.push({
        code: 'ERR_HTML_JS_REF',
        message: 'HTML inline script could not be tokenized safely (malformed or unsupported syntax)',
      });
      continue;
    }
    const { specifiers, problems } = collectModuleSpecifiers(tokens);
    for (const problem of problems) {
      violations.push({ code: 'ERR_HTML_JS_REF', message: `HTML inline script ${problem}` });
    }
    for (const { specifier } of specifiers) {
      if (specifier === REQUIRED_GLUE_SPECIFIER) {
        entryReferences += 1;
      } else {
        violations.push({
          code: 'ERR_HTML_JS_REF',
          message: `HTML inline script imports ${safeDisplay(specifier)}; only the static glue path ${REQUIRED_GLUE_SPECIFIER} is allowed`,
        });
      }
    }
  }
  if (entryReferences === 0) {
    violations.push({
      code: 'ERR_HTML_JS_REF',
      message: `HTML entry has no executable import of the normal static glue path ${REQUIRED_GLUE_SPECIFIER}`,
    });
  }
  const seen = new Set();
  return {
    violations: violations.filter((violation) => {
      const key = `${violation.code}|${violation.message}`;
      if (seen.has(key)) return false;
      seen.add(key);
      return true;
    }),
  };
}

function resolveRootAssetSpecifier(specifier) {
  if (typeof specifier !== 'string' || specifier.length === 0 || specifier.length > 512) {
    return null;
  }
  if (
    specifier.includes('\\') ||
    specifier.includes('\0') ||
    specifier.includes('%') ||
    specifier.includes('?') ||
    specifier.includes('#')
  ) {
    return null;
  }
  if (specifier.split('/').includes('..')) return null;
  let url;
  try {
    url = new URL(specifier, STATIC_BASE_URL);
  } catch {
    return null;
  }
  if (url.origin !== 'https://d2s.invalid' || url.search !== '' || url.hash !== '') return null;
  if (!url.pathname.startsWith('/') || url.pathname === '/') return null;
  return url.pathname.slice(1);
}

function isWasmLikeLiteral(value) {
  return typeof value === 'string' && value.toLowerCase().includes('.wasm');
}

/**
 * Bounded validation of the generated JavaScript glue:
 *   - executable string/template literals containing `.wasm` are collected
 *     (comments, strings and regex literals are distinguished by the
 *     tokenizer, so a commented decoy is ignored);
 *   - every such literal must be a plain relative/root specifier resolving to
 *     exactly root `d2s_web_bg.wasm` (no subdirectory, `..`, query, hash,
 *     percent-encoding, backslash or foreign origin), otherwise the bundle is
 *     rejected (conflicting/ambiguous references are never last-wins);
 *   - at least one executable `new URL("<wasm>", import.meta.url)` expression
 *     resolving to the required root `d2s_web_bg.wasm` is required; an
 *     unrelated string mention or a decoy module does not satisfy it.
 * This is a static structure audit for static-asset integrity, not a general
 * JavaScript interpreter.
 */
function validateJsEntry(text) {
  const violations = [];
  const { tokens, malformed } = tokenizeJs(text);
  if (malformed) {
    violations.push({
      code: 'ERR_JS_WASM_REF',
      message: 'JavaScript glue could not be tokenized safely (malformed or unsupported syntax)',
    });
    return { violations };
  }
  const wasmLiterals = [];
  for (const token of tokens) {
    if (
      (token.type === 'string' || token.type === 'template' || token.type === 'template-dynamic') &&
      isWasmLikeLiteral(token.value)
    ) {
      if (token.type === 'template-dynamic') {
        violations.push({
          code: 'ERR_JS_WASM_REF',
          message: 'JavaScript glue has a dynamic template literal containing .wasm; it cannot be uniquely verified as the required static module',
        });
        continue;
      }
      wasmLiterals.push(token);
    }
  }
  const urlCalls = [];
  for (let index = 0; index < tokens.length; index += 1) {
    const token = tokens[index];
    if (token.type !== 'ident' || token.value !== 'new') continue;
    const urlToken = tokens[index + 1];
    const open = tokens[index + 2];
    if (
      !urlToken ||
      urlToken.type !== 'ident' ||
      urlToken.value !== 'URL' ||
      !open ||
      open.type !== 'punct' ||
      open.value !== '('
    ) {
      continue;
    }
    const arg = tokens[index + 3];
    if (!arg) continue;
    if (arg.type === 'template-dynamic') {
      // Any dynamic template in a new URL(...) module position could resolve
      // to an arbitrary wasm module at runtime. It is not uniquely verifiable
      // even when another good static reference exists.
      violations.push({
        code: 'ERR_JS_WASM_REF',
        message: 'JavaScript glue has a dynamic template literal in a new URL(...) module position; it cannot be uniquely verified as the required root module',
      });
      continue;
    }
    if (arg.type !== 'string' && arg.type !== 'template') {
      violations.push({
        code: 'ERR_JS_WASM_REF',
        message: 'JavaScript glue has a non-literal new URL(...) argument; module reference cannot be uniquely verified',
      });
      continue;
    }
    if (!isWasmLikeLiteral(arg.value)) continue;
    const second = tokens[index + 4];
    const importToken = tokens[index + 5];
    const dotMeta = tokens[index + 6];
    const metaToken = tokens[index + 7];
    const dotUrl = tokens[index + 8];
    const urlName = tokens[index + 9];
    const close = tokens[index + 10];
    const hasImportMetaUrl =
      second &&
      second.type === 'punct' &&
      second.value === ',' &&
      importToken &&
      importToken.type === 'ident' &&
      importToken.value === 'import' &&
      dotMeta &&
      dotMeta.type === 'punct' &&
      dotMeta.value === '.' &&
      metaToken &&
      metaToken.type === 'ident' &&
      metaToken.value === 'meta' &&
      dotUrl &&
      dotUrl.type === 'punct' &&
      dotUrl.value === '.' &&
      urlName &&
      urlName.type === 'ident' &&
      urlName.value === 'url' &&
      close &&
      close.type === 'punct' &&
      close.value === ')';
    urlCalls.push({ specifier: arg.value, hasImportMetaUrl });
  }
  let validModuleUrlReferences = 0;
  for (const literalToken of wasmLiterals) {
    const resolved = resolveRootAssetSpecifier(literalToken.value);
    if (resolved !== REQUIRED_ENTRIES.wasm) {
      violations.push({
        code: 'ERR_JS_WASM_REF',
        message: `JavaScript glue references wasm specifier ${safeDisplay(literalToken.value)} that does not resolve to the required root module ${REQUIRED_ENTRIES.wasm}`,
      });
    }
  }
  for (const call of urlCalls) {
    const resolved = resolveRootAssetSpecifier(call.specifier);
    if (resolved === REQUIRED_ENTRIES.wasm && call.hasImportMetaUrl) {
      validModuleUrlReferences += 1;
    } else if (resolved === REQUIRED_ENTRIES.wasm && !call.hasImportMetaUrl) {
      violations.push({
        code: 'ERR_JS_WASM_REF',
        message: `JavaScript glue new URL for ${safeDisplay(call.specifier)} is not resolved against import.meta.url`,
      });
    }
  }
  if (validModuleUrlReferences === 0) {
    violations.push({
      code: 'ERR_JS_WASM_REF',
      message: `JavaScript glue has no executable new URL("${REQUIRED_ENTRIES.wasm}", import.meta.url) module reference`,
    });
  }
  const seen = new Set();
  return {
    violations: violations.filter((violation) => {
      const key = `${violation.code}|${violation.message}`;
      if (seen.has(key)) return false;
      seen.add(key);
      return true;
    }),
  };
}

// ---------------------------------------------------------------------------
// Directory walker with root/directory identity revalidation and optional
// descriptor-relative path operations (see header comment).
// ---------------------------------------------------------------------------

function descriptorBaseFor(fd, expectedIdentity) {
  const candidates = [`/proc/self/fd/${fd}`, `/dev/fd/${fd}`];
  for (const candidate of candidates) {
    try {
      const baseBuf = Buffer.from(candidate, 'utf8');
      const info = statSync(baseBuf, { bigint: true });
      if (!info.isDirectory() || statIdentity(info) !== expectedIdentity) continue;
      readdirSync(baseBuf, { withFileTypes: true, encoding: 'buffer' });
      return baseBuf;
    } catch {
      // Try the next candidate; no descriptor route if none works.
    }
  }
  return null;
}

function revalidateDirectoryPath(pathBuf, expectedIdentity, options) {
  const { root, relativePath } = options;
  let info;
  try {
    info = lstatSync(pathBuf, { bigint: true });
  } catch (error) {
    return {
      ok: false,
      code: root ? 'ERR_ROOT_CHANGED' : 'ERR_DIR_CHANGED',
      relativePath,
      bytes: null,
      message: `directory could not be revalidated (${fsFailureCode(error)})`,
    };
  }
  if (info.isSymbolicLink()) {
    return {
      ok: false,
      code: root ? 'ERR_ROOT_CHANGED' : 'ERR_DIR_CHANGED',
      relativePath,
      bytes: null,
      message: root
        ? 'root directory was replaced by a symbolic link during the scan'
        : 'directory was replaced by a symbolic link during the scan',
    };
  }
  if (!info.isDirectory()) {
    return {
      ok: false,
      code: root ? 'ERR_ROOT_CHANGED' : 'ERR_DIR_CHANGED',
      relativePath,
      bytes: null,
      message: root
        ? 'root path no longer names a directory during the scan'
        : 'directory path no longer names a directory during the scan',
    };
  }
  if (statIdentity(info) !== expectedIdentity) {
    return {
      ok: false,
      code: root ? 'ERR_ROOT_CHANGED' : 'ERR_DIR_CHANGED',
      relativePath,
      bytes: null,
      message: root
        ? 'root directory identity changed during the scan'
        : 'directory identity changed during the scan',
    };
  }
  return { ok: true, info };
}

/**
 * Scans a root directory fail-closed and returns the complete report object
 * plus violations. Exported for tests; the CLI wrapper is below.
 *
 * `rootInfo` must come from `validateRoot` and carries the recorded root
 * identity. The root path is revalidated again at the start and at the end;
 * a directory swap between validation and scanning or during scanning fails.
 */
export function checkStaticDirectory(rootInfo, options = {}) {
  const { warnBytes = null, wasmOptVersion = null, hooks = {} } = options;
  if (
    rootInfo === null ||
    typeof rootInfo !== 'object' ||
    typeof rootInfo.real !== 'string' ||
    typeof rootInfo.identity !== 'string'
  ) {
    throw new CheckError('ERR_ROOT', 'rootInfo must be produced by validateRoot()');
  }
  const hook = (name, payload) => {
    if (typeof hooks[name] === 'function') hooks[name](payload);
  };
  const rootReal = rootInfo.real;
  const rootRealBuf = Buffer.from(rootReal, 'utf8');
  const rootIdentity = rootInfo.identity;
  const filesInternal = [];
  const violations = [];
  const warnings = [];
  const seenDirectoryKeys = new Set();
  let aborted = false;
  let nonUtf8FileNameCount = 0;
  let traversalMode = 'revalidated-path';
  let rootIdentityRevalidated = false;
  let rootFd = null;

  const addViolation = (violation) => {
    violations.push(violation);
  };

  const rootDisplay = { relativePath: '.', nonUtf8: false };

  // 1. Revalidate the root path identity recorded by validateRoot and open it
  // with O_DIRECTORY|O_NOFOLLOW, then compare fstat identity with rootInfo.
  const rootPathCheck = revalidateDirectoryPath(rootRealBuf, rootIdentity, {
    root: true,
    relativePath: rootDisplay.relativePath,
  });
  if (!rootPathCheck.ok) {
    addViolation(rootPathCheck);
  } else {
    hook('onRootValidated', { mode: 'pre-open' });
    try {
      rootFd = openSync(rootRealBuf, DIR_OPEN_FLAGS);
    } catch (error) {
      addViolation({
        code: 'ERR_ROOT_CHANGED',
        relativePath: rootDisplay.relativePath,
        bytes: null,
        message: `root directory could not be opened without following links (${fsFailureCode(error)})`,
      });
    }
  }
  if (rootFd !== null) {
    let rootFdInfo;
    try {
      rootFdInfo = fstatSync(rootFd, { bigint: true });
    } catch (error) {
      addViolation({
        code: 'ERR_ROOT_CHANGED',
        relativePath: rootDisplay.relativePath,
        bytes: null,
        message: `root descriptor could not be inspected (${fsFailureCode(error)})`,
      });
    }
    if (rootFdInfo !== undefined) {
      if (!rootFdInfo.isDirectory() || statIdentity(rootFdInfo) !== rootIdentity) {
        addViolation({
          code: 'ERR_ROOT_CHANGED',
          relativePath: rootDisplay.relativePath,
          bytes: null,
          message: 'root directory identity from validateRoot no longer matches the opened root directory',
        });
      } else {
        const descriptorBase = descriptorBaseFor(rootFd, rootIdentity);
        if (descriptorBase !== null) {
          traversalMode = 'descriptor-relative';
        } else {
          traversalMode = 'revalidated-path';
        }
        hook('onRootOpened', { mode: traversalMode });
        const rootStackItem =
          traversalMode === 'descriptor-relative'
            ? {
                relBuf: Buffer.alloc(0),
                depth: 0,
                isRoot: true,
                identity: rootIdentity,
                baseBuf: descriptorBase,
                fd: rootFd,
              }
            : {
                relBuf: Buffer.alloc(0),
                depth: 0,
                isRoot: true,
                identity: rootIdentity,
                absBuf: rootRealBuf,
                fd: null,
              };
        const stack = [rootStackItem];

        // 2. Walk every directory. Stack entries are processed in ascending
        // name order (child directories are pushed in reverse).
        while (stack.length > 0 && !aborted) {
          const dir = stack.pop();
          const dirDisplay =
            dir.relBuf.length === 0 ? rootDisplay : formatRelativePath(dir.relBuf);
          let dirTrusted = true;
          let dirInfo = null;

          const closeDirFd = () => {
            if (dir.fd !== null) {
              try {
                closeSync(dir.fd);
              } catch {
                // ignore
              }
              dir.fd = null;
              if (dir.isRoot) rootFd = null;
            }
          };
          const trustDirectory = () => {
            if (traversalMode === 'revalidated-path') {
              const check = revalidateDirectoryPath(dir.absBuf, dir.identity, {
                root: dir.isRoot,
                relativePath: dirDisplay.relativePath,
              });
              if (!check.ok) {
                addViolation(check);
                return false;
              }
              dirInfo = check.info;
              return true;
            }
            try {
              dirInfo = fstatSync(dir.fd, { bigint: true });
            } catch (error) {
              addViolation({
                code: dir.isRoot ? 'ERR_ROOT_CHANGED' : 'ERR_DIR_CHANGED',
                relativePath: dirDisplay.relativePath,
                bytes: null,
                message: `directory descriptor could not be inspected (${fsFailureCode(error)})`,
              });
              return false;
            }
            if (!dirInfo.isDirectory() || statIdentity(dirInfo) !== dir.identity) {
              addViolation({
                code: dir.isRoot ? 'ERR_ROOT_CHANGED' : 'ERR_DIR_CHANGED',
                relativePath: dirDisplay.relativePath,
                bytes: null,
                message: 'directory descriptor identity changed during the scan',
              });
              return false;
            }
            return true;
          };

          if (!trustDirectory()) {
            closeDirFd();
            continue;
          }

          const readBaseBuf = traversalMode === 'descriptor-relative' ? dir.baseBuf : dir.absBuf;
          hook('onBeforeReadDirectory', { relativePath: dirDisplay.relativePath, mode: traversalMode });
          // Revalidate the directory after the pre-read hook so a hook that
          // replaces the directory pathname persistently is not followed.
          if (!trustDirectory()) {
            closeDirFd();
            continue;
          }
          let dirents;
          try {
            dirents = readdirSync(readBaseBuf, { withFileTypes: true, encoding: 'buffer' });
          } catch (error) {
            addViolation({
              code: 'ERR_UNREADABLE_DIR',
              relativePath: dirDisplay.relativePath,
              bytes: null,
              message: `directory could not be read (${fsFailureCode(error)})`,
            });
            closeDirFd();
            continue;
          }

          // Deterministic order independent of filesystem enumeration order.
          dirents.sort((left, right) => Buffer.compare(left.name, right.name));

          // Revalidate the parent after readdir, then snapshot every child entry
          // identity BEFORE any post-readdir hook runs. The recorded child
          // identities are the only expected identities for descent/opening;
          // a hook or concurrent actor that swaps a real child directory/file
          // after this snapshot cannot bless the replacement at first lstat.
          if (!trustDirectory()) {
            closeDirFd();
            continue;
          }
          const snapshots = [];
          for (const dirent of dirents) {
            if (aborted) break;
            const nameBuf = dirent.name;
            if (!Buffer.isBuffer(nameBuf)) {
              snapshots.push({
                violation: {
                  code: 'ERR_UNSAFE_NAME',
                  relativePath: null,
                  bytes: null,
                  message: 'filesystem returned a non-binary directory-entry name',
                },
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
            const formatted = formatRelativePath(relBuf);
            if (formatted.nonUtf8) nonUtf8FileNameCount += 1;
            if (nameIsUnsafe) {
              snapshots.push({
                violation: {
                  code: 'ERR_UNSAFE_NAME',
                  relativePath: formatted.relativePath,
                  bytes: null,
                  message: 'directory-entry name contains a path separator, NUL or dot-segment',
                },
              });
              continue;
            }
            const opBaseBuf = traversalMode === 'descriptor-relative' ? dir.baseBuf : dir.absBuf;
            const childOpBuf = Buffer.concat([
              opBaseBuf,
              traversalMode === 'descriptor-relative' ? SLASH : Buffer.from(sep, 'utf8'),
              nameBuf,
            ]);
            let info = null;
            let earlyViolation = null;
            try {
              info = lstatSync(childOpBuf, { bigint: true });
            } catch (error) {
              earlyViolation = {
                code: 'ERR_UNREADABLE_ENTRY',
                relativePath: formatted.relativePath,
                bytes: null,
                message: `entry metadata could not be read (${fsFailureCode(error)})`,
              };
            }
            snapshots.push({
              dirent,
              nameBuf,
              relBuf,
              childOpBuf,
              formatted,
              info,
              earlyViolation,
            });
          }

          hook('onAfterReadDirectory', { relativePath: dirDisplay.relativePath, mode: traversalMode });

          if (!trustDirectory()) {
            closeDirFd();
            continue;
          }

          const childDirs = [];
          for (const snapshot of snapshots) {
            if (aborted) break;
            if (snapshot.violation !== undefined) {
              addViolation(snapshot.violation);
              continue;
            }
            const { dirent, nameBuf, relBuf, childOpBuf, formatted, info, earlyViolation } = snapshot;
            if (earlyViolation !== null) {
              addViolation(earlyViolation);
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
            // Compare the live entry with the early snapshot identity taken
            // immediately after readdir and before the post-readdir hook.
            let liveInfo;
            try {
              liveInfo = lstatSync(childOpBuf, { bigint: true });
            } catch (error) {
              addViolation({
                code: 'ERR_ENTRY_CHANGED',
                relativePath: formatted.relativePath,
                bytes: sizeToNumber(info.size),
                message: `entry could not be revalidated after directory enumeration (${fsFailureCode(error)})`,
              });
              continue;
            }
            if (liveInfo.isSymbolicLink()) {
              addViolation({
                code: 'ERR_SYMLINK',
                relativePath: formatted.relativePath,
                bytes: null,
                message: 'entry was replaced by a symbolic link after directory enumeration',
              });
              continue;
            }
            if (statIdentity(liveInfo) !== statIdentity(info)) {
              addViolation({
                code: liveInfo.isDirectory() || info.isDirectory() ? 'ERR_DIR_CHANGED' : 'ERR_ENTRY_CHANGED',
                relativePath: formatted.relativePath,
                bytes: sizeToNumber(liveInfo.size),
                message: 'entry identity changed after directory enumeration; refusing to use the replacement',
              });
              continue;
            }
            if (info.isDirectory()) {
              if (!liveInfo.isDirectory()) {
                addViolation({
                  code: 'ERR_ENTRY_CHANGED',
                  relativePath: formatted.relativePath,
                  bytes: sizeToNumber(liveInfo.size),
                  message: 'directory entry type changed after directory enumeration',
                });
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
              const key = statIdentity(info);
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
              if (traversalMode === 'descriptor-relative') {
                let childFd;
                try {
                  childFd = openSync(childOpBuf, DIR_OPEN_FLAGS);
                } catch (error) {
                  addViolation({
                    code: 'ERR_DIR_CHANGED',
                    relativePath: formatted.relativePath,
                    bytes: null,
                    message: `child directory could not be opened relative to its parent descriptor (${fsFailureCode(error)})`,
                  });
                  continue;
                }
                let childInfo;
                try {
                  childInfo = fstatSync(childFd, { bigint: true });
                } catch {
                  childInfo = null;
                }
                if (
                  childInfo === null ||
                  !childInfo.isDirectory() ||
                  statIdentity(childInfo) !== key
                ) {
                  try {
                    closeSync(childFd);
                  } catch {
                    // ignore
                  }
                  addViolation({
                    code: 'ERR_DIR_CHANGED',
                    relativePath: formatted.relativePath,
                    bytes: null,
                    message: 'child directory identity changed between enumeration snapshot and descriptor-relative open',
                  });
                  continue;
                }
                const childBaseBuf = Buffer.from(`/proc/self/fd/${childFd}`, 'utf8');
                let childBaseStat = null;
                try {
                  childBaseStat = statSync(childBaseBuf, { bigint: true });
                } catch {
                  childBaseStat = null;
                }
                if (
                  childBaseStat === null ||
                  !childBaseStat.isDirectory() ||
                  statIdentity(childBaseStat) !== key
                ) {
                  try {
                    closeSync(childFd);
                  } catch {
                    // ignore
                  }
                  addViolation({
                    code: 'ERR_DIR_CHANGED',
                    relativePath: formatted.relativePath,
                    bytes: null,
                    message: 'child directory descriptor path is not usable for descriptor-relative traversal',
                  });
                  continue;
                }
                childDirs.push({
                  relBuf,
                  depth: dir.depth + 1,
                  isRoot: false,
                  identity: key,
                  baseBuf: childBaseBuf,
                  fd: childFd,
                });
              } else {
                childDirs.push({
                  relBuf,
                  depth: dir.depth + 1,
                  isRoot: false,
                  identity: key,
                  absBuf: childOpBuf,
                  fd: null,
                });
              }
              continue;
            }
            if (!info.isFile() || !liveInfo.isFile()) {
              addViolation({
                code: 'ERR_NON_REGULAR',
                relativePath: formatted.relativePath,
                bytes: sizeToNumber(info.size),
                message: 'entry is not a regular file or directory (FIFO, socket or device)',
              });
              continue;
            }
            if (filesInternal.length >= MAX_FILE_COUNT) {
              addViolation({
                code: 'ERR_TOO_MANY_FILES',
                relativePath: formatted.relativePath,
                bytes: sizeToNumber(info.size),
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
              childOpBuf,
              formatted.relativePath,
              formatted.nonUtf8,
              statIdentity(info),
              info.size,
              wantText,
              isWasm,
              hooks,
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

          if (!trustDirectory()) {
            closeDirFd();
            continue;
          }
          closeDirFd();
          // Push child directories in reverse sorted order so the LIFO stack
          // visits them in ascending name order.
          if (!aborted) {
            for (let index = childDirs.length - 1; index >= 0; index -= 1) {
              stack.push(childDirs[index]);
            }
          }
        }
        // Close any child descriptors left on the stack after an abort.
        for (const leftover of stack) {
          if (leftover.fd !== null && leftover.fd !== undefined) {
            try {
              closeSync(leftover.fd);
            } catch {
              // ignore
            }
            leftover.fd = null;
          }
        }
      }
    }
  }

  // Close any root descriptor left after aborts/early failures.
  if (rootFd !== null) {
    try {
      closeSync(rootFd);
    } catch {
      // ignore
    }
    rootFd = null;
  }

  // 3. Revalidate the original root pathname after scanning. A persistent
  // root swap is always detected, even in descriptor-relative mode.
  hook('onBeforeRootFinalRevalidation', { mode: traversalMode });
  const finalRootCheck = revalidateDirectoryPath(rootRealBuf, rootIdentity, {
    root: true,
    relativePath: rootDisplay.relativePath,
  });
  if (finalRootCheck.ok) {
    rootIdentityRevalidated = true;
  } else {
    addViolation(finalRootCheck);
  }
  hook('onAfterRootFinalRevalidation', {
    mode: traversalMode,
    rootIdentityRevalidated,
  });

  filesInternal.sort((left, right) => {
    if (left.relativePath !== right.relativePath) {
      return left.relativePath < right.relativePath ? -1 : 1;
    }
    return left.nonUtf8 === right.nonUtf8 ? 0 : left.nonUtf8 ? 1 : -1;
  });

  const byPath = new Map(filesInternal.map((file) => [file.relativePath, file]));

  // Validate real WebAssembly headers on every `.wasm` file (including any
  // additional static wasm modules): magic + version must be present.
  for (const file of filesInternal) {
    if (!file.isWasm) continue;
    if (file.sha256 === null) continue; // unreadable/oversized/changed already failed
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
    if (file.sha256 === null) return null; // read/changed/oversize violation already recorded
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
    for (const violation of validateHtmlEntry(text).violations) {
      addViolation({
        code: violation.code,
        relativePath: html.relativePath,
        bytes: html.bytes,
        message: violation.message,
      });
    }
  }

  const js = requireEntry(REQUIRED_ENTRIES.js, 'JavaScript');
  if (js !== null && js.bytes > 0) {
    const text = js.textContent ? js.textContent.toString('utf8') : '';
    for (const violation of validateJsEntry(text).violations) {
      addViolation({
        code: violation.code,
        relativePath: js.relativePath,
        bytes: js.bytes,
        message: violation.message,
      });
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
  const withinLimit =
    violations.length === 0 && !aborted && rootIdentityRevalidated;
  const report = {
    schema: REPORT_SCHEMA,
    limitBytes: HARD_CAP_BYTES,
    maxFileCount: MAX_FILE_COUNT,
    budgetBasis: 'uncompressed_file_bytes',
    withinLimit,
    traversalMode,
    rootIdentityRevalidated,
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
  lines.push(`traversalMode: ${report.traversalMode}`);
  lines.push(`rootIdentityRevalidated: ${report.rootIdentityRevalidated}`);
  lines.push(`withinLimit: ${report.withinLimit}`);
  process.stdout.write(`${lines.join('\n')}\n`);
}

function printViolations(stream, label, items) {
  for (const item of items) {
    const location = item.relativePath === null ? '- ' : safeDisplay(item.relativePath);
    const bytes = item.bytes === null || item.bytes === undefined ? 'n/a' : String(item.bytes);
    stream.write(`check-size: ${label} [${item.code}] ${location} bytes=${bytes}: ${item.message}\n`);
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
