#!/usr/bin/env node
// Fail-closed static-asset budget checker for the Cloudflare Pages output
// directory produced by `tools/cloudflare-pages/build.sh`.
//
// Dependency-free Node CLI (built-ins only). It never executes, imports or
// JavaScript-evaluates anything inside the scanned root. Every filesystem
// read/stat is performed through `tools/cloudflare-pages/fsbroker.py` using
// Python stdlib `dir_fd=` operations pinned to already-open directory file
// descriptors (O_DIRECTORY|O_NOFOLLOW on open; O_NOFOLLOW on every child).
// Path name swaps, planted symlinks or replaced real directories therefore
// cannot redirect reads/hashes to an unrelated tree; the pathname identity is
// also revalidated at checkpoints to fail closed on persistent replacement.
// Unsupported Python/platform primitives fail with a typed ERR_PLATFORM error;
// there is no fallback to path-based traversal.
//
// It reads every regular file under the pinned root recursively, fails on
// symlinks, non-regular entries and unreadable files, enforces an immutable
// hard per-file cap of 25 MiB (26,214,400 uncompressed on-disk bytes) and a
// 20,000-file deployment count gate, and validates executable static entry
// references with bounded HTML/JS tokenizers:
//   - HTML: real script elements (comments, attributes, rawtext/RCDATA
//     elements and template inertness handled) must execute exactly the
//     normal glue import ./d2s_web.js;
//   - JS: executable string/template literals must resolve exactly to root
//     d2s_web_bg.wasm, and every `new URL(...)` call must be exactly
//     `new URL("d2s_web_bg.wasm", import.meta.url)` (string concatenation,
//     dynamic templates, non-literal arguments, other bases/modules fail);
//   - wasm: every `.wasm` file must start with the real WebAssembly magic and
//     version header.
//
// There is deliberately no environment override, no ignore list, no
// compression-ratio accounting and no "best effort" mode. `--warn-bytes` can
// only lower an advisory warning threshold below the hard cap. A failure exits
// non-zero with a typed error code naming the relative file and exact bytes
// where one exists.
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
  closeSync,
  constants as fsConstants,
  fstatSync,
  lstatSync,
  openSync,
  readFileSync,
  realpathSync,
  renameSync,
  statSync,
  unlinkSync,
  writeFileSync,
} from 'node:fs';
import { basename, dirname, isAbsolute, join, relative, resolve, sep } from 'node:path';
import { fileURLToPath } from 'node:url';

import { DirFdBroker, FsOpError, preflightDirFd } from './fsdirfd.mjs';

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
const WASM_HEADER = Buffer.from([0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00]);
const SLASH = Buffer.from('/');
const DOT = Buffer.from('.');
const DOTDOT = Buffer.from('..');
const WASM_OPT_VERSION_PATTERN = /^[A-Za-z0-9 .()_+:-]{1,96}$/;
const utf8Fatal = new TextDecoder('utf-8', { fatal: true });
const DIR_OPEN_FLAGS =
  fsConstants.O_RDONLY | (fsConstants.O_DIRECTORY ?? 0) | (fsConstants.O_NOFOLLOW ?? 0);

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
 * device:inode identity. The identity of the initial lstat, the resolved
 * realpath lstat and the O_DIRECTORY|O_NOFOLLOW-opened descriptor are all
 * compared; any difference throws ERR_ROOT_CHANGED instead of trusting a
 * pathname that changed between those observations.
 *
 * The optional third parameter is an internal test seam only (never read from
 * CLI arguments or the environment): it allows deterministic regression tests
 * to swap the pathname between lstat and realpath resolution.
 */
export function validateRoot(rootArg, cwd, testHooks = {}) {
  if (typeof rootArg !== 'string' || rootArg.length === 0 || rootArg.includes('\0')) {
    throw new CheckError('ERR_ROOT_MISSING', '--root requires a non-empty directory path');
  }
  const resolved = resolve(cwd, rootArg);
  let initial;
  try {
    initial = lstatSync(resolved, { bigint: true });
  } catch {
    throw new CheckError('ERR_ROOT_MISSING', '--root directory does not exist or cannot be inspected');
  }
  if (initial.isSymbolicLink()) {
    throw new CheckError('ERR_ROOT_SYMLINK', '--root must not be a symbolic link');
  }
  if (!initial.isDirectory()) {
    throw new CheckError('ERR_ROOT_NOT_DIR', '--root must be a regular directory');
  }
  if (typeof testHooks.afterInitialLstat === 'function') {
    testHooks.afterInitialLstat();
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
    throw new CheckError('ERR_ROOT_CHANGED', 'resolved root changed type during root validation');
  }
  if (statIdentity(realInfo) !== statIdentity(initial)) {
    throw new CheckError(
      'ERR_ROOT_CHANGED',
      'root identity changed between initial inspection and realpath resolution',
    );
  }
  if (typeof testHooks.afterRealpath === 'function') {
    testHooks.afterRealpath();
  }
  const rootOfFs = resolve(real, sep);
  if (real === rootOfFs || resolve(real, '..') === real) {
    throw new CheckError('ERR_ROOT_UNSAFE', '--root must not be a filesystem root');
  }
  let fd = null;
  try {
    fd = openSync(real, DIR_OPEN_FLAGS);
  } catch (error) {
    throw new CheckError(
      'ERR_ROOT_CHANGED',
      `root directory could not be opened without following links (${fsFailureCode(error)})`,
    );
  }
  try {
    let fdInfo;
    try {
      fdInfo = fstatSync(fd, { bigint: true });
    } catch {
      throw new CheckError('ERR_ROOT_CHANGED', 'opened root descriptor could not be inspected');
    }
    if (!fdInfo.isDirectory() || statIdentity(fdInfo) !== statIdentity(initial)) {
      throw new CheckError(
        'ERR_ROOT_CHANGED',
        'opened root identity does not match the validated root identity',
      );
    }
    if (typeof testHooks.afterOpen === 'function') {
      testHooks.afterOpen();
    }
  } finally {
    try {
      closeSync(fd);
    } catch {
      // A close error on an already-invalid descriptor does not change the validation result.
    }
  }
  return { resolved, real, identity: statIdentity(initial) };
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

function violationSort(left, right) {
  const a = left.relativePath ?? '';
  const b = right.relativePath ?? '';
  if (a !== b) return a < b ? -1 : 1;
  if (left.code !== right.code) return left.code < right.code ? -1 : 1;
  return 0;
}

function dedupeViolations(violations) {
  const seen = new Set();
  return violations.filter((violation) => {
    const key = `${violation.code}|${violation.relativePath ?? ''}|${violation.message}`;
    if (seen.has(key)) return false;
    seen.add(key);
    return true;
  });
}

// ---------------------------------------------------------------------------
// Bounded static JS tokenizer, HTML tokenizer and entry-reference validation.
//
// These are NOT a general JavaScript interpreter or a browser HTML parser.
// They lex comments, strings, template literals (tracking dynamic
// substitutions separately), regex literals and punctuation, and implement a
// bounded HTML tokenizer with comments, quoted attributes, rawtext/RCDATA
// elements (script, style, textarea, title, xmp, iframe, noembed, noframes,
// noscript, plaintext), template inertness and foreign-content rejection so
// that entry references are validated from executable script elements only.
// No scanned content is ever executed or evaluated.
// ---------------------------------------------------------------------------

const REGEX_PREFIX_KEYWORDS = new Set([
  'return', 'throw', 'case', 'delete', 'void', 'typeof', 'instanceof', 'in',
  'of', 'new', 'yield', 'await', 'else', 'do', 'try', 'finally',
]);
const ALLOWED_SCRIPT_TYPES = new Set([
  '', 'module', 'text/javascript', 'application/javascript', 'text/ecmascript',
  'application/ecmascript',
]);
const STATIC_BASE_URL = 'https://d2s.invalid/d2s_web.js';
const RAW_TEXT_ELEMENTS = new Set([
  'script', 'style', 'textarea', 'title', 'xmp', 'iframe', 'noembed', 'noframes',
  'noscript',
]);
const ALLOWED_URL_PROPERTIES = new Set(['createObjectURL', 'revokeObjectURL']);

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
      if (next === '/' || next === '*') {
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

function isStringish(token) {
  return token.type === 'string' || token.type === 'template' || token.type === 'template-dynamic';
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

function findMatchingParen(tokens, openIndex) {
  let depth = 0;
  for (let index = openIndex; index < tokens.length; index += 1) {
    const token = tokens[index];
    if (token.type !== 'punct') continue;
    if (token.value === '(') depth += 1;
    else if (token.value === ')') {
      depth -= 1;
      if (depth === 0) return index;
      if (depth < 0) return -1;
    }
  }
  return -1;
}

function splitCallArguments(tokens, openIndex, closeIndex) {
  const args = [];
  let current = [];
  let depth = 0;
  for (let index = openIndex + 1; index < closeIndex; index += 1) {
    const token = tokens[index];
    if (token.type === 'punct') {
      if (token.value === '(' || token.value === '[' || token.value === '{') depth += 1;
      else if (token.value === ')' || token.value === ']' || token.value === '}') depth -= 1;
      else if (token.value === ',' && depth === 0) {
        args.push(current);
        current = [];
        continue;
      }
    }
    current.push(token);
  }
  if (current.length > 0 || args.length > 0) args.push(current);
  return args;
}

function isExactImportMetaUrl(tokens) {
  return (
    tokens.length === 5 &&
    tokens[0].type === 'ident' &&
    tokens[0].value === 'import' &&
    tokens[1].type === 'punct' &&
    tokens[1].value === '.' &&
    tokens[2].type === 'ident' &&
    tokens[2].value === 'meta' &&
    tokens[3].type === 'punct' &&
    tokens[3].value === '.' &&
    tokens[4].type === 'ident' &&
    tokens[4].value === 'url'
  );
}

function describeArg(tokens) {
  if (tokens.length === 1 && (tokens[0].type === 'string' || tokens[0].type === 'template')) {
    return safeDisplay(tokens[0].value);
  }
  if (tokens.length === 1 && tokens[0].type === 'template-dynamic') {
    return 'a dynamic template';
  }
  if (tokens.length === 1 && tokens[0].type === 'ident') {
    return `identifier ${safeDisplay(tokens[0].value)}`;
  }
  if (tokens.length > 1 && tokens.some((token) => token.type === 'punct' && token.value === '+')) {
    return 'a concatenation expression';
  }
  return 'a non-literal expression';
}

function operandSpanLeft(tokens, index) {
  // Returns [start, endExclusive] for one primary operand ending at index.
  const token = tokens[index];
  if (token === undefined) return null;
  if (isStringish(token) || token.type === 'ident' || token.type === 'number' || token.type === 'regex') {
    return [index, index + 1];
  }
  if (token.type === 'punct' && token.value === ')') {
    let depth = 0;
    for (let cursor = index; cursor >= 0; cursor -= 1) {
      const item = tokens[cursor];
      if (item.type !== 'punct') continue;
      if (item.value === ')') depth += 1;
      else if (item.value === '(') {
        depth -= 1;
        if (depth === 0) return [cursor, index + 1];
      }
    }
  }
  return null;
}

function operandSpanRight(tokens, index) {
  const token = tokens[index];
  if (token === undefined) return null;
  if (isStringish(token) || token.type === 'ident' || token.type === 'number' || token.type === 'regex') {
    return [index, index + 1];
  }
  if (token.type === 'punct' && token.value === '(') {
    let depth = 0;
    for (let cursor = index; cursor < tokens.length; cursor += 1) {
      const item = tokens[cursor];
      if (item.type !== 'punct') continue;
      if (item.value === '(') depth += 1;
      else if (item.value === ')') {
        depth -= 1;
        if (depth === 0) return [index, cursor + 1];
      }
    }
  }
  return null;
}

function validateAdditiveChains(tokens, violations) {
  const visited = new Set();
  for (let index = 0; index < tokens.length; index += 1) {
    const token = tokens[index];
    if (token.type !== 'punct' || token.value !== '+') continue;
    // Find the operand immediately left and right of this '+'.
    const left = operandSpanLeft(tokens, index - 1);
    if (left === null) continue;
    const right = operandSpanRight(tokens, index + 1);
    if (right === null) continue;
    let start = left[0];
    let end = right[1];
    // Extend the chain across neighboring '+' operators at the same simple
    // token level (operands are single tokens or parenthesized groups).
    for (;;) {
      if (start >= 1 && tokens[start - 1].type === 'punct' && tokens[start - 1].value === '+') {
        const prev = operandSpanLeft(tokens, start - 2);
        if (prev === null) break;
        start = prev[0];
        continue;
      }
      break;
    }
    for (;;) {
      if (end < tokens.length && tokens[end].type === 'punct' && tokens[end].value === '+') {
        const next = operandSpanRight(tokens, end + 1);
        if (next === null) break;
        end = next[1];
        continue;
      }
      break;
    }
    const key = `${start}:${end}`;
    if (visited.has(key)) continue;
    visited.add(key);
    // Split operands on top-level '+' within [start, end).
    const operands = [];
    let cursor = start;
    let depth = 0;
    let currentStart = start;
    while (cursor < end) {
      const item = tokens[cursor];
      if (item.type === 'punct') {
        if (item.value === '(' || item.value === '[' || item.value === '{') depth += 1;
        else if (item.value === ')' || item.value === ']' || item.value === '}') depth -= 1;
        else if (item.value === '+' && depth === 0) {
          operands.push(tokens.slice(currentStart, cursor));
          currentStart = cursor + 1;
        }
      }
      cursor += 1;
    }
    operands.push(tokens.slice(currentStart, end));
    let allStatic = true;
    let dynamic = false;
    const staticPieces = [];
    let hasDynamicLiteral = false;
    for (const operand of operands) {
      if (operand.length === 1 && (operand[0].type === 'string' || operand[0].type === 'template')) {
        staticPieces.push(operand[0].value);
      } else if (operand.length === 1 && operand[0].type === 'template-dynamic') {
        dynamic = true;
        allStatic = false;
        if (isWasmLikeLiteral(operand[0].value)) {
          hasDynamicLiteral = true;
          staticPieces.push(operand[0].value);
        }
      } else {
        dynamic = true;
        allStatic = false;
      }
    }
    const knownJoined = staticPieces.join('');
    if (allStatic) {
      if (isWasmLikeLiteral(knownJoined)) {
        const resolved = resolveRootAssetSpecifier(knownJoined);
        if (resolved !== REQUIRED_ENTRIES.wasm) {
          violations.push({
            code: 'ERR_JS_WASM_REF',
            message: `JavaScript glue concatenation yields wasm specifier ${safeDisplay(knownJoined)} that does not resolve to the required root module ${REQUIRED_ENTRIES.wasm}`,
          });
        }
      }
    } else if (dynamic && (isWasmLikeLiteral(knownJoined) || hasDynamicLiteral)) {
      violations.push({
        code: 'ERR_JS_WASM_REF',
        message: 'JavaScript glue has a dynamic string/template concatenation that could reference a wasm module and cannot be uniquely verified',
      });
    }
  }
}

/**
 * Bounded validation of the generated JavaScript glue:
 *   - all tokenization is static; comments/regex/strings/templates are
 *     distinguished and no code is evaluated;
 *   - executable string/static-template literals containing `.wasm` must be a
 *     plain relative/root specifier resolving to exactly root
 *     `d2s_web_bg.wasm`; dynamic templates or concatenations that could form a
 *     wasm specifier are rejected;
 *   - every `new URL(...)` call must be exactly
 *     `new URL("d2s_web_bg.wasm", import.meta.url)` (or `./`/root-slash
 *     equivalent resolving to the same root module). Non-literal arguments,
 *     identifiers, concatenations, dynamic templates, other bases and
 *     additional/conflicting calls are rejected even when a good call exists;
 *   - at least one exact executable module URL reference is required;
 *   - URL identifier uses other than the exact new URL reference, `typeof`/
 *     `instanceof` checks and `createObjectURL`/`revokeObjectURL` calls are
 *     rejected (pinned glue-shape audit).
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
    if (isStringish(token) && isWasmLikeLiteral(token.value)) {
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
  for (const literalToken of wasmLiterals) {
    const resolved = resolveRootAssetSpecifier(literalToken.value);
    if (resolved !== REQUIRED_ENTRIES.wasm) {
      violations.push({
        code: 'ERR_JS_WASM_REF',
        message: `JavaScript glue references wasm specifier ${safeDisplay(literalToken.value)} that does not resolve to the required root module ${REQUIRED_ENTRIES.wasm}`,
      });
    }
  }
  validateAdditiveChains(tokens, violations);

  let validModuleUrlReferences = 0;
  const acceptedUrlTokenIndices = new Set();
  for (let index = 0; index < tokens.length; index += 1) {
    const token = tokens[index];
    if (token.type !== 'ident' || token.value !== 'new') continue;
    let urlIndex = -1;
    let openIndex = -1;
    if (tokens[index + 1]?.type === 'ident' && tokens[index + 1].value === 'URL') {
      urlIndex = index + 1;
      openIndex = index + 2;
    } else if (
      tokens[index + 1]?.type === 'ident' &&
      tokens[index + 1].value === 'globalThis' &&
      tokens[index + 2]?.type === 'punct' &&
      tokens[index + 2].value === '.' &&
      tokens[index + 3]?.type === 'ident' &&
      tokens[index + 3].value === 'URL'
    ) {
      urlIndex = index + 3;
      openIndex = index + 4;
    }
    if (urlIndex === -1) continue;
    const open = tokens[openIndex];
    if (open?.type !== 'punct' || open.value !== '(') {
      violations.push({
        code: 'ERR_JS_WASM_REF',
        message: 'JavaScript glue contains a new URL expression that is not the exact required static module reference',
      });
      continue;
    }
    const closeIndex = findMatchingParen(tokens, openIndex);
    if (closeIndex === -1) {
      violations.push({
        code: 'ERR_JS_WASM_REF',
        message: 'JavaScript glue new URL(...) expression is malformed or unterminated',
      });
      continue;
    }
    const args = splitCallArguments(tokens, openIndex, closeIndex);
    const arg0 = args[0] ?? [];
    const arg1 = args[1] ?? [];
    let valid = false;
    if (args.length === 2) {
      const arg0IsSingleStatic =
        arg0.length === 1 && (arg0[0].type === 'string' || arg0[0].type === 'template');
      if (arg0IsSingleStatic) {
        const resolved = resolveRootAssetSpecifier(arg0[0].value);
        if (resolved !== REQUIRED_ENTRIES.wasm) {
          violations.push({
            code: 'ERR_JS_WASM_REF',
            message: `JavaScript glue new URL(${safeDisplay(arg0[0].value)}, ...) does not resolve to the required root module ${REQUIRED_ENTRIES.wasm}`,
          });
        } else if (!isExactImportMetaUrl(arg1)) {
          violations.push({
            code: 'ERR_JS_WASM_REF',
            message: 'JavaScript glue new URL wasm reference is not resolved against import.meta.url',
          });
        } else {
          valid = true;
        }
      } else if (arg0.length === 1 && arg0[0].type === 'template-dynamic') {
        violations.push({
          code: 'ERR_JS_WASM_REF',
          message: 'JavaScript glue has a dynamic template literal in a new URL(...) expression; it cannot be uniquely verified as the required root module',
        });
      } else if (arg0.length === 1 && arg0[0].type === 'ident') {
        violations.push({
          code: 'ERR_JS_WASM_REF',
          message: `JavaScript glue has a non-literal new URL(...) argument (identifier ${safeDisplay(arg0[0].value)}); module reference cannot be uniquely verified`,
        });
      } else if (arg0.some((item) => item.type === 'punct' && item.value === '+')) {
        violations.push({
          code: 'ERR_JS_WASM_REF',
          message: 'JavaScript glue has a new URL(...) concatenation argument; module reference cannot be uniquely verified',
        });
      } else {
        violations.push({
          code: 'ERR_JS_WASM_REF',
          message: `JavaScript glue has a non-literal new URL(...) argument (${describeArg(arg0)}); module reference cannot be uniquely verified`,
        });
      }
    } else {
      violations.push({
        code: 'ERR_JS_WASM_REF',
        message: 'JavaScript glue new URL(...) expression does not have the exact (specifier, import.meta.url) arguments',
      });
    }
    if (valid) {
      validModuleUrlReferences += 1;
      acceptedUrlTokenIndices.add(urlIndex);
    }
  }
  if (validModuleUrlReferences === 0) {
    violations.push({
      code: 'ERR_JS_WASM_REF',
      message: `JavaScript glue has no executable new URL("${REQUIRED_ENTRIES.wasm}", import.meta.url) module reference`,
    });
  }
  // Restrict other URL identifier uses to the pinned glue's known safe APIs.
  for (let index = 0; index < tokens.length; index += 1) {
    const token = tokens[index];
    if (token.type !== 'ident' || token.value !== 'URL') continue;
    if (acceptedUrlTokenIndices.has(index)) continue;
    const prev = tokens[index - 1];
    const next = tokens[index + 1];
    if (prev?.type === 'ident' && (prev.value === 'typeof' || prev.value === 'instanceof')) continue;
    if (
      next?.type === 'punct' &&
      next.value === '.' &&
      tokens[index + 2]?.type === 'ident' &&
      ALLOWED_URL_PROPERTIES.has(tokens[index + 2].value)
    ) {
      continue;
    }
    violations.push({
      code: 'ERR_JS_WASM_REF',
      message: 'JavaScript glue uses the URL identifier outside the allowed pinned module-reference/typeof/instanceof/blob-URL API shape',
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

function isHtmlSpace(ch) {
  return ch === ' ' || ch === '\t' || ch === '\n' || ch === '\f' || ch === '\r';
}

function isAsciiAlpha(ch) {
  return ch !== undefined && /[A-Za-z]/.test(ch);
}

/**
 * Parses a start or end tag at `start` ('<'). Returns null when the '<' does
 * not begin a valid tag. Handles quoted/unquoted attributes with '/' treated
 * as an attribute separator (HTML5 tag state) and reports malformed/unclosed
 * tags fail-closed.
 */
function parseHtmlTag(text, start, isEndTag) {
  let i = start + (isEndTag ? 2 : 1);
  let name = '';
  while (i < text.length && !isHtmlSpace(text[i]) && text[i] !== '/' && text[i] !== '>') {
    name += text[i];
    i += 1;
  }
  if (name === '' || !/^[A-Za-z][A-Za-z0-9:-]*$/.test(name)) {
    return null;
  }
  const attrs = [];
  const seen = new Set();
  let duplicateAttr = null;
  let malformed = false;
  let closed = false;
  let selfClosing = false;
  while (i < text.length) {
    while (i < text.length && (isHtmlSpace(text[i]) || text[i] === '/')) {
      if (text[i] === '/' && text[i + 1] === '>') selfClosing = true;
      i += 1;
    }
    if (i >= text.length) {
      malformed = true;
      break;
    }
    if (text[i] === '>') {
      i += 1;
      closed = true;
      break;
    }
    let attrName = '';
    while (
      i < text.length &&
      !isHtmlSpace(text[i]) &&
      text[i] !== '=' &&
      text[i] !== '/' &&
      text[i] !== '>'
    ) {
      attrName += text[i];
      i += 1;
    }
    if (attrName === '') {
      malformed = true;
      i += 1;
      continue;
    }
    const lowerName = attrName.toLowerCase();
    if (seen.has(lowerName)) duplicateAttr = lowerName;
    seen.add(lowerName);
    while (i < text.length && isHtmlSpace(text[i])) i += 1;
    let value = '';
    if (text[i] === '=') {
      i += 1;
      while (i < text.length && isHtmlSpace(text[i])) i += 1;
      if (i < text.length && (text[i] === '"' || text[i] === '\'')) {
        const quote = text[i];
        i += 1;
        const valueStart = i;
        while (i < text.length && text[i] !== quote) i += 1;
        if (i >= text.length) {
          malformed = true;
          value = text.slice(valueStart);
        } else {
          value = text.slice(valueStart, i);
          i += 1;
        }
      } else {
        const valueStart = i;
        while (i < text.length && !isHtmlSpace(text[i]) && text[i] !== '>') i += 1;
        value = text.slice(valueStart, i);
      }
    }
    attrs.push({ name: lowerName, value });
  }
  return {
    name: name.toLowerCase(),
    attrs,
    duplicateAttr,
    selfClosing,
    closed,
    malformed,
    end: i,
    isEndTag,
  };
}

function getAttr(tag, name) {
  const found = tag.attrs.find((attr) => attr.name === name);
  return found === undefined ? null : found.value;
}

function findRawTextEnd(text, from, name) {
  const pattern = new RegExp(`</${name}(?=[\\t\\n\\f\\r />])`, 'ig');
  pattern.lastIndex = from;
  const match = pattern.exec(text);
  return match === null ? -1 : match.index;
}

/**
 * Bounded HTML tokenizer / entry validation:
 *   - comments (including unclosed comments running to EOF), doctypes and
 *     bogus comments are skipped;
 *   - tags and attributes are parsed with quoted values, unquoted values and
 *     '/' as an attribute separator so `<script/src=...>` is recognized as a
 *     script with `src`;
 *   - rawtext/RCDATA elements (script, style, textarea, title, xmp, iframe,
 *     noembed, noframes, noscript, plaintext) consume their content so a
 *     `<script>` substring inside CSS/textarea/plain text is not executable;
 *   - template elements are inert for script execution;
 *   - foreign content (svg/math) is rejected unsupported;
 *   - every executable script element (outside templates) must either have
 *     `src` exactly equal to ./d2s_web.js, or have no src with an allowed
 *     JavaScript/module type whose inline module specifiers (static import,
 *     side-effect import, export-from, literal dynamic import) are all exactly
 *     ./d2s_web.js; non-literal dynamic imports and unsupported script types
 *     are rejected; at least one executable entry reference is required.
 */
function validateHtmlEntry(text) {
  const violations = [];
  const htmlLength = text.length;
  let i = 0;
  let templateDepth = 0;
  let entryReferences = 0;

  const add = (message) => violations.push({ code: 'ERR_HTML_JS_REF', message });

  while (i < htmlLength) {
    const ch = text[i];
    if (ch !== '<') {
      i += 1;
      continue;
    }
    if (text.startsWith('<!--', i)) {
      if (text.startsWith('<!-->', i)) {
        i += 5;
        continue;
      }
      if (text.startsWith('<!--->', i)) {
        i += 6;
        continue;
      }
      const end = text.indexOf('-->', i + 4);
      if (end === -1) {
        i = htmlLength;
        break;
      }
      i = end + 3;
      continue;
    }
    if (text.startsWith('<!', i) || text.startsWith('<?', i)) {
      const end = text.indexOf('>', i + 2);
      i = end === -1 ? htmlLength : end + 1;
      continue;
    }
    if (text.startsWith('</', i)) {
      const endTag = parseHtmlTag(text, i, true);
      if (endTag === null) {
        i += 2;
        continue;
      }
      if (endTag.name === 'template' && templateDepth > 0) templateDepth -= 1;
      i = endTag.end;
      continue;
    }
    const startTag = parseHtmlTag(text, i, false);
    if (startTag === null) {
      i += 1;
      continue;
    }
    i = startTag.end;
    if (!startTag.closed || startTag.malformed) {
      add(`HTML tag <${startTag.name}> is malformed or unclosed`);
      if (startTag.end >= htmlLength) break;
    }
    const name = startTag.name;
    if (name === 'svg' || name === 'math') {
      add(`HTML foreign content <${name}> is not supported in this static entry`);
      continue;
    }
    if (name === 'template') {
      templateDepth += 1;
      continue;
    }
    if (RAW_TEXT_ELEMENTS.has(name) || name === 'plaintext') {
      let contentStart = i;
      let contentEnd = -1;
      let afterEnd = htmlLength;
      let endTagFound = false;
      if (name === 'plaintext') {
        contentEnd = htmlLength;
      } else {
        const found = findRawTextEnd(text, contentStart, name);
        if (found === -1) {
          contentEnd = htmlLength;
        } else {
          endTagFound = true;
          contentEnd = found;
          const close = text.indexOf('>', found + 2 + name.length);
          afterEnd = close === -1 ? htmlLength : close + 1;
        }
      }
      if (name === 'script' && templateDepth === 0) {
        if (startTag.duplicateAttr !== null) {
          add(`HTML script has duplicate attribute ${safeDisplay(startTag.duplicateAttr)}`);
        }
        const src = getAttr(startTag, 'src');
        const type = (getAttr(startTag, 'type') ?? '').trim().toLowerCase();
        if (!ALLOWED_SCRIPT_TYPES.has(type)) {
          add(`HTML script has unsupported type ${safeDisplay(type)}; only executable JavaScript/module scripts are allowed`);
        }
        if (!endTagFound && name !== 'plaintext') {
          add('HTML script element is unclosed or malformed');
        }
        if (src !== null) {
          if (src === REQUIRED_GLUE_SPECIFIER) {
            entryReferences += 1;
          } else {
            add(`HTML script src ${safeDisplay(src)} is not the required static glue path ${REQUIRED_GLUE_SPECIFIER}`);
          }
        } else {
          const body = text.slice(contentStart, contentEnd);
          if (body.trim() !== '') {
            const { tokens, malformed } = tokenizeJs(body);
            if (malformed) {
              add('HTML inline script could not be tokenized safely (malformed or unsupported syntax)');
            } else {
              const { specifiers, problems } = collectModuleSpecifiers(tokens);
              for (const problem of problems) add(`HTML inline script ${problem}`);
              for (const { specifier } of specifiers) {
                if (specifier === REQUIRED_GLUE_SPECIFIER) {
                  entryReferences += 1;
                } else {
                  add(`HTML inline script imports ${safeDisplay(specifier)}; only the static glue path ${REQUIRED_GLUE_SPECIFIER} is allowed`);
                }
              }
              const inlineViolations = [];
              validateAdditiveChains(tokens, inlineViolations);
              for (const inlineViolation of inlineViolations) {
                add(inlineViolation.message);
              }
            }
          }
        }
      }
      i = afterEnd;
      continue;
    }
    // Other non-rawtext elements: their attribute values were parsed above, so
    // markup-looking text inside quoted attributes is not treated as a tag.
  }
  if (entryReferences === 0) {
    add(`HTML entry has no executable import of the normal static glue path ${REQUIRED_GLUE_SPECIFIER}`);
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
      if (tokens[index + 1]?.type === 'punct' && tokens[index + 1].value === '*') {
        for (let cursor = index + 2; cursor < tokens.length && cursor < index + 200; cursor += 1) {
          if (
            tokens[cursor].type === 'ident' &&
            tokens[cursor].value === 'from' &&
            tokens[cursor + 1]?.type === 'string'
          ) {
            specifiers.push({ specifier: tokens[cursor + 1].value, kind: 'export-from', index });
            break;
          }
        }
      }
    }
  }
  return { specifiers, problems };
}

// ---------------------------------------------------------------------------
// dir_fd-pinned directory walker.
// ---------------------------------------------------------------------------

function brokerStatToNode(stat) {
  // Broker stats use decimal strings for exact integers; convert sizes for
  // report arithmetic (values <= 2^53 for any realistic file, and cap logic
  // uses BigInt comparisons where needed).
  if (stat === null || typeof stat !== 'object') return stat;
  return {
    ...stat,
    sizeNumber: stat.size === undefined ? 0 : Number(stat.size),
  };
}

function violationFromStat(stat, relativePath, fallbackCode, messagePrefix) {
  if (stat.type === 'symlink') {
    return {
      code: 'ERR_SYMLINK',
      relativePath,
      bytes: null,
      message: 'symbolic links are not followed and are not allowed in the static output',
    };
  }
  if (stat.type === 'missing') {
    return {
      code: fallbackCode,
      relativePath,
      bytes: null,
      message: `${messagePrefix} (entry is missing)`,
    };
  }
  return {
    code: fallbackCode,
    relativePath,
    bytes: stat.size !== undefined ? Number(stat.size) : null,
    message: `${messagePrefix} (${stat.error_code ?? stat.type ?? 'unreadable'})`,
  };
}

/**
 * Scans an already-open root directory handle through `broker`. The root
 * handle is not closed here (caller owns it). `revalidateRoot` returns
 * `{ok, message?}` and is called at root checkpoints; it should verify the
 * intended root identity (and for publisher, parent/artifacts path identity).
 * Every directory is opened relative to its parent fd with O_NOFOLLOW and an
 * identity check against the early snapshot; every file is opened relative to
 * its directory fd with O_NOFOLLOW and snapshot identity/metadata checks.
 * Exported for publish.mjs and tests.
 */
export function checkOpenedRoot(options) {
  const {
    broker,
    rootHandle,
    rootIdentity,
    rootPath = null,
    revalidateRoot,
    hooks = {},
    warnBytes = null,
    wasmOptVersion = null,
  } = options;
  const filesInternal = [];
  const violations = [];
  const warnings = [];
  const seenDirectoryKeys = new Set([rootIdentity]);
  let aborted = false;
  let nonUtf8FileNameCount = 0;
  let rootIdentityRevalidated = false;

  const addViolation = (violation) => {
    violations.push(violation);
  };
  const hook = (name, payload) => {
    if (typeof hooks[name] === 'function') hooks[name](payload);
  };

  const rootDisplay = { relativePath: '.', nonUtf8: false };
  const verifyRoot = (phase) => {
    if (typeof revalidateRoot !== 'function') return true;
    const result = revalidateRoot(phase);
    if (result && result.ok === false) {
      addViolation({
        code: result.code ?? 'ERR_ROOT_CHANGED',
        relativePath: rootDisplay.relativePath,
        bytes: null,
        message: result.message ?? `root directory identity or path changed during scan (${phase})`,
      });
      return false;
    }
    return true;
  };

  const verifyChildDir = (dir, phase) => {
    if (dir.isRoot) return verifyRoot(phase);
    if (dir.pathBuf === null) return true;
    let st;
    try {
      st = broker.statPathBuf(dir.pathBuf);
    } catch {
      st = { type: 'error' };
    }
    if (st.type !== 'dir' || st.identity !== dir.identity) {
      addViolation({
        code: 'ERR_DIR_CHANGED',
        relativePath: formatRelativePath(dir.relBuf).relativePath,
        bytes: null,
        message: `directory identity or path changed during scan (${phase})`,
      });
      return false;
    }
    return true;
  };

  const verifyDir = (dir, phase) => (dir.isRoot ? verifyRoot(phase) : verifyChildDir(dir, phase));

  const closeDirHandle = (dir) => {
    // The root handle is owned by the caller.
    if (dir.isRoot) return;
    if (dir.handle !== null && dir.handle !== undefined) {
      const handle = dir.handle;
      dir.handle = null;
      try {
        broker.closeHandle(handle);
      } catch {
        // ignore close failures during cleanup/abort
      }
    }
  };

  const failScanRoot = (message) => {
    addViolation({
      code: 'ERR_ROOT_CHANGED',
      relativePath: rootDisplay.relativePath,
      bytes: null,
      message,
    });
    const report = buildReport({
      filesInternal,
      violations,
      warnings,
      nonUtf8FileNameCount,
      wasmOptVersion,
      withinLimit: false,
      rootIdentityRevalidated: false,
    });
    return { report, violations: report.violations, warnings, withinLimit: false };
  };

  if (!verifyRoot('start')) {
    return failScanRoot('root directory could not be revalidated before scanning');
  }
  hook('onRootOpened', { mode: 'dirfd' });

  const stack = [
    {
      handle: rootHandle,
      identity: rootIdentity,
      relBuf: Buffer.alloc(0),
      pathBuf: rootPath === null ? null : Buffer.from(rootPath, 'utf8'),
      depth: 0,
      isRoot: true,
    },
  ];

  try {
    while (stack.length > 0 && !aborted) {
      const dir = stack.pop();
      const dirDisplay =
        dir.relBuf.length === 0 ? rootDisplay : formatRelativePath(dir.relBuf);
      let dirTrusted = true;

      const trustDir = (phase) => {
        const ok = verifyDir(dir, phase);
        if (!ok) dirTrusted = false;
        return ok;
      };

      if (!trustDir('before-hook')) {
        closeDirHandle(dir);
        if (dir.isRoot) aborted = true;
        continue;
      }
      hook('onBeforeReadDirectory', { relativePath: dirDisplay.relativePath, mode: 'dirfd' });
      if (!trustDir('after-before-read-hook')) {
        closeDirHandle(dir);
        if (dir.isRoot) aborted = true;
        continue;
      }
      let rawEntries;
      try {
        rawEntries = broker.snapshotDir(dir.handle);
      } catch (error) {
        addViolation({
          code: 'ERR_UNREADABLE_DIR',
          relativePath: dirDisplay.relativePath,
          bytes: null,
          message: `directory could not be read (${error?.code ?? 'IO error'})`,
        });
        closeDirHandle(dir);
        continue;
      }
      // Deterministic order independent of filesystem enumeration order.
      rawEntries.sort((left, right) => Buffer.compare(left.nameBuf, right.nameBuf));

      // Early snapshot: every child's identity/type is recorded BEFORE the
      // post-readdir hook runs. That snapshot is the only expected identity
      // for live checks, child directory opens and file opens/reads.
      const earlyEntries = [];
      for (const raw of rawEntries) {
        if (aborted) break;
        const nameBuf = raw.nameBuf;
        const relBuf = dir.relBuf.length === 0
          ? nameBuf
          : Buffer.concat([dir.relBuf, SLASH, nameBuf]);
        const formatted = formatRelativePath(relBuf);
        if (formatted.nonUtf8) nonUtf8FileNameCount += 1;
        earlyEntries.push({ raw, nameBuf, relBuf, formatted });
      }
      hook('onAfterReadDirectory', { relativePath: dirDisplay.relativePath, mode: 'dirfd' });
      if (!trustDir('after-read-hook')) {
        closeDirHandle(dir);
        if (dir.isRoot) aborted = true;
        continue;
      }
      // Re-read live child metadata after the hook, relative to the pinned
      // directory fd, and compare against the early snapshot.
      const liveStats = earlyEntries.length === 0
        ? []
        : broker.lstatMany(dir.handle, earlyEntries.map((item) => item.nameBuf));

      const candidates = [];
      const childDirItems = [];
      for (let index = 0; index < earlyEntries.length; index += 1) {
        if (aborted) break;
        const { raw, nameBuf, relBuf, formatted } = earlyEntries[index];
        const nameIsUnsafe =
          nameBuf.length === 0 ||
          nameBuf.includes(0x00) ||
          nameBuf.includes(0x2f) ||
          nameBuf.includes(0x5c) ||
          nameBuf.equals(DOT) ||
          nameBuf.equals(DOTDOT);
        if (nameIsUnsafe) {
          addViolation({
            code: 'ERR_UNSAFE_NAME',
            relativePath: formatted.relativePath,
            bytes: null,
            message: 'directory-entry name contains a path separator, NUL or dot-segment',
          });
          continue;
        }
        if (raw.type === 'symlink') {
          addViolation({
            code: 'ERR_SYMLINK',
            relativePath: formatted.relativePath,
            bytes: null,
            message: 'symbolic links are not followed and are not allowed in the static output',
          });
          continue;
        }
        if (raw.type === 'error') {
          addViolation({
            code: 'ERR_UNREADABLE_ENTRY',
            relativePath: formatted.relativePath,
            bytes: null,
            message: `entry metadata could not be read (${raw.error_code ?? 'IO error'})`,
          });
          continue;
        }
        const live = liveStats[index] ?? { type: 'missing' };
        if (live.type === 'symlink') {
          addViolation({
            code: 'ERR_SYMLINK',
            relativePath: formatted.relativePath,
            bytes: null,
            message: 'entry was replaced by a symbolic link after directory enumeration',
          });
          continue;
        }
        if (live.type !== raw.type || live.identity === undefined || live.identity !== raw.identity) {
          addViolation({
            code: raw.type === 'dir' || live.type === 'dir' ? 'ERR_DIR_CHANGED' : 'ERR_ENTRY_CHANGED',
            relativePath: formatted.relativePath,
            bytes: live.size !== undefined ? Number(live.size) : null,
            message: 'entry identity or type changed after directory enumeration; refusing to use the replacement',
          });
          continue;
        }
        if (raw.type === 'dir') {
          if (dir.depth + 1 > MAX_DEPTH) {
            addViolation({
              code: 'ERR_DIR_DEPTH',
              relativePath: formatted.relativePath,
              bytes: null,
              message: `directory nesting exceeds the ${MAX_DEPTH}-level limit`,
            });
            continue;
          }
          if (seenDirectoryKeys.has(raw.identity)) {
            addViolation({
              code: 'ERR_DIR_CYCLE',
              relativePath: formatted.relativePath,
              bytes: null,
              message: 'directory cycle detected',
            });
            continue;
          }
          seenDirectoryKeys.add(raw.identity);
          let opened;
          try {
            opened = broker.openDirAt(dir.handle, nameBuf, raw);
          } catch (error) {
            addViolation({
              code: 'ERR_DIR_CHANGED',
              relativePath: formatted.relativePath,
              bytes: null,
              message: error?.message ?? 'child directory could not be opened relative to its parent descriptor',
            });
            continue;
          }
          const childPathBuf = dir.pathBuf === null
            ? null
            : Buffer.concat([dir.pathBuf, Buffer.from(sep, 'utf8'), nameBuf]);
          childDirItems.push({
            handle: opened.handle,
            identity: raw.identity,
            relBuf,
            pathBuf: childPathBuf,
            depth: dir.depth + 1,
            isRoot: false,
          });
          continue;
        }
        if (raw.type !== 'file') {
          addViolation({
            code: 'ERR_NON_REGULAR',
            relativePath: formatted.relativePath,
            bytes: raw.size !== undefined ? Number(raw.size) : null,
            message: 'entry is not a regular file or directory (FIFO, socket or device)',
          });
          continue;
        }
        if (filesInternal.length + candidates.length >= MAX_FILE_COUNT) {
          addViolation({
            code: 'ERR_TOO_MANY_FILES',
            relativePath: formatted.relativePath,
            bytes: raw.size !== undefined ? Number(raw.size) : null,
            message: `more than ${MAX_FILE_COUNT} regular files found; enumeration stopped`,
          });
          aborted = true;
          break;
        }
        const isTopLevel = dir.relBuf.length === 0;
        const wantText =
          isTopLevel &&
          (nameBuf.equals(Buffer.from(REQUIRED_ENTRIES.html)) ||
            nameBuf.equals(Buffer.from(REQUIRED_ENTRIES.js)));
        const isWasm = isWasmRelativePath(relBuf);
        candidates.push({
          early: raw,
          nameBuf,
          relBuf,
          formatted,
          wantText,
          wantHead: isWasm,
          isWasm,
        });
      }

      if (aborted) {
        for (const child of childDirItems) closeDirHandle(child);
        closeDirHandle(dir);
        break;
      }
      if (!trustDir('before-file-operations')) {
        for (const child of childDirItems) closeDirHandle(child);
        closeDirHandle(dir);
        continue;
      }

      const siblingHooks =
        typeof hooks.onBeforeFileRead === 'function' || typeof hooks.onAfterFileRead === 'function';

      const recordResult = (candidate, result) => {
        const entry = {
          relativePath: candidate.formatted.relativePath,
          bytes: result.bytes !== undefined && result.bytes !== null
            ? Number(result.bytes)
            : candidate.early.size !== undefined
              ? Number(candidate.early.size)
              : 0,
          sha256: null,
          nonUtf8: candidate.formatted.nonUtf8,
          isWasm: candidate.isWasm,
          textContent: null,
          wasmHead: null,
        };
        if (result.ok === true) {
          entry.bytes = Number(result.bytes);
          entry.sha256 = result.sha256;
          if (result.text_b64 !== null && result.text_b64 !== undefined) {
            entry.textContent = Buffer.from(result.text_b64, 'base64');
          }
          if (result.head_b64 !== null && result.head_b64 !== undefined) {
            entry.wasmHead = Buffer.from(result.head_b64, 'base64');
          }
        } else {
          addViolation({
            code: result.code ?? 'ERR_UNREADABLE_FILE',
            relativePath: candidate.formatted.relativePath,
            bytes: result.bytes !== undefined ? Number(result.bytes) : entry.bytes,
            message: result.message ?? 'file could not be read safely',
          });
        }
        return entry;
      };

      const toBrokerEntry = (candidate) => ({
        nameBuf: candidate.nameBuf,
        dev: candidate.early.dev,
        ino: candidate.early.ino,
        size: candidate.early.size,
        mtime_ns: candidate.early.mtime_ns,
        ctime_ns: candidate.early.ctime_ns,
        type: candidate.early.type,
        wantText: candidate.wantText,
        wantHead: candidate.wantHead,
      });

      if (candidates.length > 0) {
        if (siblingHooks) {
          for (const candidate of candidates) {
            if (aborted) break;
            if (!trustDir('before-file')) {
              aborted = true;
              break;
            }
            hook('onBeforeFileRead', {
              relativePath: candidate.formatted.relativePath,
                          });
            if (!trustDir('after-before-file-hook')) {
              aborted = true;
              break;
            }
            let results;
            try {
              results = broker.hashFiles(dir.handle, [toBrokerEntry(candidate)], HARD_CAP_BYTES);
            } catch (error) {
              results = [{ ok: false, code: error?.code ?? 'ERR_UNREADABLE_FILE', message: error?.message ?? 'file read failed', bytes: Number(candidate.early.size ?? 0) }];
            }
            const entry = recordResult(candidate, results[0]);
            filesInternal.push(entry);
            hook('onAfterFileRead', { relativePath: candidate.formatted.relativePath });
            if (!trustDir('after-file-read-hook')) {
              // Discard the hash for the file whose read was followed by a
              // path change, and abort scanning so no further entries can be
              // read after the detected replacement.
              entry.sha256 = null;
              entry.textContent = null;
              entry.wasmHead = null;
              aborted = true;
              break;
            }
          }
        } else {
          let results;
          try {
            results = broker.hashFiles(
              dir.handle,
              candidates.map(toBrokerEntry),
              HARD_CAP_BYTES,
            );
          } catch (error) {
            results = candidates.map((candidate) => ({
              ok: false,
              code: error?.code ?? 'ERR_UNREADABLE_FILE',
              message: error?.message ?? 'file read failed',
              bytes: Number(candidate.early.size ?? 0),
            }));
          }
          const addedEntries = [];
          for (let index = 0; index < candidates.length; index += 1) {
            const entry = recordResult(
              candidates[index],
              results[index] ?? {
                ok: false,
                code: 'ERR_UNREADABLE_FILE',
                message: 'broker returned no result for file',
                bytes: Number(candidates[index].early.size ?? 0),
              },
            );
            filesInternal.push(entry);
            addedEntries.push(entry);
          }
          if (!trustDir('after-file-operations')) {
            for (const entry of addedEntries) {
              entry.sha256 = null;
              entry.textContent = null;
              entry.wasmHead = null;
            }
            aborted = true;
          }
        }
      }

      if (!trustDir('after-entries')) {
        aborted = true;
      }
      closeDirHandle(dir);
      if (!aborted) {
        for (let index = childDirItems.length - 1; index >= 0; index -= 1) {
          stack.push(childDirItems[index]);
        }
      } else {
        for (const child of childDirItems) closeDirHandle(child);
      }
    }
  } finally {
    for (const leftover of stack) {
      if (leftover !== undefined && !leftover.isRoot) closeDirHandle(leftover);
    }
  }

  hook('onBeforeRootFinalRevalidation', { mode: 'dirfd' });
  if (verifyRoot('final')) {
    rootIdentityRevalidated = !aborted;
  } else {
    rootIdentityRevalidated = false;
  }
  hook('onAfterRootFinalRevalidation', { mode: 'dirfd', rootIdentityRevalidated });

  if (warnBytes !== null) {
    for (const entry of filesInternal) {
      if (entry.bytes > warnBytes) {
        warnings.push({
          code: 'WARN_FILE_OVER_WARN_THRESHOLD',
          relativePath: entry.relativePath,
          bytes: entry.bytes,
          message: `file is ${entry.bytes} bytes, above the advisory ${warnBytes}-byte warning threshold (hard cap ${HARD_CAP_BYTES} is unchanged)`,
        });
      }
    }
  }
  filesInternal.sort((left, right) => {
    if (left.relativePath !== right.relativePath) {
      return left.relativePath < right.relativePath ? -1 : 1;
    }
    return left.nonUtf8 === right.nonUtf8 ? 0 : left.nonUtf8 ? 1 : -1;
  });
  const byPath = new Map();
  for (const file of filesInternal) {
    if (!byPath.has(file.relativePath)) byPath.set(file.relativePath, file);
  }

  // Validate real WebAssembly headers on every `.wasm` file.
  for (const file of filesInternal) {
    if (!file.isWasm) continue;
    if (file.sha256 === null) continue;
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
    if (head === null || head.length < WASM_HEADER.length || !head.equals(WASM_HEADER)) {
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
    if (file.sha256 === null) return null;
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

  const sortedViolations = dedupeViolations(violations).sort(violationSort);
  const sortedWarnings = dedupeViolations(warnings).sort(violationSort);
  const withinLimit = sortedViolations.length === 0 && !aborted && rootIdentityRevalidated;
  const report = buildReport({
    filesInternal,
    violations: sortedViolations,
    warnings: sortedWarnings,
    nonUtf8FileNameCount,
    wasmOptVersion,
    withinLimit,
    rootIdentityRevalidated,
  });
  return {
    report,
    violations: sortedViolations,
    warnings: sortedWarnings,
    withinLimit,
  };
}

function buildReport({
  filesInternal,
  violations,
  warnings,
  nonUtf8FileNameCount,
  wasmOptVersion,
  withinLimit,
  rootIdentityRevalidated,
}) {
  const files = filesInternal.map((file, index) => ({
    relativePath: file.relativePath,
    bytes: file.bytes,
    sha256: file.sha256,
    _index: index,
  }));
  files.sort((a, b) => {
    if (a.relativePath !== b.relativePath) return a.relativePath < b.relativePath ? -1 : 1;
    return 0;
  });
  const cleanFiles = files.map(({ relativePath, bytes, sha256 }) => ({
    relativePath,
    bytes,
    sha256,
  }));
  const totalBytes = cleanFiles.reduce((sum, file) => sum + file.bytes, 0);
  let largestFile = null;
  for (const file of cleanFiles) {
    if (largestFile === null || file.bytes > largestFile.bytes) {
      largestFile = { relativePath: file.relativePath, bytes: file.bytes };
    }
  }
  return {
    schema: REPORT_SCHEMA,
    limitBytes: HARD_CAP_BYTES,
    maxFileCount: MAX_FILE_COUNT,
    budgetBasis: 'uncompressed_file_bytes',
    withinLimit,
    traversalMode: 'dirfd',
    rootIdentityRevalidated,
    fileCount: cleanFiles.length,
    nonUtf8FileNameCount,
    totalBytes,
    largestFile,
    files: cleanFiles,
    entryPoints: { ...REQUIRED_ENTRIES },
    wasmOptVersion: wasmOptVersion ?? null,
    violations: violations.map((violation) => ({ ...violation })),
    warnings: warnings.map((warning) => ({ ...warning })),
  };
}

/**
 * Scans a root directory fail-closed using the dir_fd broker and returns the
 * report object plus violations. `rootInfo` must come from `validateRoot` and
 * carries the expected dev:ino identity; the broker re-opens the root with
 * O_DIRECTORY|O_NOFOLLOW and compares identities, and the pathname identity is
 * revalidated before/after scanning. Exported for tests and the CLI.
 */
export function checkStaticDirectory(rootInfo, options = {}) {
  if (
    rootInfo === null ||
    typeof rootInfo !== 'object' ||
    typeof rootInfo.real !== 'string' ||
    typeof rootInfo.identity !== 'string'
  ) {
    throw new CheckError('ERR_ROOT', 'rootInfo must be produced by validateRoot()');
  }
  try {
    preflightDirFd();
  } catch (error) {
    throw new CheckError(error.code ?? 'ERR_PLATFORM', error.message);
  }
  const broker = new DirFdBroker();
  let rootHandle = null;
  try {
    let opened;
    try {
      opened = broker.openRoot(rootInfo.real);
    } catch (error) {
      const code = error instanceof FsOpError ? error.code : 'ERR_ROOT_CHANGED';
      const violations = [{
        code: 'ERR_ROOT_CHANGED',
        relativePath: '.',
        bytes: null,
        message: `root directory could not be opened for scanning (${code}: ${error?.message ?? 'error'})`,
      }];
      const report = buildReport({
        filesInternal: [],
        violations,
        warnings: [],
        nonUtf8FileNameCount: 0,
        wasmOptVersion: options.wasmOptVersion ?? null,
        withinLimit: false,
        rootIdentityRevalidated: false,
      });
      return { report, violations: report.violations, warnings: [], withinLimit: false };
    }
    rootHandle = opened.handle;
    if (opened.identity !== rootInfo.identity) {
      broker.closeHandle(rootHandle);
      rootHandle = null;
      const violations = [{
        code: 'ERR_ROOT_CHANGED',
        relativePath: '.',
        bytes: null,
        message: 'root directory identity no longer matches the validated root identity',
      }];
      const report = buildReport({
        filesInternal: [],
        violations,
        warnings: [],
        nonUtf8FileNameCount: 0,
        wasmOptVersion: options.wasmOptVersion ?? null,
        withinLimit: false,
        rootIdentityRevalidated: false,
      });
      return { report, violations: report.violations, warnings: [], withinLimit: false };
    }
    const rootRealBuf = Buffer.from(rootInfo.real, 'utf8');
    const revalidateRoot = () => {
      const st = broker.statPath(rootInfo.real);
      if (st.type !== 'dir' || st.identity !== rootInfo.identity) {
        return {
          ok: false,
          message: 'root directory pathname identity changed or was replaced during scan',
        };
      }
      return { ok: true };
    };
    return checkOpenedRoot({
      broker,
      rootHandle,
      rootIdentity: rootInfo.identity,
      rootPath: rootInfo.real,
      revalidateRoot,
      hooks: options.hooks ?? {},
      warnBytes: options.warnBytes ?? null,
      wasmOptVersion: options.wasmOptVersion ?? null,
    });
  } finally {
    if (rootHandle !== null) {
      try {
        broker.closeHandle(rootHandle);
      } catch {
        // ignore close failure during cleanup
      }
    }
    broker.close();
  }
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
    try {
      checkJsonDestination(args.json, cwd, rootInfo.real);
    } catch (error) {
      process.stderr.write(`check-size: [${error.code ?? 'ERR_JSON_PATH'}] ${error.message}\n`);
      return 2;
    }
  }
  let result;
  try {
    result = checkStaticDirectory(rootInfo, {
      warnBytes: args.warnBytes,
      wasmOptVersion: args.wasmOptVersion,
    });
  } catch (error) {
    if (error instanceof CheckError) {
      process.stderr.write(`check-size: [${error.code ?? 'ERR_PLATFORM'}] ${error.message}\n`);
      return 2;
    }
    process.stderr.write(`check-size: [ERR_SCAN] ${error?.message ?? 'scan failed'}\n`);
    return 1;
  }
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
