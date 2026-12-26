// Tests for the explicit `--pack-provenance <file>` opt-in and reserved exact
// `/pack-provenance.json` mount of the dependency-free Gate 1 web host.
// All fixtures are synthetic temporary files; no private import data is used.
// Run with: node --test web-host/serve.provenance.test.mjs

import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import {
  chmod,
  mkdir,
  mkdtemp,
  readFile,
  realpath,
  rm,
  symlink,
  writeFile,
} from 'node:fs/promises';
import { request as httpRequest } from 'node:http';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { after, before, describe, test } from 'node:test';
import { fileURLToPath } from 'node:url';

import {
  PACK_PROVENANCE_MIME_TYPE,
  PACK_PROVENANCE_PATH,
  createStaticServer,
  parseArgs,
  resolvePackProvenanceFile,
} from './serve.mjs';

const SERVED_BY = resolve(fileURLToPath(new URL('./serve.mjs', import.meta.url)));
const WASM_BYTES = Buffer.from([0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00]);
const PACK_JSON = '{"schemaVersion":1,"entries":[]}\n';
const PROVENANCE_BYTES = Buffer.from(
  '{"schemaVersion":1,"synthetic":"caf\u00e9/\u2713","entries":[]}\n',
  'utf8',
);
const PROVENANCE_ALT_BYTES = Buffer.from(
  '{"schemaVersion":1,"synthetic":"alternate-selection","entries":[]}\n',
  'utf8',
);
const OUTSIDE_PROVENANCE_BYTES = Buffer.from(
  '{"schemaVersion":1,"synthetic":"TOP SECRET OUTSIDE (must never be served)","entries":[]}\n',
  'utf8',
);
const DECOY_ARTIFACT_TEXT = 'TOP SECRET ARTIFACT DECOY (synthetic, must never be served)';
const PACK_SECRET_JS = 'TOP SECRET PACK JS (synthetic, must never be served)';
const PACK_SECRET_TXT = 'TOP SECRET PACK TXT (synthetic, must never be served)';
const SNAPSHOT_STATUS_TEXT = 'TOP SECRET SNAPSHOT STATUS (synthetic, must never be served)';

async function trySymlink(target, linkPath) {
  try {
    await symlink(target, linkPath);
    return true;
  } catch (error) {
    if (error.code === 'EPERM' || error.code === 'EACCES') return false;
    throw error;
  }
}

function requestOn(port, path, method = 'GET', headers = {}) {
  return new Promise((resolvePromise, rejectPromise) => {
    const request = httpRequest(
      {
        host: '127.0.0.1',
        port,
        method,
        path,
        headers: { Host: '127.0.0.1', ...headers },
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

// `exit` precedes stdio `close`, and can leave late buffered output unread.
// Capture output only once all CLI standard streams have closed.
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
      if (
        match &&
        stdout.includes('Pack files:') &&
        stdout.includes('Pack provenance:')
      ) {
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

function assertNoSecretsOrMachinePath(response, workspace, label) {
  const text = response.body.toString('utf8');
  for (const forbidden of [
    workspace,
    'TOP SECRET',
    DECOY_ARTIFACT_TEXT,
    PACK_SECRET_JS,
    PACK_SECRET_TXT,
    SNAPSHOT_STATUS_TEXT,
    'alternate-selection',
    'caf\u00e9/\u2713',
    'must never be served',
  ]) {
    assert.ok(!text.includes(forbidden), `${label} leaked "${forbidden}"`);
  }
  assert.ok(text.length < 256, `${label} response body is not a generic denial: ${text}`);
}

describe('pack provenance option validation, direct API and CLI errors', () => {
  let workspace;
  let root;
  let validPath;
  let aliasPath;
  let txtPath;
  let aliasToTxtPath;
  let dirPath;
  let unreadablePath;
  let missingPath;
  let aliasCreated = false;
  let aliasToTxtCreated = false;

  before(async () => {
    workspace = await mkdtemp(join(tmpdir(), 'd2rust-web-host-provenance-options-'));
    root = join(workspace, 'artifacts', 'web');
    await mkdir(root, { recursive: true });
    await writeFile(join(root, 'index.html'), '<!DOCTYPE html><canvas id="bevy"></canvas>');
    validPath = join(workspace, 'provenance.json');
    await writeFile(validPath, PROVENANCE_BYTES);
    txtPath = join(workspace, 'provenance.txt');
    await writeFile(txtPath, PROVENANCE_BYTES);
    dirPath = join(workspace, 'directory.json');
    await mkdir(dirPath, { recursive: true });
    missingPath = join(workspace, 'missing.json');
    aliasPath = join(workspace, 'alias.txt');
    aliasToTxtPath = join(workspace, 'alias-to-txt.json');
    unreadablePath = join(workspace, 'unreadable.json');
    await writeFile(unreadablePath, PROVENANCE_BYTES);
    aliasCreated = await trySymlink(validPath, aliasPath);
    aliasToTxtCreated = await trySymlink(txtPath, aliasToTxtPath);
  });

  after(async () => {
    if (unreadablePath) {
      try {
        await chmod(unreadablePath, 0o600);
      } catch {
        // best effort before cleanup
      }
    }
    if (workspace) await rm(workspace, { recursive: true, force: true });
  });

  test('parseArgs defaults provenance off, resolves explicit paths and last duplicate wins', () => {
    const defaults = parseArgs([]);
    assert.equal(defaults.packProvenance, null);
    const first = join(workspace, 'first.json');
    const second = join(workspace, 'second.json');
    const single = parseArgs(['--pack-provenance', first]);
    assert.equal(single.packProvenance, resolve(first));
    const duplicate = parseArgs([
      '--pack-provenance',
      first,
      '--root',
      root,
      '--pack-provenance',
      second,
    ]);
    assert.equal(duplicate.packProvenance, resolve(second));
    assert.equal(duplicate.root, resolve(root));
  });

  test('parseArgs rejects missing, empty and whitespace provenance arguments', () => {
    assert.throws(
      () => parseArgs(['--pack-provenance']),
      /missing value for --pack-provenance/,
    );
    assert.throws(
      () => parseArgs(['--pack-provenance', '--port', '0']),
      /missing value for --pack-provenance/,
    );
    assert.throws(() => parseArgs(['--pack-provenance', '']), /empty path/);
    assert.throws(() => parseArgs(['--pack-provenance', '   ']), /empty path/);
  });

  test('resolvePackProvenanceFile canonicalizes a direct file and a .txt alias to the real .json target', async () => {
    const direct = resolvePackProvenanceFile(validPath);
    assert.equal(direct.selectedPath, resolve(validPath));
    assert.equal(direct.realTarget, await realpath(validPath));

    if (aliasCreated) {
      const alias = resolvePackProvenanceFile(aliasPath);
      assert.equal(alias.selectedPath, resolve(aliasPath));
      assert.equal(alias.realTarget, await realpath(validPath));
      assert.match(alias.realTarget, /\.json$/);
      assert.match(alias.selectedPath, /alias\.txt$/);
    }
  });

  test('resolvePackProvenanceFile rejects missing, directory, non-json real target and escaped alias', async (t) => {
    assert.throws(
      () => resolvePackProvenanceFile(missingPath),
      (error) =>
        error.code === 'ERR_PACK_PROVENANCE' && /pack provenance is not readable/.test(error.message),
    );
    assert.throws(
      () => resolvePackProvenanceFile(dirPath),
      (error) =>
        error.code === 'ERR_PACK_PROVENANCE' && /not a regular file/.test(error.message),
    );
    assert.throws(
      () => resolvePackProvenanceFile(txtPath),
      (error) => error.code === 'ERR_PACK_PROVENANCE' && /not a \.json file/.test(error.message),
    );
    if (aliasToTxtCreated) {
      assert.throws(
        () => resolvePackProvenanceFile(aliasToTxtPath),
        (error) => error.code === 'ERR_PACK_PROVENANCE' && /not a \.json file/.test(error.message),
      );
    }
    if (typeof process.getuid === 'function' && process.getuid() === 0) {
      t.diagnostic('unreadable-file check skipped when running as root');
      return;
    }
    await chmod(unreadablePath, 0o000);
    try {
      assert.throws(
        () => resolvePackProvenanceFile(unreadablePath),
        (error) =>
          error.code === 'ERR_PACK_PROVENANCE' && /not readable/.test(error.message),
      );
    } finally {
      await chmod(unreadablePath, 0o600);
    }
  });

  test('createStaticServer options reject invalid descriptors without crashing and keep provenance off by default', () => {
    assert.throws(() => createStaticServer(null), /server options must be an object/);
    assert.throws(() => createStaticServer('not-options'), /server options must be an object/);
    assert.throws(() => createStaticServer([]), /server options must be an object/);
    assert.throws(() => createStaticServer(42), /server options must be an object/);

    for (const invalid of ['', '   ', 42, true, {}, [], () => {}]) {
      assert.throws(
        () => createStaticServer({ root, packProvenance: invalid }),
        /packProvenance must be a non-empty file path/,
        `invalid option ${String(invalid)}`,
      );
    }
    assert.throws(
      () => createStaticServer({ root, packProvenance: missingPath }),
      (error) =>
        error.code === 'ERR_PACK_PROVENANCE' && /pack provenance is not readable/.test(error.message),
    );
    assert.throws(
      () => createStaticServer({ root, packProvenance: dirPath }),
      /pack provenance is not a regular file/,
    );
    assert.throws(
      () => createStaticServer({ root, packProvenance: txtPath }),
      /pack provenance is not a \.json file/,
    );

    for (const p of [null, undefined]) {
      const server = createStaticServer({ root, packProvenance: p });
      assert.equal(typeof server.listen, 'function');
      server.close();
    }
  });

  test('--help documents --pack-provenance and exits 0', async () => {
    const result = await runCli(['--help'], workspace);
    assert.equal(result.code, 0);
    assert.match(result.stdout, /--pack-provenance <file>/);
    assert.ok(result.stdout.includes('/pack-provenance.json'));
    assert.equal(PACK_PROVENANCE_PATH, '/pack-provenance.json');
    assert.match(result.stdout, /default: disabled/);
    assert.equal(result.stderr, '');
  });

  test('short CLI exits preserve stdout through repeatedly drained streams', async () => {
    for (let iteration = 0; iteration < 32; iteration += 1) {
      const result = await runCli(['--help'], workspace);
      assert.equal(result.code, 0, `iteration ${iteration}: ${result.stderr}`);
      assert.ok(result.stdout.length > 0, `iteration ${iteration}: stdout was lost before close`);
      assert.match(result.stdout, /--pack-provenance <file>/, `iteration ${iteration}`);
      assert.match(result.stdout, /\/pack-provenance.json/, `iteration ${iteration}`);
      assert.equal(result.stderr, '', `iteration ${iteration}`);
    }
  });

  test('missing, empty and whitespace provenance flags exit 2 with usage', async () => {
    for (const args of [
      ['--root', root, '--pack-provenance'],
      ['--root', root, '--pack-provenance', '--port', '0'],
      ['--root', root, '--pack-provenance', ''],
      ['--root', root, '--pack-provenance', '   '],
    ]) {
      const result = await runCli(args, workspace);
      assert.equal(result.code, 2, args.join(' '));
      assert.match(result.stderr, /Usage: node web-host\/serve\.mjs/);
    }
  });

  test('startup provenance errors exit 1 for missing, directory, non-json and escaped alias files', async (t) => {
    const missing = await runCli(
      ['--root', root, '--pack-provenance', missingPath],
      workspace,
    );
    assert.equal(missing.code, 1);
    assert.match(missing.stderr, /pack provenance is not readable/);
    assert.match(missing.stderr, /--pack-provenance/);

    const directory = await runCli(['--root', root, '--pack-provenance', dirPath], workspace);
    assert.equal(directory.code, 1);
    assert.match(directory.stderr, /pack provenance is not a regular file/);

    const notJson = await runCli(['--root', root, '--pack-provenance', txtPath], workspace);
    assert.equal(notJson.code, 1);
    assert.match(notJson.stderr, /pack provenance is not a \.json file/);

    if (aliasToTxtCreated) {
      const aliasNotJson = await runCli(
        ['--root', root, '--pack-provenance', aliasToTxtPath],
        workspace,
      );
      assert.equal(aliasNotJson.code, 1);
      assert.match(aliasNotJson.stderr, /pack provenance is not a \.json file/);
    }

    if (typeof process.getuid === 'function' && process.getuid() === 0) {
      t.diagnostic('CLI unreadable-file check skipped when running as root');
      return;
    }
    await chmod(unreadablePath, 0o000);
    try {
      const unreadable = await runCli(
        ['--root', root, '--pack-provenance', unreadablePath],
        workspace,
      );
      assert.equal(unreadable.code, 1);
      assert.match(unreadable.stderr, /pack provenance is not readable/);
    } finally {
      await chmod(unreadablePath, 0o600);
    }
  });

  test('duplicate --pack-provenance CLI flags use the last value', async () => {
    const alternativePath = join(workspace, 'provenance-b.json');
    await writeFile(alternativePath, PROVENANCE_ALT_BYTES);
    let cli;
    try {
      cli = await startCli(
        [
          '--root',
          root,
          '--pack-provenance',
          validPath,
          '--pack-provenance',
          alternativePath,
          '--host',
          '127.0.0.1',
          '--port',
          '0',
        ],
        workspace,
      );
      assert.ok(
        cli.stdout().includes(`Pack provenance: ${await realpath(alternativePath)} read-only at /pack-provenance.json`),
        cli.stdout(),
      );
      const response = await requestOn(cli.port, '/pack-provenance.json');
      assert.equal(response.status, 200);
      assert.deepEqual(response.body, PROVENANCE_ALT_BYTES);
    } finally {
      if (cli) await cli.stop();
    }

    const badLast = await runCli(
      ['--root', root, '--pack-provenance', validPath, '--pack-provenance', missingPath],
      workspace,
    );
    assert.equal(badLast.code, 1);
    assert.match(badLast.stderr, /pack provenance is not readable/);
  });

  test('CLI serves a selected .txt alias with the real JSON target MIME and bytes', async (t) => {
    if (!aliasCreated) {
      t.skip('symlink creation is not permitted on this platform');
      return;
    }
    let cli;
    try {
      cli = await startCli(
        [
          '--root',
          root,
          '--pack-provenance',
          aliasPath,
          '--host',
          '127.0.0.1',
          '--port',
          '0',
        ],
        workspace,
      );
      assert.ok(
        cli.stdout().includes(`Pack provenance: ${await realpath(validPath)} read-only at /pack-provenance.json`),
        cli.stdout(),
      );
      const response = await requestOn(cli.port, '/pack-provenance.json');
      assert.equal(response.status, 200);
      assert.equal(response.headers['content-type'], PACK_PROVENANCE_MIME_TYPE);
      assert.equal(response.headers['content-length'], String(PROVENANCE_BYTES.length));
      assert.deepEqual(response.body, PROVENANCE_BYTES);
    } finally {
      if (cli) await cli.stop();
    }
  });
});

describe('pack provenance HTTP mount behavior', () => {
  let workspace;
  let root;
  let decoyFileRoot;
  let decoyDirRoot;
  let packRoot;
  let provenancePath;
  let aliasTxtPath;
  let outsideProvenancePath;
  let outsideStatusPath;
  let servers = [];
  let defaultDecoyFilePort;
  let defaultDecoyDirPort;
  let provenancePort;
  let aliasPort;
  let packOnlyPort;
  let bothPort;
  let decoyWithProvenancePort;
  let rootOnlyPort;
  let swapFilePort;
  let swapParentPort;
  let swapDirectoryPort;
  let swapFilePath;
  let swapParentDir;
  let swapDirectoryPath;
  let aliasTxtCreated = false;
  let badPackAliasesCreated = false;

  async function listen(server) {
    await new Promise((resolvePromise) => server.listen(0, '127.0.0.1', resolvePromise));
    servers.push(server);
    return server.address().port;
  }

  before(async () => {
    workspace = await mkdtemp(join(tmpdir(), 'd2rust-web-host-provenance-http-'));
    root = join(workspace, 'artifacts', 'web');
    decoyFileRoot = join(workspace, 'artifacts', 'web-decoy-file');
    decoyDirRoot = join(workspace, 'artifacts', 'web-decoy-dir');
    const importDir = join(workspace, 'classic-import');
    packRoot = join(importDir, 'snapshot');
    provenancePath = join(importDir, 'provenance.json');
    aliasTxtPath = join(importDir, 'alias.txt');
    outsideProvenancePath = join(workspace, 'outside', 'provenance.json');

    await mkdir(join(root), { recursive: true });
    await mkdir(join(root, 'pack-provenance.jsonx', 'nested'), { recursive: true });
    await mkdir(join(root, 'pack-provenance.json'), { recursive: true });
    await mkdir(join(root, 'sub'), { recursive: true });
    await mkdir(join(decoyFileRoot), { recursive: true });
    await mkdir(join(decoyFileRoot, 'pack-provenance.jsonx'), { recursive: true });
    await mkdir(join(decoyDirRoot, 'pack-provenance.json'), { recursive: true });
    await mkdir(join(decoyDirRoot, 'pack-provenance.jsonx', 'nested'), { recursive: true });
    await mkdir(join(packRoot, 'nested'), { recursive: true });
    await mkdir(join(workspace, 'outside'), { recursive: true });

    await writeFile(
      join(root, 'index.html'),
      '<!DOCTYPE html><canvas id="bevy"></canvas><script type="module">import init from "./d2s_web.js";</script>',
    );
    await writeFile(join(root, 'd2s_web.js'), 'export default async function init() {}\n');
    await writeFile(join(root, 'd2s_web_bg.wasm'), WASM_BYTES);
    // Decoy directories inside the main artifact root for the reserved
    // provenance namespace and its encoded suffixes.
    await writeFile(
      join(root, 'pack-provenance.jsonx', 'index.html'),
      `<!DOCTYPE html><title>${DECOY_ARTIFACT_TEXT}</title>`,
    );
    await writeFile(
      join(root, 'pack-provenance.jsonx', 'nested', 'index.html'),
      `<!DOCTYPE html><title>${DECOY_ARTIFACT_TEXT} nested</title>`,
    );
    await writeFile(
      join(root, 'pack-provenance.json', 'index.html'),
      `<!DOCTYPE html><title>${DECOY_ARTIFACT_TEXT}</title>`,
    );
    // Legitimate static files outside the reserved namespace must stay
    // reachable through normal artifact resolution.
    await writeFile(join(root, 'alias.file'), 'legitimate artifact file\n');
    await writeFile(join(root, 'pack-provenance-note.txt'), 'legitimate note\n');
    await writeFile(join(root, 'provenance.jsonx'), 'legitimate jsonx-named file\n');
    await writeFile(join(root, 'sub', 'index.html'), '<!DOCTYPE html><title>legit sub</title>');

    await writeFile(join(decoyFileRoot, 'index.html'), '<!DOCTYPE html><title>decoy file root</title>');
    await writeFile(join(decoyFileRoot, 'pack-provenance.json'), DECOY_ARTIFACT_TEXT);
    await writeFile(
      join(decoyFileRoot, 'pack-provenance.jsonx', 'index.html'),
      `<!DOCTYPE html><title>${DECOY_ARTIFACT_TEXT}</title>`,
    );
    await writeFile(join(decoyDirRoot, 'index.html'), '<!DOCTYPE html><title>decoy dir root</title>');
    await writeFile(
      join(decoyDirRoot, 'pack-provenance.json', 'index.html'),
      `<!DOCTYPE html><title>${DECOY_ARTIFACT_TEXT}</title>`,
    );
    await writeFile(
      join(decoyDirRoot, 'pack-provenance.jsonx', 'index.html'),
      `<!DOCTYPE html><title>${DECOY_ARTIFACT_TEXT}</title>`,
    );
    await writeFile(
      join(decoyDirRoot, 'pack-provenance.jsonx', 'nested', 'index.html'),
      `<!DOCTYPE html><title>${DECOY_ARTIFACT_TEXT} nested</title>`,
    );

    await writeFile(join(packRoot, 'data.json'), PACK_JSON);
    await writeFile(join(packRoot, 'nested', 'config.json'), '{"nested":true}\n');
    await writeFile(join(packRoot, 'sprite.png'), Buffer.from([0x89, 0x50, 0x4e, 0x47]));
    await writeFile(join(packRoot, 'secret.js'), PACK_SECRET_JS);
    await writeFile(join(packRoot, 'secret.txt'), PACK_SECRET_TXT);
    const badJsonAlias = await trySymlink(join(packRoot, 'secret.js'), join(packRoot, 'bad-alias.json'));
    const badPngAlias = await trySymlink(join(packRoot, 'secret.txt'), join(packRoot, 'bad-alias.png'));
    badPackAliasesCreated = badJsonAlias && badPngAlias;

    await writeFile(provenancePath, PROVENANCE_BYTES);
    outsideStatusPath = join(importDir, 'snapshot.status.json');
    await writeFile(outsideStatusPath, SNAPSHOT_STATUS_TEXT);
    await writeFile(outsideProvenancePath, OUTSIDE_PROVENANCE_BYTES);
    aliasTxtCreated = await trySymlink(provenancePath, aliasTxtPath);

    defaultDecoyFilePort = await listen(createStaticServer({ root: decoyFileRoot }));
    defaultDecoyDirPort = await listen(createStaticServer({ root: decoyDirRoot }));
    rootOnlyPort = await listen(createStaticServer({ root }));
    provenancePort = await listen(createStaticServer({ root, packProvenance: provenancePath }));
    if (aliasTxtCreated) {
      aliasPort = await listen(createStaticServer({ root, packProvenance: aliasTxtPath }));
    }
    packOnlyPort = await listen(createStaticServer({ root, packRoot }));
    bothPort = await listen(createStaticServer({ root, packRoot, packProvenance: provenancePath }));
    decoyWithProvenancePort = await listen(
      createStaticServer({ root: decoyFileRoot, packProvenance: provenancePath }),
    );

    const swapFileDir = join(workspace, 'swap-file');
    await mkdir(swapFileDir, { recursive: true });
    swapFilePath = join(swapFileDir, 'provenance.json');
    await writeFile(swapFilePath, PROVENANCE_BYTES);
    swapFilePort = await listen(createStaticServer({ root, packProvenance: swapFilePath }));

    swapParentDir = join(workspace, 'swap-parent');
    await mkdir(swapParentDir, { recursive: true });
    await writeFile(join(swapParentDir, 'provenance.json'), PROVENANCE_BYTES);
    swapParentPort = await listen(
      createStaticServer({ root, packProvenance: join(swapParentDir, 'provenance.json') }),
    );

    const swapDirectoryDir = join(workspace, 'swap-directory');
    await mkdir(swapDirectoryDir, { recursive: true });
    swapDirectoryPath = join(swapDirectoryDir, 'provenance.json');
    await writeFile(swapDirectoryPath, PROVENANCE_BYTES);
    swapDirectoryPort = await listen(
      createStaticServer({ root, packProvenance: swapDirectoryPath }),
    );
  });

  after(async () => {
    for (const server of servers) {
      if (server) await new Promise((resolvePromise) => server.close(resolvePromise));
    }
    if (workspace) await rm(workspace, { recursive: true, force: true });
  });

  test('provenance mount is off by default and artifact decoys are never served', async () => {
    for (const port of [defaultDecoyFilePort, defaultDecoyDirPort]) {
      for (const target of [
        PACK_PROVENANCE_PATH,
        `${PACK_PROVENANCE_PATH}?v=1`,
        `${PACK_PROVENANCE_PATH}/`,
        '/%70ack-provenance.json',
      ]) {
        for (const method of ['GET', 'HEAD']) {
          const response = await requestOn(port, target, method);
          assert.equal(response.status, 404, `${method} ${target}`);
          if (method === 'GET') {
            assertNoSecretsOrMachinePath(response, workspace, `${target}`);
            assert.ok(!response.body.toString('utf8').includes('<html'));
          } else {
            assert.equal(response.body.length, 0, `${method} ${target}`);
          }
        }
      }
    }
    const artifact = await requestOn(defaultDecoyFilePort, '/');
    assert.equal(artifact.status, 200);
  });

  test('serves exact provenance bytes with JSON MIME, no-store, nosniff and exact length', async () => {
    const response = await requestOn(provenancePort, PACK_PROVENANCE_PATH);
    assert.equal(response.status, 200);
    assert.equal(response.headers['content-type'], PACK_PROVENANCE_MIME_TYPE);
    assert.equal(response.headers['cache-control'], 'no-store');
    assert.equal(response.headers['x-content-type-options'], 'nosniff');
    assert.equal(response.headers['content-length'], String(PROVENANCE_BYTES.length));
    assert.deepEqual(response.body, PROVENANCE_BYTES);

    const query = await requestOn(provenancePort, `${PACK_PROVENANCE_PATH}?v=2&cache=bust`);
    assert.equal(query.status, 200);
    assert.deepEqual(query.body, PROVENANCE_BYTES);
    assert.equal(query.headers['content-length'], String(PROVENANCE_BYTES.length));

    const head = await requestOn(provenancePort, PACK_PROVENANCE_PATH, 'HEAD');
    assert.equal(head.status, 200);
    assert.equal(head.headers['content-type'], PACK_PROVENANCE_MIME_TYPE);
    assert.equal(head.headers['cache-control'], 'no-store');
    assert.equal(head.headers['x-content-type-options'], 'nosniff');
    assert.equal(head.headers['content-length'], String(PROVENANCE_BYTES.length));
    assert.equal(head.body.length, 0);
  });

  test('ignores Range requests and never returns 206 partial content', async () => {
    for (const range of ['bytes=0-3', 'bytes=4-', 'bytes=0-0']) {
      const response = await requestOn(provenancePort, PACK_PROVENANCE_PATH, 'GET', {
        Range: range,
      });
      assert.equal(response.status, 200, range);
      assert.equal(response.headers['content-range'], undefined, range);
      assert.equal(response.headers['content-length'], String(PROVENANCE_BYTES.length), range);
      assert.deepEqual(response.body, PROVENANCE_BYTES, range);
    }
  });

  test('rejects non-GET/HEAD methods on the reserved endpoint with 405 Allow GET, HEAD', async () => {
    for (const method of ['POST', 'PUT', 'PATCH', 'DELETE', 'OPTIONS']) {
      for (const target of [PACK_PROVENANCE_PATH, `${PACK_PROVENANCE_PATH}?x=1`]) {
        const response = await requestOn(provenancePort, target, method);
        assert.equal(response.status, 405, `${method} ${target}`);
        assert.equal(response.headers.allow, 'GET, HEAD');
        assert.equal(response.headers['cache-control'], 'no-store');
        assertNoSecretsOrMachinePath(response, workspace, `${method} ${target}`);
      }
    }
  });

  test('a selected .txt alias resolving to real provenance.json is served as JSON from the real target', async (t) => {
    if (!aliasTxtCreated) {
      t.skip('symlink creation is not permitted on this platform');
      return;
    }
    const response = await requestOn(aliasPort, PACK_PROVENANCE_PATH);
    assert.equal(response.status, 200);
    assert.equal(response.headers['content-type'], PACK_PROVENANCE_MIME_TYPE);
    assert.equal(response.headers['content-length'], String(PROVENANCE_BYTES.length));
    assert.deepEqual(response.body, PROVENANCE_BYTES);

    const head = await requestOn(aliasPort, PACK_PROVENANCE_PATH, 'HEAD');
    assert.equal(head.status, 200);
    assert.equal(head.headers['content-type'], PACK_PROVENANCE_MIME_TYPE);
    assert.equal(head.headers['content-length'], String(PROVENANCE_BYTES.length));
    assert.equal(head.body.length, 0);
  });

  test('mounts are independent: pack root never exposes sibling provenance and provenance never enables /pack/', async () => {
    for (const target of [PACK_PROVENANCE_PATH, `${PACK_PROVENANCE_PATH}?v=1`]) {
      for (const method of ['GET', 'HEAD']) {
        const disabled = await requestOn(packOnlyPort, target, method);
        assert.equal(disabled.status, 404, `${method} ${target}`);
        if (method === 'GET') {
          assertNoSecretsOrMachinePath(disabled, workspace, `${method} ${target}`);
          assert.ok(!disabled.body.toString('utf8').includes('caf'));
        } else {
          assert.equal(disabled.body.length, 0);
        }
      }
    }
    const disabledPost = await requestOn(packOnlyPort, PACK_PROVENANCE_PATH, 'POST');
    assert.equal(disabledPost.status, 405);
    assert.equal(disabledPost.headers.allow, 'GET, HEAD');

    for (const target of ['/pack/data.json', '/pack/nested/config.json', '/pack/sprite.png', '/pack/']) {
      const response = await requestOn(provenancePort, target);
      assert.equal(response.status, 404, target);
      assertNoSecretsOrMachinePath(response, workspace, target);
      assert.ok(!response.body.toString('utf8').includes('schemaVersion'), target);
    }
    const enabled = await requestOn(provenancePort, PACK_PROVENANCE_PATH);
    assert.equal(enabled.status, 200);
    assert.deepEqual(enabled.body, PROVENANCE_BYTES);

    const bothPack = await requestOn(bothPort, '/pack/data.json');
    assert.equal(bothPack.status, 200);
    assert.equal(bothPack.body.toString('utf8'), PACK_JSON);
    const bothProvenance = await requestOn(bothPort, PACK_PROVENANCE_PATH);
    assert.equal(bothProvenance.status, 200);
    assert.deepEqual(bothProvenance.body, PROVENANCE_BYTES);
  });

  test('denies sibling provenance, status files and legacy paths without leaking', async () => {
    for (const target of [
      '/pack/../provenance.json',
      '/pack/%2e%2e/provenance.json',
      '/pack/%2E%2E/provenance.json',
      '/pack/..%5cprovenance.json',
      '/pack/nested/../../provenance.json',
      '/pack/../snapshot.status.json',
      '/../provenance.json',
      '/%2e%2e/provenance.json',
      '/pack/alias.txt',
    ]) {
      const response = await requestOn(bothPort, target);
      assert.equal(response.status, 403, target);
      assertNoSecretsOrMachinePath(response, workspace, target);
      assert.ok(!response.body.toString('utf8').includes('caf'), target);
    }
    for (const target of [
      '/pack/provenance.json',
      '/snapshot.status.json',
      '/other/provenance.json',
      '/provenance.json',
      '/pack/alias.json',
    ]) {
      const response = await requestOn(bothPort, target);
      assert.equal(response.status, 404, target);
      assertNoSecretsOrMachinePath(response, workspace, target);
      assert.ok(!response.body.toString('utf8').includes('caf'), target);
    }
  });

  test('reserved path variants and suffixes never match the mount or fall through to artifacts', async () => {
    const variants = [
      '/pack-provenance.json/',
      '/pack-provenance.json/extra',
      '/pack-provenance.json/extra.js',
      '/pack-provenance.json%2F',
      '/pack-provenance.json%2fextra',
      '/pack-provenance.json%5Cextra',
      '/pack-provenance.json/%zz',
      '/%70ack-provenance.json',
      '/%70%61%63%6b-provenance.json',
      '/pack%2Dprovenance.json',
      '/pack-provenance%2Ejson',
      '//pack-provenance.json',
      '/./pack-provenance.json',
      '/%2e/pack-provenance.json',
      '/pack-provenance.jsonx',
      '/pack-provenance.jsonx/',
      '/pack-provenance.jsonx/index.html',
      '/pack-provenance.jsonx/nested/',
      '/pack-provenance.jsonx/nested/index.html',
      '/pack-provenance%2Ejsonx',
      '/pack-provenance%2Ejsonx/',
      '/pack-provenance%2Ejsonx/index.html',
      '/pack-provenance%2Ejsonx/nested/',
      '/pack-provenance%2Ejsonx/nested/index.html',
      '/pack-provenance%2Ejsonx%2Findex.html',
      '/pack-provenance%2Ejsonx%2Fnested%2F',
      '/pack-provenance%2ejson%78',
      '/pack-provenance%2ejson%78/',
      '/pack-provenance%2ejson%78/index.html',
      '/pack-provenance%2ejson%78%2Findex.html',
      '/pack-provenance%2ejson%78%2Fnested%2Findex.html',
      '/pack-provenance%2Ejson%78/',
      '/pack-provenance%2Ejson%78?v=1',
      '/pack-provenance%2Ejson/',
      '/pack-provenance%2Ejson%2Fextra',
      '/pack-provenance%2Ejson/../index.html',
      '/PACK-PROVENANCE%2EJSONX/',
      '/PACK-PROVENANCE.JSON',
      '/pack-provenance.json/../index.html',
    ];
    for (const port of [
      provenancePort,
      bothPort,
      rootOnlyPort,
      defaultDecoyFilePort,
      defaultDecoyDirPort,
    ]) {
      for (const target of variants) {
        const response = await requestOn(port, target);
        assert.equal(response.status, 404, `${port} ${target} -> ${response.status}`);
        assertNoSecretsOrMachinePath(response, workspace, `${port} ${target}`);
        assert.ok(!response.body.toString('utf8').includes('<html'), target);
        assert.ok(!response.body.toString('utf8').includes('caf'), target);
      }
    }
    for (const target of variants) {
      const head = await requestOn(provenancePort, target, 'HEAD');
      assert.equal(head.status, 404, `HEAD ${target}`);
      assert.equal(head.body.length, 0, `HEAD ${target}`);
    }
  });

  test('encoded reserved prefix cannot reach artifact decoy directories (Kimi reproduction)', async () => {
    const attacks = [
      '/pack-provenance%2Ejsonx/',
      '/pack-provenance%2ejson%78/',
      '/pack-provenance%2Ejsonx',
      '/pack-provenance%2ejson%78',
      '/pack-provenance%2Ejsonx/index.html',
      '/pack-provenance%2ejson%78/index.html',
      '/pack-provenance%2Ejsonx/nested/',
      '/pack-provenance%2Ejsonx/nested/index.html',
      '/pack-provenance%2ejson%78/nested/',
      '/pack-provenance%2ejson%78/nested/index.html',
      '/pack-provenance%2Ejsonx%2F',
      '/pack-provenance%2Ejsonx%2Fnested%2F',
      '/pack-provenance%2ejson%78%2Findex.html',
      '/pack-provenance%2ejson%78?v=1',
      '/pack-provenance%2Ejsonx/?v=1',
      '/pack-provenance%2Ejson/',
      '/./pack-provenance%2Ejsonx/',
      '//pack-provenance%2Ejsonx/',
    ];
    // Disabled (root only, pack only, decoy roots) and enabled servers alike.
    for (const port of [
      rootOnlyPort,
      packOnlyPort,
      provenancePort,
      bothPort,
      decoyWithProvenancePort,
      defaultDecoyFilePort,
      defaultDecoyDirPort,
    ]) {
      for (const target of attacks) {
        for (const method of ['GET', 'HEAD']) {
          const response = await requestOn(port, target, method);
          assert.equal(response.status, 404, `${method} ${port} ${target} -> ${response.status}`);
          assertNoSecretsOrMachinePath(response, workspace, `${method} ${target}`);
          assert.ok(!response.body.toString('utf8').includes('<html'), `${method} ${target}`);
          if (method === 'HEAD') {
            assert.equal(response.body.length, 0, `${method} ${target}`);
          }
        }
      }
    }
    // The exact raw reserved route still serves the configured provenance and
    // is still 404 when disabled, while the encoded forms never do.
    const enabled = await requestOn(provenancePort, PACK_PROVENANCE_PATH);
    assert.equal(enabled.status, 200);
    assert.deepEqual(enabled.body, PROVENANCE_BYTES);
    const encodedExact = await requestOn(provenancePort, '/pack-provenance%2Ejson');
    assert.equal(encodedExact.status, 404);
    assertNoSecretsOrMachinePath(encodedExact, workspace, 'encoded exact name');
    const disabled = await requestOn(rootOnlyPort, PACK_PROVENANCE_PATH);
    assert.equal(disabled.status, 404);
    assertNoSecretsOrMachinePath(disabled, workspace, 'disabled exact');
  });

  test('Unicode long-s casefold aliases of the reserved namespace are denied (DeepSeek reproduction)', async () => {
    const attacks = [
      '/pack-provenance.j%C5%BFon',
      '/pack-provenance.j%C5%BFon/',
      '/pack-provenance.j%C5%BFon/extra',
      '/pack-provenance.j%C5%BFon/index.html',
      '/pack-provenance.j%C5%BFon/nested/',
      '/pack-provenance.j%C5%BFon/nested/index.html',
      '/pack-provenance.j%C5%BFon%2F',
      '/pack-provenance.j%C5%BFon%2Fextra',
      '/pack-provenance.j%C5%BFon?v=1',
      '/pack-provenance.j%c5%bfon/',
      '/pack-provenance%2Ej%C5%BFon',
      '/pack-provenance%2ej%C5%BFon/',
      '/pack-provenance%2ej%c5%bfon/extra',
      '/pack-provenance.j%C5%BFonx/',
      '/pack-provenance.j%C5%BFonx/nested/',
      '/PACK-PROVENANCE.J%C5%BFON/',
      '/./pack-provenance.j%C5%BFon/',
      '//pack-provenance.j%C5%BFon/',
    ];
    for (const port of [
      rootOnlyPort,
      packOnlyPort,
      provenancePort,
      bothPort,
      decoyWithProvenancePort,
      defaultDecoyFilePort,
      defaultDecoyDirPort,
    ]) {
      for (const target of attacks) {
        for (const method of ['GET', 'HEAD']) {
          const response = await requestOn(port, target, method);
          assert.equal(response.status, 404, `${method} ${port} ${target} -> ${response.status}`);
          assertNoSecretsOrMachinePath(response, workspace, `${method} ${target}`);
          assert.ok(!response.body.toString('utf8').includes('<html'), `${method} ${target}`);
          assert.ok(!response.body.toString('utf8').includes('caf'), `${method} ${target}`);
          if (method === 'HEAD') {
            assert.equal(response.body.length, 0, `${method} ${target}`);
          }
        }
      }
    }
  });

  test('legitimate static files outside the reserved namespace still resolve normally', async () => {
    for (const port of [rootOnlyPort, provenancePort, bothPort]) {
      const alias = await requestOn(port, '/alias.file');
      assert.equal(alias.status, 200, `alias.file on ${port}`);
      assert.equal(alias.headers['content-type'], 'application/octet-stream');
      assert.equal(alias.body.toString('utf8'), 'legitimate artifact file\n');

      const note = await requestOn(port, '/pack-provenance-note.txt');
      assert.equal(note.status, 200, `note on ${port}`);
      assert.equal(note.body.toString('utf8'), 'legitimate note\n');

      const jsonxNamed = await requestOn(port, '/provenance.jsonx');
      assert.equal(jsonxNamed.status, 200, `provenance.jsonx on ${port}`);
      assert.equal(jsonxNamed.body.toString('utf8'), 'legitimate jsonx-named file\n');

      const sub = await requestOn(port, '/sub/');
      assert.equal(sub.status, 200, `sub/ on ${port}`);
      assert.equal(sub.headers['content-type'], 'text/html; charset=utf-8');
      assert.match(sub.body.toString('utf8'), /<title>legit sub<\/title>/);

      const index = await requestOn(port, '/');
      assert.equal(index.status, 200, `index on ${port}`);
    }
  });

  test('artifact decoy is never preferred over the configured provenance mount', async () => {
    const response = await requestOn(decoyWithProvenancePort, PACK_PROVENANCE_PATH);
    assert.equal(response.status, 200);
    assert.deepEqual(response.body, PROVENANCE_BYTES);
    assert.ok(!response.body.toString('utf8').includes(DECOY_ARTIFACT_TEXT));

    const suffix = await requestOn(decoyWithProvenancePort, `${PACK_PROVENANCE_PATH}/`);
    assert.equal(suffix.status, 404);
    assertNoSecretsOrMachinePath(suffix, workspace, 'decoy suffix');

    const artifact = await requestOn(decoyWithProvenancePort, '/');
    assert.equal(artifact.status, 200);
    assert.match(artifact.body.toString('utf8'), /decoy file root/);
  });

  test('default artifact serving is unchanged when both mounts are enabled', async () => {
    const index = await requestOn(bothPort, '/');
    assert.equal(index.status, 200);
    assert.equal(index.headers['content-type'], 'text/html; charset=utf-8');
    assert.match(index.body.toString('utf8'), /<canvas id="bevy">/);

    const js = await requestOn(bothPort, '/d2s_web.js');
    assert.equal(js.status, 200);
    assert.equal(js.headers['content-type'], 'text/javascript; charset=utf-8');

    const wasm = await requestOn(bothPort, '/d2s_web_bg.wasm');
    assert.equal(wasm.status, 200);
    assert.equal(wasm.headers['content-type'], 'application/wasm');
    assert.deepEqual(wasm.body, WASM_BYTES);

    const missing = await requestOn(bothPort, '/missing.js');
    assert.equal(missing.status, 404);
    assertNoSecretsOrMachinePath(missing, workspace, 'missing artifact');
  });

  test('post-start file swap to an outside JSON symlink is denied generically', async (t) => {
    const before = await requestOn(swapFilePort, PACK_PROVENANCE_PATH);
    assert.equal(before.status, 200);
    assert.deepEqual(before.body, PROVENANCE_BYTES);

    try {
      await rm(swapFilePath);
      await symlink(outsideProvenancePath, swapFilePath);
    } catch (error) {
      if (error.code === 'EPERM' || error.code === 'EACCES') {
        t.skip('symlink creation is not permitted on this platform');
        return;
      }
      throw error;
    }
    const afterSwap = await requestOn(swapFilePort, PACK_PROVENANCE_PATH);
    assert.ok([403, 404].includes(afterSwap.status), `status ${afterSwap.status}`);
    assertNoSecretsOrMachinePath(afterSwap, workspace, 'file swap');
    assert.ok(!afterSwap.body.toString('utf8').includes('caf'));

    const head = await requestOn(swapFilePort, PACK_PROVENANCE_PATH, 'HEAD');
    assert.equal(head.status, afterSwap.status);
    assert.equal(head.body.length, 0);
  });

  test('post-start parent directory swap to an outside symlink is denied generically', async (t) => {
    const before = await requestOn(swapParentPort, PACK_PROVENANCE_PATH);
    assert.equal(before.status, 200);
    assert.deepEqual(before.body, PROVENANCE_BYTES);

    try {
      await rm(swapParentDir, { recursive: true, force: true });
      await symlink(join(workspace, 'outside'), swapParentDir);
    } catch (error) {
      if (error.code === 'EPERM' || error.code === 'EACCES') {
        t.skip('symlink creation is not permitted on this platform');
        return;
      }
      throw error;
    }
    const afterSwap = await requestOn(swapParentPort, PACK_PROVENANCE_PATH);
    assert.ok([403, 404].includes(afterSwap.status), `status ${afterSwap.status}`);
    assertNoSecretsOrMachinePath(afterSwap, workspace, 'parent swap');
    assert.ok(!afterSwap.body.toString('utf8').includes('caf'));
    assert.ok(!afterSwap.body.toString('utf8').includes('OUTSIDE'));

    const head = await requestOn(swapParentPort, PACK_PROVENANCE_PATH, 'HEAD');
    assert.equal(head.status, afterSwap.status);
    assert.equal(head.body.length, 0);
  });

  test('post-start alias swap to another valid outside JSON is denied because the canonical target changed', async (t) => {
    const aliasSwapTarget = join(workspace, 'alias-swap-target.json');
    const aliasSwapPath = join(workspace, 'alias-swap.txt');
    await writeFile(aliasSwapTarget, PROVENANCE_BYTES);
    if (!(await trySymlink(aliasSwapTarget, aliasSwapPath))) {
      t.skip('symlink creation is not permitted on this platform');
      return;
    }
    const server = createStaticServer({ root, packProvenance: aliasSwapPath });
    try {
      const port = await listen(server);
      const before = await requestOn(port, PACK_PROVENANCE_PATH);
      assert.equal(before.status, 200);
      assert.deepEqual(before.body, PROVENANCE_BYTES);

      await rm(aliasSwapPath);
      await symlink(outsideProvenancePath, aliasSwapPath);
      const afterSwap = await requestOn(port, PACK_PROVENANCE_PATH);
      assert.ok([403, 404].includes(afterSwap.status), `status ${afterSwap.status}`);
      assertNoSecretsOrMachinePath(afterSwap, workspace, 'alias swap');
      assert.ok(!afterSwap.body.toString('utf8').includes('caf'));
      assert.ok(!afterSwap.body.toString('utf8').includes('OUTSIDE'));
    } finally {
      await new Promise((resolvePromise) => server.close(resolvePromise));
      servers = servers.filter((entry) => entry !== server);
    }
  });

  test('post-start regular file replaced by a directory is denied generically', async () => {
    const before = await requestOn(swapDirectoryPort, PACK_PROVENANCE_PATH);
    assert.equal(before.status, 200);
    await rm(swapDirectoryPath);
    await mkdir(swapDirectoryPath, { recursive: true });
    const afterSwap = await requestOn(swapDirectoryPort, PACK_PROVENANCE_PATH);
    assert.ok([403, 404].includes(afterSwap.status), `status ${afterSwap.status}`);
    assertNoSecretsOrMachinePath(afterSwap, workspace, 'directory replacement');
    assert.ok(!afterSwap.body.toString('utf8').includes('caf'));
  });

  test('missing target after startup returns 404 and never 500', async () => {
    const missingDir = join(workspace, 'runtime-missing');
    await mkdir(missingDir, { recursive: true });
    const runtimePath = join(missingDir, 'provenance.json');
    await writeFile(runtimePath, PROVENANCE_BYTES);
    const server = createStaticServer({ root, packProvenance: runtimePath });
    try {
      const port = await listen(server);
      const before = await requestOn(port, PACK_PROVENANCE_PATH);
      assert.equal(before.status, 200);

      await rm(runtimePath);
      const missing = await requestOn(port, PACK_PROVENANCE_PATH);
      assert.equal(missing.status, 404, `status ${missing.status}`);
      assertNoSecretsOrMachinePath(missing, workspace, 'missing target');
      assert.ok(!missing.body.toString('utf8').includes('caf'));

      const head = await requestOn(port, PACK_PROVENANCE_PATH, 'HEAD');
      assert.equal(head.status, 404);
      assert.equal(head.body.length, 0);
    } finally {
      await new Promise((resolvePromise) => server.close(resolvePromise));
      servers = servers.filter((entry) => entry !== server);
    }
  });

  test('pack symlink final-extension security is not weakened when provenance is enabled', async (t) => {
    for (const target of ['/pack/secret.js', '/pack/secret.txt']) {
      const response = await requestOn(bothPort, target);
      assert.equal(response.status, 403, target);
      assertNoSecretsOrMachinePath(response, workspace, target);
    }
    if (!badPackAliasesCreated) {
      t.skip('symlink creation is not permitted on this platform');
      return;
    }
    for (const target of ['/pack/bad-alias.json', '/pack/bad-alias.png']) {
      for (const method of ['GET', 'HEAD']) {
        const response = await requestOn(bothPort, target, method);
        assert.equal(response.status, 403, `${method} ${target}`);
        if (method === 'GET') {
          assertNoSecretsOrMachinePath(response, workspace, `${method} ${target}`);
        } else {
          assert.equal(response.body.length, 0);
        }
      }
    }
    const valid = await requestOn(bothPort, '/pack/data.json');
    assert.equal(valid.status, 200);
    assert.equal(valid.body.toString('utf8'), PACK_JSON);
  });

  test('CLI serves both independent mounts and logs the selected canonical provenance file', async () => {
    let cli;
    try {
      cli = await startCli(
        [
          '--root',
          root,
          '--pack-root',
          packRoot,
          '--pack-provenance',
          provenancePath,
          '--host',
          '127.0.0.1',
          '--port',
          '0',
        ],
        workspace,
      );
      assert.ok(
        cli.stdout().includes(`Pack provenance: ${await realpath(provenancePath)} read-only at /pack-provenance.json`),
        cli.stdout(),
      );
      assert.ok(
        cli.stdout().includes(`Pack files: ${await realpath(packRoot)} read-only at /pack/`),
        cli.stdout(),
      );
      const provenance = await requestOn(cli.port, PACK_PROVENANCE_PATH);
      assert.equal(provenance.status, 200);
      assert.deepEqual(provenance.body, PROVENANCE_BYTES);
      const pack = await requestOn(cli.port, '/pack/data.json');
      assert.equal(pack.status, 200);
      assert.equal(pack.body.toString('utf8'), PACK_JSON);
      const post = await requestOn(cli.port, PACK_PROVENANCE_PATH, 'POST');
      assert.equal(post.status, 405);
      assert.equal(post.headers.allow, 'GET, HEAD');
      const denied = await requestOn(cli.port, '/pack/../provenance.json');
      assert.equal(denied.status, 403);
      assertNoSecretsOrMachinePath(denied, workspace, 'CLI sibling denial');
    } finally {
      if (cli) await cli.stop();
    }
  });

  test('CLI without --pack-provenance logs disabled and returns 404', async () => {
    let cli;
    try {
      cli = await startCli(['--root', root, '--host', '127.0.0.1', '--port', '0'], workspace);
      assert.match(cli.stdout(), /Pack provenance: disabled/);
      const response = await requestOn(cli.port, PACK_PROVENANCE_PATH);
      assert.equal(response.status, 404);
      assertNoSecretsOrMachinePath(response, workspace, 'CLI disabled');
    } finally {
      if (cli) await cli.stop();
    }
  });
});
