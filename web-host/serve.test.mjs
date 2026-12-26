// Tests for the dependency-free Gate 0 web host.
// Run with: node --test web-host/serve.test.mjs

import assert from 'node:assert/strict';
import { mkdir, mkdtemp, rm, symlink, writeFile } from 'node:fs/promises';
import { request as httpRequest } from 'node:http';
import { tmpdir } from 'node:os';
import { isAbsolute, join, relative, resolve, sep } from 'node:path';
import { after, before, describe, test } from 'node:test';

import {
  DEFAULT_MIME_TYPE,
  DEFAULT_ROOT,
  REPO_ROOT,
  createStaticServer,
  mimeTypeFor,
  resolveRequestPath,
} from './serve.mjs';

const WASM_BYTES = Buffer.from([0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00]);
const SECRET_TEXT = 'TOP SECRET (must never be served)';

describe('mimeTypeFor', () => {
  test('serves wasm and javascript with the browser-required MIME types', () => {
    assert.equal(mimeTypeFor('/artifacts/web/d2s_web_bg.wasm'), 'application/wasm');
    assert.equal(mimeTypeFor('/artifacts/web/d2s_web.js'), 'text/javascript; charset=utf-8');
    assert.equal(mimeTypeFor('/artifacts/web/extra.mjs'), 'text/javascript; charset=utf-8');
    assert.equal(mimeTypeFor('/artifacts/web/index.html'), 'text/html; charset=utf-8');
    assert.equal(mimeTypeFor('/artifacts/web/style.CSS'), 'text/css; charset=utf-8');
    assert.equal(mimeTypeFor('/artifacts/web/data.json'), 'application/json; charset=utf-8');
  });

  test('falls back to octet-stream for unknown extensions and extensionless files', () => {
    assert.equal(mimeTypeFor('/artifacts/web/d2s_web.wasm.bin'), 'application/octet-stream');
    assert.equal(mimeTypeFor('/artifacts/web/README'), DEFAULT_MIME_TYPE);
    assert.equal(mimeTypeFor('/artifacts/web/noext'), 'application/octet-stream');
  });
});

describe('resolveRequestPath (lexical path safety)', () => {
  const root = resolve('srv', 'd2rust', 'artifacts', 'web');

  function expectAllowed(target, relativePath) {
    const resolved = resolveRequestPath(root, target);
    assert.equal(resolved.status, 200, `${target} should be allowed (${resolved.reason ?? ''})`);
    assert.equal(resolved.relativePath, relativePath, target);
    const insideRoot = relative(root, resolved.filePath);
    assert.ok(
      insideRoot === '' ||
        (insideRoot !== '..' && !insideRoot.startsWith(`..${sep}`) && !isAbsolute(insideRoot)),
      `${target} resolved outside the web root: ${resolved.filePath}`,
    );
  }

  function expectRejected(target, status) {
    const resolved = resolveRequestPath(root, target);
    assert.equal(resolved.status, status, `${target} should be rejected with ${status}`);
    assert.equal(typeof resolved.reason, 'string');
    assert.equal(resolved.filePath, undefined);
  }

  test('maps origin-form paths under the web root', () => {
    expectAllowed('/', 'index.html');
    expectAllowed('/index.html', 'index.html');
    expectAllowed('/d2s_web.js', 'd2s_web.js');
    expectAllowed('/d2s_web_bg.wasm', 'd2s_web_bg.wasm');
    expectAllowed('/d2s_web_bg.wasm?v=2', 'd2s_web_bg.wasm');
    expectAllowed('/d2s_web.js#frag', 'd2s_web.js');
    expectAllowed('/a/./b', 'a/b');
    expectAllowed('/a//b/', 'a/b');
    expectAllowed('/sub/', 'sub');
  });

  test('rejects traversal in plain, encoded and backslash forms with 403', () => {
    for (const target of [
      '/../secret.txt',
      '/../../etc/passwd',
      '/%2e%2e/secret.txt',
      '/%2E%2E/secret.txt',
      '/%2e%2e%2fsecret.txt',
      '/a/../../secret.txt',
      '/a/%2e%2e/%2e%2e/secret.txt',
      '/a/..%5c..%5csecret.txt',
      '/a\\..\\secret.txt',
      '/..\\secret.txt',
      '/..%5csecret.txt',
      '/%2e%2e%5csecret.txt',
    ]) {
      expectRejected(target, 403);
    }
  });

  test('rejects drive and scheme separators with 403', () => {
    expectRejected('/C:/Windows/win.ini', 403);
    expectRejected('/foo:bar', 403);
    expectRejected('/%63%3a/secret.txt', 403);
  });

  test('rejects null bytes and malformed percent-encoding with 400', () => {
    expectRejected('/%00', 400);
    expectRejected('/a%00b.js', 400);
    expectRejected('/%zz', 400);
    expectRejected('/%2', 400);
    expectRejected('', 400);
  });

  test('rejects non origin-form request targets with 400', () => {
    expectRejected('http://example.com/index.html', 400);
    expectRejected('relative/path', 400);
    expectRejected('*', 400);
    assert.equal(resolveRequestPath(root, undefined).status, 400);
  });
});

describe('createStaticServer (HTTP behavior)', () => {
  let workspace;
  let root;
  let server;
  let port;
  let symlinkCreated = false;

  function rawRequest(path, method = 'GET') {
    return new Promise((resolvePromise, rejectPromise) => {
      const request = httpRequest(
        {
          host: '127.0.0.1',
          port,
          method,
          path,
          headers: { Host: '127.0.0.1' },
        },
        (response) => {
          const chunks = [];
          response.on('data', (chunk) => chunks.push(chunk));
          response.on('end', () => {
            resolvePromise({
              status: response.statusCode,
              headers: response.headers,
              body: Buffer.concat(chunks),
            });
          });
        },
      );
      request.on('error', rejectPromise);
      request.end();
    });
  }

  before(async () => {
    workspace = await mkdtemp(join(tmpdir(), 'd2rust-web-host-test-'));
    root = join(workspace, 'artifacts', 'web');
    await mkdir(join(root, 'sub'), { recursive: true });
    await writeFile(
      join(root, 'index.html'),
      '<!DOCTYPE html><canvas id="bevy"></canvas><script type="module">import init from "./d2s_web.js";</script>',
    );
    await writeFile(join(root, 'd2s_web.js'), 'export default async function init() {}\n');
    await writeFile(join(root, 'd2s_web_bg.wasm'), WASM_BYTES);
    await writeFile(join(root, 'sub', 'index.html'), '<!DOCTYPE html><title>sub</title>');
    await writeFile(join(workspace, 'secret.txt'), SECRET_TEXT);
    try {
      await symlink(join(workspace, 'secret.txt'), join(root, 'escape.txt'));
      symlinkCreated = true;
    } catch (error) {
      if (error.code !== 'EPERM' && error.code !== 'EACCES') throw error;
    }

    server = createStaticServer({ root });
    await new Promise((resolvePromise) => server.listen(0, '127.0.0.1', resolvePromise));
    port = server.address().port;
  });

  after(async () => {
    if (server) await new Promise((resolvePromise) => server.close(resolvePromise));
    if (workspace) await rm(workspace, { recursive: true, force: true });
  });

  test('serves the index page with text/html and defensive headers', async () => {
    const response = await rawRequest('/');
    assert.equal(response.status, 200);
    assert.equal(response.headers['content-type'], 'text/html; charset=utf-8');
    assert.equal(response.headers['cache-control'], 'no-store');
    assert.equal(response.headers['x-content-type-options'], 'nosniff');
    const body = response.body.toString('utf8');
    assert.ok(body.includes('<canvas id="bevy"'));
    assert.ok(body.includes('./d2s_web.js'));
  });

  test('serves bindgen javascript as text/javascript', async () => {
    const response = await rawRequest('/d2s_web.js');
    assert.equal(response.status, 200);
    assert.equal(response.headers['content-type'], 'text/javascript; charset=utf-8');
    assert.match(response.body.toString('utf8'), /export default async function init/);
  });

  test('serves wasm as application/wasm with exact bytes', async () => {
    const response = await rawRequest('/d2s_web_bg.wasm');
    assert.equal(response.status, 200);
    assert.equal(response.headers['content-type'], 'application/wasm');
    assert.equal(response.headers['content-length'], String(WASM_BYTES.length));
    assert.deepEqual(response.body, WASM_BYTES);
  });

  test('HEAD returns the same headers as GET with an empty body', async () => {
    const get = await rawRequest('/d2s_web_bg.wasm');
    const head = await rawRequest('/d2s_web_bg.wasm', 'HEAD');
    assert.equal(head.status, 200);
    assert.equal(head.headers['content-type'], get.headers['content-type']);
    assert.equal(head.headers['content-length'], get.headers['content-length']);
    assert.equal(head.headers['cache-control'], get.headers['cache-control']);
    assert.equal(head.body.length, 0);

    const headIndex = await rawRequest('/', 'HEAD');
    assert.equal(headIndex.status, 200);
    assert.equal(headIndex.headers['content-type'], 'text/html; charset=utf-8');
    assert.equal(headIndex.body.length, 0);
  });

  test('serves directory index.html for /sub and /sub/', async () => {
    for (const target of ['/sub', '/sub/']) {
      const response = await rawRequest(target);
      assert.equal(response.status, 200, target);
      assert.equal(response.headers['content-type'], 'text/html; charset=utf-8');
      assert.ok(response.body.toString('utf8').includes('<title>sub</title>'));
    }
  });

  test('returns 404 for missing files', async () => {
    for (const target of ['/missing.js', '/etc/passwd', '/sub/missing.wasm']) {
      const response = await rawRequest(target);
      assert.equal(response.status, 404, target);
      assert.equal(response.headers['content-type'], 'text/plain; charset=utf-8');
      assert.ok(response.body.toString('utf8').startsWith('404 Not Found'));
    }
  });

  test('rejects path traversal attempts with 403 and leaks nothing', async () => {
    for (const target of [
      '/../secret.txt',
      '/../../secret.txt',
      '/%2e%2e/secret.txt',
      '/%2e%2e%2fsecret.txt',
      '/sub/../../secret.txt',
      '/..%5csecret.txt',
      '/sub/..%5c..%5csecret.txt',
    ]) {
      const response = await rawRequest(target);
      assert.equal(response.status, 403, `${target} -> ${response.status}`);
      assert.ok(!response.body.toString('utf8').includes('TOP SECRET'), target);
      assert.ok(!response.body.toString('utf8').includes('root:'), target);
    }
  });

  test('rejects null bytes and malformed encodings with 400', async () => {
    for (const target of ['/%00', '/a%00b.js', '/%zz']) {
      const response = await rawRequest(target);
      assert.equal(response.status, 400, `${target} -> ${response.status}`);
    }
  });

  test('rejects non-GET/HEAD methods with 405 and Allow header', async () => {
    for (const method of ['POST', 'PUT', 'DELETE', 'OPTIONS']) {
      const response = await rawRequest('/', method);
      assert.equal(response.status, 405, method);
      assert.equal(response.headers.allow, 'GET, HEAD');
      assert.equal(response.headers['cache-control'], 'no-store');
    }
  });

  test('rejects symlinks that escape the web root with 403', async (t) => {
    if (!symlinkCreated) {
      t.skip('symlink creation is not permitted on this platform');
      return;
    }
    const response = await rawRequest('/escape.txt');
    assert.equal(response.status, 403);
    assert.ok(!response.body.toString('utf8').includes('TOP SECRET'));
  });
});

describe('repository wiring', () => {
  test('defaults to the ignored artifacts/web directory inside the repository', () => {
    assert.equal(DEFAULT_ROOT, join(REPO_ROOT, 'artifacts', 'web'));
    const inside = relative(REPO_ROOT, DEFAULT_ROOT);
    assert.ok(inside !== '..' && !inside.startsWith(`..${sep}`) && !isAbsolute(inside));
  });
});
