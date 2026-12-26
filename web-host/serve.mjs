#!/usr/bin/env node
// Dependency-free static file host for the generated, gitignored D2Rust web
// artifacts. It only ever serves files under its web root (`artifacts/web` by
// default) and refuses path traversal, malformed encodings and symlink escapes.
//
// Usage: node web-host/serve.mjs [--root <dir>] [--host 127.0.0.1] [--port 8080]
//
// The helpers are exported so `node --test web-host/serve.test.mjs` can exercise
// path safety and MIME handling without starting a browser.

import { createReadStream } from 'node:fs';
import { realpath, stat } from 'node:fs/promises';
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
 * @param {{root?: string}} [options]
 */
export function createStaticServer({ root = DEFAULT_ROOT } = {}) {
  const rootDir = resolve(root);

  return createHttpServer(async (request, response) => {
    const method = request.method ?? 'GET';
    try {
      if (method !== 'GET' && method !== 'HEAD') {
        writeText(response, method, 405, `${method} is not supported`, { Allow: 'GET, HEAD' });
        return;
      }

      const resolved = await resolveRequestFile(rootDir, request.url ?? '');
      if (resolved.status !== 200) {
        writeText(response, method, resolved.status, resolved.reason);
        return;
      }

      response.writeHead(
        200,
        baseHeaders({
          'Content-Type': mimeTypeFor(resolved.filePath),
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
          writeText(response, method, 500, error.message);
        } else {
          response.destroy(error);
        }
      });
      stream.pipe(response);
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      if (!response.headersSent) {
        writeText(response, method, 500, message);
      } else {
        response.destroy();
      }
    }
  });
}

function usage() {
  return [
    'Usage: node web-host/serve.mjs [--root <dir>] [--host <addr>] [--port <n>]',
    '',
    '  --root <dir>   directory to serve (default: artifacts/web in this repo)',
    '  --host <addr>  listen address (default: 127.0.0.1)',
    '  --port <n>     listen port (default: 8080; 0 picks a free port)',
    '  --help         show this message',
  ].join('\n');
}

function parseArgs(argv) {
  const options = { root: DEFAULT_ROOT, host: DEFAULT_HOST, port: DEFAULT_PORT, help: false };
  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index];
    const value = argv[index + 1];
    if (arg === '--help' || arg === '-h') {
      options.help = true;
      continue;
    }
    if (arg === '--root' || arg === '--host' || arg === '--port') {
      if (value === undefined || value.startsWith('--')) {
        throw new Error(`missing value for ${arg}`);
      }
      index += 1;
      if (arg === '--root') {
        options.root = resolve(value);
      } else if (arg === '--host') {
        options.host = value;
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

  try {
    const info = await stat(options.root);
    if (!info.isDirectory()) throw new Error('not a directory');
  } catch (error) {
    console.error(`web root is not readable: ${options.root} (${error.message})`);
    console.error('Build the WASM shell first; see web-host/README.md.');
    process.exitCode = 1;
    return;
  }

  const server = createStaticServer({ root: options.root });
  server.on('error', (error) => {
    console.error(`web host error: ${error.message}`);
    process.exitCode = 1;
  });
  server.listen(options.port, options.host, () => {
    const address = server.address();
    const port = typeof address === 'object' && address !== null ? address.port : options.port;
    console.log(`D2Rust Gate 0 web host: serving ${options.root} at http://${options.host}:${port}/`);
  });
}

const invokedDirectly =
  process.argv[1] !== undefined &&
  import.meta.url === pathToFileURL(resolve(process.argv[1])).href;

if (invokedDirectly) {
  await main();
}
