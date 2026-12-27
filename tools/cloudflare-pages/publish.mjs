#!/usr/bin/env node
// Bundle-atomic publication with rollback for the Cloudflare Pages static
// build produced by `tools/cloudflare-pages/build.sh`.
//
// The build script compiles and stages a complete bundle under
// `artifacts/.pages-stage.*`; this module validates the complete staged bundle,
// pins the process working directory to the opened artifacts directory (kernel
// cwd inode, so later parent-path swaps cannot redirect relative operations),
// publishes the staged bundle by directory rename (keeping the previous
// `artifacts/pages` as an owned backup until commit), re-runs the full
// fail-closed checker on the published directory, and only then atomically
// installs the diagnostic size report. Any error before commit rolls back both
// `artifacts/pages` and the report to the previous complete state (or previous
// absence on a first build). Rollback handles hostile leaf replacement
// (symlinks or other files/directories inserted at `artifacts/pages` or the
// report path) without following symlink targets and without deleting outside
// targets.
//
// There is no deployment, account, token, Cloudflare configuration, network
// access or media handling here. Only owned backup/temp/guard paths inside the
// pinned artifacts directory are removed, and only under guarded allowlists.
//
// Node on macOS does not support descriptor-relative /dev/fd subpath or
// /proc/self/fd operations, so path operations under the pinned cwd are
// identity-revalidated at every hook/rename checkpoint and the cwd pin makes
// the actual mutations relative to the opened directory inode. Linux
// descriptor-relative traversal is implemented/probe-gated in check-size.mjs
// and not exercised on the macOS host. See README concurrency notes.
//
// Usage: node tools/cloudflare-pages/publish.mjs <absolute-stage-dir> <wasm-opt-version>

import { createHash, randomBytes } from 'node:crypto';
import {
  closeSync,
  fsyncSync,
  linkSync,
  lstatSync,
  openSync,
  readFileSync,
  readdirSync,
  realpathSync,
  renameSync,
  rmdirSync,
  unlinkSync,
  writeFileSync,
} from 'node:fs';
import { basename, dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import {
  CheckError,
  REQUIRED_ENTRIES,
  checkStaticDirectory,
  safeDisplay,
  validateRelativeRoot,
} from './check-size.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
/** Repository root derived from this module's location. */
export const DEFAULT_REPO_ROOT = resolve(HERE, '..', '..');
const REPORT_BASENAME = 'cloudflare-pages-size-report.json';
const ALLOWED_PAGE_FILES = new Set([
  REQUIRED_ENTRIES.html,
  REQUIRED_ENTRIES.js,
  REQUIRED_ENTRIES.wasm,
  'd2s_web.d.ts',
  'd2s_web_bg.wasm.d.ts',
]);
const REQUIRED_PAGE_FILES = [REQUIRED_ENTRIES.html, REQUIRED_ENTRIES.js, REQUIRED_ENTRIES.wasm];
const VERSION_PATTERN = /^[A-Za-z0-9 .()_+:-]{1,96}$/;

function fsCode(error) {
  return error && typeof error === 'object' && typeof error.code === 'string'
    ? error.code
    : 'IO error';
}

function lstatOrNull(path, options = undefined) {
  try {
    return lstatSync(path, options);
  } catch (error) {
    if (error && typeof error === 'object' && error.code === 'ENOENT') return null;
    throw error;
  }
}

function identityOf(info) {
  return `${info.dev}:${info.ino}`;
}

function sha256Text(text) {
  return createHash('sha256').update(text).digest('hex');
}

function safeText(nameBuf) {
  try {
    return nameBuf.toString('utf8');
  } catch {
    return null;
  }
}

/** Allocates an unused sibling entry name relative to the pinned cwd. */
function uniqueSibling(prefix, suffix = '') {
  for (let attempt = 0; attempt < 64; attempt += 1) {
    const name = `${prefix}${process.pid}-${randomBytes(8).toString('hex')}${suffix}`;
    if (lstatOrNull(name) === null) return name;
  }
  throw new CheckError('ERR_PUBLISH_PATH', `could not allocate a unique ${prefix} path in artifacts`);
}

/**
 * Validates a flat static bundle directory relative to the pinned cwd.
 * Entries must be allowlisted regular non-empty-able files at the top level,
 * the three required entry files must be present, and no symlinks are allowed.
 * Returns the directory lstat identity info.
 */
function assertFlatBundleDirectory(relPath, expectedIdentity, label) {
  let info;
  try {
    info = lstatSync(relPath, { bigint: true });
  } catch {
    throw new CheckError('ERR_PUBLISH_PATH', `${label} does not exist or cannot be inspected`);
  }
  if (info.isSymbolicLink() || !info.isDirectory()) {
    throw new CheckError('ERR_PUBLISH_PATH', `${label} must be a real directory, not a symlink or file`);
  }
  if (expectedIdentity !== null && identityOf(info) !== expectedIdentity) {
    throw new CheckError('ERR_PUBLISH_PATH', `${label} identity changed during publication`);
  }
  let entries;
  try {
    entries = readdirSync(relPath, { withFileTypes: true, encoding: 'buffer' });
  } catch {
    throw new CheckError('ERR_PUBLISH_PATH', `${label} could not be read`);
  }
  const seen = new Set();
  for (const dirent of entries) {
    const name = dirent.name;
    if (!Buffer.isBuffer(name)) {
      throw new CheckError('ERR_PUBLISH_PATH', `${label} returned a non-binary entry name`);
    }
    const text = safeText(name);
    if (text === null || !ALLOWED_PAGE_FILES.has(text)) {
      throw new CheckError(
        'ERR_PUBLISH_PATH',
        `${label} contains an unexpected entry ${safeDisplay(name.toString('latin1'))}; refusing to replace or remove it (remove it manually)`,
      );
    }
    // Use the binary name to avoid UTF-8 re-encoding mismatches for odd names.
    const entryBuf = Buffer.concat([
      Buffer.from(`${relPath}/`, 'utf8'),
      name,
    ]);
    let entryInfo;
    try {
      entryInfo = lstatSync(entryBuf, { bigint: true });
    } catch {
      throw new CheckError('ERR_PUBLISH_PATH', `${label} entry ${safeDisplay(text)} could not be inspected`);
    }
    if (entryInfo.isSymbolicLink() || !entryInfo.isFile()) {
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
  return info;
}

/**
 * Validates the diagnostic report destination relative to the pinned cwd.
 * mode "any": existing entry must be a regular non-symlink file; returns its
 * lstat (or null when absent). mode "expected": the entry must match the
 * expected previous identity exactly (absent when null, same regular file
 * inode when non-null); any other entry (symlink, directory, replaced regular
 * file) is rejected without moving or deleting it.
 */
function assertReportTarget(relReport, mode, expectedIdentity, expectedSha = null) {
  let existing;
  try {
    existing = lstatOrNull(relReport, { bigint: true });
  } catch (error) {
    throw new CheckError('ERR_JSON_PATH', `size report target could not be inspected (${fsCode(error)})`);
  }
  if (mode === 'any') {
    if (existing === null) return null;
    if (existing.isSymbolicLink() || !existing.isFile()) {
      throw new CheckError('ERR_JSON_PATH', 'size report target must not be a symlink or non-regular entry');
    }
    return existing;
  }
  if (expectedIdentity === null) {
    if (existing !== null) {
      throw new CheckError(
        'ERR_JSON_PATH',
        'size report target appeared before installation (previous state had no report); refusing to overwrite it',
      );
    }
    return null;
  }
  if (existing === null) {
    throw new CheckError(
      'ERR_JSON_PATH',
      'previous size report disappeared during publication; refusing to replace it silently',
    );
  }
  if (existing.isSymbolicLink() || !existing.isFile()) {
    throw new CheckError('ERR_JSON_PATH', 'size report target must not be a symlink or non-regular entry');
  }
  if (identityOf(existing) !== expectedIdentity) {
    throw new CheckError(
      'ERR_JSON_PATH',
      'size report target identity changed during publication; previous report is preserved and the replacement was not accepted',
    );
  }
  if (expectedSha !== null) {
    let hash;
    try {
      hash = sha256Text(readFileSync(relReport, 'latin1'));
    } catch {
      throw new CheckError('ERR_JSON_PATH', 'size report target could not be re-read for identity verification');
    }
    if (hash !== expectedSha) {
      throw new CheckError('ERR_JSON_PATH', 'size report target content changed during publication');
    }
  }
  return existing;
}

/**
 * Safely removes an untrusted leaf entry (never follows symlink targets).
 * Symlinks are unlinked (removing only the link itself). Other unexpected
 * entries are renamed to an owned `.pages-quarantine.*` path inside the pinned
 * artifacts directory for inspection rather than deleted.
 */
function clearOrQuarantineLeaf(relPath, rollbackErrors = null) {
  let existing;
  try {
    existing = lstatOrNull(relPath, { bigint: true });
  } catch (error) {
    if (rollbackErrors) rollbackErrors.push(`unexpected entry at ${relPath} could not be inspected (${fsCode(error)})`);
    return null;
  }
  if (existing === null) return null;
  if (existing.isSymbolicLink()) {
    try {
      unlinkSync(relPath);
      return null;
    } catch (error) {
      if (rollbackErrors) rollbackErrors.push(`symlink at ${relPath} could not be unlinked (${fsCode(error)})`);
      return null;
    }
  }
  try {
    const quarantine = uniqueSibling('.pages-quarantine.');
    renameSync(relPath, quarantine);
    return quarantine;
  } catch (error) {
    if (rollbackErrors) {
      rollbackErrors.push(`unexpected entry at ${relPath} could not be quarantined (${fsCode(error)})`);
    }
    return null;
  }
}

/**
 * Removes only an owned backup directory relative to the pinned cwd whose
 * basename has an allowed prefix and contains exclusively allowlisted regular
 * files. Never follows symlinks.
 */
function safeRemoveOwnedDirectory(relPath, allowedPrefixes) {
  let info;
  try {
    info = lstatSync(relPath, { bigint: true });
  } catch (error) {
    if (error && typeof error === 'object' && error.code === 'ENOENT') return;
    throw new CheckError('ERR_PUBLISH_CLEANUP', 'owned backup directory could not be inspected');
  }
  if (info.isSymbolicLink() || !info.isDirectory()) {
    throw new CheckError('ERR_PUBLISH_CLEANUP', 'owned backup path is not a real directory; refusing removal');
  }
  const name = basename(relPath);
  const prefixOk = allowedPrefixes.some((prefix) => name.startsWith(prefix));
  if (!prefixOk) {
    throw new CheckError('ERR_PUBLISH_CLEANUP', 'refusing to remove a path outside owned artifacts backups');
  }
  const entries = readdirSync(relPath, { withFileTypes: true, encoding: 'buffer' });
  for (const dirent of entries) {
    const entryName = dirent.name;
    if (!Buffer.isBuffer(entryName)) {
      throw new CheckError('ERR_PUBLISH_CLEANUP', 'backup directory returned a non-binary entry name');
    }
    const text = safeText(entryName);
    if (text === null || !ALLOWED_PAGE_FILES.has(text)) {
      throw new CheckError(
        'ERR_PUBLISH_CLEANUP',
        `refusing to remove owned backup containing unexpected entry ${safeDisplay(entryName.toString('latin1'))}`,
      );
    }
    const entryBuf = Buffer.concat([
      Buffer.from(`${relPath}/`, 'utf8'),
      entryName,
    ]);
    const entryInfo = lstatSync(entryBuf, { bigint: true });
    if (entryInfo.isSymbolicLink() || !entryInfo.isFile()) {
      throw new CheckError(
        'ERR_PUBLISH_CLEANUP',
        `refusing to remove non-regular backup entry ${safeDisplay(text)}`,
      );
    }
    unlinkSync(entryBuf);
  }
  rmdirSync(relPath);
}

function writeTempFileDurable(relTemp, content) {
  let fd = null;
  try {
    fd = openSync(relTemp, 'wx', 0o644);
    writeFileSync(fd, content);
    fsyncSync(fd);
  } catch (error) {
    throw new CheckError('ERR_JSON_PATH', `could not write temporary size report (${fsCode(error)})`);
  } finally {
    if (fd !== null) {
      try {
        closeSync(fd);
      } catch {
        // ignore close failure after write error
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
 * final gate succeeds on the published directory. On any error before commit,
 * both the previous published bundle and the previous size report are
 * restored (or left absent when they did not exist).
 *
 * `hooks` are programmatic test seams only (never read from CLI args or the
 * environment). Supported hooks: beforePagesSwap, beforeNewPagesRename,
 * afterPagesSwap, beforeReportRename, afterReportRename; plus
 * `failNewPagesRename` and `failReportRename` booleans for deterministic
 * failure injection. Hooks that throw trigger the normal rollback path.
 * Every hook is followed by parent-artifact identity revalidation and all
 * relative mutations run against the kernel-pinned artifacts cwd, so a parent
 * pathname redirect cannot redirect writes outside the opened artifacts dir.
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

  const originalCwd = process.cwd();
  let repoReal;
  try {
    repoReal = realpathSync(resolve(repoRootArg));
  } catch {
    throw new CheckError('ERR_PUBLISH_PATH', 'repository root could not be resolved');
  }
  const artifactsPath = join(repoReal, 'artifacts');
  let artifactsInfo;
  try {
    artifactsInfo = lstatSync(artifactsPath, { bigint: true });
  } catch {
    throw new CheckError('ERR_PUBLISH_PATH', 'repository artifacts directory does not exist');
  }
  if (artifactsInfo.isSymbolicLink() || !artifactsInfo.isDirectory()) {
    throw new CheckError('ERR_PUBLISH_PATH', 'repository artifacts path must be a real directory, not a symlink');
  }
  const artifactsReal = realpathSync(artifactsPath);
  if (artifactsReal !== join(repoReal, 'artifacts')) {
    throw new CheckError('ERR_PUBLISH_PATH', 'repository artifacts directory resolves outside the repository');
  }
  const artifactsIdentity = identityOf(artifactsInfo);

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
  let stageParentReal;
  try {
    stageParentReal = realpathSync(dirname(stageCandidate));
  } catch {
    throw new CheckError('ERR_PUBLISH_PATH', 'staged bundle parent directory could not be resolved');
  }
  if (stageParentReal !== artifactsReal) {
    throw new CheckError('ERR_PUBLISH_PATH', 'staged bundle must live directly inside repository artifacts');
  }
  let stageInfo;
  try {
    stageInfo = lstatSync(stageCandidate, { bigint: true });
  } catch {
    throw new CheckError('ERR_PUBLISH_PATH', 'staged bundle does not exist or cannot be inspected');
  }
  if (stageInfo.isSymbolicLink() || !stageInfo.isDirectory()) {
    throw new CheckError('ERR_PUBLISH_PATH', 'staged bundle must be a real directory, not a symlink');
  }
  const stageIdentity = identityOf(stageInfo);
  const stageRel = stageBasename;
  const pagesRel = 'pages';
  const reportRel = REPORT_BASENAME;

  // Pin the process working directory to the opened artifacts inode. On POSIX
  // the kernel cwd is a directory reference, so subsequent relative file
  // operations stay in this artifacts directory even if its pathname is later
  // renamed or replaced by a symlink. The original cwd is restored in finally.
  let pinned = false;
  try {
    process.chdir(artifactsReal);
    pinned = true;
  } catch {
    throw new CheckError('ERR_PUBLISH_PATH', 'could not pin working directory to repository artifacts');
  }

  const revalidateParentArtifacts = () => {
    let info;
    try {
      info = lstatSync(artifactsPath, { bigint: true });
    } catch {
      throw new CheckError(
        'ERR_PUBLISH_PATH',
        'repository artifacts directory path disappeared or cannot be inspected during publication',
      );
    }
    if (info.isSymbolicLink() || !info.isDirectory() || identityOf(info) !== artifactsIdentity) {
      throw new CheckError(
        'ERR_PUBLISH_PATH',
        'repository artifacts directory path was replaced or redirected during publication; refusing to continue',
      );
    }
  };

  try {
    revalidateParentArtifacts();
    // Validate the stage relative to the pinned cwd and confirm its identity
    // matches the pre-chdir lstat.
    assertFlatBundleDirectory(stageRel, stageIdentity, 'staged bundle');

    // Full pre-publication gate on the staged bundle. Nothing has been altered
    // yet; a failure here leaves the previous publication and report untouched.
    const stageRootInfo = validateRelativeRoot(stageRel);
    if (stageRootInfo.identity !== stageIdentity) {
      throw new CheckError('ERR_PUBLISH_PATH', 'staged bundle identity changed before the staged gate');
    }
    const stageResult = checkStaticDirectory(stageRootInfo, { wasmOptVersion });
    if (!stageResult.withinLimit) {
      throw reportFromViolations(
        stageResult,
        'ERR_PUBLISH_STAGE_GATE',
        'staged static asset bundle failed the per-file budget/entry gate; published output was not modified',
      );
    }

    // Pre-publication destination checks relative to pinned cwd.
    let existingPagesInfo = null;
    try {
      existingPagesInfo = lstatOrNull(pagesRel, { bigint: true });
    } catch (error) {
      throw new CheckError('ERR_PUBLISH_PATH', `existing artifacts/pages could not be inspected (${fsCode(error)})`);
    }
    let pagesExist = false;
    let previousPagesIdentity = null;
    if (existingPagesInfo !== null) {
      const checked = assertFlatBundleDirectory(pagesRel, null, 'existing artifacts/pages');
      previousPagesIdentity = identityOf(checked);
      pagesExist = true;
    }
    const previousReportInfo = assertReportTarget(reportRel, 'any', null);
    const previousReportIdentity = previousReportInfo === null ? null : identityOf(previousReportInfo);
    const previousReportSha =
      previousReportInfo === null ? null : sha256Text(readFileSync(reportRel));
    if (previousReportInfo !== null && previousReportSha === null) {
      throw new CheckError('ERR_JSON_PATH', 'previous size report could not be read');
    }

    // Preserve the previous report inode/content via a hard link guard before
    // any hook can replace it at the report pathname. Cleanup removes only our
    // guard link.
    let reportGuardPath = null;
    if (previousReportIdentity !== null) {
      reportGuardPath = uniqueSibling('.pages-report-guard.');
      try {
        linkSync(reportRel, reportGuardPath);
      } catch (error) {
        throw new CheckError(
          'ERR_PUBLISH_PATH',
          `could not create the previous-report guard link (${fsCode(error)})`,
        );
      }
      let guardInfo;
      try {
        guardInfo = lstatSync(reportGuardPath, { bigint: true });
      } catch {
        guardInfo = null;
      }
      if (guardInfo === null || !guardInfo.isFile() || identityOf(guardInfo) !== previousReportIdentity) {
        try {
          unlinkSync(reportGuardPath);
        } catch {
          // own guard cleanup best effort
        }
        reportGuardPath = null;
        throw new CheckError('ERR_PUBLISH_PATH', 'previous-report guard identity did not match');
      }
    }

    let backupDir = null;
    let newPagesInstalled = false;
    let installedPagesIdentity = null;
    let reportTempPath = null;
    let reportBackupPath = null;
    let reportInstalled = false;
    let installedReportIdentity = null;
    let installedReportHash = null;

    const restoreReport = (rollbackErrors) => {
      if (reportInstalled) {
        try {
          const current = lstatSync(reportRel, { bigint: true });
          if (
            !current.isSymbolicLink() &&
            current.isFile() &&
            identityOf(current) === installedReportIdentity
          ) {
            unlinkSync(reportRel);
          } else {
            // A hook replaced our installed report; move it aside safely so
            // the previous report can be restored without deleting unknown or
            // outside entries.
            clearOrQuarantineLeaf(reportRel, rollbackErrors);
          }
        } catch (error) {
          if (!(error && typeof error === 'object' && error.code === 'ENOENT')) {
            rollbackErrors.push(`installed size report could not be rolled back (${fsCode(error)})`);
          }
        }
        reportInstalled = false;
      }
      if (reportTempPath !== null) {
        try {
          const tempInfo = lstatOrNull(reportTempPath, { bigint: true });
          if (tempInfo !== null && !tempInfo.isSymbolicLink() && tempInfo.isFile()) {
            unlinkSync(reportTempPath);
          }
        } catch {
          // Owned temp cleanup best effort; publication result already failed.
        }
        reportTempPath = null;
      }

      if (previousReportIdentity !== null) {
        // Determine which owned copy still holds the original previous report.
        const isOriginal = (path) => {
          try {
            const info = lstatOrNull(path, { bigint: true });
            if (info === null || info.isSymbolicLink() || !info.isFile()) return false;
            return identityOf(info) === previousReportIdentity;
          } catch {
            return false;
          }
        };
        let source = null;
        if (reportBackupPath !== null && isOriginal(reportBackupPath)) source = reportBackupPath;
        else if (reportGuardPath !== null && isOriginal(reportGuardPath)) source = reportGuardPath;

        let currentInfo = null;
        try {
          currentInfo = lstatOrNull(reportRel, { bigint: true });
        } catch {
          currentInfo = null;
        }
        if (
          currentInfo !== null &&
          !currentInfo.isSymbolicLink() &&
          currentInfo.isFile() &&
          identityOf(currentInfo) === previousReportIdentity
        ) {
          // Previous report is already at its pathname; drop duplicate links.
          source = null;
        } else if (source !== null) {
          // Move/quarantine whatever currently occupies the report path (hook
          // hijack, symlink or unrelated file) without following targets.
          try {
            clearOrQuarantineLeaf(reportRel, rollbackErrors);
            renameSync(source, reportRel);
            if (source === reportBackupPath) reportBackupPath = null;
          } catch (error) {
            rollbackErrors.push(`previous size report could not be restored (${fsCode(error)}; original retained at ${source})`);
          }
        } else {
          rollbackErrors.push('previous size report original inode could not be located for rollback');
        }
      }
      if (reportGuardPath !== null) {
        try {
          const guardInfo = lstatOrNull(reportGuardPath, { bigint: true });
          if (
            guardInfo !== null &&
            !guardInfo.isSymbolicLink() &&
            guardInfo.isFile() &&
            identityOf(guardInfo) === previousReportIdentity
          ) {
            unlinkSync(reportGuardPath);
          }
        } catch {
          // Owned guard cleanup best effort.
        }
        reportGuardPath = null;
      }
      if (reportBackupPath !== null) {
        try {
          const backupInfo = lstatOrNull(reportBackupPath, { bigint: true });
          if (
            backupInfo !== null &&
            !backupInfo.isSymbolicLink() &&
            backupInfo.isFile() &&
            identityOf(backupInfo) === previousReportIdentity
          ) {
            unlinkSync(reportBackupPath);
            reportBackupPath = null;
          }
        } catch {
          // Leave backup for inspection if it no longer matches.
        }
      }
      if (previousReportIdentity === null) {
        // First build: prior state had no report. Remove any hook-planted leaf
        // safely (symlink unlink or owned quarantine) so rollback returns to
        // prior absence instead of leaving an unexpected report path.
        try {
          if (lstatOrNull(reportRel, { bigint: true }) !== null) {
            clearOrQuarantineLeaf(reportRel, rollbackErrors);
          }
        } catch (error) {
          rollbackErrors.push(`unexpected report leaf could not be cleared (${fsCode(error)})`);
        }
      }
    };

    const restorePages = (rollbackErrors) => {
      if (newPagesInstalled) {
        let currentInfo = null;
        try {
          currentInfo = lstatOrNull(pagesRel, { bigint: true });
        } catch {
          currentInfo = null;
        }
        if (
          currentInfo !== null &&
          !currentInfo.isSymbolicLink() &&
          currentInfo.isDirectory() &&
          identityOf(currentInfo) === installedPagesIdentity
        ) {
          try {
            renameSync(pagesRel, stageRel);
            newPagesInstalled = false;
          } catch {
            try {
              const failedBundleDir = uniqueSibling('.pages-rollback.');
              renameSync(pagesRel, failedBundleDir);
              newPagesInstalled = false;
              try {
                safeRemoveOwnedDirectory(failedBundleDir, ['.pages-rollback.']);
              } catch (cleanupError) {
                rollbackErrors.push(`failed new bundle retained at ${failedBundleDir} (${cleanupError.code ?? 'error'})`);
              }
            } catch (moveError) {
              rollbackErrors.push(`failed new bundle could not be moved out of artifacts/pages (${fsCode(moveError)})`);
            }
          }
        } else {
          // A hook replaced the installed pages leaf with a symlink or other
          // entry; clear/quarantine the leaf itself without following targets.
          clearOrQuarantineLeaf(pagesRel, rollbackErrors);
          newPagesInstalled = false;
        }
      }
      if (backupDir !== null) {
        let backupInfo = null;
        try {
          backupInfo = lstatOrNull(backupDir, { bigint: true });
        } catch {
          backupInfo = null;
        }
        if (
          backupInfo === null ||
          backupInfo.isSymbolicLink() ||
          !backupInfo.isDirectory() ||
          identityOf(backupInfo) !== previousPagesIdentity
        ) {
          rollbackErrors.push(`previous artifacts/pages backup is missing or changed (${backupDir})`);
          return;
        }
        // If something unexpected currently occupies artifacts/pages (for
        // example a symlink planted by a hook), move/unlink that leaf safely
        // before restoring the verified real backup directory.
        try {
          clearOrQuarantineLeaf(pagesRel, rollbackErrors);
        } catch (error) {
          rollbackErrors.push(`unexpected leaf at ${pagesRel} could not be cleared (${fsCode(error)})`);
        }
        try {
          const stillThere = lstatOrNull(pagesRel, { bigint: true });
          if (stillThere !== null) {
            rollbackErrors.push('artifacts/pages is occupied by an unknown entry; previous backup retained');
            return;
          }
          renameSync(backupDir, pagesRel);
          backupDir = null;
        } catch (restoreError) {
          rollbackErrors.push(
            `previous artifacts/pages could not be restored (${fsCode(restoreError)}; backup retained as ${backupDir})`,
          );
        }
      }
      if (backupDir === null && previousPagesIdentity === null && !newPagesInstalled) {
        // First build: prior state had no pages directory. Remove any
        // hook-planted leaf safely so rollback returns to prior absence.
        try {
          if (lstatOrNull(pagesRel, { bigint: true }) !== null) {
            clearOrQuarantineLeaf(pagesRel, rollbackErrors);
          }
        } catch (error) {
          rollbackErrors.push(`unexpected pages leaf could not be cleared (${fsCode(error)})`);
        }
      }
    };

    try {
      hook('beforePagesSwap');
      revalidateParentArtifacts();
      // Revalidate leaves after the hook before mutating either of them.
      if (pagesExist) {
        assertFlatBundleDirectory(pagesRel, previousPagesIdentity, 'existing artifacts/pages');
      } else {
        const appeared = lstatOrNull(pagesRel, { bigint: true });
        if (appeared !== null) {
          throw new CheckError('ERR_PUBLISH_TARGET', 'artifacts/pages appeared during publication before swap');
        }
      }
      assertReportTarget(reportRel, 'any', null);

      if (pagesExist) {
        backupDir = uniqueSibling('.pages-prev.');
        renameSync(pagesRel, backupDir);
        const backupInfo = lstatOrNull(backupDir, { bigint: true });
        if (
          backupInfo === null ||
          backupInfo.isSymbolicLink() ||
          !backupInfo.isDirectory() ||
          identityOf(backupInfo) !== previousPagesIdentity
        ) {
          try {
            renameSync(backupDir, pagesRel);
          } catch {
            // fall through to error
          }
          backupDir = null;
          throw new CheckError(
            'ERR_PUBLISH_TARGET',
            'existing artifacts/pages changed while preparing publication; previous publication preserved',
          );
        }
      }

      hook('beforeNewPagesRename');
      revalidateParentArtifacts();
      {
        const leafNow = lstatOrNull(pagesRel, { bigint: true });
        if (leafNow !== null) {
          throw new CheckError(
            'ERR_PUBLISH_TARGET',
            'artifacts/pages is unexpectedly occupied before installing the new bundle; refusing to overwrite it',
          );
        }
      }
      if (hooks.failNewPagesRename === true) {
        throw new CheckError('ERR_PUBLISH_INJECTED', 'injected failure before renaming staged bundle into artifacts/pages');
      }
      revalidateParentArtifacts();
      renameSync(stageRel, pagesRel);
      newPagesInstalled = true;
      installedPagesIdentity = identityOf(lstatSync(pagesRel, { bigint: true }));

      hook('afterPagesSwap');
      revalidateParentArtifacts();
      {
        const installedInfo = lstatSync(pagesRel, { bigint: true });
        if (
          installedInfo.isSymbolicLink() ||
          !installedInfo.isDirectory() ||
          identityOf(installedInfo) !== installedPagesIdentity
        ) {
          throw new CheckError(
            'ERR_PUBLISH_TARGET',
            'artifacts/pages was replaced during publication after installation; rolling back',
          );
        }
      }

      // Final gate on the actual published directory (relative to pinned cwd).
      const finalRootInfo = validateRelativeRoot(pagesRel);
      if (finalRootInfo.identity !== installedPagesIdentity) {
        throw new CheckError('ERR_PUBLISH_TARGET', 'published artifacts/pages identity changed before the final gate');
      }
      const finalResult = checkStaticDirectory(finalRootInfo, { wasmOptVersion });
      if (!finalResult.withinLimit) {
        throw reportFromViolations(
          finalResult,
          'ERR_PUBLISH_FINAL_GATE',
          'published static asset bundle failed the per-file budget/entry gate; rolling back',
        );
      }

      const reportText = `${JSON.stringify(finalResult.report, null, 2)}\n`;
      const reportHash = sha256Text(reportText);
      revalidateParentArtifacts();
      reportTempPath = uniqueSibling('.pages-report.', '.tmp');
      writeTempFileDurable(reportTempPath, reportText);

      hook('beforeReportRename');
      revalidateParentArtifacts();
      // Strict expected-identity check: a hook/concurrent actor that replaced
      // the previous report with a different regular file (or symlink/dir)
      // must be rejected before moving it or installing the new report.
      assertReportTarget(
        reportRel,
        'expected',
        previousReportIdentity,
        previousReportSha,
      );
      if (hooks.failReportRename === true) {
        throw new CheckError('ERR_PUBLISH_INJECTED', 'injected failure before installing the size report');
      }
      revalidateParentArtifacts();
      assertReportTarget(
        reportRel,
        'expected',
        previousReportIdentity,
        previousReportSha,
      );

      if (previousReportIdentity !== null) {
        reportBackupPath = uniqueSibling('.pages-report-prev.');
        renameSync(reportRel, reportBackupPath);
        const movedInfo = lstatOrNull(reportBackupPath, { bigint: true });
        if (
          movedInfo === null ||
          movedInfo.isSymbolicLink() ||
          !movedInfo.isFile() ||
          identityOf(movedInfo) !== previousReportIdentity ||
          sha256Text(readFileSync(reportBackupPath)) !== previousReportSha
        ) {
          throw new CheckError(
            'ERR_PUBLISH_REPORT',
            'previous size report changed while being backed up; restoring instead of installing the new report',
          );
        }
      }
      revalidateParentArtifacts();
      renameSync(reportTempPath, reportRel);
      reportTempPath = null;
      reportInstalled = true;
      installedReportIdentity = identityOf(lstatSync(reportRel, { bigint: true }));
      installedReportHash = sha256Text(readFileSync(reportRel, 'utf8'));
      if (installedReportHash !== reportHash) {
        throw new CheckError('ERR_PUBLISH_REPORT', 'installed size report content did not match the staged report');
      }

      hook('afterReportRename');
      revalidateParentArtifacts();
      {
        const reportInfo = lstatSync(reportRel, { bigint: true });
        if (
          reportInfo.isSymbolicLink() ||
          !reportInfo.isFile() ||
          identityOf(reportInfo) !== installedReportIdentity ||
          sha256Text(readFileSync(reportRel, 'utf8')) !== installedReportHash
        ) {
          throw new CheckError(
            'ERR_PUBLISH_REPORT',
            'installed size report was replaced or changed after installation; rolling back',
          );
        }
        const pagesInfo = lstatSync(pagesRel, { bigint: true });
        if (
          pagesInfo.isSymbolicLink() ||
          !pagesInfo.isDirectory() ||
          identityOf(pagesInfo) !== installedPagesIdentity
        ) {
          throw new CheckError(
            'ERR_PUBLISH_TARGET',
            'artifacts/pages was replaced after the final gate; rolling back',
          );
        }
      }

      // Commit: remove owned guard/backups after successful verification.
      const cleanupWarnings = [];
      revalidateParentArtifacts();
      if (reportGuardPath !== null) {
        try {
          unlinkSync(reportGuardPath);
        } catch (error) {
          cleanupWarnings.push(`previous-report guard link could not be removed (${fsCode(error)})`);
        }
        reportGuardPath = null;
      }
      if (reportBackupPath !== null) {
        try {
          const backupInfo = lstatOrNull(reportBackupPath, { bigint: true });
          if (
            backupInfo !== null &&
            !backupInfo.isSymbolicLink() &&
            backupInfo.isFile() &&
            identityOf(backupInfo) === previousReportIdentity
          ) {
            unlinkSync(reportBackupPath);
            reportBackupPath = null;
          } else {
            cleanupWarnings.push('previous size report backup changed unexpectedly; left in artifacts for inspection');
          }
        } catch (error) {
          cleanupWarnings.push(`previous size report backup could not be removed (${fsCode(error)})`);
        }
      }
      if (backupDir !== null) {
        try {
          safeRemoveOwnedDirectory(backupDir, ['.pages-prev.']);
          backupDir = null;
        } catch (error) {
          cleanupWarnings.push(`previous pages backup could not be removed (${error.code ?? 'error'}); left in artifacts for inspection`);
        }
      }
      return { report: finalResult.report, cleanupWarnings };
    } catch (error) {
      const rollbackErrors = [];
      restoreReport(rollbackErrors);
      restorePages(rollbackErrors);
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
    if (pinned) {
      try {
        process.chdir(originalCwd);
      } catch {
        // best effort restore; CLI process exits after result anyway
      }
    }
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
  if (argv.length !== 2 || argv[0] === '' || argv[0].startsWith('--')) {
    process.stderr.write(
      'cloudflare-pages publish: usage: node tools/cloudflare-pages/publish.mjs <absolute-stage-dir> <wasm-opt-version>\n',
    );
    return 2;
  }
  const [stageDir, wasmOptVersion] = argv;
  try {
    const result = publishBundle({ stageDir, wasmOptVersion });
    printFinalReport(result.report);
    for (const warning of result.cleanupWarnings) {
      process.stderr.write(`cloudflare-pages publish: warning: ${warning}\n`);
    }
    return 0;
  } catch (error) {
    const code = error instanceof CheckError ? error.code : 'ERR_PUBLISH';
    process.stderr.write(`cloudflare-pages publish: [${code}] ${error.message}\n`);
    return code === 'ERR_ARGS' ? 2 : 1;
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
