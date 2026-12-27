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
// references with maintained parsers (parse5 HTML5 tree construction and
// acorn ECMAScript AST) under a bounded pinned-shape policy:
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
import { loadParsers, parsersSync } from './parsers.mjs';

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
let parserLoadFailure = null;
try {
  await loadParsers();
} catch (error) {
  parserLoadFailure = error;
}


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

// Maintained-parser static validation of the pinned HTML/JS entry shape.
//
// HTML is parsed with parse5 (HTML5 tree construction/tokenizer, pinned
// version) and executable `<script type="module">` elements are extracted from
// the real DOM tree: comments, attribute values, rawtext/RCDATA elements,
// inert template contents and foreign content are handled by the HTML5 parser
// rather than substring heuristics. JavaScript (inline module scripts and the
// generated glue) is parsed with acorn (ECMAScript parser, pinned version);
// every syntax node including template substitutions is walked statically.
// Nothing is executed or evaluated. This is a fail-closed structural audit for
// the pinned generated static entry shape (module script type, exact
// ./d2s_web.js import, exact root d2s_web_bg.wasm module URL, bounded
// constructor/identifier shape) — not a general JavaScript sandbox or replay
// proof. Diagnostics never echo scanned literals/specifiers, only relative
// filenames, byte counts and structural codes/messages.

const HTML_NAMESPACE = 'http://www.w3.org/1999/xhtml';
const GLOBAL_OBJECT_NAMES = new Set([
  'globalThis', 'window', 'self', 'global', 'top', 'parent', 'frames',
]);
const DANGEROUS_IDENTIFIERS = new Set([
  'eval', 'Function', 'constructor', 'AsyncFunction', 'GeneratorFunction', 'Proxy', 'require',
]);
const DESCRIPTOR_APIS = new Set([
  'getOwnPropertyDescriptor', 'getOwnPropertyDescriptors', 'getOwnPropertyNames',
  'getOwnPropertySymbols', 'defineProperty', 'defineProperties', '__defineGetter__',
  '__defineSetter__', '__lookupGetter__', '__lookupSetter__',
]);
const MAX_BINDING_NODES = 500_000;
const MAX_BINDING_FIXPOINT_ITERATIONS = 512;
const ALLOWED_URL_PROPERTIES = new Set(['createObjectURL', 'revokeObjectURL']);
const GLUE_ALLOWED_CONSTRUCTORS = new Set([
  'Error', 'Uint8Array', 'Array', 'MessageChannel', 'AbortController',
  'IntersectionObserver', 'Promise', 'ResizeObserver', 'Object', 'Worker', 'Request',
  'Blob', 'FinalizationRegistry', 'DataView', 'Float32Array', 'Int16Array', 'Int32Array',
  'Int8Array', 'Uint16Array', 'Uint32Array', 'TextDecoder', 'TextEncoder',
]);
const GLUE_ALLOWED_MEMBER_CONSTRUCTORS = new Set(['WebAssembly.Module', 'WebAssembly.Instance']);
const HTML_INLINE_ALLOWED_CONSTRUCTORS = new Set(['Error', 'Promise', 'URLSearchParams']);
const HTML_INLINE_ALLOWED_MEMBER_CONSTRUCTORS = new Set([]);

function parserDependencyCheck() {
  if (parserLoadFailure !== null) {
    throw new CheckError('ERR_PARSER_DEP', parserLoadFailure.message);
  }
  return parsersSync();
}

function resolveRootAssetSpecifier(specifier) {
  if (typeof specifier !== 'string' || specifier.length === 0 || specifier.length > 512) {
    return null;
  }
  // Only the documented LOCAL sibling forms are accepted. Absolute URL
  // schemes/authorities (including the analyzer's synthetic origin), network
  // path forms and alternate paths cannot fetch the published sibling module
  // at the concrete deployed origin and must not be resolved against a
  // synthetic base URL.
  if (
    specifier.includes('\\') ||
    specifier.includes('\0') ||
    specifier.includes('%') ||
    specifier.includes('?') ||
    specifier.includes('#')
  ) {
    return null;
  }
  if (specifier.includes(':')) return null;
  if (specifier.startsWith('//')) return null;
  if (specifier.split('/').includes('..')) return null;
  if (
    specifier === REQUIRED_ENTRIES.wasm ||
    specifier === `./${REQUIRED_ENTRIES.wasm}` ||
    specifier === `/${REQUIRED_ENTRIES.wasm}`
  ) {
    return REQUIRED_ENTRIES.wasm;
  }
  return null;
}

function isWasmLikeLiteral(value) {
  return typeof value === 'string' && value.toLowerCase().includes('.wasm');
}

function looksLikeWasmFragment(value) {
  return typeof value === 'string' && /\.wa/i.test(value);
}

function templateQuasiValue(quasi) {
  const cooked = quasi?.value?.cooked;
  if (typeof cooked === 'string') return cooked;
  const raw = quasi?.value?.raw;
  return typeof raw === 'string' ? raw : null;
}

function astStaticString(node) {
  if (!node || typeof node !== 'object') return null;
  if (node.type === 'Literal' && typeof node.value === 'string') return node.value;
  if (node.type === 'TemplateLiteral') {
    if (node.expressions.length !== 0) return null;
    const pieces = [];
    for (const quasi of node.quasis) {
      const value = templateQuasiValue(quasi);
      if (value === null) return null;
      pieces.push(value);
    }
    return pieces.join('');
  }
  if (node.type === 'BinaryExpression' && node.operator === '+') {
    const left = astStaticString(node.left);
    if (left === null) return null;
    const right = astStaticString(node.right);
    if (right === null) return null;
    return left + right;
  }
  return null;
}

function collectConcatLeaves(node, pieces, allStaticRef) {
  if (node && node.type === 'BinaryExpression' && node.operator === '+') {
    collectConcatLeaves(node.left, pieces, allStaticRef);
    collectConcatLeaves(node.right, pieces, allStaticRef);
    return;
  }
  const value = astStaticString(node);
  if (value !== null) {
    pieces.push(value);
  } else {
    allStaticRef.value = false;
  }
}

function isImportMetaUrl(node) {
  return (
    node !== null &&
    typeof node === 'object' &&
    node.type === 'MemberExpression' &&
    node.computed === false &&
    node.property?.type === 'Identifier' &&
    node.property.name === 'url' &&
    node.object?.type === 'MetaProperty' &&
    node.object.meta?.type === 'Identifier' &&
    node.object.meta.name === 'import' &&
    node.object.property?.type === 'Identifier' &&
    node.object.property.name === 'meta'
  );
}

function isIdentifierNamed(node, name) {
  return node !== null && typeof node === 'object' && node.type === 'Identifier' && node.name === name;
}

function memberStaticPropertyName(node) {
  if (node.computed) return astStaticString(node.property);
  if (node.property?.type === 'Identifier') return node.property.name;
  if (node.property?.type === 'PrivateIdentifier') return `#${node.property.name}`;
  return null;
}

function isAllowedUrlIdentifierContext(node, parent, key) {
  if (parent === null) return false;
  if (parent.type === 'UnaryExpression' && parent.operator === 'typeof' && key === 'argument') return true;
  if (parent.type === 'BinaryExpression' && parent.operator === 'instanceof' && key === 'right') return true;
  if (
    parent.type === 'MemberExpression' &&
    parent.computed === false &&
    key === 'object' &&
    parent.property?.type === 'Identifier' &&
    ALLOWED_URL_PROPERTIES.has(parent.property.name)
  ) {
    return true;
  }
  return false;
}

/**
 * Validates a parsed acorn module AST for the pinned static entry shape.
 * `mode` is "glue" for d2s_web.js or "html-inline" for inline module scripts.
 * Returns `{ entryReferences }`; violations are appended to `outViolations`
 * as `{code, message}` with no scanned source literals in messages.
 */
function validateModuleAst(moduleAst, mode, outViolations) {
  const isGlue = mode === 'glue';
  const violationCode = isGlue ? 'ERR_JS_WASM_REF' : 'ERR_HTML_JS_REF';
  const shapeCode = isGlue ? 'ERR_JS_MODULE_SHAPE' : 'ERR_HTML_JS_REF';
  const add = (code, message) => outViolations.push({ code, message });

  // ---------------------------------------------------------------------
  // Bounded static binding analysis (syntactic fold only, no evaluation).
  // This is deliberately conservative over-approximation for the narrow
  // pinned bundle shape: a name is treated as a constant string only when it
  // has exactly one declarator, no writes/updates, is not a function parameter
  // and its initializer folds to a string. Global-object aliases are closed
  // transitively to a bounded fixpoint (no recursion depth dependency).
  // Names with shadowing/redeclaration/mutation are never assumed safe.
  // ---------------------------------------------------------------------
  const acceptedUrlCallees = new Set();
  const state = { entryReferences: 0, validModuleUrls: 0 };

  const declarators = new Map(); // name -> array of init nodes
  const nonConstantNames = new Set();
  const stringWriteExprs = new Map(); // name -> array of value expressions
  const nonSimpleStringNames = new Set();
  const addStringWrite = (name, expr) => {
    if (!stringWriteExprs.has(name)) stringWriteExprs.set(name, []);
    stringWriteExprs.get(name).push(expr ?? null);
  };
  const writeConstraints = new Map(); // name -> array of numeric write constraints
  const addWriteConstraint = (name, constraint) => {
    if (!writeConstraints.has(name)) writeConstraints.set(name, []);
    writeConstraints.get(name).push(constraint);
  };
  const markPatternNonConstant = (node) => {
    if (!node || typeof node !== 'object') return;
    if (node.type === 'Identifier') {
      nonConstantNames.add(node.name);
      nonSimpleStringNames.add(node.name);
      return;
    }
    if (node.type === 'ObjectPattern') {
      for (const property of node.properties ?? []) {
        markPatternNonConstant(property.type === 'RestElement' ? property.argument : property.value);
      }
      return;
    }
    if (node.type === 'ArrayPattern') {
      for (const element of node.elements ?? []) markPatternNonConstant(element);
      return;
    }
    if (node.type === 'AssignmentPattern') {
      markPatternNonConstant(node.left);
      return;
    }
    if (node.type === 'RestElement') {
      markPatternNonConstant(node.argument);
      return;
    }
  };

  (function collectBindings(root) {
    const stack = [root];
    let visited = 0;
    while (stack.length > 0) {
      const node = stack.pop();
      if (!node || typeof node !== 'object') continue;
      if (Array.isArray(node)) {
        for (const item of node) stack.push(item);
        continue;
      }
      if (typeof node.type !== 'string') continue;
      visited += 1;
      if (visited > MAX_BINDING_NODES) {
        throw new Error('AST node bound exceeded');
      }
      switch (node.type) {
        case 'VariableDeclarator': {
          if (node.id?.type === 'Identifier') {
            const name = node.id.name;
            if (!declarators.has(name)) declarators.set(name, []);
            declarators.get(name).push(node.init ?? null);
            addStringWrite(name, node.init ?? null);
            addWriteConstraint(name, { kind: 'expr', expr: node.init ?? null });
          } else {
            markPatternNonConstant(node.id);
          }
          break;
        }
        case 'AssignmentExpression': {
          if (node.left?.type === 'Identifier') {
            const name = node.left.name;
            if (node.operator === '=') {
              addStringWrite(name, node.right);
              addWriteConstraint(name, { kind: 'expr', expr: node.right });
            } else {
              nonSimpleStringNames.add(name);
              if (node.operator === '+=') {
                addWriteConstraint(name, { kind: 'addAssign', expr: node.right });
              } else {
                addWriteConstraint(name, { kind: 'numericAssign', expr: node.right });
              }
            }
          } else {
            markPatternNonConstant(node.left);
          }
          break;
        }
        case 'UpdateExpression': {
          if (node.argument?.type === 'Identifier') {
            nonSimpleStringNames.add(node.argument.name);
            addWriteConstraint(node.argument.name, { kind: 'update' });
          } else {
            markPatternNonConstant(node.argument);
          }
          break;
        }
        case 'ForInStatement':
        case 'ForOfStatement': {
          if (node.left?.type === 'VariableDeclaration') {
            for (const decl of node.left.declarations ?? []) {
              markPatternNonConstant(decl.id);
              if (decl.id?.type === 'Identifier') {
                nonConstantNames.add(decl.id.name);
                nonSimpleStringNames.add(decl.id.name);
                addWriteConstraint(decl.id.name, { kind: 'never' });
              }
            }
          } else {
            markPatternNonConstant(node.left);
          }
          break;
        }
        case 'FunctionDeclaration':
        case 'FunctionExpression':
        case 'ArrowFunctionExpression': {
          for (const param of node.params ?? []) {
            if (param?.type === 'Identifier') {
              nonConstantNames.add(param.name);
              nonSimpleStringNames.add(param.name);
              addWriteConstraint(param.name, { kind: 'never' });
            } else {
              markPatternNonConstant(param);
            }
          }
          break;
        }
        case 'CatchClause': {
          if (node.param) {
            if (node.param.type === 'Identifier') {
              nonConstantNames.add(node.param.name);
              nonSimpleStringNames.add(node.param.name);
              addWriteConstraint(node.param.name, { kind: 'never' });
            } else {
              markPatternNonConstant(node.param);
            }
          }
          break;
        }
        case 'ClassDeclaration':
        case 'ClassExpression': {
          if (node.id?.type === 'Identifier') {
            nonConstantNames.add(node.id.name);
            nonSimpleStringNames.add(node.id.name);
          }
          break;
        }
        default:
          break;
      }
      for (const key of Object.keys(node)) {
        if (key === 'type' || key === 'start' || key === 'end') continue;
        const value = node[key];
        if (Array.isArray(value)) {
          for (const item of value) {
            if (item && typeof item === 'object' && typeof item.type === 'string') stack.push(item);
          }
        } else if (value && typeof value === 'object' && typeof value.type === 'string') {
          stack.push(value);
        }
      }
    }
  })(moduleAst);

  const HTML_DYNAMIC_TEMPLATE_QUASIS = [
    ['', ''],
    ['', ' failed: '],
    ['', ': '],
    ['D2Rust failed to select a page mode: ', ''],
    ['', ': loading Classic pack provenance...'],
    ['', ' failed: ', ''],
    ['', '', ''],
    ['', ': ', ''],
  ];
  const HTML_DYNAMIC_CONCAT_STATIC_PIECES = [
    ['='],
    ['<redacted-path>'],
    ['=', '<redacted-path>'],
    ['...'],
    [' ... '],
  ];
  const GLUE_DYNAMIC_CONCAT_STATIC_PIECES = [
    ['['],
    ['[', ']'],
    ['Object('],
    ['Object(', ')'],
  ];
  const GLUE_DYNAMIC_TEMPLATE_QUASIS = [
    ['', ''],
    ['', 'n'],
    ['Symbol(', ')'],
    ['Function(', ')'],
    ['', ': ', '\n', ''],
    ['failed to fetch Wasm: ', ' ', " fetching '", "'"],
  ];
  const quasisAllowed = (quasis, allowed) =>
    allowed.some((pattern) => pattern.length === quasis.length && pattern.every((value, index) => value === quasis[index]));
  const MAX_STATIC_STRING_VALUES = 64;
  const staticStringBindings = new Map(); // name -> Set of possible static strings

  const evaluateStaticStringValuesExpr = (node, env) => {
    if (!node || typeof node !== 'object') return null;
    if (node.type === 'Literal' && typeof node.value === 'string') return new Set([node.value]);
    if (node.type === 'TemplateLiteral') {
      let results = new Set(['']);
      for (let index = 0; index < node.quasis.length; index += 1) {
        const quasi = templateQuasiValue(node.quasis[index]);
        if (quasi === null) return null;
        results = new Set([...results].map((prefix) => prefix + quasi));
        if (index < node.expressions.length) {
          const exprValues = evaluateStaticStringValuesExpr(node.expressions[index], env);
          if (exprValues === null) return null;
          const next = new Set();
          for (const prefix of results) {
            for (const value of exprValues) {
              next.add(prefix + value);
              if (next.size > MAX_STATIC_STRING_VALUES) return null;
            }
          }
          results = next;
        }
      }
      return results;
    }
    if (node.type === 'BinaryExpression' && node.operator === '+') {
      const left = evaluateStaticStringValuesExpr(node.left, env);
      if (left === null) return null;
      const right = evaluateStaticStringValuesExpr(node.right, env);
      if (right === null) return null;
      const combined = new Set();
      for (const l of left) {
        for (const r of right) {
          combined.add(l + r);
          if (combined.size > MAX_STATIC_STRING_VALUES) return null;
        }
      }
      return combined;
    }
    if (node.type === 'Identifier') {
      const values = env.get(node.name);
      return values === undefined ? null : values;
    }
    return null;
  };
  const evaluateStaticStringValues = (node) =>
    evaluateStaticStringValuesExpr(node, staticStringBindings);
  const evaluateStaticString = (node) => {
    const values = evaluateStaticStringValues(node);
    return values !== null && values.size === 1 ? [...values][0] : null;
  };

  // Fixed-point possible-string propagation over all simple writes
  // (declarations and plain assignments). A name is eligible only when every
  // write is a string expression that folds under the current environment, it
  // has no compound/update/parameter/destructuring write, and the set of
  // possible values stays bounded. Shadowing across scopes unions possible
  // values conservatively (never assumes a value safe because another scope
  // assigned something else).
  for (let iteration = 0; iteration < MAX_BINDING_FIXPOINT_ITERATIONS; iteration += 1) {
    let changed = false;
    for (const [name, exprs] of stringWriteExprs) {
      if (staticStringBindings.has(name)) continue;
      if (nonConstantNames.has(name) || nonSimpleStringNames.has(name)) continue;
      if (exprs.length === 0) continue;
      const combined = new Set();
      let staticAll = true;
      for (const expr of exprs) {
        const values = evaluateStaticStringValues(expr);
        if (values === null) {
          staticAll = false;
          break;
        }
        for (const value of values) {
          combined.add(value);
          if (combined.size > MAX_STATIC_STRING_VALUES) {
            staticAll = false;
            break;
          }
        }
        if (!staticAll) break;
      }
      if (staticAll) {
        staticStringBindings.set(name, combined);
        changed = true;
      }
    }
    if (!changed) break;
    if (iteration === MAX_BINDING_FIXPOINT_ITERATIONS - 1) {
      throw new Error('string binding fixpoint bound exceeded');
    }
  }

  // Flow-tolerant alias analysis for global-object and Reflect aliases.
  // Events are collected per lexical function/program scope with source order;
  // unconditional plain assignments overwrite, assignments inside conditional
  // constructs merge (union) conservatively, and parameters/unknown writes
  // poison the binding. This is bounded syntactic analysis, not execution.
  const aliasEventsByScope = new WeakMap();
  const aliasScopeParent = new WeakMap();
  const addAliasEvent = (scope, name, event) => {
    let byName = aliasEventsByScope.get(scope);
    if (!byName) {
      byName = new Map();
      aliasEventsByScope.set(scope, byName);
    }
    if (!byName.has(name)) byName.set(name, []);
    byName.get(name).push(event);
  };
  const CONTROL_NODES = new Set([
    'IfStatement', 'ForStatement', 'ForInStatement', 'ForOfStatement', 'WhileStatement',
    'DoWhileStatement', 'SwitchStatement', 'SwitchCase', 'TryStatement', 'CatchClause',
    'ConditionalExpression', 'LogicalExpression',
  ]);
  const aliasParamEvent = (name) => ({ pos: -1, expr: null, unknown: true, unconditional: true });
  const recordAliasEvents = (node, scope, conditionalDepth) => {
    if (!node || typeof node !== 'object') return;
    if (Array.isArray(node)) {
      for (const item of node) recordAliasEvents(item, scope, conditionalDepth);
      return;
    }
    if (typeof node.type !== 'string') return;
    switch (node.type) {
      case 'FunctionDeclaration':
      case 'FunctionExpression':
      case 'ArrowFunctionExpression': {
        const childScope = node;
        aliasScopeParent.set(childScope, scope);
        if (node.type === 'FunctionDeclaration' && node.id?.type === 'Identifier') {
          addAliasEvent(scope, node.id.name, { pos: node.start, expr: null, unknown: true, unconditional: true });
        }
        if (node.id?.type === 'Identifier' && node.type !== 'FunctionDeclaration') {
          addAliasEvent(childScope, node.id.name, aliasParamEvent(node.id.name));
        }
        for (const param of node.params ?? []) {
          if (param?.type === 'Identifier') {
            addAliasEvent(childScope, param.name, { pos: -1, expr: null, unknown: true, unconditional: true });
          } else if (param?.type === 'AssignmentPattern' && param.left?.type === 'Identifier') {
            addAliasEvent(childScope, param.left.name, { pos: -1, expr: null, unknown: true, unconditional: true });
            recordAliasEvents(param.right, childScope, 0);
          } else {
            // Destructured/default parameters are conservatively unknown; walk defaults.
            recordAliasEvents(param, childScope, 0);
          }
        }
        if (node.body) recordAliasEvents(node.body, childScope, 0);
        return;
      }
      case 'VariableDeclarator': {
        if (node.id?.type === 'Identifier') {
          addAliasEvent(scope, node.id.name, {
            pos: node.start,
            expr: node.init ?? null,
            unknown: node.init == null,
            unconditional: conditionalDepth === 0,
          });
        }
        if (node.init) recordAliasEvents(node.init, scope, conditionalDepth);
        return;
      }
      case 'AssignmentExpression': {
        if (node.left?.type === 'Identifier') {
          addAliasEvent(scope, node.left.name, {
            pos: node.start,
            expr: node.operator === '=' ? node.right : null,
            unknown: node.operator !== '=',
            unconditional: conditionalDepth === 0,
          });
        } else {
          recordAliasEvents(node.left, scope, conditionalDepth);
        }
        recordAliasEvents(node.right, scope, conditionalDepth);
        return;
      }
      case 'UpdateExpression': {
        if (node.argument?.type === 'Identifier') {
          addAliasEvent(scope, node.argument.name, {
            pos: node.start,
            expr: null,
            unknown: true,
            unconditional: conditionalDepth === 0,
          });
        } else {
          recordAliasEvents(node.argument, scope, conditionalDepth);
        }
        return;
      }
      case 'CatchClause': {
        if (node.param?.type === 'Identifier') {
          addAliasEvent(scope, node.param.name, { pos: -1, expr: null, unknown: true, unconditional: true });
        }
        recordAliasEvents(node.body, scope, conditionalDepth + 1);
        return;
      }
      case 'ClassDeclaration':
      case 'ClassExpression': {
        if (node.id?.type === 'Identifier' && node.type === 'ClassDeclaration') {
          addAliasEvent(scope, node.id.name, { pos: node.start, expr: null, unknown: true, unconditional: conditionalDepth === 0 });
        }
        recordAliasEvents(node.body, scope, conditionalDepth);
        return;
      }
      default: {
        const nextDepth = CONTROL_NODES.has(node.type) ? conditionalDepth + 1 : conditionalDepth;
        for (const key of Object.keys(node)) {
          if (key === 'type' || key === 'start' || key === 'end') continue;
          const value = node[key];
          if (Array.isArray(value)) {
            for (const item of value) recordAliasEvents(item, scope, nextDepth);
          } else if (value && typeof value === 'object' && typeof value.type === 'string') {
            recordAliasEvents(value, scope, nextDepth);
          }
        }
        return;
      }
    }
  };
  aliasScopeParent.set(moduleAst, null);
  recordAliasEvents(moduleAst, moduleAst, 0);

  const ALIAS_BUILTINS = new Map([
    ['Reflect', 'reflect'],
    ['Object', 'object'],
  ]);
  for (const name of GLOBAL_OBJECT_NAMES) ALIAS_BUILTINS.set(name, 'global');

  // Names written by a nested function and not declared local to that function
  // are poisoned globally: the function may be invoked and mutate the outer
  // binding at any point. This is conservative syntactic analysis, never
  // execution.
  const nestedMutatedNames = new Set();
  (function scanNestedNonLocalWrites(root) {
    const collectPatternIds = (pattern, out) => {
      if (!pattern || typeof pattern !== 'object') return;
      switch (pattern.type) {
        case 'Identifier':
          out.push(pattern.name);
          return;
        case 'ObjectPattern':
          for (const prop of pattern.properties ?? []) {
            if (prop.type === 'RestElement') collectPatternIds(prop.argument, out);
            else collectPatternIds(prop.value, out);
          }
          return;
        case 'ArrayPattern':
          for (const el of pattern.elements ?? []) collectPatternIds(el, out);
          return;
        case 'AssignmentPattern':
          collectPatternIds(pattern.left, out);
          return;
        case 'RestElement':
          collectPatternIds(pattern.argument, out);
          return;
        default:
          return;
      }
    };
    const functionNodes = [];
    (function findFunctions(node) {
      if (!node || typeof node !== 'object') return;
      if (Array.isArray(node)) {
        for (const item of node) findFunctions(item);
        return;
      }
      if (typeof node.type !== 'string') return;
      if (node.type === 'FunctionDeclaration' || node.type === 'FunctionExpression' || node.type === 'ArrowFunctionExpression') {
        functionNodes.push(node);
      }
      for (const key of Object.keys(node)) {
        if (key === 'type' || key === 'start' || key === 'end') continue;
        const value = node[key];
        if (Array.isArray(value)) {
          for (const item of value) {
            if (item && typeof item === 'object' && typeof item.type === 'string') findFunctions(item);
          }
        } else if (value && typeof value === 'object' && typeof value.type === 'string') {
          findFunctions(value);
        }
      }
    })(root);
    const isFn = (n) =>
      n?.type === 'FunctionDeclaration' ||
      n?.type === 'FunctionExpression' ||
      n?.type === 'ArrowFunctionExpression';
    for (const fn of functionNodes) {
      const localNames = new Set();
      for (const param of fn.params ?? []) {
        const ids = [];
        collectPatternIds(param, ids);
        for (const id of ids) localNames.add(id);
      }
      (function collectLocals(node, descend) {
        if (!node || typeof node !== 'object') return;
        if (Array.isArray(node)) {
          for (const item of node) collectLocals(item, descend);
          return;
        }
        if (typeof node.type !== 'string') return;
        if (isFn(node)) {
          if (node.type === 'FunctionDeclaration' && node.id?.type === 'Identifier') localNames.add(node.id.name);
          return;
        }
        if (node.type === 'ClassDeclaration' && node.id?.type === 'Identifier') {
          localNames.add(node.id.name);
        }
        if (node.type === 'VariableDeclarator') {
          const ids = [];
          collectPatternIds(node.id, ids);
          for (const id of ids) localNames.add(id);
        }
        if (node.type === 'CatchClause' && node.param) {
          const ids = [];
          collectPatternIds(node.param, ids);
          for (const id of ids) localNames.add(id);
        }
        for (const key of Object.keys(node)) {
          if (key === 'type' || key === 'start' || key === 'end') continue;
          const value = node[key];
          if (Array.isArray(value)) {
            for (const item of value) {
              if (item && typeof item === 'object' && typeof item.type === 'string') collectLocals(item, descend);
            }
          } else if (value && typeof value === 'object' && typeof value.type === 'string') {
            collectLocals(value, descend);
          }
        }
      })(fn.body, false);
      const markWritten = (target) => {
        const ids = [];
        collectPatternIds(target, ids);
        for (const id of ids) {
          if (!localNames.has(id)) nestedMutatedNames.add(id);
        }
      };
      (function scanWrites(node) {
        if (!node || typeof node !== 'object') return;
        if (Array.isArray(node)) {
          for (const item of node) scanWrites(item);
          return;
        }
        if (typeof node.type !== 'string') return;
        if (isFn(node)) return;
        if (node.type === 'AssignmentExpression') markWritten(node.left);
        if (node.type === 'UpdateExpression') markWritten(node.argument);
        if (node.type === 'ForInStatement' || node.type === 'ForOfStatement') {
          if (node.left?.type !== 'VariableDeclaration') markWritten(node.left);
        }
        for (const key of Object.keys(node)) {
          if (key === 'type' || key === 'start' || key === 'end') continue;
          const value = node[key];
          if (Array.isArray(value)) {
            for (const item of value) {
              if (item && typeof item === 'object' && typeof item.type === 'string') scanWrites(item);
            }
          } else if (value && typeof value === 'object' && typeof value.type === 'string') {
            scanWrites(value);
          }
        }
      })(fn.body);
    }
  })(moduleAst);

  const INERT_KEY_DENY = new Set(['__proto__', 'prototype', 'constructor', 'URL']);
  const isInertObjectLiteral = (node) => {
    if (node?.type !== 'ObjectExpression') return false;
    for (const prop of node.properties ?? []) {
      if (!prop || prop.type !== 'Property') return false;
      if (prop.kind !== 'init' || prop.method === true || prop.shorthand === true || prop.computed === true) {
        return false;
      }
      let keyName = null;
      if (prop.key?.type === 'Identifier') keyName = prop.key.name;
      else if (prop.key?.type === 'Literal' && (typeof prop.key.value === 'string' || typeof prop.key.value === 'number')) {
        keyName = String(prop.key.value);
      } else {
        return false;
      }
      if (INERT_KEY_DENY.has(keyName)) return false;
      if (!isInertAliasValue(prop.value)) return false;
    }
    return true;
  };
  const isInertAliasValue = (node) => {
    if (!node || typeof node !== 'object') return false;
    if (node.type === 'Literal') return true;
    if (node.type === 'TemplateLiteral') return node.expressions.length === 0;
    if (node.type === 'UnaryExpression') return true;
    if (node.type === 'BinaryExpression') return true;
    if (node.type === 'ArrayExpression') {
      return (node.elements ?? []).every((el) => el === null || (el.type !== 'SpreadElement' && isInertAliasValue(el)));
    }
    if (node.type === 'ObjectExpression') return isInertObjectLiteral(node);
    return false;
  };
  const unionAliasSets = (...sets) => {
    const out = new Set();
    for (const set of sets) for (const value of set) out.add(value);
    return out;
  };

  const resolveAliasSet = (name, atPos, scope, depth) => {
    if (ALIAS_BUILTINS.has(name)) return new Set([ALIAS_BUILTINS.get(name)]);
    if (depth > 256) return new Set(['unknown']);
    const byName = aliasEventsByScope.get(scope);
    const events = byName?.get(name);
    let resolved = null;
    if (events !== undefined) {
      const ordered = events.filter((event) => event.pos < atPos).sort((a, b) => a.pos - b.pos);
      if (ordered.length > 0) {
        let state = new Set(['unknown']);
        for (const event of ordered) {
          let valueSet;
          if (event.unknown || event.expr === null || event.expr === undefined) {
            valueSet = new Set(['unknown']);
          } else {
            valueSet = evaluateAliasExpr(event.expr, scope, depth + 1);
          }
          if (event.unconditional) {
            state = valueSet;
          } else {
            state = new Set([...state, ...valueSet]);
          }
        }
        resolved = state;
      }
    }
    if (resolved === null) {
      const parentScope = aliasScopeParent.get(scope);
      if (parentScope && parentScope !== scope) {
        resolved = resolveAliasSet(name, atPos, parentScope, depth + 1);
      } else {
        resolved = new Set(['unknown']);
      }
    }
    if (nestedMutatedNames.has(name)) {
      resolved = new Set([...resolved, 'unknown']);
    }
    return resolved;
  };
  const evaluateAliasExpr = (expr, scope, depth) => {
    if (!expr || typeof expr !== 'object') return new Set(['unknown']);
    if (depth > 256) return new Set(['unknown']);
    if (expr.type === 'SequenceExpression' && expr.expressions.length > 0) {
      return evaluateAliasExpr(expr.expressions[expr.expressions.length - 1], scope, depth + 1);
    }
    if (expr.type === 'AssignmentExpression') {
      return evaluateAliasExpr(expr.right, scope, depth + 1);
    }
    if (expr.type === 'Identifier') {
      return resolveAliasSet(expr.name, expr.start, scope, depth + 1);
    }
    if (expr.type === 'ChainExpression') {
      return evaluateAliasExpr(expr.expression, scope, depth + 1);
    }
    if (expr.type === 'ConditionalExpression') {
      return unionAliasSets(
        evaluateAliasExpr(expr.consequent, scope, depth + 1),
        evaluateAliasExpr(expr.alternate, scope, depth + 1),
      );
    }
    if (expr.type === 'LogicalExpression') {
      return unionAliasSets(
        evaluateAliasExpr(expr.left, scope, depth + 1),
        evaluateAliasExpr(expr.right, scope, depth + 1),
      );
    }
    if (expr.type === 'MemberExpression') {
      const prop = memberStaticPropName(expr);
      if (prop === 'Reflect' && isAliasGlobalExpr(expr.object, scope, depth + 1)) {
        return new Set(['reflect']);
      }
      if (prop === 'Object' && isAliasGlobalExpr(expr.object, scope, depth + 1)) {
        return new Set(['object']);
      }
      const globalProps = new Set(GLOBAL_OBJECT_NAMES);
      globalProps.add('globalThis');
      if (prop !== null && globalProps.has(prop) && isAliasGlobalExpr(expr.object, scope, depth + 1)) {
        return new Set(['global']);
      }
      return new Set(['unknown']);
    }
    if (expr.type === 'Literal') return new Set(['nonReflect']);
    if (expr.type === 'TemplateLiteral' && expr.expressions.length === 0) return new Set(['nonReflect']);
    if (expr.type === 'ObjectExpression') {
      return new Set([isInertObjectLiteral(expr) ? 'nonReflect' : 'unknown']);
    }
    if (expr.type === 'ArrayExpression') {
      const inert = (expr.elements ?? []).every(
        (el) => el === null || (el.type !== 'SpreadElement' && isInertAliasValue(el)),
      );
      return new Set([inert ? 'nonReflect' : 'unknown']);
    }
    return new Set(['unknown']);
  };
  function isAliasGlobalExpr(expr, scope, depth) {
    const kinds = evaluateAliasExpr(expr, scope, depth);
    return kinds.has('global') && !kinds.has('unknown') && !kinds.has('reflect') && !kinds.has('object');
  }
  const currentAliasScope = (ancestors) => {
    for (let index = ancestors.length - 1; index >= 0; index -= 1) {
      if (isFunctionNode(ancestors[index]) || ancestors[index] === moduleAst) return ancestors[index];
    }
    return moduleAst;
  };
  const aliasKindAtIdentifier = (identifierNode, ancestors) => {
    const scope = currentAliasScope(ancestors);
    return resolveAliasSet(identifierNode.name, identifierNode.start, scope, 0);
  };
  const aliasKindsAtExpr = (expr, ancestors) => {
    if (!expr) return new Set(['unknown']);
    const scope = currentAliasScope(ancestors);
    return evaluateAliasExpr(expr, scope, 0);
  };
  const isReflectAliasExpr = (expr, ancestors) => {
    if (!expr) return false;
    return aliasKindsAtExpr(expr, ancestors).has('reflect');
  };
  const isGlobalAliasExpr = (expr, ancestors) => {
    if (!expr) return false;
    if (expr.type === 'ThisExpression') return true;
    const kinds = aliasKindsAtExpr(expr, ancestors);
    return kinds.has('global');
  };

  // Bounded numeric provenance for the pinned bundle: property/method names
  // alone never imply numeric results. Only literal/semantic numeric
  // operations plus the exact pinned string/encoder/enum shapes observed in
  // the tracked page and generated glue are classified numeric.
  const functionScopeDeclaratorCache = new WeakMap();
  const functionScopedDeclarators = (fn) => {
    if (!fn) return new Map();
    const cached = functionScopeDeclaratorCache.get(fn);
    if (cached) return cached;
    const map = new Map();
    const stack = [];
    if (fn.body && typeof fn.body === 'object') stack.push(fn.body);
    while (stack.length > 0) {
      const node = stack.pop();
      if (!node || typeof node !== 'object') continue;
      if (Array.isArray(node)) {
        for (const item of node) stack.push(item);
        continue;
      }
      if (typeof node.type !== 'string') continue;
      if (
        node !== fn &&
        (node.type === 'FunctionDeclaration' ||
          node.type === 'FunctionExpression' ||
          node.type === 'ArrowFunctionExpression')
      ) {
        continue;
      }
      if (node.type === 'VariableDeclarator' && node.id?.type === 'Identifier') {
        if (!map.has(node.id.name)) map.set(node.id.name, []);
        map.get(node.id.name).push(node.init ?? null);
      }
      for (const key of Object.keys(node)) {
        if (key === 'type' || key === 'start' || key === 'end') continue;
        const value = node[key];
        if (Array.isArray(value)) {
          for (const item of value) {
            if (item && typeof item === 'object' && typeof item.type === 'string') stack.push(item);
          }
        } else if (value && typeof value === 'object' && typeof value.type === 'string') {
          stack.push(value);
        }
      }
    }
    functionScopeDeclaratorCache.set(fn, map);
    return map;
  };
  const functionHasNoSimpleWriteTo = (fn, name) => {
    if (!fn) return false;
    const stack = [fn.body];
    while (stack.length > 0) {
      const node = stack.pop();
      if (!node || typeof node !== 'object') continue;
      if (Array.isArray(node)) {
        for (const item of node) stack.push(item);
        continue;
      }
      if (typeof node.type !== 'string') continue;
      if (
        node !== fn &&
        (node.type === 'FunctionDeclaration' ||
          node.type === 'FunctionExpression' ||
          node.type === 'ArrowFunctionExpression')
      ) {
        continue;
      }
      if (node.type === 'AssignmentExpression' && node.left?.type === 'Identifier' && node.left.name === name) return false;
      if (node.type === 'UpdateExpression' && node.argument?.type === 'Identifier' && node.argument.name === name) return false;
      for (const key of Object.keys(node)) {
        if (key === 'type' || key === 'start' || key === 'end') continue;
        const value = node[key];
        if (Array.isArray(value)) {
          for (const item of value) {
            if (item && typeof item === 'object' && typeof item.type === 'string') stack.push(item);
          }
        } else if (value && typeof value === 'object' && typeof value.type === 'string') {
          stack.push(value);
        }
      }
    }
    return true;
  };
  const astIsPinnedTextEncoderSetup = (() => {
    let cached = null;
    const compute = () => {
      let encoderDecl = false;
      const deniedNames = new Set(['TextEncoder', 'cachedTextEncoder']);
      let shadowOrWrite = false;
      const stack = [moduleAst];
      let skipRoot = true;
      while (stack.length > 0) {
        const node = stack.pop();
        if (!node || typeof node !== 'object') continue;
        if (Array.isArray(node)) {
          for (const item of node) stack.push(item);
          continue;
        }
        if (typeof node.type !== 'string') continue;
        if (
          node !== moduleAst &&
          (node.type === 'FunctionDeclaration' ||
            node.type === 'FunctionExpression' ||
            node.type === 'ArrowFunctionExpression')
        ) {
          // Names local to functions do not affect the top-level encoder.
          continue;
        }
        if (node.type === 'VariableDeclarator' && node.id?.type === 'Identifier') {
          if (node.id.name === 'cachedTextEncoder') {
            const init = node.init;
            if (
              init?.type === 'NewExpression' &&
              init.callee?.type === 'Identifier' &&
              init.callee.name === 'TextEncoder' &&
              (init.arguments?.length ?? 0) === 0
            ) {
              encoderDecl = true;
            } else {
              shadowOrWrite = true;
            }
          } else if (node.id.name === 'TextEncoder') {
            shadowOrWrite = true;
          }
        }
        if (
          (node.type === 'FunctionDeclaration' || node.type === 'ClassDeclaration') &&
          node.id?.type === 'Identifier' &&
          deniedNames.has(node.id.name)
        ) {
          shadowOrWrite = true;
        }
        if (node.type === 'AssignmentExpression' && node.left?.type === 'Identifier' && deniedNames.has(node.left.name)) {
          shadowOrWrite = true;
        }
        if (node.type === 'UpdateExpression' && node.argument?.type === 'Identifier' && deniedNames.has(node.argument.name)) {
          shadowOrWrite = true;
        }
        for (const key of Object.keys(node)) {
          if (key === 'type' || key === 'start' || key === 'end') continue;
          const value = node[key];
          if (Array.isArray(value)) {
            for (const item of value) {
              if (item && typeof item === 'object' && typeof item.type === 'string') stack.push(item);
            }
          } else if (value && typeof value === 'object' && typeof value.type === 'string') {
            stack.push(value);
          }
        }
      }
      return encoderDecl && !shadowOrWrite;
    };
    return () => {
      if (cached === null) cached = compute();
      return cached;
    };
  })();
  const isCachedTextEncoderCall = (expr, method, argNames) => {
    if (!expr || expr.type !== 'CallExpression') return false;
    if (expr.arguments?.length !== argNames.length) return false;
    for (let i = 0; i < argNames.length; i += 1) {
      if (expr.arguments[i]?.type !== 'Identifier' || expr.arguments[i].name !== argNames[i]) return false;
    }
    const callee = expr.callee;
    if (callee?.type !== 'MemberExpression' || callee.computed) return false;
    if (callee.object?.type !== 'Identifier' || callee.object.name !== 'cachedTextEncoder') return false;
    if (callee.property?.type !== 'Identifier' || callee.property.name !== method) return false;
    return true;
  };
  const isPinnedStringLengthProvenance = (memberNode, fn) => {
    if (!fn || memberNode.computed) return false;
    const prop = memberNode.property?.type === 'Identifier' ? memberNode.property.name : null;
    if (prop !== 'length') return false;
    const recv = memberNode.object;
    if (recv?.type !== 'Identifier') return false;
    if (fn.id?.type !== 'Identifier' || fn.id.name !== 'passStringToWasm0') return false;
    if (!astIsPinnedTextEncoderSetup()) return false;
    if (recv.name !== 'buf') return false;
    if (!functionHasNoSimpleWriteTo(fn, 'buf')) return false;
    const inits = functionScopedDeclarators(fn).get('buf') ?? [];
    return inits.length === 1 && isCachedTextEncoderCall(inits[0], 'encode', ['arg']);
  };
  const isPinnedWrittenProvenance = (memberNode, fn) => {
    if (!fn || memberNode.computed) return false;
    const prop = memberNode.property?.type === 'Identifier' ? memberNode.property.name : null;
    if (prop !== 'written') return false;
    const recv = memberNode.object;
    if (recv?.type !== 'Identifier' || recv.name !== 'ret') return false;
    if (fn.id?.type !== 'Identifier' || fn.id.name !== 'passStringToWasm0') return false;
    if (!astIsPinnedTextEncoderSetup()) return false;
    if (!functionHasNoSimpleWriteTo(fn, 'ret')) return false;
    const inits = functionScopedDeclarators(fn).get('ret') ?? [];
    return inits.length === 1 && isCachedTextEncoderCall(inits[0], 'encodeInto', ['arg', 'view']);
  };
  const pinnedStringCallReceiver = (callNode, fn) => {
    if (!fn || fn.id?.type !== 'Identifier') return false;
    const callee = callNode.callee;
    if (callee?.type !== 'MemberExpression' || callee.computed) return false;
    const method = callee.property?.type === 'Identifier' ? callee.property.name : null;
    if (method !== 'indexOf' && method !== 'search') return false;
    const recv = callee.object;
    if (recv?.type !== 'Identifier') return false;
    if (callNode.arguments?.length !== 1) return false;
    const arg = callNode.arguments[0];
    if (fn.id.name === 'isMimeLike' && method === 'indexOf' && recv.name === 'parameter') {
      if (!(arg?.type === 'Literal' && arg.value === '=')) return false;
      if (!functionHasNoSimpleWriteTo(fn, 'parameter')) return false;
      const decls = functionScopedDeclarators(fn);
      const paramInits = decls.get('parameter') ?? [];
      const paramOk =
        paramInits.length === 1 &&
        paramInits[0]?.type === 'CallExpression' &&
        paramInits[0].callee?.type === 'Identifier' &&
        paramInits[0].callee.name === 'trimRustWhitespace' &&
        paramInits[0].arguments?.length === 1 &&
        paramInits[0].arguments[0]?.type === 'Identifier' &&
        paramInits[0].arguments[0].name === 'raw';
      if (!paramOk) return false;
      const partsInits = decls.get('parts') ?? [];
      const partsOk =
        partsInits.length === 1 &&
        partsInits[0]?.type === 'CallExpression' &&
        partsInits[0].callee?.type === 'MemberExpression' &&
        !partsInits[0].callee.computed &&
        partsInits[0].callee.property?.type === 'Identifier' &&
        partsInits[0].callee.property.name === 'split' &&
        partsInits[0].callee.object?.type === 'Identifier' &&
        partsInits[0].callee.object.name === 'text' &&
        partsInits[0].arguments?.length === 1 &&
        partsInits[0].arguments[0]?.type === 'Literal' &&
        partsInits[0].arguments[0].value === ';';
      if (!partsOk) return false;
      if (!(fn.params ?? []).some((p) => p?.type === 'Identifier' && p.name === 'text')) return false;
      let rawLoop = false;
      (function findRawLoop(node) {
        if (!node || typeof node !== 'object' || rawLoop) return;
        if (Array.isArray(node)) { for (const x of node) findRawLoop(x); return; }
        if (typeof node.type !== 'string') return;
        if (node.type === 'ForOfStatement') {
          const decl = node.left?.type === 'VariableDeclaration' ? node.left.declarations?.[0] : null;
          const right = node.right;
          if (
            decl?.id?.type === 'Identifier' &&
            decl.id.name === 'raw' &&
            right?.type === 'CallExpression' &&
            right.callee?.type === 'MemberExpression' &&
            !right.callee.computed &&
            right.callee.property?.type === 'Identifier' &&
            right.callee.property.name === 'slice' &&
            right.callee.object?.type === 'Identifier' &&
            right.callee.object.name === 'parts' &&
            right.arguments?.length === 1 &&
            right.arguments[0]?.type === 'Literal' &&
            right.arguments[0].value === 1
          ) {
            rawLoop = true;
            return;
          }
        }
        for (const key of Object.keys(node)) {
          if (key === 'type' || key === 'start' || key === 'end') continue;
          const v = node[key];
          if (Array.isArray(v)) { for (const item of v) findRawLoop(item); }
          else if (v && typeof v === 'object' && typeof v.type === 'string') findRawLoop(v);
        }
      })(fn.body);
      return rawLoop;
    }
    if (fn.id.name === 'pushUnquotedToken' && method === 'indexOf' && recv.name === 'core') {
      if (!(arg?.type === 'Literal' && arg.value === '=')) return false;
      if (!(fn.params ?? []).some((p) => p?.type === 'Identifier' && p.name === 'token')) return false;
      if (!functionHasNoSimpleWriteTo(fn, 'core')) return false;
      const decls = functionScopedDeclarators(fn);
      const coreInits = decls.get('core') ?? [];
      const coreOk =
        coreInits.length === 1 &&
        coreInits[0]?.type === 'CallExpression' &&
        coreInits[0].callee?.type === 'MemberExpression' &&
        !coreInits[0].callee.computed &&
        coreInits[0].callee.property?.type === 'Identifier' &&
        coreInits[0].callee.property.name === 'slice' &&
        coreInits[0].callee.object?.type === 'Identifier' &&
        coreInits[0].callee.object.name === 'token' &&
        coreInits[0].arguments?.length === 2 &&
        coreInits[0].arguments[0]?.type === 'Literal' &&
        coreInits[0].arguments[0].value === 0 &&
        coreInits[0].arguments[1]?.type === 'Identifier' &&
        coreInits[0].arguments[1].name === 'trimmed';
      return coreOk;
    }
    if (fn.id.name === 'describeError' && method === 'search' && recv.name === 'tailRaw') {
      if (!functionHasNoSimpleWriteTo(fn, 'tailRaw')) return false;
      const decls = functionScopedDeclarators(fn);
      const tailInits = decls.get('tail') ?? [];
      const tailOk =
        tailInits.length === 1 && tailInits[0]?.type === 'ArrayExpression';
      if (!tailOk) return false;
      const rawInits = decls.get('tailRaw') ?? [];
      if (rawInits.length !== 1) return false;
      const init = rawInits[0];
      if (
        init?.type !== 'CallExpression' ||
        init.arguments?.length !== 1 ||
        !(init.arguments[0]?.type === 'Literal' && init.arguments[0].value === '') ||
        init.callee?.type !== 'MemberExpression' ||
        init.callee.computed ||
        init.callee.property?.type !== 'Identifier' ||
        init.callee.property.name !== 'join'
      ) {
        return false;
      }
      const obj = init.callee.object;
      return (
        obj?.type === 'CallExpression' &&
        obj.callee?.type === 'MemberExpression' &&
        !obj.callee.computed &&
        obj.callee.property?.type === 'Identifier' &&
        obj.callee.property.name === 'map' &&
        obj.callee.object?.type === 'Identifier' &&
        obj.callee.object.name === 'tail'
      );
    }
    return false;
  };
  const isPinnedEnumArrayName = (name) => {
    if (typeof name !== 'string' || !name.startsWith('__wbindgen_enum_')) return false;
    const inits = declarators.get(name) ?? [];
    if (inits.length !== 1) return false;
    const init = inits[0];
    return (
      init?.type === 'ArrayExpression' &&
      (init.elements ?? []).length > 0 &&
      init.elements.every((el) => el && el.type === 'Literal' && typeof el.value === 'string')
    );
  };
  const isPinnedNumericProperty = (memberNode, fn) => {
    if (memberNode.computed) return false;
    const prop = memberNode.property?.type === 'Identifier' ? memberNode.property.name : null;
    if (prop === 'length' || prop === 'written') {
      return (
        isPinnedStringLengthProvenance(memberNode, fn) ||
        isPinnedWrittenProvenance(memberNode, fn)
      );
    }
    return false;
  };
  const isPinnedNumericCall = (node, fn) => {
    if (node.type !== 'CallExpression') return false;
    const callee = node.callee;
    if (callee?.type !== 'MemberExpression' || callee.computed) return false;
    const method = callee.property?.type === 'Identifier' ? callee.property.name : null;
    if (method === 'indexOf') {
      if (isGlue && callee.object?.type === 'Identifier' && isPinnedEnumArrayName(callee.object.name)) {
        return true;
      }
      if (pinnedStringCallReceiver(node, fn)) return true;
      return false;
    }
    if (method === 'search') {
      return pinnedStringCallReceiver(node, fn);
    }
    return false;
  };
  const isNumericExpr = (node, env, fn = null) => {
    if (!node || typeof node !== 'object') return false;
    if (node.type === 'Literal') return typeof node.value === 'number';
    if (node.type === 'Identifier') return env.has(node.name);
    if (node.type === 'UnaryExpression' && ['+', '-', '~'].includes(node.operator)) {
      return isNumericExpr(node.argument, env, fn);
    }
    if (node.type === 'BinaryExpression') {
      if (['>>>', '>>', '<<', '&', '|', '^'].includes(node.operator)) return true;
      if (['*', '/', '%', '**'].includes(node.operator)) return true;
      if (node.operator === '-') {
        // Subtraction always produces a numeric result (ToNumeric); it cannot
        // yield a string property name.
        return true;
      }
      if (node.operator === '+') {
        return isNumericExpr(node.left, env, fn) && isNumericExpr(node.right, env, fn);
      }
      return false;
    }
    if (node.type === 'ConditionalExpression') {
      return isNumericExpr(node.consequent, env, fn) && isNumericExpr(node.alternate, env, fn);
    }
    if (node.type === 'MemberExpression') {
      return isPinnedNumericProperty(node, fn);
    }
    if (node.type === 'CallExpression') {
      return isPinnedNumericCall(node, fn);
    }
    // Parenthesized expressions are transparent in acorn unless preserveParens.
    return false;
  };

  // Greatest fixed point: start with every declared/written non-parameter
  // name as a candidate, then eliminate names whose any declaration or
  // assignment expression is not provably numeric (literals, numeric
  // operators, candidate identifiers, bitwise coercions). This handles
  // cyclic numeric index variables in real generated loops without ever
  // assuming a string-valued identifier is numeric.
  const numericSafeNames = new Set();
  for (const [name, constraints] of writeConstraints) {
    if (!declarators.has(name) || declarators.get(name).length === 0) continue;
    if (constraints.some((constraint) => constraint.kind === 'never')) continue;
    numericSafeNames.add(name);
  }
  for (let iteration = 0; iteration < MAX_BINDING_FIXPOINT_ITERATIONS; iteration += 1) {
    const toRemove = [];
    for (const name of numericSafeNames) {
      const constraints = writeConstraints.get(name) ?? [];
      let allNumeric = true;
      for (const constraint of constraints) {
        switch (constraint.kind) {
          case 'expr':
            if (!isNumericExpr(constraint.expr, numericSafeNames, null)) allNumeric = false;
            break;
          case 'update':
            break;
          case 'addAssign':
            if (!isNumericExpr(constraint.expr, numericSafeNames, null)) allNumeric = false;
            break;
          case 'numericAssign':
            if (!isNumericExpr(constraint.expr, numericSafeNames, null)) allNumeric = false;
            break;
          default:
            allNumeric = false;
            break;
        }
        if (!allNumeric) break;
      }
      if (!allNumeric) toRemove.push(name);
    }
    if (toRemove.length === 0) break;
    for (const name of toRemove) numericSafeNames.delete(name);
    if (iteration === MAX_BINDING_FIXPOINT_ITERATIONS - 1) {
      throw new Error('numeric binding fixpoint bound exceeded');
    }
  }

  const isFunctionNode = (node) =>
    node?.type === 'FunctionDeclaration' ||
    node?.type === 'FunctionExpression' ||
    node?.type === 'ArrowFunctionExpression';
  const localNumericCache = new Map();
  const localNumericAnalysis = (fnNode) => {
    if (localNumericCache.has(fnNode)) return localNumericCache.get(fnNode);
    const localDeclarators = new Map();
    const localWrites = new Map();
    const localDeclared = new Set();
    const addLocalConstraint = (name, constraint) => {
      if (!localWrites.has(name)) localWrites.set(name, []);
      localWrites.get(name).push(constraint);
    };
    const markLocalNever = (name) => {
      addLocalConstraint(name, { kind: 'never' });
    };
    const stack = [fnNode];
    let visited = 0;
    while (stack.length > 0) {
      const node = stack.pop();
      if (!node || typeof node !== 'object') continue;
      if (Array.isArray(node)) {
        for (const item of node) stack.push(item);
        continue;
      }
      if (typeof node.type !== 'string') continue;
      visited += 1;
      if (visited > MAX_BINDING_NODES) throw new Error('local AST node bound exceeded');
      if (node !== fnNode && isFunctionNode(node)) {
        // Nested function scopes are analyzed by their own nearest-function
        // lookup; names declared/used there must not bless this scope.
        continue;
      }
      switch (node.type) {
        case 'VariableDeclarator': {
          if (node.id?.type === 'Identifier') {
            localDeclared.add(node.id.name);
            if (!localDeclarators.has(node.id.name)) localDeclarators.set(node.id.name, []);
            localDeclarators.get(node.id.name).push(node.init ?? null);
            addLocalConstraint(node.id.name, { kind: 'expr', expr: node.init ?? null });
          } else {
            markPatternNonConstant(node.id);
          }
          break;
        }
        case 'AssignmentExpression': {
          if (node.left?.type === 'Identifier') {
            localDeclared.add(node.left.name);
            if (node.operator === '=') addLocalConstraint(node.left.name, { kind: 'expr', expr: node.right });
            else if (node.operator === '+=') addLocalConstraint(node.left.name, { kind: 'addAssign', expr: node.right });
            else addLocalConstraint(node.left.name, { kind: 'numericAssign', expr: node.right });
          }
          break;
        }
        case 'UpdateExpression': {
          if (node.argument?.type === 'Identifier') {
            localDeclared.add(node.argument.name);
            addLocalConstraint(node.argument.name, { kind: 'update' });
          }
          break;
        }
        case 'FunctionDeclaration':
        case 'FunctionExpression':
        case 'ArrowFunctionExpression': {
          for (const param of node.params ?? []) {
            if (param?.type === 'Identifier') {
              localDeclared.add(param.name);
              markLocalNever(param.name);
            }
          }
          break;
        }
        case 'ForInStatement':
        case 'ForOfStatement': {
          if (node.left?.type === 'VariableDeclaration') {
            for (const decl of node.left.declarations ?? []) {
              if (decl.id?.type === 'Identifier') {
                localDeclared.add(decl.id.name);
                markLocalNever(decl.id.name);
              }
            }
          }
          break;
        }
        default:
          break;
      }
      for (const key of Object.keys(node)) {
        if (key === 'type' || key === 'start' || key === 'end') continue;
        const value = node[key];
        if (Array.isArray(value)) {
          for (const item of value) {
            if (item && typeof item === 'object' && typeof item.type === 'string') stack.push(item);
          }
        } else if (value && typeof value === 'object' && typeof value.type === 'string') {
          stack.push(value);
        }
      }
    }
    const localNumeric = new Set();
    for (const [name, constraints] of localWrites) {
      if (!localDeclarators.has(name) || localDeclarators.get(name).length === 0) continue;
      if (constraints.some((constraint) => constraint.kind === 'never')) continue;
      localNumeric.add(name);
    }
    for (let iteration = 0; iteration < MAX_BINDING_FIXPOINT_ITERATIONS; iteration += 1) {
      const toRemove = [];
      for (const name of localNumeric) {
        let allNumeric = true;
        for (const constraint of localWrites.get(name) ?? []) {
          if (constraint.kind === 'expr') {
            if (!isNumericExpr(constraint.expr, localNumeric, fnNode)) allNumeric = false;
          } else if (constraint.kind === 'addAssign' || constraint.kind === 'numericAssign') {
            if (!isNumericExpr(constraint.expr, localNumeric, fnNode)) allNumeric = false;
          } else if (constraint.kind === 'update') {
            // numeric update
          } else {
            allNumeric = false;
          }
          if (!allNumeric) break;
        }
        if (!allNumeric) toRemove.push(name);
      }
      if (toRemove.length === 0) break;
      for (const name of toRemove) localNumeric.delete(name);
      if (iteration === MAX_BINDING_FIXPOINT_ITERATIONS - 1) {
        throw new Error('local numeric binding fixpoint bound exceeded');
      }
    }
    // Also mark names declared by patterns/params-only as declared so they do
    // not fall back to unrelated outer numeric analysis.
    for (const name of nonConstantNames) localDeclared.add(name);
    const result = { numeric: localNumeric, declared: localDeclared };
    localNumericCache.set(fnNode, result);
    return result;
  };
  const numericEnvForAncestors = (ancestors) => {
    let fn = null;
    for (let index = ancestors.length - 1; index >= 0; index -= 1) {
      if (isFunctionNode(ancestors[index])) {
        fn = ancestors[index];
        break;
      }
    }
    if (fn === null) return numericSafeNames;
    const local = localNumericAnalysis(fn);
    const env = new Set(local.numeric);
    for (const name of numericSafeNames) {
      if (!local.declared.has(name)) env.add(name);
    }
    if (fn.id?.type === 'Identifier') {
      const fname = fn.id.name;
      if (
        /^getArray(?:F32|I16|I32|I8|U16|U32|U8)FromWasm0$/.test(fname) ||
        fname === 'getStringFromWasm0'
      ) {
        env.add('ptr');
        env.add('len');
      } else if (fname === 'passStringToWasm0') {
        env.add('ptr');
        env.add('len');
        env.add('offset');
      }
    }
    return env;
  };

  const isGlobalObjectRooted = (node, ancestors) => {
    return isGlobalAliasExpr(node, ancestors);
  };

  const enumArrayDeclarators = new Set();
  for (const [name, inits] of declarators) {
    if (!name.startsWith('__wbindgen_enum_')) continue;
    if (inits.length !== 1 || !inits[0]) continue;
    if (
      inits[0].type === 'ArrayExpression' &&
      inits[0].elements.every(
        (element) => element && element.type === 'Literal' && typeof element.value === 'string',
      )
    ) {
      enumArrayDeclarators.add(name);
    }
  }

  const memberStaticPropValues = (memberNode) => {
    if (!memberNode.computed) return null;
    return evaluateStaticStringValues(memberNode.property);
  };
  const memberStaticPropName = (memberNode) => {
    if (memberNode.computed) {
      const values = memberStaticPropValues(memberNode);
      return values !== null && values.size === 1 ? [...values][0] : null;
    }
    if (memberNode.property?.type === 'Identifier') return memberNode.property.name;
    if (memberNode.property?.type === 'PrivateIdentifier') return `#${memberNode.property.name}`;
    return null;
  };

  const memberPropertyCouldBeDangerous = (memberNode, staticPropName) => {
    if (staticPropName !== null) return DANGEROUS_IDENTIFIERS.has(staticPropName);
    if (memberNode.computed) {
      const values = memberStaticPropValues(memberNode);
      if (values !== null && [...values].some((value) => DANGEROUS_IDENTIFIERS.has(value))) return true;
    }
    return false;
  };

  const checkStaticString = (value) => {
    if (typeof value !== 'string') return;
    if (isWasmLikeLiteral(value)) {
      const resolved = resolveRootAssetSpecifier(value);
      if (resolved !== REQUIRED_ENTRIES.wasm) {
        add(
          violationCode,
          'wasm specifier does not resolve to the required root module d2s_web_bg.wasm',
        );
      }
    }
    if (value === 'URL') {
      add(
        shapeCode,
        'a static string resolving to the URL global name is not allowed in executable code',
      );
    }
  };

  const validateModuleSpecifier = (sourceNode, kind) => {
    if (sourceNode?.type === 'Literal' && typeof sourceNode.value === 'string') {
      if (isGlue) {
        add(shapeCode, `JavaScript glue contains a module ${kind}; only the pinned static bundle shape is allowed`);
        return;
      }
      if (sourceNode.value === REQUIRED_GLUE_SPECIFIER) {
        state.entryReferences += 1;
      } else {
        add(
          violationCode,
          `module script ${kind} specifier is not the required static glue path ./d2s_web.js`,
        );
      }
      return;
    }
    if (isGlue) {
      add(shapeCode, `JavaScript glue contains a module ${kind} with a non-static specifier`);
    } else {
      add(
        violationCode,
        `module script ${kind} specifier is not a static string literal; entry reference cannot be verified`,
      );
    }
  };

  const isGeneratedForwarderName = (name) =>
    name === '__wbg_get' ||
    name === '__wbg_has' ||
    name === '__wbg_set' ||
    name === '__wbg_getOwnPropertyDescriptor' ||
    /^__wbg_(?:get|has|set|getOwnPropertyDescriptor)_[0-9a-f]{16}$/.test(name);
  const nearestFunctionFromAncestors = (ancestors) => {
    for (let index = ancestors.length - 1; index >= 0; index -= 1) {
      if (isFunctionNode(ancestors[index])) return { fn: ancestors[index], index };
    }
    return { fn: null, index: -1 };
  };
  const isAllowedForwarderFunctionLocation = (fn, fnIndex, ancestors) => {
    if (fn.type === 'FunctionDeclaration') {
      return fn.id?.type === 'Identifier' && isGeneratedForwarderName(fn.id.name);
    }
    if (fn.type === 'FunctionExpression') {
      // Prior test positive: function expression directly used as generated
      // import-table property value.
      const parent = fnIndex > 0 ? ancestors[fnIndex - 1] : null;
      if (parent?.type === 'Property' && parent.value === fn) {
        const key = parent.key?.type === 'Identifier'
          ? parent.key.name
          : parent.key?.type === 'Literal' && typeof parent.key.value === 'string'
            ? parent.key.value
            : null;
        return key !== null && isGeneratedForwarderName(key);
      }
      // Actual generated glue shape: inner handler passed as first argument
      // to handleError(...), returned from an outer function expression stored
      // under a generated __wbg_* property of the import0 object.
      if (
        parent?.type === 'CallExpression' &&
        parent.arguments?.[0] === fn &&
        parent.arguments?.[1]?.type === 'Identifier' &&
        parent.arguments[1].name === 'arguments' &&
        parent.callee?.type === 'Identifier' &&
        parent.callee.name === 'handleError'
      ) {
        const ret = fnIndex >= 2 ? ancestors[fnIndex - 2] : null;
        const body = fnIndex >= 3 ? ancestors[fnIndex - 3] : null;
        const outerFn = fnIndex >= 4 ? ancestors[fnIndex - 4] : null;
        const prop = fnIndex >= 5 ? ancestors[fnIndex - 5] : null;
        const objectExpr = fnIndex >= 6 ? ancestors[fnIndex - 6] : null;
        const declarator = fnIndex >= 7 ? ancestors[fnIndex - 7] : null;
        if (
          ret?.type !== 'ReturnStatement' ||
          ret.argument !== parent ||
          body?.type !== 'BlockStatement' ||
          body.body?.length !== 1 ||
          body.body[0] !== ret ||
          outerFn?.type !== 'FunctionExpression' ||
          outerFn.body !== body ||
          outerFn.params?.length !== 0 ||
          prop?.type !== 'Property' ||
          prop.value !== outerFn ||
          objectExpr?.type !== 'ObjectExpression' ||
          declarator?.type !== 'VariableDeclarator' ||
          declarator.init !== objectExpr ||
          declarator.id?.type !== 'Identifier' ||
          declarator.id.name !== 'import0'
        ) {
          return false;
        }
        const key = prop.key?.type === 'Identifier'
          ? prop.key.name
          : prop.key?.type === 'Literal' && typeof prop.key.value === 'string'
            ? prop.key.value
            : null;
        return key !== null && isGeneratedForwarderName(key);
      }
      return false;
    }
    return false;
  };
  const exactForwarderCall = (callNode, ancestors, expectedObject, method, arity) => {
    const { fn, index } = nearestFunctionFromAncestors(ancestors);
    if (fn === null || !isAllowedForwarderFunctionLocation(fn, index, ancestors)) return false;
    const params = fn.params ?? [];
    if (params.length !== arity) return false;
    const expectedParams = arity === 3 ? ['arg0', 'arg1', 'arg2'] : ['arg0', 'arg1'];
    for (let i = 0; i < arity; i += 1) {
      if (params[i]?.type !== 'Identifier' || params[i].name !== expectedParams[i]) return false;
    }
    const bodyStatements = fn.body?.type === 'BlockStatement' ? fn.body.body : null;
    if (bodyStatements === null || (bodyStatements.length !== 1 && bodyStatements.length !== 2)) return false;
    let exactCall = null;
    if (bodyStatements.length === 1) {
      const stmt = bodyStatements[0];
      if (stmt.type !== 'ReturnStatement') return false;
      exactCall = stmt.argument;
    } else {
      const stmt0 = bodyStatements[0];
      const stmt1 = bodyStatements[1];
      if (stmt0.type !== 'VariableDeclaration' || stmt0.declarations.length !== 1) return false;
      const decl = stmt0.declarations[0];
      if (decl.id?.type !== 'Identifier' || decl.id.name !== 'ret') return false;
      if (stmt1.type !== 'ReturnStatement' || stmt1.argument?.type !== 'Identifier' || stmt1.argument.name !== 'ret') return false;
      exactCall = decl.init;
    }
    if (exactCall !== callNode) return false;
    const callee = callNode.callee;
    if (callee?.type !== 'MemberExpression' || callee.computed) return false;
    if (callee.object?.type !== 'Identifier' || callee.object.name !== expectedObject) return false;
    if (callee.property?.type !== 'Identifier' || callee.property.name !== method) return false;
    if (callNode.arguments.length !== arity || callNode.arguments.some((arg) => arg?.type === 'SpreadElement')) return false;
    for (let i = 0; i < arity; i += 1) {
      if (callNode.arguments[i]?.type !== 'Identifier' || callNode.arguments[i].name !== expectedParams[i]) return false;
    }
    return true;
  };
  const isPinnedHtmlRedactionConcat = (leafNodes, ancestors) => {
    if (isGlue) return false;
    const { fn } = nearestFunctionFromAncestors(ancestors);
    if (fn?.id?.type !== 'Identifier' || fn.id.name !== 'redactPathLikeTokens') return false;
    const allowedNames = new Set(['quote', 'content', 'redacted']);
    if (!leafNodes.some((node) => node.type === 'Identifier' && node.name === 'quote')) return false;
    return leafNodes.every((node) => node.type === 'Identifier' && allowedNames.has(node.name));
  };
  const isHandleErrorApplyCall = (callNode, ancestors) => {
    if (callNode.callee?.type !== 'MemberExpression' || callNode.callee.computed) return false;
    if (callNode.callee.object?.type !== 'Identifier' || callNode.callee.object.name !== 'f') return false;
    if (callNode.callee.property?.type !== 'Identifier' || callNode.callee.property.name !== 'apply') return false;
    const args = callNode.arguments;
    if (args.length !== 2) return false;
    if (args[0]?.type !== 'ThisExpression' || args[1]?.type !== 'Identifier' || args[1].name !== 'args') return false;
    const { fn } = nearestFunctionFromAncestors(ancestors);
    // Actual generated glue wraps the forwarding apply in function handleError.
    if (fn?.type !== 'FunctionDeclaration' || fn.id?.type !== 'Identifier' || fn.id.name !== 'handleError') return false;
    return Array.isArray(fn.params) && fn.params.length === 2 &&
      fn.params[0]?.type === 'Identifier' && fn.params[0].name === 'f' &&
      fn.params[1]?.type === 'Identifier' && fn.params[1].name === 'args';
  };

  const isPinnedIdent = (node, name) => node?.type === 'Identifier' && node.name === name;
  const isPinnedCallOneIdent = (node, fnName, argName) =>
    node?.type === 'CallExpression' &&
    node.arguments?.length === 1 &&
    isPinnedIdent(node.arguments[0], argName) &&
    node.callee?.type === 'Identifier' &&
    node.callee.name === fnName;
  const isPinnedMember = (node, objName, propNames) =>
    node?.type === 'MemberExpression' &&
    !node.computed &&
    isPinnedIdent(node.object, objName) &&
    node.property?.type === 'Identifier' &&
    propNames.includes(node.property.name);
  const pinnedTemplateAllowed = (quasis, expressions, isGlueMode) => {
    const key = JSON.stringify(quasis);
    if (isGlueMode) {
      const e0 = expressions[0];
      if (key === JSON.stringify(['', '']) && expressions.length === 1 && isPinnedIdent(e0, 'val')) return true;
      if (
        key === JSON.stringify(['', ': ', '\n', '']) &&
        expressions.length === 3 &&
        isPinnedMember(expressions[0], 'val', ['name']) &&
        isPinnedMember(expressions[1], 'val', ['message']) &&
        isPinnedMember(expressions[2], 'val', ['stack'])
      ) return true;
      if (key === JSON.stringify(['', 'n']) && expressions.length === 1 && isPinnedIdent(e0, 'val')) return true;
      if (
        key === JSON.stringify(['Function(', ')']) &&
        expressions.length === 1 &&
        isPinnedMember(e0, 'val', ['name'])
      ) return true;
      if (
        key === JSON.stringify(['Symbol(', ')']) &&
        expressions.length === 1 &&
        isPinnedMember(e0, 'val', ['description'])
      ) return true;
      if (
        key === JSON.stringify(['failed to fetch Wasm: ', ' ', " fetching '", "'"]) &&
        expressions.length === 3 &&
        isPinnedMember(expressions[0], 'module', ['status']) &&
        isPinnedMember(expressions[1], 'module', ['statusText']) &&
        isPinnedMember(expressions[2], 'module', ['url'])
      ) return true;
      return false;
    }
    const e0 = expressions[0];
    if (
      key === JSON.stringify(['', ' failed: ', '']) &&
      expressions.length === 2 &&
      isPinnedIdent(e0, 'CLASSIC_LABEL') &&
      isPinnedIdent(expressions[1], 'detail')
    ) return true;
    if (key === JSON.stringify(['', ' failed: ']) && expressions.length === 1 && isPinnedIdent(e0, 'CLASSIC_LABEL')) return true;
    if (
      key === JSON.stringify(['', '', '']) &&
      expressions.length === 2 &&
      ((isPinnedCallOneIdent(e0, 'failurePrefix', 'activeRoute') && isPinnedIdent(expressions[1], 'detail')) ||
        (isPinnedCallOneIdent(e0, 'failurePrefix', 'route') &&
          isPinnedCallOneIdent(expressions[1], 'describeError', 'error')))
    ) return true;
    if (
      key === JSON.stringify(['', ': ', '']) &&
      expressions.length === 2 &&
      isPinnedIdent(e0, 'DEMO_LABEL') &&
      isPinnedIdent(expressions[1], 'detail')
    ) return true;
    if (key === JSON.stringify(['', ': ']) && expressions.length === 1 && isPinnedIdent(e0, 'DEMO_LABEL')) return true;
    if (
      key === JSON.stringify(['', ': loading Classic pack provenance...']) &&
      expressions.length === 1 &&
      isPinnedIdent(e0, 'CLASSIC_LABEL')
    ) return true;
    if (
      key === JSON.stringify(['D2Rust failed to select a page mode: ', '']) &&
      expressions.length === 1 &&
      isPinnedCallOneIdent(e0, 'describeError', 'error')
    ) return true;
    return false;
  };

  const ancestors = [];
  const visit = (node, parent, key) => {
    if (!node || typeof node !== 'object') return;
    if (Array.isArray(node)) {
      for (const item of node) visit(item, parent, key);
      return;
    }
    if (typeof node.type !== 'string') return;

    switch (node.type) {
      case 'ImportDeclaration':
        validateModuleSpecifier(node.source, 'import');
        break;
      case 'ExportNamedDeclaration':
        if (node.source) validateModuleSpecifier(node.source, 'export-from');
        break;
      case 'ExportAllDeclaration':
        validateModuleSpecifier(node.source, 'export-from');
        break;
      case 'ImportExpression':
        if (isGlue) {
          add(shapeCode, 'JavaScript glue contains a dynamic import(); only the pinned static bundle shape is allowed');
        } else if (node.source?.type === 'Literal' && typeof node.source.value === 'string') {
          if (node.source.value === REQUIRED_GLUE_SPECIFIER) {
            state.entryReferences += 1;
          } else {
            add(
              violationCode,
              'dynamic import() specifier is not the required static glue path ./d2s_web.js',
            );
          }
        } else {
          add(
            violationCode,
            'dynamic import() argument is not a static string literal; entry reference cannot be verified',
          );
        }
        break;
      case 'Literal':
        if (typeof node.value === 'string') checkStaticString(node.value);
        break;
      case 'TemplateLiteral': {
        const staticValues = evaluateStaticStringValues(node);
        if (staticValues !== null) {
          for (const staticValue of staticValues) checkStaticString(staticValue);
        } else {
          const quasis = node.quasis.map(templateQuasiValue);
          if (quasis.some((value) => isWasmLikeLiteral(value) || looksLikeWasmFragment(value))) {
            add(
              violationCode,
              'dynamic template literal contains wasm specifier text and cannot be uniquely verified',
            );
          }
          if (quasis.some((value) => value === 'URL')) {
            add(
              shapeCode,
              'a dynamic template literal contains the URL global name',
            );
          }
          const allowedShapes = isGlue ? GLUE_DYNAMIC_TEMPLATE_QUASIS : HTML_DYNAMIC_TEMPLATE_QUASIS;
          const numericExpressions = node.expressions.every((expression) =>
            isNumericExpr(expression, numericEnvForAncestors(ancestors), nearestFunctionFromAncestors(ancestors).fn),
          );
          const pinnedTemplate = pinnedTemplateAllowed(quasis, node.expressions, isGlue);
          if (!quasisAllowed(quasis, allowedShapes) && !numericExpressions) {
            add(
              shapeCode,
              'dynamic template literal is not an allowlisted pinned generated format and its parts are not provably numeric',
            );
          } else if (!pinnedTemplate && !numericExpressions) {
            add(
              shapeCode,
              'dynamic template literal expressions are not the exact pinned generated expression shapes and are not provably numeric',
            );
          }
        }
        break;
      }
      case 'BinaryExpression': {
        if (node.operator === '+') {
          const combinedValues = evaluateStaticStringValues(node);
          if (combinedValues !== null) {
            for (const combined of combinedValues) checkStaticString(combined);
          } else {
            const numericConcat = isNumericExpr(node, numericEnvForAncestors(ancestors), nearestFunctionFromAncestors(ancestors).fn);
            const pieces = [];
            const leafNodes = [];
            let unknownLeaves = 0;
            let staticLeafCount = 0;
            (function collectLeaves(current) {
              if (current && current.type === 'BinaryExpression' && current.operator === '+') {
                collectLeaves(current.left);
                collectLeaves(current.right);
                return;
              }
              leafNodes.push(current);
              const values = evaluateStaticStringValues(current);
              if (values !== null) {
                staticLeafCount += 1;
                for (const value of values) pieces.push(value);
              } else {
                unknownLeaves += 1;
              }
            })(node);
            const staticJoined = pieces.join('');
            if (
              isWasmLikeLiteral(staticJoined) ||
              pieces.some((piece) => isWasmLikeLiteral(piece) || looksLikeWasmFragment(piece))
            ) {
              add(
                violationCode,
                'dynamic string concatenation could form a wasm specifier and cannot be uniquely verified',
              );
            }
            if (staticJoined === 'URL') {
              add(
                shapeCode,
                'a dynamic string concatenation resolving to the URL global name is not allowed',
              );
            }
            const allowedPieces = isGlue
              ? GLUE_DYNAMIC_CONCAT_STATIC_PIECES
              : HTML_DYNAMIC_CONCAT_STATIC_PIECES;
            const allowedConcat = allowedPieces.some(
              (pattern) =>
                pattern.length === pieces.length &&
                pattern.every((value, index) => value === pieces[index]),
            );
            const pinnedHtmlRedaction = isPinnedHtmlRedactionConcat(leafNodes, ancestors);
            if (!numericConcat && unknownLeaves > 0 && !allowedConcat && !pinnedHtmlRedaction) {
              if (staticLeafCount === 0) {
                add(
                  shapeCode,
                  'dynamic concatenation has no statically resolved pieces and is not provably numeric or an allowlisted pinned redaction expression',
                );
              } else if (staticLeafCount >= 2) {
                add(
                  shapeCode,
                  'dynamic string concatenation has multiple static literal pieces and unknown parts; it is not an allowlisted pinned generated format',
                );
              } else {
                add(
                  shapeCode,
                  'dynamic string concatenation is not an allowlisted pinned generated format',
                );
              }
            }
          }
        }
        break;
      }
      case 'NewExpression': {
        const callee = node.callee;
        if (isIdentifierNamed(callee, 'URL')) {
          acceptedUrlCallees.add(callee);
          const args = node.arguments;
          let valid = false;
          if (args.length === 2) {
            const first = args[0];
            const second = args[1];
            if (first?.type === 'Literal' && typeof first.value === 'string') {
              const resolved = resolveRootAssetSpecifier(first.value);
              if (resolved !== REQUIRED_ENTRIES.wasm) {
                add(
                  violationCode,
                  'new URL wasm specifier does not resolve to the required root module d2s_web_bg.wasm',
                );
              } else if (!isImportMetaUrl(second)) {
                add(
                  violationCode,
                  'new URL wasm reference is not resolved against import.meta.url',
                );
              } else {
                valid = true;
              }
            } else {
              add(
                violationCode,
                'new URL module reference argument is not a static string literal and cannot be uniquely verified',
              );
            }
          } else {
            add(
              violationCode,
              'new URL expression does not have the exact (specifier, import.meta.url) arguments',
            );
          }
          if (valid) state.validModuleUrls += 1;
        } else {
          const propName = callee?.type === 'MemberExpression' ? memberStaticPropName(callee) : null;
          if (callee?.type === 'MemberExpression' && propName === 'URL') {
            add(
              shapeCode,
              'new expression uses a URL-named member callee outside the allowed pinned module reference shape',
            );
          } else if (callee?.type === 'Identifier' && !isGlue && HTML_INLINE_ALLOWED_CONSTRUCTORS.has(callee.name)) {
            // allowed pinned inline constructor
          } else if (callee?.type === 'Identifier' && isGlue && GLUE_ALLOWED_CONSTRUCTORS.has(callee.name)) {
            // allowed pinned glue constructor
          } else if (
            callee?.type === 'MemberExpression' &&
            !callee.computed &&
            callee.object?.type === 'Identifier' &&
            callee.object.name === 'WebAssembly' &&
            callee.property?.type === 'Identifier' &&
            (isGlue
              ? GLUE_ALLOWED_MEMBER_CONSTRUCTORS.has(`WebAssembly.${callee.property.name}`)
              : HTML_INLINE_ALLOWED_MEMBER_CONSTRUCTORS.has(`WebAssembly.${callee.property.name}`))
          ) {
            // allowed pinned WebAssembly constructor
          } else {
            add(
              shapeCode,
              'new expression uses a constructor outside the pinned static bundle shape',
            );
          }
        }
        break;
      }
      case 'MemberExpression': {
        const propName = memberStaticPropName(node);
        if (memberPropertyCouldBeDangerous(node, propName)) {
          add(
            shapeCode,
            'dynamic-evaluation or reflection-named member property access is not allowed in the pinned static bundle shape',
          );
        }
        if (propName === 'URL') {
          add(
            shapeCode,
            'URL-named member access is not allowed in executable code outside the pinned module reference shape',
          );
        }
        const receiverAliasKinds = aliasKindsAtExpr(node.object, ancestors);
        const isDirectObjectIdentifier =
          node.object?.type === 'Identifier' && node.object.name === 'Object';
        if (receiverAliasKinds.has('object') && !isDirectObjectIdentifier) {
          add(
            shapeCode,
            'Object alias/global-object member access is not in the pinned generated shape (use direct Object only)',
          );
        }
        if (isDirectObjectIdentifier) {
          const allowedDescriptorWrapper =
            propName === 'getOwnPropertyDescriptor' &&
            parent?.type === 'CallExpression' &&
            key === 'callee' &&
            exactForwarderCall(parent, ancestors, 'Object', 'getOwnPropertyDescriptor', 2);
          const allowedObjectBasics =
            propName === 'prototype' ||
            propName === 'is' ||
            propName === 'getPrototypeOf';
          if (!allowedDescriptorWrapper && !allowedObjectBasics) {
            add(
              shapeCode,
              'Object member API is outside the pinned generated shape allowlist (only prototype, is, getPrototypeOf, and exact getOwnPropertyDescriptor wrapper)',
            );
          }
        }
        if (propName !== null && DESCRIPTOR_APIS.has(propName)) {
          const allowedCanonicalDescriptor =
            propName === 'getOwnPropertyDescriptor' &&
            isDirectObjectIdentifier &&
            parent?.type === 'CallExpression' &&
            key === 'callee' &&
            exactForwarderCall(parent, ancestors, 'Object', 'getOwnPropertyDescriptor', 2);
          if (!allowedCanonicalDescriptor) {
            add(
              shapeCode,
              'descriptor/property-definition property access is allowed only in the exact generated getOwnPropertyDescriptor forwarding wrapper',
            );
          }
        }
        const reflectObjectName =
          node.object?.type === 'Identifier' && isReflectAliasExpr(node.object, ancestors)
            ? node.object.name
            : null;
        if (propName === 'Reflect' && isGlobalObjectRooted(node.object, ancestors)) {
          add(
            shapeCode,
            'Reflect property access on a global object is not allowed in the pinned static bundle shape',
          );
        }
        if (reflectObjectName !== null) {
          if (propName === 'get' || propName === 'has' || propName === 'set') {
            const directReflectCall =
              reflectObjectName === 'Reflect' &&
              parent?.type === 'CallExpression' &&
              key === 'callee';
            if (!directReflectCall) {
              add(
                shapeCode,
                'Reflect access is allowed only as the exact generated get/has/set forwarding wrapper shape',
              );
            }
          } else if (!['get', 'has', 'set'].includes(propName ?? '')) {
            add(
              shapeCode,
              'Reflect access is limited to exact generated get/has/set forwarding wrapper shape',
            );
          }
          if (!['get', 'has', 'set'].includes(propName ?? '')) {
            // already reported above; avoid duplicate below
          }
        }
        if (propName === 'construct' || propName === 'apply') {
          if (propName === 'construct') {
            const receiverKinds = aliasKindsAtExpr(node.object, ancestors);
            const receiverDefinitelyNonReflect =
              receiverKinds.size > 0 && [...receiverKinds].every((kind) => kind === 'nonReflect');
            if (!receiverDefinitelyNonReflect) {
              add(
                shapeCode,
                'construct property access is rejected unless the receiver is a provably non-Reflect literal/inert object (unknown aliases fail closed)',
              );
            }
          }
          if (propName === 'apply') {
            const allowedApply =
              parent?.type === 'CallExpression' &&
              key === 'callee' &&
              isHandleErrorApplyCall(parent, ancestors);
            if (!allowedApply) {
              add(
                shapeCode,
                'apply property access is rejected outside the pinned handleError forwarding pattern',
              );
            }
          }
        }
        if (node.computed) {
          const objectIsGlobal = isGlobalObjectRooted(node.object, ancestors);
          if (objectIsGlobal) {
            add(
              shapeCode,
              'computed member access on a global object is not allowed in the pinned static bundle shape',
            );
          }
          if (reflectObjectName !== null) {
            add(
              shapeCode,
              'computed member access on Reflect is not allowed in the pinned static bundle shape',
            );
          }
          const deleteContext =
            parent?.type === 'UnaryExpression' && parent.operator === 'delete' && key === 'argument';
          const propValues = memberStaticPropValues(node);
          let computedAllowed = false;
          if (propValues !== null) {
            if ([...propValues].every((value) => /^[0-9]+$/.test(value))) {
              computedAllowed = true;
            } else if (!deleteContext) {
              add(
                shapeCode,
                'computed member property resolves to a non-numeric property name outside the pinned static bundle shape',
              );
            }
          } else if (isNumericExpr(node.property, numericEnvForAncestors(ancestors), nearestFunctionFromAncestors(ancestors).fn)) {
            computedAllowed = true;
          } else if (deleteContext) {
            computedAllowed = true;
          } else if (
            isGlue &&
            node.object?.type === 'Identifier' &&
            enumArrayDeclarators.has(node.object.name)
          ) {
            computedAllowed = true;
          } else {
            add(
              shapeCode,
              'computed member property is not a verifiably numeric index or allowed pinned delete/enum access',
            );
          }
          void computedAllowed;
        }
        break;
      }
      case 'CallExpression': {
        const callee = node.callee;
        if (callee?.type === 'MemberExpression') {
          const method = memberStaticPropName(callee);
          const objectNode = callee.object;
          if (isReflectAliasExpr(objectNode, ancestors)) {
            if (method === 'get' || method === 'has' || method === 'set') {
              const arity = method === 'set' ? 3 : 2;
              if (!exactForwarderCall(node, ancestors, 'Reflect', method, arity)) {
                add(
                  shapeCode,
                  'Reflect get/has/set is allowed only in the exact generated forwarding wrapper shape (arg0,arg1[,arg2]) returning the result',
                );
              }
            } else {
              add(
                shapeCode,
                'Reflect access is limited to exact generated get/has/set forwarding wrappers',
              );
            }
          }
          if (
            objectNode?.type === 'Identifier' &&
            objectNode.name === 'Object' &&
            (method === 'getOwnPropertyDescriptor' || method === 'getOwnPropertyDescriptors')
          ) {
            if (
              method !== 'getOwnPropertyDescriptor' ||
              !exactForwarderCall(node, ancestors, 'Object', 'getOwnPropertyDescriptor', 2)
            ) {
              add(
                shapeCode,
                'Object descriptor access is allowed only in the exact generated getOwnPropertyDescriptor forwarding wrapper shape',
              );
            }
          }
          if (
            objectNode?.type === 'Identifier' &&
            objectNode.name === 'Object' &&
            (method === 'defineProperty' || method === 'defineProperties')
          ) {
            add(
              shapeCode,
              'Object property definition is not supported in the pinned static bundle shape',
            );
          }
          if (method !== null && isGeneratedForwarderName(method)) {
            add(
              shapeCode,
              'invoking generated reflection wrapper outside the wasm import table is not supported',
            );
          }
          if (method === 'call' || method === 'construct' || method === 'apply') {
            // direct call/construct/apply on a function receiver: only the
            // pinned handleError apply is allowed; other generic uses are
            // rejected when their object alias is not statically non-Reflect.
            if (method === 'apply' && !isHandleErrorApplyCall(node, ancestors)) {
              // Already reported in MemberExpression; no duplicate needed.
            } else if (method === 'construct') {
              // MemberExpression handler reports receiver-dependent policy.
            }
          }
        } else if (callee?.type === 'Identifier' && isGeneratedForwarderName(callee.name)) {
          add(
            shapeCode,
            'invoking generated reflection wrapper outside the wasm import table is not supported',
          );
        } else if (
          callee?.type === 'Identifier' &&
          ['getOwnPropertyDescriptor', 'getOwnPropertyDescriptors', 'getOwnPropertyNames',
            'getOwnPropertySymbols', 'defineProperty', 'defineProperties'].includes(callee.name)
        ) {
          add(
            shapeCode,
            'bare descriptor/property-definition helpers are not supported in the pinned static bundle shape',
          );
        }
        break;
      }
      case 'Identifier': {
        if (DESCRIPTOR_APIS.has(node.name)) {
          const asMemberProperty =
            parent?.type === 'MemberExpression' &&
            !parent.computed &&
            key === 'property' &&
            parent.property === node;
          if (!asMemberProperty) {
            add(
              shapeCode,
              'descriptor/property-definition identifier is allowed only as a validated member property in the canonical wrapper',
            );
          }
        }
        if (isGeneratedForwarderName(node.name)) {
          const grandParent = ancestors.length >= 2 ? ancestors[ancestors.length - 2] : null;
          const parentPropertyKey =
            parent?.type === 'Property' &&
            key === 'key' &&
            parent.key === node &&
            !parent.computed &&
            grandParent?.type === 'ObjectExpression' &&
            parent.value?.type === 'FunctionExpression';
          const fnDeclId =
            parent?.type === 'FunctionDeclaration' &&
            parent.id === node;
          if (!parentPropertyKey && !fnDeclId) {
            add(
              shapeCode,
              'generated reflection wrapper name may only appear as its function declaration or generated import-table property key',
            );
          }
        }
        if (node.name === 'URL') {
          const accepted =
            acceptedUrlCallees.has(node) ||
            isAllowedUrlIdentifierContext(node, parent, key);
          if (!accepted) {
            add(
              shapeCode,
              'URL identifier is used outside the allowed pinned module-reference/typeof/instanceof/blob-URL shape',
            );
          }
        } else if (DANGEROUS_IDENTIFIERS.has(node.name)) {
          add(
            shapeCode,
            'dynamic code evaluation or reflection identifier is not allowed in the pinned static bundle shape',
          );
        }
        break;
      }
      default:
        break;
    }

    ancestors.push(node);
    try {
      for (const childKey of Object.keys(node)) {
        if (childKey === 'type' || childKey === 'start' || childKey === 'end') continue;
        const child = node[childKey];
        if (Array.isArray(child)) {
          for (const item of child) {
            if (item && typeof item === 'object' && typeof item.type === 'string') {
              visit(item, node, childKey);
            }
          }
        } else if (child && typeof child === 'object' && typeof child.type === 'string') {
          visit(child, node, childKey);
        }
      }
    } finally {
      ancestors.pop();
    }
  };

  try {
    visit(moduleAst, null, null);
  } catch (error) {
    add(shapeCode, 'JavaScript AST exceeds the bounded static validation limits or is malformed');
  }
  return state;
}

function parseModuleWithAcorn(text, parsers) {
  try {
    const ast = parsers.acorn.parse(text, {
      sourceType: 'module',
      ecmaVersion: 'latest',
      allowHashBang: true,
    });
    return { ast, error: null };
  } catch {
    return { ast: null, error: true };
  }
}

/**
 * Validates the generated JavaScript glue entry using the pinned ECMAScript
 * parser and the narrow executable shape audit above.
 */
function validateJsEntry(text, parsers) {
  const violations = [];
  const parsed = parseModuleWithAcorn(text, parsers);
  if (parsed.error) {
    violations.push({
      code: 'ERR_JS_SYNTAX',
      message: 'JavaScript glue is not valid ECMAScript module syntax under the pinned parser',
    });
    return { violations };
  }
  const state = validateModuleAst(parsed.ast, 'glue', violations);
  if (state.validModuleUrls === 0) {
    violations.push({
      code: 'ERR_JS_WASM_REF',
      message:
        'JavaScript glue has no executable new URL("d2s_web_bg.wasm", import.meta.url) module reference',
    });
  }
  const deduped = dedupeViolations(
    violations.map((violation) => ({
      ...violation,
      relativePath: null,
      bytes: null,
    })),
  );
  return { violations: deduped };
}

function parse5TextContent(node) {
  let out = '';
  for (const child of node?.childNodes ?? []) {
    if (child.nodeName === '#text' && typeof child.value === 'string') out += child.value;
  }
  return out;
}

function htmlAttrMap(node) {
  const map = new Map();
  let duplicates = false;
  for (const attr of node.attrs ?? []) {
    if (map.has(attr.name)) duplicates = true;
    map.set(attr.name, attr.value);
  }
  return { map, duplicates };
}

/**
 * Validates the tracked page HTML using the pinned HTML5 parser (parse5):
 * parse errors fail closed, foreign content is rejected, only executable
 * `<script type="module">` elements (outside inert template contents) are
 * considered, external script src must be exactly ./d2s_web.js, and inline
 * modules are parsed/validated with acorn including template substitutions.
 */
function validateHtmlEntry(text, parsers) {
  const violations = [];
  const add = (message) => violations.push({ code: 'ERR_HTML_JS_REF', message });

  const parseErrors = [];
  let doc;
  try {
    doc = parsers.parse5.parse(text, {
      sourceCodeLocationInfo: false,
      scriptingEnabled: true,
      onParseError: (error) => {
        parseErrors.push(error);
      },
    });
  } catch {
    add('HTML could not be parsed with the HTML5 parser (malformed or unsupported input)');
    return { violations: dedupeViolations(violations) };
  }
  const realParseErrors = parseErrors.filter(
    (error) => error?.code !== 'missing-doctype' && error?.code !== 'incorrectly-closed-comment',
  );
  if (realParseErrors.length > 0) {
    add('HTML did not parse cleanly with the HTML5 parser (malformed or unclosed markup)');
  }

  let entryReferences = 0;
  const seenForeign = new Set();

  const visit = (node, insideTemplate) => {
    if (!node || typeof node !== 'object') return;
    if (Array.isArray(node)) {
      for (const item of node) visit(item, insideTemplate);
      return;
    }
    const tagName = typeof node.tagName === 'string' ? node.tagName.toLowerCase() : null;
    const isElement = tagName !== null;
    const inTemplate = insideTemplate || tagName === 'template';
    if (isElement && node.namespaceURI && node.namespaceURI !== HTML_NAMESPACE) {
      if (!seenForeign.has(node.namespaceURI)) {
        seenForeign.add(node.namespaceURI);
        add('HTML foreign content (non-HTML namespace) is not supported in this static entry');
      }
    }
    if (isElement && tagName === 'base' && !insideTemplate && node.namespaceURI === HTML_NAMESPACE) {
      add('HTML base element is not allowed in this static entry');
    }
    if (isElement && tagName === 'script' && !insideTemplate && node.namespaceURI === HTML_NAMESPACE) {
      const { map: attrs, duplicates } = htmlAttrMap(node);
      if (duplicates) {
        add('HTML module script has duplicate attributes');
      }
      if (attrs.has('nomodule')) {
        add('HTML script with nomodule is not allowed in this static entry');
      }
      const rawType = attrs.get('type') ?? '';
      const typeValue = rawType.replace(/^[\t\n\f\r ]+|[\t\n\f\r ]+$/g, '').toLowerCase();
      if (typeValue !== 'module') {
        add('HTML script is not an ECMAScript module script; only type=module is allowed');
      } else {
        const src = attrs.has('src') ? attrs.get('src') : null;
        if (src !== null) {
          const inlineText = parse5TextContent(node);
          if (src !== REQUIRED_GLUE_SPECIFIER) {
            add('HTML module script src is not the required static glue path ./d2s_web.js');
          } else if (inlineText.trim() !== '') {
            add('HTML module script with src must not contain inline script content');
          } else {
            entryReferences += 1;
          }
        } else {
          const inlineText = parse5TextContent(node);
          if (inlineText.trim() !== '') {
            const parsed = parseModuleWithAcorn(inlineText, parsers);
            if (parsed.error) {
              add('HTML inline module script is not valid ECMAScript module syntax under the pinned parser');
            } else {
              const inlineViolations = [];
              const state = validateModuleAst(parsed.ast, 'html-inline', inlineViolations);
              for (const violation of inlineViolations) {
                // Inline module reference/shape issues use ERR_HTML_JS_REF code.
                violations.push({ code: 'ERR_HTML_JS_REF', message: violation.message });
              }
              entryReferences += state.entryReferences;
            }
          }
        }
      }
    }
    if (node.tagName === 'template' && node.content) {
      visit(node.content.childNodes ?? [], true);
    }
    for (const child of node.childNodes ?? []) visit(child, inTemplate);
    if (node.content) {
      // parse5 templates expose children only through node.content; do not double-walk.
      if (node.tagName !== 'template') visit(node.content.childNodes ?? [], inTemplate);
    }
  };
  visit(doc, false);

  if (entryReferences === 0) {
    add('HTML entry has no executable module import of the normal static glue path ./d2s_web.js');
  }
  return { violations: dedupeViolations(violations) };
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
  if (rootIdentityRevalidated) {
    if (!verifyRoot('final-after-hook')) {
      rootIdentityRevalidated = false;
    }
  }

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
    const parsers = parserDependencyCheck();
    for (const violation of validateHtmlEntry(text, parsers).violations) {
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
    const parsers = parserDependencyCheck();
    for (const violation of validateJsEntry(text, parsers).violations) {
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
    if (opened.identity !== rootInfo.identity || opened.real !== rootInfo.real) {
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
    const ancestors = Array.isArray(opened.ancestors) ? opened.ancestors : [];
    const revalidateRoot = () => {
      const st = broker.statPath(rootInfo.real);
      if (st.type !== 'dir' || st.identity !== rootInfo.identity) {
        return {
          ok: false,
          message: 'root directory pathname identity changed or was replaced during scan',
        };
      }
      for (const ancestor of ancestors) {
        const pathBuf = Buffer.from(ancestor.path_b64, 'base64');
        const ancSt = broker.statPathBuf(pathBuf);
        if (ancSt.type !== 'dir' || ancSt.identity !== ancestor.identity) {
          return {
            ok: false,
            message: 'an ancestor directory of the root changed identity or type during scan',
          };
        }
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
export function writeJsonReport(jsonArg, cwd, rootReal, report, options = {}) {
  const hook = (name, payload) => {
    if (typeof options?.hooks?.[name] === 'function') options.hooks[name](payload);
  };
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
  if (base === '' || base === '.' || base === '..' || base.includes('\0') || base.includes('/') || base.includes('\\')) {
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
  const targetBuf = Buffer.from(base, 'utf8');
  const tempName = `.d2s-size-report.tmp-${process.pid}-${randomBytes(8).toString('hex')}`;
  const tempBuf = Buffer.from(tempName, 'utf8');
  const content = Buffer.from(`${JSON.stringify(report, null, 2)}\n`, 'utf8');
  let broker = null;
  let parentHandle = null;
  let tempWritten = false;
  try {
    broker = new DirFdBroker();
    let opened;
    try {
      opened = broker.openDir(parentReal);
    } catch (error) {
      throw new CheckError('ERR_JSON_PATH', `--json parent directory could not be pinned safely (${error?.code ?? 'error'})`);
    }
    parentHandle = opened.handle;
    if (opened.real !== parentReal) {
      throw new CheckError('ERR_JSON_PATH', '--json parent directory changed identity or resolution during write');
    }
    hook('afterParentOpened', {});
    if (broker.statPath(parentReal).type !== 'dir' || broker.statPath(parentReal).identity !== opened.identity) {
      // Pathname identity is rechecked before continuing; all writes still use
      // the pinned descriptor so a swapped parent path cannot redirect them.
      throw new CheckError('ERR_JSON_PATH', '--json parent directory path identity changed before write');
    }
    let existing;
    try {
      existing = broker.statAt(parentHandle, targetBuf);
    } catch {
      throw new CheckError('ERR_JSON_PATH', '--json target could not be inspected');
    }
    if (existing.type !== 'missing') {
      if (existing.type !== 'file') {
        throw new CheckError('ERR_JSON_PATH', '--json target must not be a symlink or non-regular entry');
      }
    }
    let tempStat;
    try {
      const written = broker.writeNewAt(parentHandle, tempBuf, content, 0o644);
      tempWritten = true;
      tempStat = written.stat;
    } catch {
      throw new CheckError('ERR_JSON_PATH', '--json report could not be written atomically');
    }
    const expectDst =
      existing.type === 'missing'
        ? { mode: 'missing' }
        : { mode: 'identity', type: 'file', dev: existing.dev, ino: existing.ino };
    try {
      broker.renameAtChecked(
        parentHandle,
        tempBuf,
        parentHandle,
        targetBuf,
        { dev: tempStat.dev, ino: tempStat.ino },
        expectDst,
      );
      tempWritten = false;
    } catch {
      throw new CheckError('ERR_JSON_PATH', '--json report could not be written atomically');
    }
    const installed = broker.statAt(parentHandle, targetBuf);
    if (installed.type !== 'file' || installed.identity !== tempStat.identity) {
      throw new CheckError('ERR_JSON_PATH', '--json report identity verification failed after write');
    }
  } finally {
    if (broker !== null && parentHandle !== null && tempWritten) {
      try {
        broker.unlinkAt(parentHandle, tempBuf);
      } catch {
        // best effort cleanup of our own temp file
      }
    }
    if (broker !== null) {
      if (parentHandle !== null) {
        try {
          broker.closeHandle(parentHandle);
        } catch {
          // ignore close failure
        }
      }
      broker.close();
    }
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
