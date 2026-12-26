#!/usr/bin/env node
// Dependency-free static file host for the generated, gitignored D2Rust web
// artifacts. It only ever serves files under its web root (`artifacts/web` by
// default) and refuses path traversal, malformed encodings and symlink escapes.
//
// An explicit `--pack-root <dir>` opt-in mounts player-owned local pack files
// read-only under the exact `/pack/` URL prefix with a restricted asset
// extension allowlist. Without it, `/pack/` requests return 404.
//
// An independent explicit `--pack-provenance <file>` opt-in serves one local
// provenance JSON file read-only at the reserved exact `/pack-provenance.json`
// URL. It never broadens the pack root, never derives a sibling path from it
// and never falls back to the artifact root. Without it, that URL returns 404.
//
// Usage: node web-host/serve.mjs [--root <dir>] [--host 127.0.0.1] [--port 8080]
//                                 [--pack-root <dir>] [--pack-provenance <file>]
//
// The helpers are exported so `node --test web-host/serve.test.mjs` can exercise
// path safety and MIME handling without starting a browser.

import {
  accessSync,
  constants as fsConstants,
  createReadStream,
  realpathSync,
  statSync,
} from 'node:fs';
import { readFile, realpath, stat } from 'node:fs/promises';
import { createServer as createHttpServer } from 'node:http';
import { dirname, extname, isAbsolute, join, relative, resolve, sep } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const DEFAULT_HOST = '127.0.0.1';
const DEFAULT_PORT = 8080;
const SCRIPT_DIR = dirname(fileURLToPath(import.meta.url));

/** Repository root derived from this script's location (`<repo>/web-host/serve.mjs`). */
export const REPO_ROOT = resolve(SCRIPT_DIR, '..');
/** Default web root: the ignored directory holding generated bindgen + index.html output. */
export const DEFAULT_ROOT = join(REPO_ROOT, 'artifacts', 'web');

const MIME_TYPES = new Map([
  ['.html', 'text/html; charset=utf-8'],
  ['.js', 'text/javascript; charset=utf-8'],
  ['.mjs', 'text/javascript; charset=utf-8'],
  ['.css', 'text/css; charset=utf-8'],
  ['.json', 'application/json; charset=utf-8'],
  ['.map', 'application/json; charset=utf-8'],
  ['.wasm', 'application/wasm'],
  ['.svg', 'image/svg+xml'],
  ['.png', 'image/png'],
  ['.ico', 'image/x-icon'],
  ['.txt', 'text/plain; charset=utf-8'],
]);

/** Fallback content type for files without a known web extension. */
export const DEFAULT_MIME_TYPE = 'application/octet-stream';

/** Exact URL prefix for player-owned local pack files (off unless opted in). */
export const PACK_PREFIX = '/pack/';

/** Reserved exact URL of the opt-in local provenance mount. */
export const PACK_PROVENANCE_PATH = '/pack-provenance.json';

/** Fixed content type served for the validated real `.json` provenance target. */
export const PACK_PROVENANCE_MIME_TYPE = 'application/json; charset=utf-8';

function isJsonTargetPath(filePath) {
  return extname(filePath).toLowerCase() === '.json';
}

/**
 * Resolves the explicitly selected provenance file at startup. The selected
 * path may be a symlink (its own filename does not matter); the canonical
 * `realpath` target must exist, be readable, be a regular file and have a real
 * `.json` extension. Returns both the resolved selected path (revalidated on
 * every request) and the canonical target stored for comparison.
 *
 * @param {string} filePath
 * @returns {{selectedPath: string, realTarget: string}}
 */
export function resolvePackProvenanceFile(filePath) {
  if (typeof filePath !== 'string' || filePath.trim() === '') {
    throw new TypeError('packProvenance must be a non-empty file path');
  }
  const selectedPath = resolve(filePath);
  let realTarget;
  try {
    realTarget = realpathSync(selectedPath);
  } catch (error) {
    const failure = new Error(
      `pack provenance is not readable: ${selectedPath} (${error instanceof Error ? error.message : String(error)})`,
    );
    failure.code = 'ERR_PACK_PROVENANCE';
    throw failure;
  }
  let info;
  try {
    accessSync(realTarget, fsConstants.R_OK);
    info = statSync(realTarget);
  } catch (error) {
    const failure = new Error(
      `pack provenance is not readable: ${selectedPath} (${error instanceof Error ? error.message : String(error)})`,
    );
    failure.code = 'ERR_PACK_PROVENANCE';
    throw failure;
  }
  if (!info.isFile()) {
    const failure = new Error(`pack provenance is not a regular file: ${selectedPath}`);
    failure.code = 'ERR_PACK_PROVENANCE';
    throw failure;
  }
  if (!isJsonTargetPath(realTarget)) {
    const failure = new Error(`pack provenance is not a .json file: ${selectedPath}`);
    failure.code = 'ERR_PACK_PROVENANCE';
    throw failure;
  }
  return { selectedPath, realTarget };
}

/**
 * Extension allowlist for `/pack/` assets. Only passive media/metadata types
 * are served; HTML, JavaScript, SVG, WASM and other active or unknown content
 * stay denied even when a matching file exists under the pack root.
 */
export const PACK_MIME_TYPES = new Map([
  ['.png', 'image/png'],
  ['.jpg', 'image/jpeg'],
  ['.jpeg', 'image/jpeg'],
  ['.webp', 'image/webp'],
  ['.gif', 'image/gif'],
  ['.json', 'application/json; charset=utf-8'],
  ['.bin', 'application/octet-stream'],
  ['.dat', 'application/octet-stream'],
  ['.ogg', 'audio/ogg'],
  ['.wav', 'audio/wav'],
  ['.mp3', 'audio/mpeg'],
]);

const STATUS_TEXT = new Map([
  [400, 'Bad Request'],
  [403, 'Forbidden'],
  [404, 'Not Found'],
  [405, 'Method Not Allowed'],
  [500, 'Internal Server Error'],
]);

/**
 * Content type for a served file path.
 * @param {string} filePath
 * @returns {string}
 */
export function mimeTypeFor(filePath) {
  return MIME_TYPES.get(extname(filePath).toLowerCase()) ?? DEFAULT_MIME_TYPE;
}

/**
 * Content type for an allowlisted pack asset path, or `null` when the extension
 * is not allowed for `/pack/` exposure.
 * @param {string} filePath
 * @returns {string | null}
 */
export function packMimeTypeFor(filePath) {
  return PACK_MIME_TYPES.get(extname(filePath).toLowerCase()) ?? null;
}

/**
 * Raw path portion (query/fragment stripped) of an origin-form request target,
 * used only for exact-prefix routing; validation happens in the resolvers.
 * @param {unknown} requestTarget
 * @returns {string | null}
 */
function requestPathPart(requestTarget) {
  if (typeof requestTarget !== 'string' || !requestTarget.startsWith('/')) return null;
  const terminator = requestTarget.search(/[?#]/);
  return terminator === -1 ? requestTarget : requestTarget.slice(0, terminator);
}

/** Reserved provenance namespace prefix, normalized for comparison. */
const PACK_PROVENANCE_NAMESPACE = 'pack-provenance.json';

/**
 * Normalizes a decoded path segment for the reserved-namespace comparison.
 * NFKC folds compatibility characters consistently across platforms and
 * runtimes (for example U+017F LONG S `ſ` -> `s`, which JavaScript's
 * `toLowerCase()` leaves unchanged but some filesystem casefoldings match as
 * `s`), then lowercases the ASCII/Unicode result. This is only used for the
 * reserved provenance prefix check; ordinary artifact and pack paths keep
 * their original decoded spelling.
 *
 * @param {string} segment
 * @returns {string}
 */
function normalizeReservedSegment(segment) {
  return segment.normalize('NFKC').toLowerCase();
}

/**
 * Classifies the reserved provenance route. Only the exact raw
 * `/pack-provenance.json` path (query stripped) is the mount. Any path
 * spelling, encoded form, case variant or trailing suffix that could resolve
 * to the same artifact-root location is reported as `variation` so it is
 * denied explicitly and can never fall through to artifact resolution or an
 * artifact-root `index.html` directory fallback.
 *
 * The same reserved-namespace guard is applied after percent-decoding, using
 * the NFKC-normalized first meaningful decoded path segment as a prefix check
 * so encoded suffix forms such as `/pack-provenance%2Ejsonx/`, decoded
 * compatibility aliases such as `/pack-provenance.j%C5%BFon/` and longer
 * suffixes cannot fall through to an artifact-root decoy directory. Only the
 * raw exact pathname can ever select the mount.
 *
 * @param {unknown} requestTarget
 * @returns {'exact' | 'variation' | null}
 */
function provenanceRouteKind(requestTarget) {
  const rawPath = requestPathPart(requestTarget);
  if (rawPath === null) return null;
  if (rawPath === PACK_PROVENANCE_PATH) return 'exact';
  if (rawPath.toLowerCase().startsWith(PACK_PROVENANCE_PATH)) return 'variation';
  let decoded;
  try {
    decoded = decodeURIComponent(rawPath);
  } catch {
    return null;
  }
  if (decoded.includes('\0')) return null;
  let firstSegment = null;
  for (const segment of decoded.replace(/\\/g, '/').split('/')) {
    if (segment === '' || segment === '.') continue;
    if (segment === '..') return null;
    firstSegment = segment;
    break;
  }
  if (
    firstSegment !== null &&
    normalizeReservedSegment(firstSegment).startsWith(PACK_PROVENANCE_NAMESPACE)
  ) {
    return 'variation';
  }
  return null;
}

/**
 * Lexically maps a raw HTTP request target to a candidate file under `rootDir`.
 * Rejects anything that is not an origin-form path, any `..` segment (before or
 * after percent-decoding, with `/` or `\` separators), null bytes, malformed
 * percent-encoding and anything that would resolve outside the root.
 * Symlink escapes are checked against the real path in `resolveRequestFile`.
 *
 * @param {string} rootDir
 * @param {string} requestTarget raw `req.url` value
 * @returns {{status: number, filePath: string, relativePath: string} | {status: number, reason: string}}
 */
export function resolveRequestPath(rootDir, requestTarget) {
  if (typeof requestTarget !== 'string' || requestTarget.length === 0) {
    return { status: 400, reason: 'empty request target' };
  }
  if (!requestTarget.startsWith('/')) {
    return { status: 400, reason: 'request target must be an origin-form path' };
  }

  const terminator = requestTarget.search(/[?#]/);
  const rawPath = terminator === -1 ? requestTarget : requestTarget.slice(0, terminator);

  let decoded;
  try {
    decoded = decodeURIComponent(rawPath);
  } catch {
    return { status: 400, reason: 'malformed percent-encoding' };
  }
  if (decoded.includes('\0')) {
    return { status: 400, reason: 'null byte in request path' };
  }

  const segments = [];
  for (const segment of decoded.replace(/\\/g, '/').split('/')) {
    if (segment === '' || segment === '.') continue;
    if (segment === '..') {
      return { status: 403, reason: 'path traversal is forbidden' };
    }
    if (segment.includes(':')) {
      return { status: 403, reason: 'drive or scheme separator is forbidden' };
    }
    segments.push(segment);
  }

  const root = resolve(rootDir);
  const candidate = segments.length === 0 ? join(root, 'index.html') : join(root, ...segments);
  const rel = relative(root, candidate);
  if (rel === '' || rel === '..' || rel.startsWith(`..${sep}`) || isAbsolute(rel)) {
    return { status: 403, reason: 'resolved path escapes the web root' };
  }

  return {
    status: 200,
    filePath: candidate,
    relativePath: rel.split(sep).join('/'),
  };
}

/**
 * Resolves a request target to an existing regular file under `rootDir`,
 * falling back to `index.html` for directory requests. Rejects symlinks that
 * point outside the real web root.
 *
 * @param {string} rootDir
 * @param {string} requestTarget
 * @returns {Promise<{status: 200, filePath: string, relativePath: string, size: number} | {status: number, reason: string}>}
 */
export async function resolveRequestFile(rootDir, requestTarget) {
  const lexical = resolveRequestPath(rootDir, requestTarget);
  if (lexical.status !== 200) return lexical;

  let realRoot;
  try {
    realRoot = await realpath(resolve(rootDir));
  } catch {
    return { status: 404, reason: 'web root is missing' };
  }

  let filePath = lexical.filePath;
  let info = await statFile(filePath);
  if (!info) {
    // A directory request serves its `index.html`; anything else is a 404.
    const indexCandidate = join(filePath, 'index.html');
    const indexInfo = await statFile(indexCandidate);
    if (!indexInfo) return { status: 404, reason: 'file not found' };
    filePath = indexCandidate;
    info = indexInfo;
  }

  let realFile;
  try {
    realFile = await realpath(filePath);
  } catch {
    return { status: 404, reason: 'file not found' };
  }
  const rel = relative(realRoot, realFile);
  if (rel === '' || rel === '..' || rel.startsWith(`..${sep}`) || isAbsolute(rel)) {
    return { status: 403, reason: 'symlink escapes the web root' };
  }

  return {
    status: 200,
    filePath: realFile,
    relativePath: lexical.relativePath,
    size: info.size,
  };
}

async function statFile(filePath) {
  try {
    const info = await stat(filePath);
    return info.isFile() ? info : null;
  } catch {
    return null;
  }
}

/**
 * Lexically maps an origin-form request target under the exact `/pack/` prefix
 * to a candidate pack asset file under `packRootDir`.
 *
 * The `/pack/` suffix must be a validated asset relative path: it may not be
 * empty, absolute, backslash-separated, contain empty/`.`/`..` segments, drive
 * or scheme separators, or an extension outside [`PACK_MIME_TYPES`]. Directory
 * requests and `index.html` fallbacks do not exist for pack files.
 * Symlink containment is checked against the real pack root in
 * [`resolvePackFile`].
 *
 * @param {string} packRootDir
 * @param {string} requestTarget raw `req.url` value
 * @returns {{status: number, filePath: string, relativePath: string, mimeType: string} | {status: number, reason: string}}
 */
export function resolvePackRequestPath(packRootDir, requestTarget) {
  if (typeof requestTarget !== 'string' || requestTarget.length === 0) {
    return { status: 400, reason: 'empty request target' };
  }
  if (!requestTarget.startsWith('/')) {
    return { status: 400, reason: 'request target must be an origin-form path' };
  }

  const rawPath = requestPathPart(requestTarget);
  if (rawPath === null || !rawPath.startsWith(PACK_PREFIX)) {
    return { status: 404, reason: 'not a pack request' };
  }

  let decoded;
  try {
    decoded = decodeURIComponent(rawPath);
  } catch {
    return { status: 400, reason: 'malformed percent-encoding' };
  }
  if (decoded.includes('\0')) {
    return { status: 400, reason: 'null byte in request path' };
  }
  if (!decoded.startsWith(PACK_PREFIX)) {
    return { status: 404, reason: 'not a pack request' };
  }

  const remainder = decoded.slice(PACK_PREFIX.length);
  if (remainder.length === 0) {
    return { status: 404, reason: 'pack asset path is required' };
  }
  if (remainder.startsWith('/') || remainder.startsWith('\\')) {
    return { status: 403, reason: 'absolute paths are forbidden in pack requests' };
  }
  if (remainder.includes('\\')) {
    return { status: 403, reason: 'backslash separators are forbidden in pack requests' };
  }

  const segments = [];
  for (const segment of remainder.split('/')) {
    if (segment === '') {
      return { status: 403, reason: 'empty path segment is not a valid asset path' };
    }
    if (segment === '.') {
      return { status: 403, reason: 'dot path segment is not a valid asset path' };
    }
    if (segment === '..') {
      return { status: 403, reason: 'path traversal is forbidden' };
    }
    if (segment.includes(':')) {
      return { status: 403, reason: 'drive or scheme separator is forbidden' };
    }
    segments.push(segment);
  }

  const mimeType = packMimeTypeFor(segments[segments.length - 1]);
  if (mimeType === null) {
    return { status: 403, reason: 'pack asset type is not allowed' };
  }

  const root = resolve(packRootDir);
  const candidate = join(root, ...segments);
  const rel = relative(root, candidate);
  if (rel === '' || rel === '..' || rel.startsWith(`..${sep}`) || isAbsolute(rel)) {
    return { status: 403, reason: 'resolved path escapes the pack root' };
  }

  return {
    status: 200,
    filePath: candidate,
    relativePath: segments.join('/'),
    mimeType,
  };
}

/**
 * Resolves an exact `/pack/` request to an existing regular file under
 * `packRootDir`. The real pack root is resolved and must be a directory; a
 * missing pack root yields 404 (never a fallback to the artifact root).
 *
 * Every request resolves the requested path with `realpath`, which follows
 * symlink chains to the final target. Symlinks are allowed only when that real
 * target stays inside the real pack root. The extension allowlist is then
 * revalidated against the real target's last path component (the request URL
 * extension was already checked lexically by [`resolvePackRequestPath`]) and
 * the returned MIME type is derived from that validated real target, not from
 * the URL extension. A symlink in the pack root therefore cannot alias a
 * prohibited file type behind an allowlisted URL extension. Directories and
 * other non-regular files are never listed or mapped to `index.html`.
 *
 * @param {string} packRootDir
 * @param {string} requestTarget
 * @returns {Promise<{status: 200, filePath: string, relativePath: string, size: number, mimeType: string} | {status: number, reason: string}>}
 */
export async function resolvePackFile(packRootDir, requestTarget) {
  const lexical = resolvePackRequestPath(packRootDir, requestTarget);
  if (lexical.status !== 200) return lexical;

  let realRoot;
  try {
    realRoot = await realpath(resolve(packRootDir));
    const rootInfo = await stat(realRoot);
    if (!rootInfo.isDirectory()) return { status: 404, reason: 'pack root is missing' };
  } catch {
    return { status: 404, reason: 'pack root is missing' };
  }

  let realFile;
  try {
    realFile = await realpath(lexical.filePath);
  } catch {
    return { status: 404, reason: 'pack asset not found' };
  }
  const rel = relative(realRoot, realFile);
  if (rel === '' || rel === '..' || rel.startsWith(`..${sep}`) || isAbsolute(rel)) {
    return { status: 403, reason: 'symlink escapes the pack root' };
  }

  // Revalidate the allowed asset type on the real resolved target, and derive
  // the response MIME type from that validated target extension.
  const mimeType = packMimeTypeFor(realFile);
  if (mimeType === null) {
    return { status: 403, reason: 'pack asset type is not allowed' };
  }

  let info;
  try {
    info = await stat(realFile);
  } catch {
    return { status: 404, reason: 'pack asset not found' };
  }
  if (!info.isFile()) {
    return { status: 403, reason: 'pack asset is not a regular file' };
  }

  return {
    status: 200,
    filePath: realFile,
    relativePath: lexical.relativePath,
    size: info.size,
    mimeType,
  };
}

/**
 * Revalidates the opt-in provenance source on every request. The selected
 * path's current canonical `realpath` must still equal the canonical target
 * captured at startup, that target must still have a real `.json` extension
 * and be a regular file. Any post-start replacement (including a parent
 * directory or the selected file being swapped to an outside symlink, even
 * to another otherwise valid `.json`) is rejected with a generic 403/404
 * denial that never carries machine paths or bytes.
 *
 * @param {{selectedPath: string, realTarget: string} | null} provenance
 * @returns {Promise<{status: 200, filePath: string} | {status: number, reason: string}>}
 */
async function resolvePackProvenanceRequest(provenance) {
  if (provenance === null) {
    return { status: 404, reason: 'pack provenance is not enabled' };
  }
  let currentReal;
  try {
    currentReal = await realpath(provenance.selectedPath);
  } catch {
    return { status: 404, reason: 'pack provenance is unavailable' };
  }
  if (currentReal !== provenance.realTarget) {
    return { status: 403, reason: 'pack provenance is unavailable' };
  }
  if (!isJsonTargetPath(currentReal)) {
    return { status: 403, reason: 'pack provenance is unavailable' };
  }
  let info;
  try {
    info = await stat(currentReal);
  } catch {
    return { status: 404, reason: 'pack provenance is unavailable' };
  }
  if (!info.isFile()) {
    return { status: 403, reason: 'pack provenance is unavailable' };
  }
  return { status: 200, filePath: currentReal };
}

function baseHeaders(extra) {
  return {
    'Cache-Control': 'no-store',
    'X-Content-Type-Options': 'nosniff',
    ...extra,
  };
}

function writeText(response, method, status, body, extraHeaders = {}) {
  const payload = `${status} ${STATUS_TEXT.get(status) ?? 'Error'}: ${body}\n`;
  response.writeHead(
    status,
    baseHeaders({
      'Content-Type': 'text/plain; charset=utf-8',
      'Content-Length': Buffer.byteLength(payload),
      ...extraHeaders,
    }),
  );
  if (method === 'HEAD') {
    response.end();
  } else {
    response.end(payload);
  }
}

/**
 * Creates the HTTP server (not yet listening).
 * Supports GET and HEAD only; every response carries `Cache-Control: no-store`
 * and `X-Content-Type-Options: nosniff`.
 *
 * `packRoot` is an explicit opt-in: when omitted or null, every `/pack/`
 * request returns 404 and only the artifact web root is served. Requests whose
 * raw path starts with the exact `/pack/` prefix never fall back to the
 * artifact root; all other requests follow the existing artifact resolution.
 *
 * `packProvenance` is an independent explicit opt-in: a non-empty path to a
 * local `.json` file (its selected filename may be a symlink alias) served
 * read-only at the reserved exact `/pack-provenance.json` URL. It is validated
 * synchronously at construction and revalidated on every request. Invalid
 * option values throw typed errors synchronously instead of falling back to
 * the artifact root or serving an empty document.
 *
 * @param {{root?: string, packRoot?: string | null, packProvenance?: string | null}} [options]
 */
export function createStaticServer(options = {}) {
  if (options === null || typeof options !== 'object' || Array.isArray(options)) {
    throw new TypeError('server options must be an object');
  }
  const { root = DEFAULT_ROOT, packRoot = null, packProvenance = null } = options;
  const rootDir = resolve(root);
  let packRootDir = null;
  if (packRoot !== null && packRoot !== undefined) {
    if (typeof packRoot !== 'string' || packRoot.trim() === '') {
      throw new TypeError('packRoot must be a non-empty directory path');
    }
    packRootDir = resolve(packRoot);
  }
  let provenance = null;
  if (packProvenance !== null && packProvenance !== undefined) {
    if (typeof packProvenance !== 'string' || packProvenance.trim() === '') {
      throw new TypeError('packProvenance must be a non-empty file path');
    }
    provenance = resolvePackProvenanceFile(packProvenance);
  }

  return createHttpServer(async (request, response) => {
    const method = request.method ?? 'GET';
    try {
      if (method !== 'GET' && method !== 'HEAD') {
        writeText(response, method, 405, `${method} is not supported`, { Allow: 'GET, HEAD' });
        return;
      }

      const requestTarget = request.url ?? '';
      const provenanceRoute = provenanceRouteKind(requestTarget);
      if (provenanceRoute === 'variation') {
        // Reserved-name variants (trailing/encoded slash, encoded spelling,
        // extra suffix) never match the mount and never fall through to the
        // artifact root or its directory index fallback.
        writeText(response, method, 404, 'file not found');
        return;
      }
      if (provenanceRoute === 'exact') {
        try {
          const resolved = await resolvePackProvenanceRequest(provenance);
          if (resolved.status !== 200) {
            writeText(response, method, resolved.status, resolved.reason);
            return;
          }
          let body;
          try {
            body = await readFile(resolved.filePath);
          } catch {
            writeText(response, method, 404, 'pack provenance is unavailable');
            return;
          }
          response.writeHead(
            200,
            baseHeaders({
              'Content-Type': PACK_PROVENANCE_MIME_TYPE,
              'Content-Length': body.length,
            }),
          );
          if (method === 'HEAD') {
            response.end();
          } else {
            response.end(body);
          }
        } catch {
          if (!response.headersSent) {
            writeText(response, method, 404, 'pack provenance is unavailable');
          } else {
            response.destroy();
          }
        }
        return;
      }

      const rawPath = requestPathPart(requestTarget);
      const isPackRequest = rawPath !== null && rawPath.startsWith(PACK_PREFIX);
      let resolved;
      if (isPackRequest) {
        resolved =
          packRootDir === null
            ? { status: 404, reason: 'pack root is not enabled' }
            : await resolvePackFile(packRootDir, requestTarget);
      } else {
        resolved = await resolveRequestFile(rootDir, requestTarget);
      }
      if (resolved.status !== 200) {
        writeText(response, method, resolved.status, resolved.reason);
        return;
      }

      response.writeHead(
        200,
        baseHeaders({
          'Content-Type': resolved.mimeType ?? mimeTypeFor(resolved.filePath),
          'Content-Length': resolved.size,
        }),
      );
      if (method === 'HEAD') {
        response.end();
        return;
      }

      const stream = createReadStream(resolved.filePath);
      stream.on('error', (error) => {
        if (!response.headersSent) {
          // Never echo filesystem error details (which can include machine paths).
          writeText(response, method, 500, 'internal server error');
        } else {
          response.destroy(error);
        }
      });
      stream.pipe(response);
    } catch {
      if (!response.headersSent) {
        writeText(response, method, 500, 'internal server error');
      } else {
        response.destroy();
      }
    }
  });
}

function usage() {
  return [
    'Usage: node web-host/serve.mjs [--root <dir>] [--host <addr>] [--port <n>] [--pack-root <dir>] [--pack-provenance <file>]',
    '',
    '  --root <dir>              directory to serve (default: artifacts/web in this repo)',
    '  --host <addr>             listen address (default: 127.0.0.1)',
    '  --port <n>                listen port (default: 8080; 0 picks a free port)',
    '  --pack-root <dir>         opt in to serving player-owned pack files read-only',
    '                            under the exact /pack/ URL prefix (default: disabled)',
    '  --pack-provenance <file>  opt in to serving one local provenance .json file',
    '                            read-only at the exact /pack-provenance.json URL',
    '                            (default: disabled)',
    '  --help                    show this message',
  ].join('\n');
}

/**
 * Parses CLI arguments. Exported for `node:test` coverage of error handling.
 * @param {string[]} argv
 */
export function parseArgs(argv) {
  const options = {
    root: DEFAULT_ROOT,
    host: DEFAULT_HOST,
    port: DEFAULT_PORT,
    packRoot: null,
    packProvenance: null,
    help: false,
  };
  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index];
    const value = argv[index + 1];
    if (arg === '--help' || arg === '-h') {
      options.help = true;
      continue;
    }
    if (
      arg === '--root' ||
      arg === '--host' ||
      arg === '--port' ||
      arg === '--pack-root' ||
      arg === '--pack-provenance'
    ) {
      if (value === undefined || value.startsWith('--')) {
        throw new Error(`missing value for ${arg}`);
      }
      index += 1;
      if (arg === '--root') {
        options.root = resolve(value);
      } else if (arg === '--host') {
        options.host = value;
      } else if (arg === '--pack-root') {
        if (value.trim() === '') {
          throw new Error('invalid pack root: empty path');
        }
        options.packRoot = resolve(value);
      } else if (arg === '--pack-provenance') {
        if (value.trim() === '') {
          throw new Error('invalid pack provenance: empty path');
        }
        options.packProvenance = resolve(value);
      } else {
        const port = Number(value);
        if (!Number.isInteger(port) || port < 0 || port > 65535 || String(port) !== value) {
          throw new Error(`invalid port: ${value}`);
        }
        options.port = port;
      }
      continue;
    }
    throw new Error(`unknown argument: ${arg}`);
  }
  return options;
}

/**
 * Resolves an existing directory to its real path (symlinks resolved).
 * @param {string} label
 * @param {string} dir
 * @returns {Promise<string>}
 */
async function resolveExistingDirectory(label, dir) {
  let real;
  try {
    real = await realpath(resolve(dir));
  } catch (error) {
    throw new Error(`${label} is not readable: ${dir} (${error instanceof Error ? error.message : String(error)})`);
  }
  let info;
  try {
    info = await stat(real);
  } catch (error) {
    throw new Error(`${label} is not readable: ${dir} (${error instanceof Error ? error.message : String(error)})`);
  }
  if (!info.isDirectory()) {
    throw new Error(`${label} is not a directory: ${dir}`);
  }
  return real;
}

async function main() {
  let options;
  try {
    options = parseArgs(process.argv.slice(2));
  } catch (error) {
    console.error(error instanceof Error ? error.message : String(error));
    console.error(usage());
    process.exitCode = 2;
    return;
  }
  if (options.help) {
    console.log(usage());
    return;
  }

  let rootDir;
  try {
    rootDir = await resolveExistingDirectory('web root', options.root);
  } catch (error) {
    console.error(error.message);
    console.error('Build the WASM shell first; see web-host/README.md.');
    process.exitCode = 1;
    return;
  }

  let packRootDir = null;
  if (options.packRoot !== null) {
    try {
      packRootDir = await resolveExistingDirectory('pack root', options.packRoot);
    } catch (error) {
      console.error(error.message);
      console.error('Pass --pack-root only with an existing directory of player-owned pack files.');
      process.exitCode = 1;
      return;
    }
  }

  let provenance = null;
  if (options.packProvenance !== null) {
    try {
      provenance = resolvePackProvenanceFile(options.packProvenance);
    } catch (error) {
      console.error(error instanceof Error ? error.message : String(error));
      console.error('Pass --pack-provenance only with an existing regular .json provenance file.');
      process.exitCode = 1;
      return;
    }
  }

  let server;
  try {
    server = createStaticServer({
      root: rootDir,
      packRoot: packRootDir,
      packProvenance: provenance === null ? null : provenance.selectedPath,
    });
  } catch (error) {
    console.error(error instanceof Error ? error.message : String(error));
    process.exitCode = 1;
    return;
  }
  server.on('error', (error) => {
    console.error(`web host error: ${error.message}`);
    process.exitCode = 1;
  });
  server.listen(options.port, options.host, () => {
    const address = server.address();
    const port = typeof address === 'object' && address !== null ? address.port : options.port;
    console.log(`D2Rust Gate 1 web host: serving ${rootDir} at http://${options.host}:${port}/`);
    if (packRootDir !== null) {
      console.log(`Pack files: ${packRootDir} read-only at /pack/`);
    } else {
      console.log('Pack files: disabled (pass --pack-root <dir> to opt in)');
    }
    if (provenance !== null) {
      console.log(`Pack provenance: ${provenance.realTarget} read-only at /pack-provenance.json`);
    } else {
      console.log('Pack provenance: disabled (pass --pack-provenance <file> to opt in)');
    }
  });
}

const invokedDirectly =
  process.argv[1] !== undefined &&
  import.meta.url === pathToFileURL(resolve(process.argv[1])).href;

if (invokedDirectly) {
  await main();
}
