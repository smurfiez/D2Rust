// Descriptor-pinned filesystem client for the Cloudflare Pages tooling.
//
// Spawns `tools/cloudflare-pages/fsbroker.py` (Python 3 standard library only)
// with an explicit interpreter and helper path (no shell, no dependencies).
// The broker keeps directory file descriptors open; every operation on a child
// entry is performed by Python via `dir_fd=` with `O_NOFOLLOW` on the final
// component so a swapped pathname or planted symlink cannot redirect reads,
// hashes, writes, renames or unlinks to an unrelated tree.
//
// The broker is preflighted at startup (`python3 fsbroker.py --preflight`),
// which verifies Python version/dir_fd primitives in an owned temp directory.
// Unsupported platforms (for example Windows) or missing Python fail with a
// typed ERR_PLATFORM error; there is no fallback to path-based traversal.
//
// Communication is synchronous newline-delimited JSON over the child's
// stdin/stdout pipes. Node exposes the underlying pipe descriptors on
// stream handles; if they are unavailable the client fails typed instead of
// silently degrading. This is a CLI/test tool, not a browser or library API.

import { spawn, spawnSync } from 'node:child_process';
import fs from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const HERE = dirname(fileURLToPath(import.meta.url));
export const BROKER_PATH = join(HERE, 'fsbroker.py');
export const PYTHON_BIN = process.env.D2S_PYTHON || 'python3';
const SLEEP_ARRAY = new Int32Array(new SharedArrayBuffer(4));
const CALL_TIMEOUT_MS = 300_000;

/** Typed filesystem/broker error. */
export class FsOpError extends Error {
  constructor(code, message) {
    super(message);
    this.name = 'FsOpError';
    this.code = code;
  }
}

/** Validates that a parsed broker response is a JSON object (never null/array/scalar). */
export function validateBrokerResponse(response) {
  return response !== null && typeof response === 'object' && !Array.isArray(response);
}

/** Strips path-like tokens and control characters from diagnostic text. */
export function sanitizeDiagnostic(text) {
  if (typeof text !== 'string') return 'filesystem operation failed';
  let cleaned = text.replace(/(^|[\s('"`=])(?:[A-Za-z]:)?[/~][^\s,;()'"`]+/g, '$1<path>');
  cleaned = cleaned.replace(/[^\x20-\x7e]/g, '?');
  if (cleaned.length > 240) cleaned = `${cleaned.slice(0, 237)}...`;
  return cleaned;
}

function sleep(ms) {
  Atomics.wait(SLEEP_ARRAY, 0, 0, ms);
}

let cachedPreflight = null;
let cachedPreflightError = null;

/**
 * Preflights Python + dir_fd support (cached per process). Returns metadata
 * `{python, platform, dir_fd}` or throws FsOpError with ERR_PLATFORM.
 */
export function preflightDirFd() {
  if (cachedPreflight !== null) return cachedPreflight;
  if (cachedPreflightError !== null) throw cachedPreflightError;
  let result;
  try {
    result = spawnSync(PYTHON_BIN, [BROKER_PATH, '--preflight'], {
      encoding: 'utf8',
      timeout: 20_000,
      maxBuffer: 1024 * 1024,
    });
  } catch (error) {
    cachedPreflightError = new FsOpError(
      'ERR_PLATFORM',
      `Python 3 with stdlib dir_fd support is required; could not launch ${PYTHON_BIN} (${error?.code ?? 'error'})`,
    );
    throw cachedPreflightError;
  }
  if (result.error !== undefined && result.error !== null) {
    cachedPreflightError = new FsOpError(
      'ERR_PLATFORM',
      `Python 3 dir_fd preflight failed to start (${result.error.code ?? 'error'})`,
    );
    throw cachedPreflightError;
  }
  const lines = String(result.stdout ?? '').trim().split('\n');
  let parsed = null;
  try {
    parsed = JSON.parse(lines[lines.length - 1] ?? '');
  } catch {
    parsed = null;
  }
  if (result.status !== 0 || parsed === null || parsed.ok !== true) {
    const code = parsed?.error?.code ?? 'ERR_PLATFORM';
    const message =
      parsed?.error?.message ??
      `Python 3 dir_fd preflight failed (exit ${result.status}; stderr: ${String(result.stderr ?? '').trim().slice(0, 300)})`;
    cachedPreflightError = new FsOpError(
      code === 'ERR_PLATFORM' ? 'ERR_PLATFORM' : code,
      `Descriptor-pinned filesystem support is required: ${message}`,
    );
    throw cachedPreflightError;
  }
  cachedPreflight = parsed;
  return cachedPreflight;
}

function pipeFd(stream, name) {
  const fd = stream?._handle?.fd ?? stream?.fd;
  if (typeof fd !== 'number' || fd < 0) {
    throw new FsOpError(
      'ERR_PLATFORM',
      `Node did not expose a synchronous ${name} pipe descriptor for the Python dir_fd broker; refusing to fall back to path-based traversal`,
    );
  }
  return fd;
}

export class DirFdBroker {
  constructor() {
    preflightDirFd();
    this.child = spawn(PYTHON_BIN, ['-u', BROKER_PATH], {
      stdio: ['pipe', 'pipe', 'ignore'],
      windowsHide: true,
    });
    if (this.child.error) {
      throw new FsOpError('ERR_PLATFORM', `could not start Python dir_fd broker (${this.child.error.code ?? 'error'})`);
    }
    this.inFd = pipeFd(this.child.stdin, 'stdin');
    this.outFd = pipeFd(this.child.stdout, 'stdout');
    this.nextId = 1;
    this.readBuffer = Buffer.alloc(0);
    this.closed = false;
    this.pid = this.child.pid;
  }

  call(op, params = {}) {
    if (this.closed) throw new FsOpError('ERR_BROKER', 'dir_fd broker is already closed');
    const id = this.nextId;
    this.nextId += 1;
    const line = Buffer.from(`${JSON.stringify({ id, op, ...params })}\n`, 'utf8');
    this.#writeAll(line);
    const deadline = Date.now() + CALL_TIMEOUT_MS;
    for (;;) {
      const newline = this.readBuffer.indexOf(0x0a);
      if (newline !== -1) {
        const text = this.readBuffer.subarray(0, newline).toString('utf8');
        this.readBuffer = this.readBuffer.subarray(newline + 1);
        let response;
        try {
          response = JSON.parse(text);
        } catch {
          throw new FsOpError('ERR_BROKER', 'dir_fd broker returned invalid JSON');
        }
        if (!validateBrokerResponse(response)) {
          throw new FsOpError('ERR_BROKER', 'dir_fd broker returned a non-object response');
        }
        if (response.id !== id) {
          throw new FsOpError('ERR_BROKER', 'dir_fd broker response id mismatch');
        }
        if (response.ok !== true) {
          const code = typeof response.error?.code === 'string' ? response.error.code : 'ERR_BROKER';
          const message = sanitizeDiagnostic(
            typeof response.error?.message === 'string' ? response.error.message : 'dir_fd broker operation failed',
          );
          throw new FsOpError(code, message);
        }
        if (!Object.prototype.hasOwnProperty.call(response, 'result')) {
          throw new FsOpError('ERR_BROKER', 'dir_fd broker response is missing result');
        }
        return response.result;
      }
      if (Date.now() > deadline) {
        throw new FsOpError('ERR_BROKER', `dir_fd broker operation ${op} timed out`);
      }
      const chunk = Buffer.allocUnsafe(65536);
      let count = 0;
      try {
        count = fs.readSync(this.outFd, chunk, 0, chunk.length, null);
      } catch (error) {
        if (error && typeof error === 'object' && (error.code === 'EAGAIN' || error.code === 'EINTR')) {
          sleep(1);
          continue;
        }
        throw new FsOpError('ERR_BROKER', `dir_fd broker read failed (${error?.code ?? 'error'})`);
      }
      if (count === 0) {
        throw new FsOpError('ERR_BROKER', 'dir_fd broker exited unexpectedly');
      }
      this.readBuffer = this.readBuffer.length === 0
        ? Buffer.from(chunk.subarray(0, count))
        : Buffer.concat([this.readBuffer, chunk.subarray(0, count)]);
    }
  }

  #writeAll(buffer) {
    let offset = 0;
    const deadline = Date.now() + CALL_TIMEOUT_MS;
    while (offset < buffer.length) {
      let written = 0;
      try {
        written = fs.writeSync(this.inFd, buffer, offset, buffer.length - offset);
      } catch (error) {
        if (error && typeof error === 'object' && (error.code === 'EAGAIN' || error.code === 'EINTR')) {
          if (Date.now() > deadline) throw new FsOpError('ERR_BROKER', 'dir_fd broker write timed out');
          sleep(1);
          continue;
        }
        throw new FsOpError('ERR_BROKER', `dir_fd broker write failed (${error?.code ?? 'error'})`);
      }
      if (written <= 0) {
        if (Date.now() > deadline) throw new FsOpError('ERR_BROKER', 'dir_fd broker write made no progress');
        sleep(1);
        continue;
      }
      offset += written;
    }
  }

  close() {
    if (this.closed) return;
    this.closed = true;
    try {
      // Best effort shutdown notification; do not throw during cleanup.
      const line = `${JSON.stringify({ id: this.nextId, op: 'shutdown' })}\n`;
      fs.writeSync(this.inFd, Buffer.from(line, 'utf8'));
    } catch {
      // broker may already be gone
    }
    try {
      // Detach Node's stream watchers before destroying the pipes so no
      // asynchronous EBADF/read error is emitted after synchronous shutdown.
      this.child.stdin.on('error', () => {});
      this.child.stdout.on('error', () => {});
      this.child.stdin.destroy();
      this.child.stdout.destroy();
    } catch {
      // ignore cleanup failures
    }
    try {
      if (this.child.pid !== undefined) {
        this.child.kill('SIGTERM');
      }
      this.child.unref();
    } catch {
      // ignore cleanup failures
    }
  }

  // ---- typed operation wrappers ----
  openRoot(path) {
    return this.call('open_root', { path });
  }

  openDir(path) {
    return this.call('open_dir', { path });
  }

  closeHandle(handle) {
    return this.call('close', { handle });
  }

  statPath(path) {
    return this.call('stat_path', { path });
  }

  statPathBuf(pathBuf) {
    return this.call('stat_path', { path_b64: pathBuf.toString('base64') });
  }

  statAt(handle, nameBuf) {
    return this.call('stat_at', { handle, name_b64: nameBuf.toString('base64') });
  }

  snapshotDir(handle) {
    const result = this.call('snapshot_dir', { handle });
    return result.entries.map((entry) => ({
      ...entry,
      nameBuf: Buffer.from(entry.name_b64, 'base64'),
    }));
  }

  lstatMany(handle, nameBufs) {
    return this.call('lstat_many', {
      handle,
      names_b64: nameBufs.map((buf) => buf.toString('base64')),
    }).stats;
  }

  openDirAt(handle, nameBuf, expectedStat = null) {
    return this.call('open_dir_at', {
      handle,
      name_b64: nameBuf.toString('base64'),
      expected_dev: expectedStat?.dev ?? null,
      expected_ino: expectedStat?.ino ?? null,
    });
  }

  hashFiles(handle, entries, capBytes) {
    return this.call('hash_files', {
      handle,
      cap_bytes: capBytes,
      entries: entries.map((entry) => ({
        name_b64: entry.nameBuf.toString('base64'),
        dev: entry.dev ?? null,
        ino: entry.ino ?? null,
        size: entry.size ?? null,
        mtime_ns: entry.mtime_ns ?? null,
        ctime_ns: entry.ctime_ns ?? null,
        type: entry.type ?? null,
        want_text: entry.wantText === true,
        want_head: entry.wantHead === true,
      })),
    }).results;
  }

  renameAtChecked(srcHandle, srcNameBuf, dstHandle, dstNameBuf, expectedStat = null, expectDst = null) {
    return this.call('rename_at_checked', {
      src_handle: srcHandle,
      dst_handle: dstHandle,
      src_name_b64: srcNameBuf.toString('base64'),
      dst_name_b64: dstNameBuf.toString('base64'),
      expected_dev: expectedStat?.dev ?? null,
      expected_ino: expectedStat?.ino ?? null,
      expect_dst: expectDst,
    });
  }

  renameAt(srcHandle, srcNameBuf, dstHandle, dstNameBuf) {
    return this.call('rename_at', {
      src_handle: srcHandle,
      dst_handle: dstHandle,
      src_name_b64: srcNameBuf.toString('base64'),
      dst_name_b64: dstNameBuf.toString('base64'),
    });
  }

  unlinkAt(handle, nameBuf) {
    return this.call('unlink_at', { handle, name_b64: nameBuf.toString('base64') });
  }

  rmdirAt(handle, nameBuf) {
    return this.call('rmdir_at', { handle, name_b64: nameBuf.toString('base64') });
  }

  linkAt(srcHandle, srcNameBuf, dstHandle, dstNameBuf) {
    return this.call('link_at', {
      src_handle: srcHandle,
      dst_handle: dstHandle,
      src_name_b64: srcNameBuf.toString('base64'),
      dst_name_b64: dstNameBuf.toString('base64'),
    });
  }

  writeNewAt(handle, nameBuf, contentBuf, mode = 0o644) {
    return this.call('write_new_at', {
      handle,
      name_b64: nameBuf.toString('base64'),
      content_b64: contentBuf.toString('base64'),
      mode,
    });
  }

  readFileAt(handle, nameBuf, { expectedStat = null, maxBytes = 1024 * 1024 } = {}) {
    const result = this.call('read_file_at', {
      handle,
      name_b64: nameBuf.toString('base64'),
      expected_dev: expectedStat?.dev ?? null,
      expected_ino: expectedStat?.ino ?? null,
      max_bytes: maxBytes,
    });
    return {
      bytes: result.bytes,
      sha256: result.sha256,
      content: Buffer.from(result.content_b64, 'base64'),
      stat: result.stat,
    };
  }

  fsyncDir(handle) {
    return this.call('fsync_dir', { handle });
  }
}

/** Runs fn(broker) with a broker that is always closed afterwards. */
export function withBroker(fn) {
  const broker = new DirFdBroker();
  try {
    return fn(broker);
  } finally {
    broker.close();
  }
}
