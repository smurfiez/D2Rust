#!/usr/bin/env node
// Bundle-atomic publication with rollback for the Cloudflare Pages static
// build produced by `tools/cloudflare-pages/build.sh`.
//
// All filesystem operations use `tools/cloudflare-pages/fsbroker.py` through
// `fsdirfd.mjs`: the repository `artifacts` directory is opened once with
// O_DIRECTORY|O_NOFOLLOW and its dev:ino identity checked against the initial
// lstat/realpath; every later stat/list/open/write/rename/link/unlink/rmdir is
// relative to that pinned directory file descriptor (`dir_fd=`). A pathname
// redirect or symlink replacement of `<repo>/artifacts` or its children can
// therefore never redirect a mutation to an unrelated tree. The original
// artifacts pathname identity is additionally revalidated after each hook and
// before/after critical mutations so a persistent redirect fails before
// publication (and rolls back under the pinned directory).
//
// The staged bundle is validated completely before publication, its complete
// directory is renamed into `artifacts/pages` (previous pages kept as an owned
// backup), the full checker re-runs on the pinned published directory handle,
// and only then is the size report installed atomically. Any failure before
// commit restores previous pages and report inode/content (or prior absence on
// a first build); report/directory leaf replacements are cleared safely
// without following symlink targets or deleting unrelated content. The
// previous report is guarded by an owned hard link created before hooks, and
// strict expected dev:ino/SHA-256 checks reject a replaced report file.
//
// There is no deployment, account, token, Cloudflare configuration, network
// access or media handling here. Unsupported platforms/languages fail with a
// typed ERR_PLATFORM error from the broker preflight; there is no fallback to
// path-based traversal.
//
// Usage: node tools/cloudflare-pages/publish.mjs <absolute-stage-dir> <wasm-opt-version>

import { createHash, randomBytes } from 'node:crypto';
import { realpathSync } from 'node:fs';
import { basename, dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import {
  CheckError,
  REQUIRED_ENTRIES,
  checkOpenedRoot,
  resolvePinnedReference,
  safeDisplay,
} from './check-size.mjs';
import { DirFdBroker, FsOpError } from './fsdirfd.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
/** Repository root derived from this module's location. */
export const DEFAULT_REPO_ROOT = resolve(HERE, '..', '..');
const REPORT_BASENAME = 'cloudflare-pages-size-report.json';
const PAGES_NAME = 'pages';
const ALLOWED_PAGE_FILES = new Set([
  REQUIRED_ENTRIES.html,
  REQUIRED_ENTRIES.js,
  REQUIRED_ENTRIES.wasm,
  'd2s_web.d.ts',
  'd2s_web_bg.wasm.d.ts',
]);
const REQUIRED_PAGE_FILES = [REQUIRED_ENTRIES.html, REQUIRED_ENTRIES.js, REQUIRED_ENTRIES.wasm];
const VERSION_PATTERN = /^[A-Za-z0-9 .()_+:-]{1,96}$/;
const REPORT_READ_MAX_BYTES = 4 * 1024 * 1024;

function fsCode(error) {
  return error && typeof error.code === 'string' ? error.code : 'IO error';
}

function sha256Buffer(buf) {
  return createHash('sha256').update(buf).digest('hex');
}

function identityParts(identity) {
  const text = String(identity);
  const colon = text.indexOf(':');
  if (colon <= 0) return null;
  return { dev: text.slice(0, colon), ino: text.slice(colon + 1) };
}

function expectedStatFromIdentity(identity) {
  const parts = identityParts(identity);
  if (parts === null) throw new CheckError('ERR_PUBLISH_PATH', 'invalid recorded directory/file identity');
  return parts;
}

function expectedFromStat(stat) {
  if (!stat || stat.dev === undefined || stat.ino === undefined) {
    throw new CheckError('ERR_PUBLISH_PATH', 'missing expected entry identity');
  }
  return { dev: stat.dev, ino: stat.ino };
}

function bufferName(text) {
  return Buffer.from(text, 'utf8');
}

function safeNameFromBuffer(nameBuf) {
  try {
    return nameBuf.toString('utf8');
  } catch {
    return null;
  }
}

function uniqueNameAt(broker, parentHandle, prefix, suffix = '') {
  for (let attempt = 0; attempt < 64; attempt += 1) {
    const name = `${prefix}${process.pid}-${randomBytes(8).toString('hex')}${suffix}`;
    const nameBuf = bufferName(name);
    let stat;
    try {
      stat = broker.statAt(parentHandle, nameBuf);
    } catch {
      stat = { type: 'error' };
    }
    if (stat.type === 'missing') return { name, nameBuf };
  }
  throw new CheckError('ERR_PUBLISH_PATH', `could not allocate a unique ${prefix} entry inside pinned artifacts`);
}

function statOrThrow(broker, handle, nameBuf, label) {
  try {
    return broker.statAt(handle, nameBuf);
  } catch (error) {
    throw new CheckError('ERR_PUBLISH_PATH', `${label} could not be inspected (${fsCode(error)})`);
  }
}

/**
 * Validates a flat static bundle directory already opened as `handle`:
 * entries must be regular files (no symlinks/directories) from the allowlist,
 * including the three required entry files. Never removes anything.
 */
function assertFlatBundleDirHandle(broker, handle, expectedIdentity, label) {
  let entries;
  try {
    entries = broker.snapshotDir(handle);
  } catch (error) {
    throw new CheckError('ERR_PUBLISH_PATH', `${label} could not be read (${fsCode(error)})`);
  }
  const seen = new Set();
  for (const entry of entries) {
    const nameBuf = entry.nameBuf;
    const text = safeNameFromBuffer(nameBuf);
    if (text === null || !ALLOWED_PAGE_FILES.has(text)) {
      throw new CheckError(
        'ERR_PUBLISH_PATH',
        `${label} contains an unexpected entry ${safeDisplay(text ?? nameBuf.toString('latin1'))}; refusing to replace or remove it (remove it manually)`,
      );
    }
    if (entry.type === 'symlink') {
      throw new CheckError(
        'ERR_PUBLISH_PATH',
        `${label} entry ${safeDisplay(text)} must be a regular file (no symlinks or directories)`,
      );
    }
    if (entry.type !== 'file') {
      throw new CheckError(
        'ERR_PUBLISH_PATH',
        `${label} entry ${safeDisplay(text)} must be a regular file (no symlinks or directories)`,
      );
    }
    seen.add(text);
  }
  for (const required of REQUIRED_PAGE_FILES) {
    if (!seen.has(required)) {
      throw new CheckError('ERR_PUBLISH_PATH', `${label} is missing required static file ${required}`);
    }
  }
  if (expectedIdentity !== undefined && expectedIdentity !== null) {
    void expectedIdentity;
  }
  return entries;
}

/**
 * Clears an untrusted leaf at `nameBuf` relative to pinned `parentHandle`
 * without following symlink targets: symlinks are unlinked (link only);
 * any other entry (regular file/dir/other) is renamed to an owned
 * `.pages-quarantine.*` entry inside the pinned directory for inspection.
 * Returns the quarantine name (or null when there was nothing/unlinked).
 */
function clearOrQuarantineLeaf(broker, parentHandle, nameBuf, rollbackErrors = null) {
  let existing;
  try {
    existing = broker.statAt(parentHandle, nameBuf);
  } catch (error) {
    if (rollbackErrors) rollbackErrors.push(`unexpected entry could not be inspected (${fsCode(error)})`);
    return null;
  }
  if (existing.type === 'missing') return null;
  if (existing.type === 'symlink') {
    try {
      broker.unlinkAt(parentHandle, nameBuf);
      return null;
    } catch (error) {
      if (rollbackErrors) rollbackErrors.push(`symlink leaf could not be unlinked (${fsCode(error)})`);
      return null;
    }
  }
  try {
    const quarantine = uniqueNameAt(broker, parentHandle, '.pages-quarantine.');
    broker.renameAtChecked(
      parentHandle,
      nameBuf,
      parentHandle,
      quarantine.nameBuf,
      expectedFromStat(existing),
    );
    return quarantine.name;
  } catch (error) {
    if (rollbackErrors) rollbackErrors.push(`unexpected entry could not be quarantined (${fsCode(error)})`);
    return null;
  }
}

/**
 * Removes only an owned backup directory relative to pinned `parentHandle`
 * whose name has an allowed prefix and which contains exclusively allowlisted
 * regular files. Never follows symlinks.
 */
function safeRemoveOwnedDirAt(broker, parentHandle, dirNameBuf, allowedPrefixes) {
  const stat = broker.statAt(parentHandle, dirNameBuf);
  if (stat.type === 'missing') return;
  if (stat.type !== 'dir') {
    throw new CheckError('ERR_PUBLISH_CLEANUP', 'owned backup path is not a real directory; refusing removal');
  }
  const name = safeNameFromBuffer(dirNameBuf);
  if (name === null || !allowedPrefixes.some((prefix) => name.startsWith(prefix))) {
    throw new CheckError('ERR_PUBLISH_CLEANUP', 'refusing to remove a path outside owned artifacts backups');
  }
  let childHandle = null;
  try {
    let opened;
    try {
      opened = broker.openDirAt(parentHandle, dirNameBuf, expectedFromStat(stat));
    } catch (error) {
      throw new CheckError('ERR_PUBLISH_CLEANUP', `owned backup directory could not be opened safely (${fsCode(error)})`);
    }
    childHandle = opened.handle;
    const entries = broker.snapshotDir(childHandle);
    for (const entry of entries) {
      const entryName = safeNameFromBuffer(entry.nameBuf);
      if (entryName === null || !ALLOWED_PAGE_FILES.has(entryName)) {
        throw new CheckError(
          'ERR_PUBLISH_CLEANUP',
          `refusing to remove owned backup containing unexpected entry ${safeDisplay(entryName ?? entry.nameBuf.toString('latin1'))}`,
        );
      }
      if (entry.type !== 'file') {
        throw new CheckError(
          'ERR_PUBLISH_CLEANUP',
          `refusing to remove non-regular backup entry ${safeDisplay(entryName)}`,
        );
      }
      broker.unlinkAt(childHandle, entry.nameBuf);
    }
    broker.closeHandle(childHandle);
    childHandle = null;
    broker.rmdirAt(parentHandle, dirNameBuf);
  } finally {
    if (childHandle !== null) {
      try {
        broker.closeHandle(childHandle);
      } catch {
        // ignore close failure during cleanup
      }
    }
  }
}

function reportFromViolations(result, code, message) {
  const details = (result?.violations ?? [])
    .slice(0, 8)
    .map((violation) => `${violation.code} ${violation.relativePath ?? '-'}: ${violation.message}`)
    .join('; ');
  const failure = new CheckError(code, details === '' ? message : `${message} (${details})`);
  failure.report = result?.report ?? null;
  return failure;
}

/**
 * Publishes a complete staged static bundle to `<repo>/artifacts/pages` and
 * installs `<repo>/artifacts/cloudflare-pages-size-report.json` only after the
 * final gate succeeds on the pinned published directory handle. On any error
 * before commit, both the previous published bundle and the previous size
 * report are restored (or left absent when they did not exist).
 *
 * `hooks` are programmatic test seams only (never read from CLI args or the
 * environment). Supported hooks: beforePagesSwap, beforeNewPagesRename,
 * afterPagesSwap, beforeReportRename, afterReportRename; plus
 * `failNewPagesRename` and `failReportRename` booleans for deterministic
 * failure injection. Hooks that throw trigger the normal rollback path.
 */
export function publishBundle(options = {}) {
  const repoRootArg = options.repoRoot ?? DEFAULT_REPO_ROOT;
  if (typeof repoRootArg !== 'string' || repoRootArg.length === 0 || repoRootArg.includes('\0')) {
    throw new CheckError('ERR_ARGS', 'repoRoot must be a non-empty path');
  }
  const wasmOptVersion = options.wasmOptVersion ?? null;
  if (
    wasmOptVersion !== null &&
    (typeof wasmOptVersion !== 'string' || !VERSION_PATTERN.test(wasmOptVersion))
  ) {
    throw new CheckError('ERR_ARGS', 'wasmOptVersion must be a short printable diagnostic string without paths');
  }
  const hooks = options.hooks ?? {};
  const hook = (name, payload) => {
    if (typeof hooks[name] === 'function') hooks[name](payload);
  };

  let repoReal;
  try {
    repoReal = realpathSync(resolve(repoRootArg));
  } catch {
    throw new CheckError('ERR_PUBLISH_PATH', 'repository root could not be resolved');
  }
  // Resolve the exact pinned toolchain reference once for both the staged and
  // final gates (tracked bootstrap HTML + fresh wasm-bindgen 0.2.130 output
  // from the raw cargo wasm). Failure here aborts before any publication
  // mutation; no path/host string enters the report.
  const pinnedRef = resolvePinnedReference({
    repoRoot: repoReal,
    rawWasm: options.rawWasm,
    bindgen: options.bindgen,
  });

  const artifactsPath = join(repoReal, 'artifacts');
  const stageArg = options.stageDir;
  if (typeof stageArg !== 'string' || stageArg.length === 0 || stageArg.includes('\0')) {
    throw new CheckError('ERR_ARGS', 'stageDir must be an absolute staged bundle path');
  }
  const stageCandidate = resolve(stageArg);
  const stageBasename = basename(stageCandidate);
  if (!stageBasename.startsWith('.pages-stage.')) {
    throw new CheckError(
      'ERR_PUBLISH_PATH',
      'stageDir must be an owned artifacts/.pages-stage.* staging directory',
    );
  }
  if (stageBasename === PAGES_NAME || stageBasename.includes('/') || stageBasename.includes('\\')) {
    throw new CheckError('ERR_PUBLISH_PATH', 'invalid staged bundle name');
  }

  const broker = new DirFdBroker();
  const handle = (() => {
    try {
      const opened = broker.openRoot(artifactsPath);
      if (opened.real !== artifactsPath || opened.real !== join(repoReal, 'artifacts')) {
        throw new CheckError('ERR_PUBLISH_PATH', 'repository artifacts directory resolves outside the repository');
      }
      return opened;
    } catch (error) {
      broker.close();
      if (error instanceof CheckError) throw error;
      throw new CheckError(
        error?.code ?? 'ERR_PUBLISH_PATH',
        `repository artifacts directory could not be pinned safely (${error?.message ?? 'error'})`,
      );
    }
  })();

  try {
    const artifactsHandle = handle.handle;
    const artifactsIdentity = handle.identity;
    const artifactsReal = handle.real;
    const artifactsAncestors = Array.isArray(handle.ancestors) ? handle.ancestors : [];
    const stageNameBuf = bufferName(stageBasename);
    const pagesNameBuf = bufferName(PAGES_NAME);
    const reportNameBuf = bufferName(REPORT_BASENAME);

    const verifyAncestors = () => {
      for (const ancestor of artifactsAncestors) {
        const pathBuf = Buffer.from(ancestor.path_b64, 'base64');
        const ancSt = broker.statPathBuf(pathBuf);
        if (ancSt.type !== 'dir' || ancSt.identity !== ancestor.identity) {
          return false;
        }
      }
      return true;
    };
    const revalidateParent = () => {
      const st = broker.statPath(artifactsPath);
      if (st.type !== 'dir' || st.identity !== artifactsIdentity || !verifyAncestors()) {
        throw new CheckError(
          'ERR_PUBLISH_PATH',
          'repository artifacts directory or an ancestor was replaced or redirected during publication; refusing to continue',
        );
      }
    };

    // The staged bundle must be the owned artifacts-relative directory; an
    // external path with a matching basename must never select another tree.
    let stageParentReal;
    try {
      stageParentReal = realpathSync(dirname(stageCandidate));
    } catch {
      broker.closeHandle(artifactsHandle);
      throw new CheckError('ERR_PUBLISH_PATH', 'staged bundle parent directory could not be resolved');
    }
    if (stageParentReal !== artifactsReal) {
      broker.closeHandle(artifactsHandle);
      throw new CheckError(
        'ERR_PUBLISH_PATH',
        'staged bundle must live directly inside the validated repository artifacts directory',
      );
    }

    const leafMatches = (nameBuf, identity, type) => {
      let st;
      try {
        st = broker.statAt(artifactsHandle, nameBuf);
      } catch {
        return false;
      }
      return st.type === type && st.identity === identity;
    };

    revalidateParent();

    // Open and validate the staged bundle relative to the pinned artifacts fd.
    const stageStatAt = statOrThrow(broker, artifactsHandle, stageNameBuf, 'staged bundle');
    if (stageStatAt.type !== 'dir') {
      throw new CheckError(
        'ERR_PUBLISH_PATH',
        'stageDir must be an owned artifacts/.pages-stage.* real directory, not a symlink or file',
      );
    }
    let stageOpen;
    try {
      stageOpen = broker.openDirAt(artifactsHandle, stageNameBuf, expectedFromStat(stageStatAt));
    } catch (error) {
      throw new CheckError(
        'ERR_PUBLISH_PATH',
        `staged bundle could not be opened relative to its pinned parent (${fsCode(error)})`,
      );
    }
    const stageHandle = stageOpen.handle;
    const stageIdentity = stageOpen.stat.identity;
    const stageStat = stageOpen.stat;
    assertFlatBundleDirHandle(broker, stageHandle, stageIdentity, 'staged bundle');

    // Full pre-publication gate on the staged bundle through the pinned stage
    // handle. Nothing has been altered yet; failure leaves prior publication
    // and report untouched.
    const stageResult = checkOpenedRoot({
      broker,
      rootHandle: stageHandle,
      rootIdentity: stageIdentity,
      rootPath: join(artifactsReal, stageBasename),
      revalidateRoot: () => {
        const parentSt = broker.statPath(artifactsPath);
        if (parentSt.type !== 'dir' || parentSt.identity !== artifactsIdentity || !verifyAncestors()) {
          return {
            ok: false,
            code: 'ERR_ROOT_CHANGED',
            message: 'repository artifacts directory path or an ancestor was replaced or redirected during staged gate',
          };
        }
        if (!leafMatches(stageNameBuf, stageIdentity, 'dir')) {
          return {
            ok: false,
            code: 'ERR_ROOT_CHANGED',
            message: 'staged bundle pathname identity changed during staged gate',
          };
        }
        return { ok: true };
      },
      hooks: {},
      warnBytes: null,
      wasmOptVersion,
      pinnedRef,
    });
    if (!stageResult.withinLimit) {
      throw reportFromViolations(
        stageResult,
        'ERR_PUBLISH_STAGE_GATE',
        'staged static asset bundle failed the per-file budget/entry gate; published output was not modified',
      );
    }

    // Pre-publication destination checks relative to the pinned artifacts fd.
    let previousPagesStat = null;
    const pagesStatAtStart = statOrThrow(broker, artifactsHandle, pagesNameBuf, 'existing artifacts/pages');
    if (pagesStatAtStart.type !== 'missing') {
      if (pagesStatAtStart.type !== 'dir') {
        throw new CheckError(
          'ERR_PUBLISH_PATH',
          'existing artifacts/pages must be a real directory, not a symlink or file',
        );
      }
      let prevOpen;
      try {
        prevOpen = broker.openDirAt(artifactsHandle, pagesNameBuf, expectedFromStat(pagesStatAtStart));
      } catch (error) {
        throw new CheckError('ERR_PUBLISH_PATH', `existing artifacts/pages could not be opened safely (${fsCode(error)})`);
      }
      try {
        assertFlatBundleDirHandle(broker, prevOpen.handle, prevOpen.stat.identity, 'existing artifacts/pages');
      } finally {
        try {
          broker.closeHandle(prevOpen.handle);
        } catch {
          // ignore close failure after validation
        }
      }
      previousPagesStat = prevOpen.stat;
    }
    const pagesExist = previousPagesStat !== null;
    const previousPagesIdentity = pagesExist ? previousPagesStat.identity : null;

    // Previous size report: capture exact identity/content/mode and guard it
    // with an owned hard link before any hook runs.
    const reportStatAtStart = statOrThrow(broker, artifactsHandle, reportNameBuf, 'size report target');
    let previousReportIdentity = null;
    let previousReportSha = null;
    let previousReportMode = null;
    let previousReportStat = null;
    if (reportStatAtStart.type !== 'missing') {
      if (reportStatAtStart.type !== 'file') {
        throw new CheckError(
          'ERR_JSON_PATH',
          'size report target must not be a symlink or non-regular entry',
        );
      }
      let read;
      try {
        read = broker.readFileAt(artifactsHandle, reportNameBuf, {
          expectedStat: expectedFromStat(reportStatAtStart),
          maxBytes: REPORT_READ_MAX_BYTES,
        });
      } catch (error) {
        throw new CheckError('ERR_JSON_PATH', `previous size report could not be verified (${fsCode(error)})`);
      }
      if (read.stat.identity !== reportStatAtStart.identity) {
        throw new CheckError('ERR_JSON_PATH', 'previous size report identity changed during verification');
      }
      previousReportIdentity = reportStatAtStart.identity;
      previousReportSha = read.sha256;
      previousReportMode = read.stat.mode & 0o777;
      previousReportStat = reportStatAtStart;
    }

    let reportGuardName = null;
    let reportGuardBuf = null;
    if (previousReportIdentity !== null) {
      const guard = uniqueNameAt(broker, artifactsHandle, '.pages-report-guard.');
      reportGuardName = guard.name;
      reportGuardBuf = guard.nameBuf;
      try {
        broker.linkAt(artifactsHandle, reportNameBuf, artifactsHandle, reportGuardBuf);
      } catch (error) {
        throw new CheckError(
          'ERR_PUBLISH_PATH',
          `could not create the previous-report guard link (${fsCode(error)})`,
        );
      }
      const guardSt = broker.statAt(artifactsHandle, reportGuardBuf);
      if (guardSt.type !== 'file' || guardSt.identity !== previousReportIdentity) {
        try {
          broker.unlinkAt(artifactsHandle, reportGuardBuf);
        } catch {
          // own guard cleanup best effort
        }
        reportGuardName = null;
        reportGuardBuf = null;
        throw new CheckError('ERR_PUBLISH_PATH', 'previous-report guard identity did not match');
      }
    }

    let backupDirName = null;
    let backupDirBuf = null;
    let newPagesInstalled = false;
    let installedPagesIdentity = null;
    let installedPagesStat = null;
    let reportTempName = null;
    let reportTempBuf = null;
    let reportTempStat = null;
    let reportBackupName = null;
    let reportBackupBuf = null;
    let reportInstalled = false;
    let installedReportIdentity = null;
    let installedReportSha = null;

    const assertPagesPath = (phase) => {
      if (!leafMatches(pagesNameBuf, installedPagesIdentity, 'dir')) {
        throw new CheckError(
          'ERR_PUBLISH_TARGET',
          `artifacts/pages was replaced or moved during publication (${phase}); rolling back`,
        );
      }
    };

    const assertReportState = (phase) => {
      let st;
      try {
        st = broker.statAt(artifactsHandle, reportNameBuf);
      } catch (error) {
        throw new CheckError('ERR_JSON_PATH', `size report target could not be inspected (${fsCode(error)})`);
      }
      if (previousReportIdentity === null) {
        if (st.type !== 'missing') {
          throw new CheckError(
            'ERR_JSON_PATH',
            `size report target appeared during publication (${phase}); refusing to overwrite it`,
          );
        }
        return;
      }
      if (st.type !== 'file') {
        throw new CheckError(
          'ERR_JSON_PATH',
          'size report target must not be a symlink or non-regular entry',
        );
      }
      if (st.identity !== previousReportIdentity) {
        throw new CheckError(
          'ERR_JSON_PATH',
          'size report target identity changed during publication; previous report is preserved and the replacement was not accepted',
        );
      }
      let read;
      try {
        read = broker.readFileAt(artifactsHandle, reportNameBuf, {
          expectedStat: expectedFromStat(st),
          maxBytes: REPORT_READ_MAX_BYTES,
        });
      } catch (error) {
        throw new CheckError('ERR_JSON_PATH', `size report target could not be verified (${fsCode(error)})`);
      }
      if (read.sha256 !== previousReportSha) {
        throw new CheckError('ERR_JSON_PATH', 'size report target content changed during publication');
      }
    };

    const readInstalledReportVerified = (expectedIdentity, expectedSha, expectedMode, phase) => {
      let st;
      try {
        st = broker.statAt(artifactsHandle, reportNameBuf);
      } catch (error) {
        throw new CheckError('ERR_PUBLISH_REPORT', `installed size report could not be inspected (${fsCode(error)})`);
      }
      if (st.type !== 'file') {
        throw new CheckError('ERR_PUBLISH_REPORT', `installed size report path was replaced (${phase})`);
      }
      if (st.identity !== expectedIdentity) {
        throw new CheckError('ERR_PUBLISH_REPORT', `installed size report identity changed (${phase})`);
      }
      // Read through O_NOFOLLOW relative to the pinned directory; never read
      // through a path that could have been swapped to a symlink.
      let read;
      try {
        read = broker.readFileAt(artifactsHandle, reportNameBuf, {
          expectedStat: { dev: identityParts(expectedIdentity).dev, ino: identityParts(expectedIdentity).ino },
          maxBytes: REPORT_READ_MAX_BYTES,
        });
      } catch (error) {
        throw new CheckError('ERR_PUBLISH_REPORT', `installed size report could not be read safely (${phase}; ${fsCode(error)})`);
      }
      if (read.sha256 !== expectedSha) {
        throw new CheckError('ERR_PUBLISH_REPORT', `installed size report content changed (${phase})`);
      }
      if (expectedMode !== null && (read.stat.mode & 0o777) !== expectedMode) {
        throw new CheckError('ERR_PUBLISH_REPORT', `installed size report mode changed (${phase})`);
      }
    };

    const restoreReport = (rollbackErrors) => {
      // Remove our installed report leaf if still at the report pathname.
      if (reportInstalled) {
        try {
          const cur = broker.statAt(artifactsHandle, reportNameBuf);
          if (cur.type === 'file' && cur.identity === installedReportIdentity) {
            broker.unlinkAt(artifactsHandle, reportNameBuf);
          } else if (cur.type !== 'missing') {
            clearOrQuarantineLeaf(broker, artifactsHandle, reportNameBuf, rollbackErrors);
          }
        } catch (error) {
          rollbackErrors.push(`installed size report could not be rolled back (${fsCode(error)})`);
        }
        reportInstalled = false;
      }
      if (reportTempBuf !== null) {
        try {
          const tempSt = broker.statAt(artifactsHandle, reportTempBuf);
          if (tempSt.type !== 'missing') {
            if (
              tempSt.type === 'file' &&
              reportTempStat !== null &&
              tempSt.identity === reportTempStat.identity
            ) {
              broker.unlinkAt(artifactsHandle, reportTempBuf);
            } else {
              clearOrQuarantineLeaf(broker, artifactsHandle, reportTempBuf, rollbackErrors);
            }
          }
        } catch {
          // Owned temp cleanup best effort; publication already failed.
        }
        reportTempName = null;
        reportTempBuf = null;
        reportTempStat = null;
      }

      if (previousReportIdentity !== null) {
        const isOriginalAt = (nameBuf) => {
          try {
            const st = broker.statAt(artifactsHandle, nameBuf);
            return st.type === 'file' && st.identity === previousReportIdentity;
          } catch {
            return false;
          }
        };
        let sourceBuf = null;
        let sourceIsBackup = false;
        if (reportBackupBuf !== null && isOriginalAt(reportBackupBuf)) {
          sourceBuf = reportBackupBuf;
          sourceIsBackup = true;
        } else if (reportGuardBuf !== null && isOriginalAt(reportGuardBuf)) {
          sourceBuf = reportGuardBuf;
        }
        let current = null;
        try {
          current = broker.statAt(artifactsHandle, reportNameBuf);
        } catch {
          current = { type: 'error' };
        }
        const alreadyRestored =
          current !== null && current.type === 'file' && current.identity === previousReportIdentity;
        if (!alreadyRestored) {
          if (sourceBuf !== null) {
            try {
              if (current !== null && current.type !== 'missing') {
                clearOrQuarantineLeaf(broker, artifactsHandle, reportNameBuf, rollbackErrors);
              }
              const now = broker.statAt(artifactsHandle, reportNameBuf);
              if (now.type !== 'missing') {
                rollbackErrors.push('previous size report could not be restored because the report path is occupied');
              } else {
                broker.renameAtChecked(
                  artifactsHandle,
                  sourceBuf,
                  artifactsHandle,
                  reportNameBuf,
                  expectedStatFromIdentity(previousReportIdentity),
                );
                if (sourceIsBackup) {
                  reportBackupName = null;
                  reportBackupBuf = null;
                } else {
                  reportGuardName = null;
                  reportGuardBuf = null;
                }
                const restored = broker.statAt(artifactsHandle, reportNameBuf);
                if (restored.type !== 'file' || restored.identity !== previousReportIdentity) {
                  rollbackErrors.push('restored previous size report identity did not verify');
                } else {
                  try {
                    const readBack = broker.readFileAt(artifactsHandle, reportNameBuf, {
                      expectedStat: expectedStatFromIdentity(previousReportIdentity),
                      maxBytes: REPORT_READ_MAX_BYTES,
                    });
                    if (readBack.sha256 !== previousReportSha || (readBack.stat.mode & 0o777) !== previousReportMode) {
                      rollbackErrors.push('restored previous size report content or mode did not verify');
                    }
                  } catch (error) {
                    rollbackErrors.push(`restored previous size report could not be verified (${fsCode(error)})`);
                  }
                }
              }
            } catch (error) {
              rollbackErrors.push(`previous size report could not be restored (${fsCode(error)})`);
            }
          } else {
            rollbackErrors.push('previous size report original inode could not be located for rollback');
          }
        }
      } else {
        // First publication: prior state had no report. Clear any leaf a hook
        // may have planted so rollback returns to prior absence.
        try {
          const cur = broker.statAt(artifactsHandle, reportNameBuf);
          if (cur.type !== 'missing') {
            clearOrQuarantineLeaf(broker, artifactsHandle, reportNameBuf, rollbackErrors);
          }
        } catch (error) {
          rollbackErrors.push(`unexpected report leaf could not be cleared (${fsCode(error)})`);
        }
      }

      // Remove our guard link if it still exists and holds the original inode.
      if (reportGuardBuf !== null) {
        try {
          const guardSt = broker.statAt(artifactsHandle, reportGuardBuf);
          if (guardSt.type === 'file' && guardSt.identity === previousReportIdentity) {
            broker.unlinkAt(artifactsHandle, reportGuardBuf);
          } else if (guardSt.type !== 'missing') {
            rollbackErrors.push('previous-report guard changed unexpectedly; left in artifacts for inspection');
          }
        } catch {
          // Guard cleanup best effort; publication already failed.
        }
        reportGuardName = null;
        reportGuardBuf = null;
      }
      // Remove a redundant previous-report backup link if the original report
      // has been restored (same inode).
      if (reportBackupBuf !== null) {
        try {
          const backupSt = broker.statAt(artifactsHandle, reportBackupBuf);
          if (backupSt.type === 'file' && backupSt.identity === previousReportIdentity) {
            broker.unlinkAt(artifactsHandle, reportBackupBuf);
            reportBackupName = null;
            reportBackupBuf = null;
          } else if (backupSt.type !== 'missing') {
            rollbackErrors.push('previous size report backup changed unexpectedly; left in artifacts for inspection');
          }
        } catch {
          // backup cleanup best effort
        }
      }
    };

    const restorePages = (rollbackErrors) => {
      if (newPagesInstalled) {
        let current;
        try {
          current = broker.statAt(artifactsHandle, pagesNameBuf);
        } catch {
          current = { type: 'error' };
        }
        if (
          current.type === 'dir' &&
          installedPagesIdentity !== null &&
          current.identity === installedPagesIdentity
        ) {
          try {
            const stageNow = broker.statAt(artifactsHandle, stageNameBuf);
            if (stageNow.type === 'missing') {
              broker.renameAtChecked(
                artifactsHandle,
                pagesNameBuf,
                artifactsHandle,
                stageNameBuf,
                expectedFromStat(installedPagesStat),
              );
            } else {
              const rb = uniqueNameAt(broker, artifactsHandle, '.pages-rollback.');
              broker.renameAtChecked(
                artifactsHandle,
                pagesNameBuf,
                artifactsHandle,
                rb.nameBuf,
                expectedFromStat(installedPagesStat),
              );
              try {
                safeRemoveOwnedDirAt(broker, artifactsHandle, rb.nameBuf, ['.pages-rollback.']);
              } catch (cleanupError) {
                rollbackErrors.push(`failed new bundle retained at ${rb.name} (${cleanupError.code ?? 'error'})`);
              }
            }
          } catch (error) {
            try {
              const rb = uniqueNameAt(broker, artifactsHandle, '.pages-rollback.');
              broker.renameAtChecked(
                artifactsHandle,
                pagesNameBuf,
                artifactsHandle,
                rb.nameBuf,
                expectedFromStat(installedPagesStat),
              );
              try {
                safeRemoveOwnedDirAt(broker, artifactsHandle, rb.nameBuf, ['.pages-rollback.']);
              } catch (cleanupError) {
                rollbackErrors.push(`failed new bundle retained at ${rb.name} (${cleanupError.code ?? 'error'})`);
              }
            } catch (moveError) {
              rollbackErrors.push(`failed new bundle could not be moved out of artifacts/pages (${fsCode(moveError)})`);
            }
          }
        } else if (current.type !== 'missing') {
          // A hook replaced the installed pages leaf (symlink/other dir). Clear
          // or quarantine the leaf itself without following targets; then the
          // verified previous pages backup (if any) is restored below.
          clearOrQuarantineLeaf(broker, artifactsHandle, pagesNameBuf, rollbackErrors);
        }
        newPagesInstalled = false;
      }
      if (backupDirBuf !== null) {
        let backupInfo;
        try {
          backupInfo = broker.statAt(artifactsHandle, backupDirBuf);
        } catch {
          backupInfo = { type: 'error' };
        }
        if (backupInfo.type !== 'dir' || backupInfo.identity !== previousPagesIdentity) {
          rollbackErrors.push(`previous artifacts/pages backup is missing or changed (${backupDirName})`);
        } else {
          try {
            const occupied = broker.statAt(artifactsHandle, pagesNameBuf);
            if (occupied.type !== 'missing') {
              clearOrQuarantineLeaf(broker, artifactsHandle, pagesNameBuf, rollbackErrors);
            }
            const after = broker.statAt(artifactsHandle, pagesNameBuf);
            if (after.type !== 'missing') {
              rollbackErrors.push('artifacts/pages is occupied by an unknown entry; previous backup retained');
            } else {
              broker.renameAtChecked(
                artifactsHandle,
                backupDirBuf,
                artifactsHandle,
                pagesNameBuf,
                expectedFromStat(previousPagesStat),
              );
              const restored = broker.statAt(artifactsHandle, pagesNameBuf);
              if (restored.type !== 'dir' || restored.identity !== previousPagesIdentity) {
                rollbackErrors.push('restored previous artifacts/pages identity did not verify');
              } else {
                backupDirName = null;
                backupDirBuf = null;
              }
            }
          } catch (error) {
            rollbackErrors.push(`previous artifacts/pages could not be restored (${fsCode(error)})`);
          }
        }
      } else if (previousPagesIdentity === null) {
        // First publication: prior state had no pages directory.
        try {
          const cur = broker.statAt(artifactsHandle, pagesNameBuf);
          if (cur.type !== 'missing') {
            clearOrQuarantineLeaf(broker, artifactsHandle, pagesNameBuf, rollbackErrors);
          }
        } catch (error) {
          rollbackErrors.push(`unexpected pages leaf could not be cleared (${fsCode(error)})`);
        }
      }
    };

    try {
      hook('beforePagesSwap');
      revalidateParent();
      if (pagesExist) {
        if (!leafMatches(pagesNameBuf, previousPagesIdentity, 'dir')) {
          throw new CheckError(
            'ERR_PUBLISH_TARGET',
            'existing artifacts/pages changed while preparing publication; previous publication preserved',
          );
        }
      } else {
        const appeared = broker.statAt(artifactsHandle, pagesNameBuf);
        if (appeared.type !== 'missing') {
          throw new CheckError('ERR_PUBLISH_TARGET', 'artifacts/pages appeared during publication before swap');
        }
      }
      assertReportState('before-pages-swap');

      if (pagesExist) {
        const backup = uniqueNameAt(broker, artifactsHandle, '.pages-prev.');
        backupDirName = backup.name;
        backupDirBuf = backup.nameBuf;
        broker.renameAtChecked(
          artifactsHandle,
          pagesNameBuf,
          artifactsHandle,
          backupDirBuf,
          expectedFromStat(previousPagesStat),
        );
        const backupInfo = broker.statAt(artifactsHandle, backupDirBuf);
        if (backupInfo.type !== 'dir' || backupInfo.identity !== previousPagesIdentity) {
          try {
            broker.renameAtChecked(
              artifactsHandle,
              backupDirBuf,
              artifactsHandle,
              pagesNameBuf,
              expectedFromStat(previousPagesStat),
            );
          } catch {
            // fall through to error
          }
          backupDirName = null;
          backupDirBuf = null;
          throw new CheckError(
            'ERR_PUBLISH_TARGET',
            'existing artifacts/pages changed while preparing publication; previous publication preserved',
          );
        }
      }

      hook('beforeNewPagesRename');
      revalidateParent();
      {
        const occupied = broker.statAt(artifactsHandle, pagesNameBuf);
        if (occupied.type !== 'missing') {
          throw new CheckError(
            'ERR_PUBLISH_TARGET',
            'artifacts/pages is unexpectedly occupied before installing the new bundle; refusing to overwrite it',
          );
        }
        if (!leafMatches(stageNameBuf, stageIdentity, 'dir')) {
          throw new CheckError(
            'ERR_PUBLISH_TARGET',
            'staged bundle changed or disappeared before installation; refusing to publish it',
          );
        }
      }
      if (hooks.failNewPagesRename === true) {
        throw new CheckError('ERR_PUBLISH_INJECTED', 'injected failure before renaming staged bundle into artifacts/pages');
      }
      revalidateParent();
      broker.renameAtChecked(
        artifactsHandle,
        stageNameBuf,
        artifactsHandle,
        pagesNameBuf,
        expectedFromStat(stageStat),
      );
      newPagesInstalled = true;
      const installedSt = broker.statAt(artifactsHandle, pagesNameBuf);
      if (installedSt.type !== 'dir' || installedSt.identity !== stageIdentity) {
        throw new CheckError('ERR_PUBLISH_TARGET', 'installed artifacts/pages identity did not match the staged bundle');
      }
      installedPagesIdentity = stageIdentity;
      installedPagesStat = installedSt;

      broker.fsyncDir(artifactsHandle);

      hook('afterPagesSwap');
      revalidateParent();
      assertPagesPath('after-pages-swap');

      // Final gate on the actual installed pages handle (pinned to the
      // published directory inode) with parent/leaf pathname identity checked
      // at every checkpoint. The resulting report hash list binds to the
      // installed directory; a hook that moves/replaces pages before report
      // installation is detected before any report rename.
      const finalResult = checkOpenedRoot({
        broker,
        rootHandle: stageHandle,
        rootIdentity: stageIdentity,
        rootPath: join(artifactsReal, PAGES_NAME),
        revalidateRoot: () => {
          const parentSt = broker.statPath(artifactsPath);
          if (parentSt.type !== 'dir' || parentSt.identity !== artifactsIdentity || !verifyAncestors()) {
            return {
              ok: false,
              code: 'ERR_ROOT_CHANGED',
              message: 'repository artifacts directory path or an ancestor was replaced or redirected during final gate',
            };
          }
          if (!leafMatches(pagesNameBuf, installedPagesIdentity, 'dir')) {
            return {
              ok: false,
              code: 'ERR_ROOT_CHANGED',
              message: 'artifacts/pages pathname identity changed during final gate',
            };
          }
          return { ok: true };
        },
        hooks: {},
        warnBytes: null,
        wasmOptVersion,
        pinnedRef,
      });
      if (!finalResult.withinLimit) {
        throw reportFromViolations(
          finalResult,
          'ERR_PUBLISH_FINAL_GATE',
          'published static asset bundle failed the per-file budget/entry gate; rolling back',
        );
      }

      const reportText = `${JSON.stringify(finalResult.report, null, 2)}\n`;
      const reportContent = Buffer.from(reportText, 'utf8');
      const reportHash = sha256Buffer(reportContent);
      revalidateParent();
      const temp = uniqueNameAt(broker, artifactsHandle, '.pages-report.', '.tmp');
      reportTempName = temp.name;
      reportTempBuf = temp.nameBuf;
      let written;
      try {
        written = broker.writeNewAt(artifactsHandle, reportTempBuf, reportContent, 0o644);
      } catch (error) {
        throw new CheckError('ERR_JSON_PATH', `size report could not be written safely (${fsCode(error)})`);
      }
      reportTempStat = written.stat;
      const tempStCheck = broker.statAt(artifactsHandle, reportTempBuf);
      if (tempStCheck.type !== 'file' || tempStCheck.identity !== reportTempStat.identity) {
        throw new CheckError('ERR_JSON_PATH', 'temporary size report identity did not verify after writing');
      }

      hook('beforeReportRename');
      revalidateParent();
      assertPagesPath('before-report-rename');
      assertReportState('before-report-rename');
      if (hooks.failReportRename === true) {
        throw new CheckError('ERR_PUBLISH_INJECTED', 'injected failure before installing the size report');
      }
      revalidateParent();
      assertPagesPath('before-report-install');
      assertReportState('before-report-install');

      if (previousReportIdentity !== null) {
        const backup = uniqueNameAt(broker, artifactsHandle, '.pages-report-prev.');
        reportBackupName = backup.name;
        reportBackupBuf = backup.nameBuf;
        broker.renameAtChecked(
          artifactsHandle,
          reportNameBuf,
          artifactsHandle,
          reportBackupBuf,
          expectedFromStat(previousReportStat),
        );
        const moved = broker.statAt(artifactsHandle, reportBackupBuf);
        if (moved.type !== 'file' || moved.identity !== previousReportIdentity) {
          throw new CheckError('ERR_PUBLISH_REPORT', 'previous size report changed while being backed up; restoring');
        }
        let backupRead;
        try {
          backupRead = broker.readFileAt(artifactsHandle, reportBackupBuf, {
            expectedStat: expectedFromStat(previousReportStat),
            maxBytes: REPORT_READ_MAX_BYTES,
          });
        } catch (error) {
          throw new CheckError('ERR_PUBLISH_REPORT', `previous size report backup could not be verified (${fsCode(error)})`);
        }
        if (backupRead.sha256 !== previousReportSha || (backupRead.stat.mode & 0o777) !== previousReportMode) {
          throw new CheckError('ERR_PUBLISH_REPORT', 'previous size report content or mode changed during backup');
        }
      } else {
        const stillMissing = broker.statAt(artifactsHandle, reportNameBuf);
        if (stillMissing.type !== 'missing') {
          throw new CheckError('ERR_JSON_PATH', 'size report target appeared before installation');
        }
      }
      revalidateParent();
      broker.renameAtChecked(
        artifactsHandle,
        reportTempBuf,
        artifactsHandle,
        reportNameBuf,
        expectedFromStat(reportTempStat),
      );
      reportTempName = null;
      reportTempBuf = null;
      reportInstalled = true;
      installedReportIdentity = reportTempStat.identity;
      installedReportSha = reportHash;
      readInstalledReportVerified(installedReportIdentity, reportHash, 0o644, 'after-report-install');
      broker.fsyncDir(artifactsHandle);

      hook('afterReportRename');
      revalidateParent();
      assertPagesPath('after-report-rename');
      readInstalledReportVerified(installedReportIdentity, reportHash, 0o644, 'after-report-rename-hook');
      const reportStAfter = broker.statAt(artifactsHandle, reportNameBuf);
      if (reportStAfter.type !== 'file' || reportStAfter.identity !== installedReportIdentity) {
        throw new CheckError('ERR_PUBLISH_REPORT', 'installed size report identity changed after final hook');
      }

      // Commit: clean up owned guard/backup entries after successful
      // verification. Cleanup failures are warnings, not publication failures.
      const cleanupWarnings = [];
      revalidateParent();
      if (reportGuardBuf !== null) {
        try {
          const guardSt = broker.statAt(artifactsHandle, reportGuardBuf);
          if (guardSt.type === 'file' && guardSt.identity === previousReportIdentity) {
            broker.unlinkAt(artifactsHandle, reportGuardBuf);
          } else if (guardSt.type !== 'missing') {
            cleanupWarnings.push('previous-report guard changed unexpectedly; left in artifacts for inspection');
          }
        } catch (error) {
          cleanupWarnings.push(`previous-report guard could not be removed (${fsCode(error)})`);
        }
        reportGuardName = null;
        reportGuardBuf = null;
      }
      if (reportBackupBuf !== null) {
        try {
          const backupSt = broker.statAt(artifactsHandle, reportBackupBuf);
          if (backupSt.type === 'file' && backupSt.identity === previousReportIdentity) {
            broker.unlinkAt(artifactsHandle, reportBackupBuf);
            reportBackupName = null;
            reportBackupBuf = null;
          } else if (backupSt.type !== 'missing') {
            cleanupWarnings.push('previous size report backup changed unexpectedly; left in artifacts for inspection');
          }
        } catch (error) {
          cleanupWarnings.push(`previous size report backup could not be removed (${fsCode(error)})`);
        }
      }
      if (backupDirBuf !== null) {
        try {
          safeRemoveOwnedDirAt(broker, artifactsHandle, backupDirBuf, ['.pages-prev.']);
          backupDirName = null;
          backupDirBuf = null;
        } catch (error) {
          cleanupWarnings.push(`previous pages backup could not be removed (${error.code ?? 'error'}); left in artifacts for inspection`);
        }
      }
      // Final host-path identity binding immediately before reporting success.
      revalidateParent();
      assertPagesPath('before-success-return');
      readInstalledReportVerified(installedReportIdentity, reportHash, 0o644, 'before-success-return');
      const finalReportSt = broker.statAt(artifactsHandle, reportNameBuf);
      const finalPagesSt = broker.statAt(artifactsHandle, pagesNameBuf);
      if (finalReportSt.type !== 'file' || finalReportSt.identity !== installedReportIdentity) {
        throw new CheckError('ERR_PUBLISH_REPORT', 'installed size report changed before success return');
      }
      if (finalPagesSt.type !== 'dir' || finalPagesSt.identity !== installedPagesIdentity) {
        throw new CheckError('ERR_PUBLISH_TARGET', 'artifacts/pages changed before success return');
      }
      return { report: finalResult.report, cleanupWarnings };
    } catch (error) {
      const rollbackErrors = [];
      try {
        restoreReport(rollbackErrors);
      } catch (rollbackError) {
        rollbackErrors.push(`report rollback failed (${fsCode(rollbackError)})`);
      }
      try {
        restorePages(rollbackErrors);
      } catch (rollbackError) {
        rollbackErrors.push(`pages rollback failed (${fsCode(rollbackError)})`);
      }
      if (rollbackErrors.length > 0) {
        const failure = new CheckError(
          'ERR_PUBLISH_ROLLBACK',
          `${error.message}; rollback issues: ${rollbackErrors.join('; ')}`,
        );
        failure.cause = error;
        throw failure;
      }
      throw error;
    }
  } finally {
    broker.close();
  }
}

function printFinalReport(report) {
  const lines = [];
  lines.push('cloudflare-pages publish: final gate passed');
  lines.push(
    `limit: ${report.limitBytes} bytes per file (uncompressed on-disk bytes); max files: ${report.maxFileCount}`,
  );
  lines.push(`fileCount: ${report.fileCount} totalBytes: ${report.totalBytes}`);
  for (const file of report.files) {
    lines.push(`  ${safeDisplay(file.relativePath)} ${file.bytes} bytes sha256=${file.sha256}`);
  }
  if (report.largestFile === null) {
    lines.push('largest: none');
  } else {
    lines.push(
      `largest: ${safeDisplay(report.largestFile.relativePath)} ${report.largestFile.bytes} bytes (headroom ${report.limitBytes - report.largestFile.bytes} bytes)`,
    );
  }
  lines.push(`traversalMode: ${report.traversalMode}`);
  lines.push(`rootIdentityRevalidated: ${report.rootIdentityRevalidated}`);
  lines.push(`withinLimit: ${report.withinLimit}`);
  process.stdout.write(`${lines.join('\n')}\n`);
}

/** CLI entrypoint. Returns the process exit code. */
export function main(argv) {
  const positional = [];
  let rawWasm = null;
  let bindgen = null;
  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index];
    if (arg === '--raw-wasm' || arg === '--bindgen') {
      const value = argv[index + 1];
      if (value === undefined || value === '' || value.startsWith('--') || value.includes('\0')) {
        process.stderr.write(
          'cloudflare-pages publish: usage: node tools/cloudflare-pages/publish.mjs <absolute-stage-dir> <wasm-opt-version> [--raw-wasm <path>] [--bindgen <path>]\n',
        );
        return 2;
      }
      index += 1;
      if (arg === '--raw-wasm') rawWasm = value;
      else bindgen = value;
    } else if (arg.startsWith('--')) {
      process.stderr.write(
        'cloudflare-pages publish: usage: node tools/cloudflare-pages/publish.mjs <absolute-stage-dir> <wasm-opt-version> [--raw-wasm <path>] [--bindgen <path>]\n',
      );
      return 2;
    } else {
      positional.push(arg);
    }
  }
  if (positional.length !== 2 || positional[0] === '' || positional[1] === '') {
    process.stderr.write(
      'cloudflare-pages publish: usage: node tools/cloudflare-pages/publish.mjs <absolute-stage-dir> <wasm-opt-version> [--raw-wasm <path>] [--bindgen <path>]\n',
    );
    return 2;
  }
  const [stageDir, wasmOptVersion] = positional;
  try {
    const result = publishBundle({ stageDir, wasmOptVersion, rawWasm, bindgen });
    printFinalReport(result.report);
    for (const warning of result.cleanupWarnings) {
      process.stderr.write(`cloudflare-pages publish: warning: ${warning}\n`);
    }
    return 0;
  } catch (error) {
    const code = error instanceof CheckError || error instanceof FsOpError ? error.code : 'ERR_PUBLISH';
    process.stderr.write(`cloudflare-pages publish: [${code}] ${error.message}\n`);
    return code === 'ERR_ARGS' || code === 'ERR_PLATFORM' ? 2 : 1;
  }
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
