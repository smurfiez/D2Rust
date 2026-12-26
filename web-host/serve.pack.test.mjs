// Tests for the explicit `--pack-root` opt-in, `/pack/` URI mapping, lexical
// validation and CLI error handling of the dependency-free Gate 1 web host.
// Run with: node --test web-host/serve.pack.test.mjs

import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { mkdir, mkdtemp, readFile, realpath, rm, symlink, writeFile } from 'node:fs/promises';
import { request as httpRequest } from 'node:http';
import { tmpdir } from 'node:os';
import { isAbsolute, join, relative, resolve, sep } from 'node:path';
import { after, before, describe, test } from 'node:test';
import { fileURLToPath } from 'node:url';

import {
  DEFAULT_ROOT,
  PACK_MIME_TYPES,
  PACK_PREFIX,
  createStaticServer,
  parseArgs,
  resolvePackFile,
  resolvePackRequestPath,
} from './serve.mjs';

const SERVED_BY = resolve(fileURLToPath(new URL('./serve.mjs', import.meta.url)));
const WASM_BYTES = Buffer.from([0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00]);
const PACK_SECRET_TEXT = 'TOP SECRET PACK (must never be served)';
const ARTIFACT_SECRET_TEXT = 'TOP SECRET ARTIFACT (must never be served)';
const PACK_JSON = '{"schemaVersion":1,"entries":[]}\n';
const PACK_CONFIG_JSON = '{"nested":true}\n';
const IN_ROOT_SECRET_JS = 'TOP SECRET PACK JS (must never be served)';
const IN_ROOT_SECRET_TXT = 'TOP SECRET PACK TXT (must never be served)';

async function trySymlink(target, linkPath) {
  try {
    await symlink(target, linkPath);
    return true;
  } catch (error) {
    if (error.code === 'EPERM' || error.code === 'EACCES') return false;
    throw error;
  }
}

function requestOn(port, path, method = 'GET') {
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

function runCli(args, cwd) {
  return new Promise((resolvePromise, rejectPromise) => {
    const child = spawn(process.execPath, [SERVED_BY, ...args], {
      cwd,
      stdio: ['ignore', 'pipe', 'pipe'],
    });
    let stdout = '';
    let stderr = '';
    child.stdout.on('data', (chunk) => {
      stdout += chunk;
    });
    child.stderr.on('data', (chunk) => {
      stderr += chunk;
    });
    const timer = setTimeout(() => {
      child.kill('SIGKILL');
      rejectPromise(new Error(`CLI timed out: ${args.join(' ')}`));
    }, 8000);
    child.on('error', (error) => {
      clearTimeout(timer);
      rejectPromise(error);
    });
    child.on('close', (code, signal) => {
      clearTimeout(timer);
      resolvePromise({ code, signal, stdout, stderr });
    });
  });
}

async function startCli(args, cwd) {
  const child = spawn(process.execPath, [SERVED_BY, ...args], {
    cwd,
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  let stdout = '';
  let stderr = '';
  const port = await new Promise((resolvePromise, rejectPromise) => {
    const timer = setTimeout(() => {
      child.kill('SIGKILL');
      rejectPromise(new Error(`CLI startup timed out: ${stderr}`));
    }, 8000);
    child.stdout.on('data', (chunk) => {
      stdout += chunk;
      const match = stdout.match(/http:\/\/127\.0\.0\.1:(\d+)\//);
      if (match && stdout.includes('Pack files:')) {
        clearTimeout(timer);
        resolvePromise(Number(match[1]));
      }
    });
    child.stderr.on('data', (chunk) => {
      stderr += chunk;
    });
    child.on('error', (error) => {
      clearTimeout(timer);
      rejectPromise(error);
    });
    child.on('close', (code) => {
      clearTimeout(timer);
      rejectPromise(new Error(`CLI exited before listening (code ${code}): ${stderr}`));
    });
  });
  const stop = () =>
    new Promise((resolvePromise) => {
      if (child.exitCode !== null || child.signalCode !== null) {
        resolvePromise();
        return;
      }
      const timer = setTimeout(() => child.kill('SIGKILL'), 2000);
      child.once('close', () => {
        clearTimeout(timer);
        resolvePromise();
      });
      child.kill('SIGTERM');
    });
  return { child, port, stop, stdout: () => stdout, stderr: () => stderr };
}

describe('resolvePackRequestPath (lexical /pack/ path validation)', () => {
  const packRoot = resolve('packs', 'player-owned');

  function expectAllowed(target, relativePath) {
    const resolved = resolvePackRequestPath(packRoot, target);
    assert.equal(resolved.status, 200, `${target} should be allowed (${resolved.reason ?? ''})`);
    assert.equal(resolved.relativePath, relativePath, target);
    assert.ok(resolved.mimeType.length > 0, target);
    const inside = relative(packRoot, resolved.filePath);
    assert.ok(
      inside !== '' && inside !== '..' && !inside.startsWith(`..${sep}`) && !isAbsolute(inside),
      `${target} resolved outside the pack root: ${resolved.filePath}`,
    );
  }

  function expectRejected(target, status) {
    const resolved = resolvePackRequestPath(packRoot, target);
    assert.equal(resolved.status, status, `${target} should be rejected with ${status}`);
    assert.equal(typeof resolved.reason, 'string');
    assert.equal(resolved.filePath, undefined);
  }

  test('maps exact /pack/ relative asset paths with allowlisted extensions', () => {
    expectAllowed('/pack/data.json', 'data.json');
    expectAllowed('/pack/data.json?v=2', 'data.json');
    expectAllowed('/pack/data.json#frag', 'data.json');
    expectAllowed('/pack/sprites/hero.png', 'sprites/hero.png');
    expectAllowed('/pack/audio/hit.ogg', 'audio/hit.ogg');
    expectAllowed('/pack/raw/layout.bin', 'raw/layout.bin');
    expectAllowed('/pack/UPPER.PNG', 'UPPER.PNG');
  });

  test('rejects unknown and active extensions with 403', () => {
    for (const target of [
      '/pack/page.html',
      '/pack/app.js',
      '/pack/module.mjs',
      '/pack/image.svg',
      '/pack/vector.wasm',
      '/pack/program.exe',
      '/pack/script.php',
      '/pack/noext',
      '/pack/.json',
    ]) {
      expectRejected(target, 403);
    }
    assert.equal(PACK_MIME_TYPES.has('.html'), false);
    assert.equal(PACK_MIME_TYPES.has('.js'), false);
  });

  test('rejects traversal in plain, encoded and backslash forms with 403', () => {
    for (const target of [
      '/pack/../secret.json',
      '/pack/../../etc/passwd.json',
      '/pack/%2e%2e/secret.json',
      '/pack/%2E%2E/secret.json',
      '/pack/%2e%2e%2fsecret.json',
      '/pack/sub/../../secret.json',
      '/pack/sub/..%5c..%5csecret.json',
      '/pack/..%5csecret.json',
      '/pack/sub\\file.json',
    ]) {
      expectRejected(target, 403);
    }
  });

  test('rejects absolute, drive and scheme forms with 403', () => {
    for (const target of [
      '/pack//etc/passwd.json',
      '/pack/%2Fetc%2Fpasswd.json',
      '/pack/%2fetc%2fpasswd.json',
      '/pack/\\etc\\passwd.json',
      '/pack/C:/Windows/win.json',
      '/pack/c%3a/secret.json',
      '/pack/http://example.com/file.json',
      '/pack/https:/example.com/file.json',
      '/pack/file:///etc/passwd.json',
      '/pack/foo:bar.json',
      '/pack/a//b.json',
      '/pack/./data.json',
      '/pack/a/./b.json',
    ]) {
      expectRejected(target, 403);
    }
  });

  test('rejects empty pack path, non-pack paths, malformed encoding and non-origin targets', () => {
    expectRejected('/pack/', 404);
    expectRejected('/pack', 404);
    expectRejected('/packs/data.json', 404);
    expectRejected('/packx/data.json', 404);
    expectRejected('/pack%2Fdata.json', 404);
    expectRejected('/pack/%00.json', 400);
    expectRejected('/pack/%zz.json', 400);
    expectRejected('http://example.com/pack/data.json', 400);
    expectRejected('', 400);
  });
});

describe('createStaticServer /pack/ opt-in (HTTP behavior)', () => {
  let workspace;
  let root;
  let packRoot;
  let artifactEscapeCreated = false;
  let packEscapeCreated = false;
  let packInternalLinkCreated = false;
  let maliciousAliasLinksCreated = false;
  let escapeChainCreated = false;
  let chainLinksCreated = false;
  let mimeAliasLinksCreated = false;
  let dirAliasLinksCreated = false;
  let defaultPort;
  let packPort;
  let missingPackPort;
  let defaultServer;
  let packServer;
  let missingPackServer;

  before(async () => {
    workspace = await mkdtemp(join(tmpdir(), 'd2rust-web-host-pack-test-'));
    root = join(workspace, 'artifacts', 'web');
    packRoot = join(workspace, 'player-pack');
    const outside = join(workspace, 'outside');
    await mkdir(join(root, 'sub'), { recursive: true });
    await mkdir(join(packRoot, 'nested', 'sub'), { recursive: true });
    await mkdir(outside, { recursive: true });

    await writeFile(
      join(root, 'index.html'),
      '<!DOCTYPE html><canvas id="bevy"></canvas><script type="module">import init from "./d2s_web.js";</script>',
    );
    await writeFile(join(root, 'd2s_web.js'), 'export default async function init() {}\n');
    await writeFile(join(root, 'd2s_web_bg.wasm'), WASM_BYTES);

    await writeFile(join(packRoot, 'data.json'), PACK_JSON);
    await writeFile(join(packRoot, 'nested', 'sub', 'config.json'), PACK_CONFIG_JSON);
    await writeFile(join(packRoot, 'sprite.png'), Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a]));
    await writeFile(join(packRoot, 'raw.bin'), Buffer.from([0x00, 0x01, 0x02, 0xff]));
    await writeFile(join(packRoot, 'page.html'), '<!DOCTYPE html><script>alert(1)</script>');
    await writeFile(join(packRoot, 'script.js'), 'console.log("must not be served");\n');
    await writeFile(join(packRoot, 'vector.svg'), '<svg xmlns="http://www.w3.org/2000/svg"></svg>');
    await writeFile(join(packRoot, 'program.exe'), Buffer.from('MZ'));
    await writeFile(join(packRoot, 'noext'), 'no extension');
    // In-root files with prohibited extensions that malicious aliases try to mask.
    await writeFile(join(packRoot, 'secret.js'), IN_ROOT_SECRET_JS);
    await writeFile(join(packRoot, 'secret.txt'), IN_ROOT_SECRET_TXT);
    await mkdir(join(packRoot, 'dir-as.png'), { recursive: true });
    await writeFile(join(packRoot, 'dir-as.png', 'inside.txt'), IN_ROOT_SECRET_TXT);
    await writeFile(join(outside, 'pack-secret.json'), PACK_SECRET_TEXT);
    await writeFile(join(outside, 'artifact-secret.txt'), ARTIFACT_SECRET_TEXT);

    try {
      await symlink(join(outside, 'artifact-secret.txt'), join(root, 'escape.txt'));
      artifactEscapeCreated = true;
    } catch (error) {
      if (error.code !== 'EPERM' && error.code !== 'EACCES') throw error;
    }
    try {
      await symlink(join(outside, 'pack-secret.json'), join(packRoot, 'evil.json'));
      packEscapeCreated = true;
    } catch (error) {
      if (error.code !== 'EPERM' && error.code !== 'EACCES') throw error;
    }
    try {
      await symlink(join(packRoot, 'data.json'), join(packRoot, 'alias.json'));
      packInternalLinkCreated = true;
    } catch (error) {
      if (error.code !== 'EPERM' && error.code !== 'EACCES') throw error;
    }

    // Prohibited real targets aliased behind allowlisted URL extensions.
    const jsAlias = await trySymlink(join(packRoot, 'secret.js'), join(packRoot, 'js-alias.json'));
    const txtAlias = await trySymlink(
      join(packRoot, 'secret.txt'),
      join(packRoot, 'txt-alias.png'),
    );
    const jsAliasPng = await trySymlink(join(packRoot, 'secret.js'), join(packRoot, 'js-alias.png'));
    const txtAliasJson = await trySymlink(
      join(packRoot, 'secret.txt'),
      join(packRoot, 'txt-alias.json'),
    );
    maliciousAliasLinksCreated = jsAlias && txtAlias && jsAliasPng && txtAliasJson;

    // Chained symlinks: intermediate extension must not matter, only final target.
    const badHop = await trySymlink(join(packRoot, 'secret.js'), join(packRoot, 'bad-hop.png'));
    const badChain =
      badHop && (await trySymlink(join(packRoot, 'bad-hop.png'), join(packRoot, 'bad-chain.json')));
    const goodHop =
      packInternalLinkCreated &&
      (await trySymlink(join(packRoot, 'alias.json'), join(packRoot, 'good-hop.png')));
    const goodChain =
      goodHop && (await trySymlink(join(packRoot, 'good-hop.png'), join(packRoot, 'good-chain.bin')));
    chainLinksCreated = badChain && goodChain;

    const escapeHop =
      packEscapeCreated &&
      (await trySymlink(join(packRoot, 'evil.json'), join(packRoot, 'escape-hop.png')));
    escapeChainCreated =
      escapeHop &&
      (await trySymlink(join(packRoot, 'escape-hop.png'), join(packRoot, 'escape-chain.json')));

    // Response MIME type must come from the validated real target extension.
    const dataBinAlias = await trySymlink(
      join(packRoot, 'data.json'),
      join(packRoot, 'data-alias.bin'),
    );
    const dataPngAlias = await trySymlink(
      join(packRoot, 'data.json'),
      join(packRoot, 'data-alias.png'),
    );
    const binPngAlias = await trySymlink(
      join(packRoot, 'raw.bin'),
      join(packRoot, 'bin-alias.png'),
    );
    mimeAliasLinksCreated = dataBinAlias && dataPngAlias && binPngAlias;

    const dirAlias = await trySymlink(
      join(packRoot, 'dir-as.png'),
      join(packRoot, 'dir-alias.json'),
    );
    dirAliasLinksCreated = dirAlias;

    defaultServer = createStaticServer({ root });
    await new Promise((resolvePromise) => defaultServer.listen(0, '127.0.0.1', resolvePromise));
    defaultPort = defaultServer.address().port;

    packServer = createStaticServer({ root, packRoot });
    await new Promise((resolvePromise) => packServer.listen(0, '127.0.0.1', resolvePromise));
    packPort = packServer.address().port;

    missingPackServer = createStaticServer({ root, packRoot: join(workspace, 'missing-pack') });
    await new Promise((resolvePromise) => missingPackServer.listen(0, '127.0.0.1', resolvePromise));
    missingPackPort = missingPackServer.address().port;
  });

  after(async () => {
    for (const server of [defaultServer, packServer, missingPackServer]) {
      if (server) await new Promise((resolvePromise) => server.close(resolvePromise));
    }
    if (workspace) await rm(workspace, { recursive: true, force: true });
  });

  test('/pack/ is disabled by default and returns 404 even when files exist', async () => {
    for (const target of ['/pack/data.json', '/pack/nested/sub/config.json', '/pack/sprite.png', '/pack/']) {
      for (const method of ['GET', 'HEAD']) {
        const response = await requestOn(defaultPort, target, method);
        assert.equal(response.status, 404, `${method} ${target}`);
        if (method === 'GET') {
          assert.ok(!response.body.toString('utf8').includes('schemaVersion'));
          assert.ok(response.body.toString('utf8').startsWith('404 Not Found'));
        } else {
          assert.equal(response.body.length, 0, `${method} ${target}`);
        }
      }
    }
    const artifact = await requestOn(defaultPort, '/');
    assert.equal(artifact.status, 200);
    assert.equal(artifact.headers['content-type'], 'text/html; charset=utf-8');
  });

  test('serves allowlisted pack assets with defensive headers when opted in', async () => {
    const json = await requestOn(packPort, '/pack/data.json');
    assert.equal(json.status, 200);
    assert.equal(json.headers['content-type'], 'application/json; charset=utf-8');
    assert.equal(json.headers['cache-control'], 'no-store');
    assert.equal(json.headers['x-content-type-options'], 'nosniff');
    assert.equal(json.headers['content-length'], String(Buffer.byteLength(PACK_JSON)));
    assert.equal(json.body.toString('utf8'), PACK_JSON);

    const nested = await requestOn(packPort, '/pack/nested/sub/config.json?v=3');
    assert.equal(nested.status, 200);
    assert.equal(nested.headers['content-type'], 'application/json; charset=utf-8');
    assert.equal(nested.body.toString('utf8'), PACK_CONFIG_JSON);

    const png = await requestOn(packPort, '/pack/sprite.png');
    assert.equal(png.status, 200);
    assert.equal(png.headers['content-type'], 'image/png');
    assert.deepEqual(png.body, Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a]));

    const bin = await requestOn(packPort, '/pack/raw.bin');
    assert.equal(bin.status, 200);
    assert.equal(bin.headers['content-type'], 'application/octet-stream');
    assert.deepEqual(bin.body, Buffer.from([0x00, 0x01, 0x02, 0xff]));

    const head = await requestOn(packPort, '/pack/data.json', 'HEAD');
    assert.equal(head.status, 200);
    assert.equal(head.headers['content-type'], json.headers['content-type']);
    assert.equal(head.headers['content-length'], json.headers['content-length']);
    assert.equal(head.body.length, 0);
  });

  test('denies unknown and active extensions even when the file exists', async () => {
    for (const target of [
      '/pack/page.html',
      '/pack/script.js',
      '/pack/vector.svg',
      '/pack/program.exe',
      '/pack/noext',
      '/pack/.json',
    ]) {
      const response = await requestOn(packPort, target);
      assert.equal(response.status, 403, `${target} -> ${response.status}`);
      const body = response.body.toString('utf8');
      assert.ok(!body.includes('alert(1)'), target);
      assert.ok(!body.includes('must not be served'), target);
      assert.ok(!body.includes('MZ'), target);
    }
  });

  test('denies traversal, absolute, drive and scheme forms without leaking bytes', async () => {
    for (const target of [
      '/pack/../outside/pack-secret.json',
      '/pack/../../outside/pack-secret.json',
      '/pack/%2e%2e/outside/pack-secret.json',
      '/pack/%2e%2e%2foutside%2fpack-secret.json',
      '/pack/nested/../../outside/pack-secret.json',
      '/pack/..%5coutside%5Cpack-secret.json',
      '/pack//etc/passwd.json',
      '/pack/%2Fetc%2Fpasswd.json',
      '/pack/C:/Windows/win.ini.json',
      '/pack/http://example.com/pack-secret.json',
      '/pack/file:///outside/pack-secret.json',
      '/pack/foo:bar.json',
      '/pack/./data.json',
      '/pack//data.json',
    ]) {
      const response = await requestOn(packPort, target);
      assert.equal(response.status, 403, `${target} -> ${response.status}`);
      const body = response.body.toString('utf8');
      assert.ok(!body.includes('TOP SECRET'), target);
    }
    for (const target of ['/pack/%00.json', '/pack/%zz.json']) {
      const response = await requestOn(packPort, target);
      assert.equal(response.status, 400, `${target} -> ${response.status}`);
    }
    const absoluteForm = await requestOn(packPort, 'http://example.com/pack/data.json');
    assert.equal(absoluteForm.status, 400);
  });

  test('matches only the exact /pack/ prefix and has no directory index fallback', async () => {
    for (const target of [
      '/pack/',
      '/pack',
      '/packs/data.json',
      '/packx/data.json',
      '/other/data.json',
      '/data.json',
    ]) {
      const response = await requestOn(packPort, target);
      assert.equal(response.status, 404, `${target} -> ${response.status}`);
    }
    for (const target of ['/pack/nested', '/pack/nested/', '/pack/nested/sub']) {
      const response = await requestOn(packPort, target);
      assert.ok([403, 404].includes(response.status), `${target} -> ${response.status}`);
      const body = response.body.toString('utf8');
      assert.ok(!body.includes('config.json'), target);
      assert.ok(!body.includes('<html'), target);
    }
  });

  test('rejects symlinks that escape the pack root with 403', async (t) => {
    if (!packEscapeCreated) {
      t.skip('symlink creation is not permitted on this platform');
      return;
    }
    const response = await requestOn(packPort, '/pack/evil.json');
    assert.equal(response.status, 403);
    assert.ok(!response.body.toString('utf8').includes('TOP SECRET'));
  });

  test('allowlists internal pack symlinks whose real target stays contained', async (t) => {
    if (!packInternalLinkCreated) {
      t.skip('symlink creation is not permitted on this platform');
      return;
    }
    const response = await requestOn(packPort, '/pack/alias.json');
    assert.equal(response.status, 200);
    assert.equal(response.headers['content-type'], 'application/json; charset=utf-8');
    assert.equal(response.body.toString('utf8'), PACK_JSON);
  });

  test('denies in-root symlink aliases whose real target type is prohibited', async (t) => {
    // Direct prohibited files are always 403, even inside the opted-in pack root.
    for (const target of ['/pack/secret.js', '/pack/secret.txt']) {
      const response = await requestOn(packPort, target);
      assert.equal(response.status, 403, `${target} -> ${response.status}`);
      const body = response.body.toString('utf8');
      assert.ok(!body.includes('TOP SECRET'), target);
      assert.ok(!body.includes('must never be served'), target);
    }

    if (!maliciousAliasLinksCreated) {
      t.skip('symlink creation is not permitted on this platform');
      return;
    }
    for (const target of [
      '/pack/js-alias.json',
      '/pack/txt-alias.png',
      '/pack/js-alias.png',
      '/pack/txt-alias.json',
    ]) {
      for (const method of ['GET', 'HEAD']) {
        const response = await requestOn(packPort, target, method);
        assert.equal(response.status, 403, `${method} ${target} -> ${response.status}`);
        if (method === 'GET') {
          assert.ok(response.body.toString('utf8').startsWith('403 Forbidden'));
          assert.ok(!response.body.toString('utf8').includes('TOP SECRET'), target);
          assert.ok(!response.body.toString('utf8').includes('secret.js'), target);
          assert.ok(!response.body.toString('utf8').includes('secret.txt'), target);
        } else {
          assert.equal(response.body.length, 0, `${method} ${target}`);
        }
      }
      const resolved = await resolvePackFile(packRoot, target);
      assert.equal(resolved.status, 403, target);
      assert.match(resolved.reason, /pack asset type is not allowed/);
    }
    // The valid JSON alias and direct valid pack assets are unaffected.
    const valid = await requestOn(packPort, '/pack/alias.json');
    assert.equal(valid.status, 200);
    assert.equal(valid.body.toString('utf8'), PACK_JSON);
  });

  test('resolves chained symlinks to the final target type and containment', async (t) => {
    if (!chainLinksCreated) {
      t.skip('symlink creation is not permitted on this platform');
      return;
    }
    const good = await requestOn(packPort, '/pack/good-chain.bin');
    assert.equal(good.status, 200);
    assert.equal(good.headers['content-type'], 'application/json; charset=utf-8');
    assert.equal(good.body.toString('utf8'), PACK_JSON);

    const bad = await requestOn(packPort, '/pack/bad-chain.json');
    assert.equal(bad.status, 403);
    assert.ok(!bad.body.toString('utf8').includes('TOP SECRET'));
    const badResolved = await resolvePackFile(packRoot, '/pack/bad-chain.json');
    assert.equal(badResolved.status, 403);
    assert.match(badResolved.reason, /pack asset type is not allowed/);

    if (escapeChainCreated) {
      const escape = await requestOn(packPort, '/pack/escape-chain.json');
      assert.equal(escape.status, 403);
      assert.ok(!escape.body.toString('utf8').includes('TOP SECRET'));
      const escapeResolved = await resolvePackFile(packRoot, '/pack/escape-chain.json');
      assert.equal(escapeResolved.status, 403);
      assert.match(escapeResolved.reason, /symlink escapes the pack root/);
    }
  });

  test('derives pack response MIME type from the validated real target extension', async (t) => {
    if (!mimeAliasLinksCreated) {
      t.skip('symlink creation is not permitted on this platform');
      return;
    }
    // URL says .bin or .png; real target is data.json.
    for (const target of ['/pack/data-alias.bin', '/pack/data-alias.png']) {
      const response = await requestOn(packPort, target);
      assert.equal(response.status, 200, target);
      assert.equal(response.headers['content-type'], 'application/json; charset=utf-8', target);
      assert.equal(response.body.toString('utf8'), PACK_JSON, target);
    }
    // URL says .png; real target is raw.bin.
    const bin = await requestOn(packPort, '/pack/bin-alias.png');
    assert.equal(bin.status, 200);
    assert.equal(bin.headers['content-type'], 'application/octet-stream');
    assert.deepEqual(bin.body, Buffer.from([0x00, 0x01, 0x02, 0xff]));
  });

  test('rejects real targets that are not regular files even with an allowlisted extension', async (t) => {
    const directDir = await requestOn(packPort, '/pack/dir-as.png');
    assert.equal(directDir.status, 403);
    assert.ok(!directDir.body.toString('utf8').includes('TOP SECRET'));

    if (!dirAliasLinksCreated) {
      t.skip('symlink creation is not permitted on this platform');
      return;
    }
    const aliasedDir = await requestOn(packPort, '/pack/dir-alias.json');
    assert.equal(aliasedDir.status, 403);
    assert.ok(!aliasedDir.body.toString('utf8').includes('TOP SECRET'));
    const resolved = await resolvePackFile(packRoot, '/pack/dir-alias.json');
    assert.equal(resolved.status, 403);
    assert.match(resolved.reason, /not a regular file/);
  });

  test('symlinked pack root directories are resolved to their real path', async (t) => {
    let linkPath;
    try {
      linkPath = join(workspace, 'pack-root-link');
      await symlink(packRoot, linkPath);
    } catch (error) {
      if (error.code !== 'EPERM' && error.code !== 'EACCES') throw error;
      t.skip('symlink creation is not permitted on this platform');
      return;
    }
    const resolved = await resolvePackFile(linkPath, '/pack/data.json');
    assert.equal(resolved.status, 200);
    assert.equal(resolved.relativePath, 'data.json');
    const realRoot = await realpath(packRoot);
    assert.ok(resolved.filePath.startsWith(realRoot));
    assert.equal(await readFile(resolved.filePath, 'utf8'), PACK_JSON);
  });

  test('missing pack root yields 404 without falling back to the artifact root', async () => {
    const viaServer = await requestOn(missingPackPort, '/pack/data.json');
    assert.equal(viaServer.status, 404);
    assert.ok(!viaServer.body.toString('utf8').includes('schemaVersion'));
    const artifact = await requestOn(missingPackPort, '/');
    assert.equal(artifact.status, 200);

    const direct = await resolvePackFile(join(workspace, 'missing-pack'), '/pack/data.json');
    assert.equal(direct.status, 404);
    assert.match(direct.reason, /pack root is missing/);
    const fileRoot = await resolvePackFile(join(packRoot, 'data.json'), '/pack/data.json');
    assert.equal(fileRoot.status, 404);
  });

  test('only GET and HEAD are accepted for pack files', async () => {
    for (const method of ['POST', 'PUT', 'PATCH', 'DELETE', 'OPTIONS']) {
      const response = await requestOn(packPort, '/pack/data.json', method);
      assert.equal(response.status, 405, method);
      assert.equal(response.headers.allow, 'GET, HEAD');
    }
    const after = await requestOn(packPort, '/pack/data.json');
    assert.equal(after.body.toString('utf8'), PACK_JSON);
  });

  test('artifact serving and its traversal/symlink behavior are unchanged when pack is enabled', async (t) => {
    const index = await requestOn(packPort, '/');
    assert.equal(index.status, 200);
    assert.equal(index.headers['content-type'], 'text/html; charset=utf-8');
    assert.ok(index.body.toString('utf8').includes('<canvas id="bevy"'));

    const js = await requestOn(packPort, '/d2s_web.js');
    assert.equal(js.status, 200);
    assert.equal(js.headers['content-type'], 'text/javascript; charset=utf-8');

    const wasm = await requestOn(packPort, '/d2s_web_bg.wasm');
    assert.equal(wasm.status, 200);
    assert.equal(wasm.headers['content-type'], 'application/wasm');
    assert.deepEqual(wasm.body, WASM_BYTES);

    for (const target of ['/missing.js', '/etc/passwd', '/pack/../escape.txt']) {
      const response = await requestOn(packPort, target);
      assert.ok([403, 404].includes(response.status), `${target} -> ${response.status}`);
    }
    for (const target of ['/../outside/artifact-secret.txt', '/%2e%2e/outside/artifact-secret.txt']) {
      const response = await requestOn(packPort, target);
      assert.equal(response.status, 403, `${target} -> ${response.status}`);
      assert.ok(!response.body.toString('utf8').includes('TOP SECRET'));
    }
    if (!artifactEscapeCreated) {
      t.diagnostic('artifact symlink creation skipped on this platform');
      return;
    }
    const symlinkEscape = await requestOn(packPort, '/escape.txt');
    assert.equal(symlinkEscape.status, 403);
    assert.ok(!symlinkEscape.body.toString('utf8').includes('TOP SECRET'));
  });

  test('packRoot option rejects empty and non-string values', () => {
    assert.throws(() => createStaticServer({ root, packRoot: '' }), /non-empty directory path/);
    assert.throws(() => createStaticServer({ root, packRoot: '   ' }), /non-empty directory path/);
    assert.throws(() => createStaticServer({ root, packRoot: 42 }), /non-empty directory path/);
  });
});

describe('CLI argument and error handling', () => {
  let workspace;
  let root;
  let packRoot;

  before(async () => {
    workspace = await mkdtemp(join(tmpdir(), 'd2rust-web-host-cli-test-'));
    root = join(workspace, 'artifacts', 'web');
    packRoot = join(workspace, 'player-pack');
    await mkdir(root, { recursive: true });
    await mkdir(packRoot, { recursive: true });
    await writeFile(join(root, 'index.html'), '<!DOCTYPE html><canvas id="bevy"></canvas>');
    await writeFile(join(packRoot, 'data.json'), PACK_JSON);
    await writeFile(join(workspace, 'not-a-root.txt'), 'file');
  });

  after(async () => {
    if (workspace) await rm(workspace, { recursive: true, force: true });
  });

  test('parseArgs defaults packRoot to disabled and resolves explicit paths', () => {
    const defaults = parseArgs([]);
    assert.equal(defaults.packRoot, null);
    assert.equal(defaults.root, DEFAULT_ROOT);
    const parsed = parseArgs(['--root', root, '--pack-root', packRoot, '--port', '0']);
    assert.equal(parsed.root, resolve(root));
    assert.equal(parsed.packRoot, resolve(packRoot));
    assert.equal(parsed.port, 0);
    assert.equal(PACK_PREFIX, '/pack/');
  });

  test('parseArgs rejects missing, empty and unknown arguments', () => {
    assert.throws(() => parseArgs(['--pack-root']), /missing value for --pack-root/);
    assert.throws(() => parseArgs(['--pack-root', '--port', '0']), /missing value for --pack-root/);
    assert.throws(() => parseArgs(['--pack-root', '']), /empty path/);
    assert.throws(() => parseArgs(['--bogus']), /unknown argument: --bogus/);
    assert.throws(() => parseArgs(['--port', 'abc']), /invalid port/);
  });

  test('--help documents --pack-root and exits 0', async () => {
    const result = await runCli(['--help'], workspace);
    assert.equal(result.code, 0);
    assert.match(result.stdout, /--pack-root <dir>/);
    assert.match(result.stdout, /default: disabled/);
    assert.equal(result.stderr, '');
  });

  test('argument errors exit 2 with usage on stderr', async () => {
    const missing = await runCli(['--root', root, '--pack-root'], workspace);
    assert.equal(missing.code, 2);
    assert.match(missing.stderr, /missing value for --pack-root/);
    assert.match(missing.stderr, /Usage: node web-host\/serve\.mjs/);

    const unknown = await runCli(['--root', root, '--bogus'], workspace);
    assert.equal(unknown.code, 2);
    assert.match(unknown.stderr, /unknown argument: --bogus/);
  });

  test('missing or non-directory roots fail fast with exit 1', async () => {
    const missingPack = await runCli(
      ['--root', root, '--pack-root', join(workspace, 'missing-pack')],
      workspace,
    );
    assert.equal(missingPack.code, 1);
    assert.match(missingPack.stderr, /pack root is not readable/);
    assert.match(missingPack.stderr, /--pack-root/);

    const filePack = await runCli(
      ['--root', root, '--pack-root', join(workspace, 'not-a-root.txt')],
      workspace,
    );
    assert.equal(filePack.code, 1);
    assert.match(filePack.stderr, /pack root is not a directory/);

    const missingRoot = await runCli(['--root', join(workspace, 'missing-web')], workspace);
    assert.equal(missingRoot.code, 1);
    assert.match(missingRoot.stderr, /web root is not readable/);
  });

  test('CLI serves artifacts and opted-in /pack/ files with resolved roots', async () => {
    let cli;
    try {
      cli = await startCli(
        ['--root', root, '--pack-root', packRoot, '--host', '127.0.0.1', '--port', '0'],
        workspace,
      );
      assert.match(cli.stdout(), /Pack files: .* read-only at \/pack\//);

      const pack = await requestOn(cli.port, '/pack/data.json');
      assert.equal(pack.status, 200);
      assert.equal(pack.headers['content-type'], 'application/json; charset=utf-8');
      assert.equal(pack.body.toString('utf8'), PACK_JSON);

      const index = await requestOn(cli.port, '/');
      assert.equal(index.status, 200);

      const denied = await requestOn(cli.port, '/pack/script.js');
      assert.equal(denied.status, 403);
    } finally {
      if (cli) await cli.stop();
    }
  });

  test('CLI resolves a symlinked --pack-root to its real directory before serving', async (t) => {
    const linkPath = join(workspace, 'pack-root-link');
    try {
      await symlink(packRoot, linkPath);
    } catch (error) {
      if (error.code !== 'EPERM' && error.code !== 'EACCES') throw error;
      t.skip('symlink creation is not permitted on this platform');
      return;
    }
    let cli;
    try {
      cli = await startCli(
        ['--root', root, '--pack-root', linkPath, '--host', '127.0.0.1', '--port', '0'],
        workspace,
      );
      const realPackRoot = await realpath(packRoot);
      assert.ok(
        cli.stdout().includes(`Pack files: ${realPackRoot} read-only at /pack/`),
        cli.stdout(),
      );
      const pack = await requestOn(cli.port, '/pack/data.json');
      assert.equal(pack.status, 200);
    } finally {
      if (cli) await cli.stop();
    }
  });

  test('CLI without --pack-root logs disabled and returns 404 for /pack/', async () => {
    let cli;
    try {
      cli = await startCli(['--root', root, '--host', '127.0.0.1', '--port', '0'], workspace);
      assert.match(cli.stdout(), /Pack files: disabled/);
      const pack = await requestOn(cli.port, '/pack/data.json');
      assert.equal(pack.status, 404);
    } finally {
      if (cli) await cli.stop();
    }
  });
});
