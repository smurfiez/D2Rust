#!/usr/bin/env node
// Bundle-atomic publication with rollback for the Cloudflare Pages static
// build produced by `tools/cloudflare-pages/build.sh`.
//
// The build script compiles and stages a complete bundle under
// `artifacts/.pages-stage.*`; this module validates the complete staged bundle,
// publishes it by directory rename (with the previous `artifacts/pages` kept as
// an owned backup until the transaction is committed), re-runs the full
// fail-closed checker on the published directory, and only then atomically
// installs the diagnostic size report. Any error before commit (checker
// failure, injected/programmatic failure, unsafe report destination, report
// rename/write failure, late error after report install) rolls back both
// `artifacts/pages` and `artifacts/cloudflare-pages-size-report.json` to the
// previous complete state (or to their previous absence on a first build).
//
// There is no deployment, account, token, Cloudflare configuration, network
// access or media handling here. Only owned backup/temp paths under the
// repository `artifacts/` directory are ever removed, and only when they are
// real directories/files containing the static-file allowlist.
//
// Usage: node tools/cloudflare-pages/publish.mjs <absolute-stage-dir> <wasm-opt-version>

import { createHash, randomBytes } from 'node:crypto';
import {
  closeSync,
  fsyncSync,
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
  validateRoot,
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

function uniqueSibling(directory, prefix, suffix = '') {
  for (let attempt = 0; attempt < 64; attempt += 1) {
    const name = `${prefix}${process.pid}-${randomBytes(8).toString('hex')}${suffix}`;
    const candidate = join(directory, name);
    if (lstatOrNull(candidate) === null) return candidate;
  }
  throw new CheckError('ERR_PUBLISH_PATH', `could not allocate a unique ${prefix} path in artifacts`);
}

function describeNameBuffer(nameBuf) {
  try {
    return nameBuf.toString('utf8');
  } catch {
    return safeDisplay(nameBuf.toString('latin1'));
  }
}

/**
 * Validates a flat static bundle directory: real directory (not symlink) at
 * the expected canonical path, containing only allowlisted regular non-empty
 * files at its top level, including the three required entry files.
 */
function assertFlatBundleDirectory(dirPath, expectedReal, label) {
  let info;
  try {
    info = lstatSync(dirPath, { bigint: true });
  } catch {
    throw new CheckError('ERR_PUBLISH_PATH', `${label} does not exist or cannot be inspected`);
  }
  if (info.isSymbolicLink() || !info.isDirectory()) {
    throw new CheckError('ERR_PUBLISH_PATH', `${label} must be a real directory, not a symlink or file`);
  }
  let real;
  try {
    real = realpathSync(dirPath);
  } catch {
    throw new CheckError('ERR_PUBLISH_PATH', `${label} could not be resolved`);
  }
  if (real !== expectedReal) {
    throw new CheckError('ERR_PUBLISH_PATH', `${label} resolves outside its expected repository artifacts path`);
  }
  let entries;
  try {
    entries = readdirSync(dirPath, { withFileTypes: true, encoding: 'buffer' });
  } catch {
    throw new CheckError('ERR_PUBLISH_PATH', `${label} could not be read`);
  }
  const seen = new Set();
  for (const dirent of entries) {
    const name = dirent.name;
    if (!Buffer.isBuffer(name)) {
      throw new CheckError('ERR_PUBLISH_PATH', `${label} returned a non-binary entry name`);
    }
    const text = name.toString('utf8');
    if (!ALLOWED_PAGE_FILES.has(text)) {
      throw new CheckError(
        'ERR_PUBLISH_PATH',
        `${label} contains an unexpected entry ${safeDisplay(text)}; refusing to replace or remove it (remove it manually)`,
      );
    }
    const entryPath = Buffer.concat([
      Buffer.from(dirPath, 'utf8'),
      Buffer.from('/', 'utf8'),
      name,
    ]);
    let entryInfo;
    try {
      entryInfo = lstatSync(entryPath, { bigint: true });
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
}

/**
 * Validates the diagnostic report destination before publication: the parent
 * must be the canonical artifacts directory and any existing target must be a
 * regular file (never a symlink or directory). Returns the existing lstat or
 * null when absent.
 */
function assertReportTarget(reportPath, artifactsReal, label = 'size report target') {
  if (dirname(reportPath) !== artifactsReal) {
    throw new CheckError('ERR_JSON_PATH', `${label} must stay directly inside repository artifacts`);
  }
  if (basename(reportPath) !== REPORT_BASENAME) {
    throw new CheckError('ERR_JSON_PATH', `${label} must be the fixed size report filename`);
  }
  if (realpathSync(dirname(reportPath)) !== artifactsReal) {
    throw new CheckError('ERR_JSON_PATH', `${label} parent resolves outside repository artifacts`);
  }
  let existing;
  try {
    existing = lstatOrNull(reportPath, { bigint: true });
  } catch (error) {
    throw new CheckError('ERR_JSON_PATH', `${label} could not be inspected (${fsCode(error)})`);
  }
  if (existing === null) return null;
  if (existing.isSymbolicLink() || !existing.isFile()) {
    throw new CheckError('ERR_JSON_PATH', `${label} must not be a symlink or non-regular entry`);
  }
  return existing;
}

/**
 * Removes only an owned backup directory under artifacts whose basename starts
 * with the given prefix and which contains exclusively allowlisted regular
 * files. Never follows symlinks and never removes anything outside artifacts.
 */
function safeRemoveOwnedDirectory(dirPath, artifactsReal, allowedPrefixes) {
  let info;
  try {
    info = lstatSync(dirPath, { bigint: true });
  } catch (error) {
    if (error && typeof error === 'object' && error.code === 'ENOENT') return;
    throw new CheckError('ERR_PUBLISH_CLEANUP', 'owned backup directory could not be inspected');
  }
  if (info.isSymbolicLink() || !info.isDirectory()) {
    throw new CheckError('ERR_PUBLISH_CLEANUP', 'owned backup path is not a real directory; refusing removal');
  }
  const real = realpathSync(dirPath);
  const name = basename(real);
  const parent = dirname(real);
  const prefixOk = allowedPrefixes.some((prefix) => name.startsWith(prefix));
  if (parent !== artifactsReal || !prefixOk) {
    throw new CheckError('ERR_PUBLISH_CLEANUP', 'refusing to remove a path outside owned artifacts backups');
  }
  const entries = readdirSync(real, { withFileTypes: true, encoding: 'buffer' });
  for (const dirent of entries) {
    const entryName = dirent.name;
    if (!Buffer.isBuffer(entryName)) {
      throw new CheckError('ERR_PUBLISH_CLEANUP', 'backup directory returned a non-binary entry name');
    }
    const text = entryName.toString('utf8');
    if (!ALLOWED_PAGE_FILES.has(text)) {
      throw new CheckError(
        'ERR_PUBLISH_CLEANUP',
        `refusing to remove owned backup containing unexpected entry ${safeDisplay(text)}`,
      );
    }
    const entryPath = Buffer.concat([
      Buffer.from(real, 'utf8'),
      Buffer.from('/', 'utf8'),
      entryName,
    ]);
    const entryInfo = lstatSync(entryPath, { bigint: true });
    if (entryInfo.isSymbolicLink() || !entryInfo.isFile()) {
      throw new CheckError(
        'ERR_PUBLISH_CLEANUP',
        `refusing to remove non-regular backup entry ${safeDisplay(text)}`,
      );
    }
    unlinkSync(entryPath);
  }
  rmdirSync(real);
}

function writeTempFileDurable(tempPath, content) {
  let fd = null;
  try {
    fd = openSync(tempPath, 'wx', 0o644);
    writeFileSync(fd, content);
    fsyncSync(fd);
  } catch (error) {
    throw new CheckError('ERR_PUBLISH_REPORT', `could not write temporary size report (${fsCode(error)})`);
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
  assertFlatBundleDirectory(stageCandidate, join(artifactsReal, stageBasename), 'staged bundle');
  const stageReal = join(artifactsReal, stageBasename);

  // Full pre-publication gate on the staged bundle. Nothing has been altered
  // yet; a failure here leaves the previous publication and report untouched.
  const stageRootInfo = validateRoot(stageReal, repoReal);
  const stageResult = checkStaticDirectory(stageRootInfo, { wasmOptVersion });
  if (!stageResult.withinLimit) {
    throw reportFromViolations(
      stageResult,
      'ERR_PUBLISH_STAGE_GATE',
      'staged static asset bundle failed the per-file budget/entry gate; published output was not modified',
    );
  }

  const pagesPath = join(artifactsReal, 'pages');
  const reportPath = join(artifactsReal, REPORT_BASENAME);

  // Pre-publication destination checks.
  let pagesInfo;
  try {
    pagesInfo = lstatOrNull(pagesPath, { bigint: true });
  } catch (error) {
    throw new CheckError('ERR_PUBLISH_PATH', `existing artifacts/pages could not be inspected (${fsCode(error)})`);
  }
  let pagesExist = false;
  let previousPagesIdentity = null;
  if (pagesInfo !== null) {
    assertFlatBundleDirectory(pagesPath, pagesPath, 'existing artifacts/pages');
    previousPagesIdentity = identityOf(pagesInfo);
    pagesExist = true;
  }
  const previousReportInfo = assertReportTarget(reportPath, artifactsReal);
  const previousReportIdentity = previousReportInfo === null ? null : identityOf(previousReportInfo);

  let backupDir = null;
  let newPagesInstalled = false;
  let reportTempPath = null;
  let reportBackupPath = null;
  let reportInstalled = false;
  let installedReportIdentity = null;

  const restoreReport = (rollbackErrors) => {
    if (reportInstalled) {
      try {
        const current = lstatSync(reportPath, { bigint: true });
        if (
          !current.isSymbolicLink() &&
          current.isFile() &&
          identityOf(current) === installedReportIdentity
        ) {
          unlinkSync(reportPath);
        } else {
          rollbackErrors.push('installed size report path was replaced; refusing to remove an unknown entry');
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
    if (reportBackupPath !== null) {
      try {
        if (lstatOrNull(reportPath) !== null) {
          // Do not overwrite an unexpected entry that appeared at the report path.
          rollbackErrors.push('previous size report could not be restored because the report path is occupied');
        } else {
          renameSync(reportBackupPath, reportPath);
          reportBackupPath = null;
        }
      } catch (error) {
        rollbackErrors.push(`previous size report could not be restored (${fsCode(error)}; backup retained)`);
      }
    }
  };

  try {
    hook('beforePagesSwap');
    if (pagesExist) {
      backupDir = uniqueSibling(artifactsReal, '.pages-prev.');
      renameSync(pagesPath, backupDir);
      let backupInfo;
      try {
        backupInfo = lstatSync(backupDir, { bigint: true });
      } catch {
        backupInfo = null;
      }
      if (
        backupInfo === null ||
        backupInfo.isSymbolicLink() ||
        !backupInfo.isDirectory() ||
        identityOf(backupInfo) !== previousPagesIdentity
      ) {
        try {
          renameSync(backupDir, pagesPath);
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

    try {
      hook('beforeNewPagesRename');
      if (hooks.failNewPagesRename === true) {
        throw new CheckError('ERR_PUBLISH_INJECTED', 'injected failure before renaming staged bundle into artifacts/pages');
      }
      renameSync(stageReal, pagesPath);
      newPagesInstalled = true;
    } catch (error) {
      if (backupDir !== null) {
        try {
          renameSync(backupDir, pagesPath);
          backupDir = null;
        } catch (restoreError) {
          throw new CheckError(
            'ERR_PUBLISH_ROLLBACK',
            `${error.message}; previous artifacts/pages could not be restored (${fsCode(restoreError)}; backup retained as ${basename(backupDir)})`,
          );
        }
      }
      throw error;
    }
    newPagesInstalled = true;

    hook('afterPagesSwap');

    // Final gate on the actual published directory. Re-setup is intentional:
    // this is what produces the final report and verifies the bytes that now
    // live at artifacts/pages.
    const finalRootInfo = validateRoot(pagesPath, repoReal);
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
    reportTempPath = uniqueSibling(artifactsReal, '.pages-report.', '.tmp');
    writeTempFileDurable(reportTempPath, reportText);

    // Revalidate the report destination immediately before installing and
    // again after the pre-install hook so a race/replacement is never followed.
    assertReportTarget(reportPath, artifactsReal);
    hook('beforeReportRename');
    if (hooks.failReportRename === true) {
      throw new CheckError('ERR_PUBLISH_INJECTED', 'injected failure before installing the size report');
    }
    assertReportTarget(reportPath, artifactsReal);

    if (previousReportInfo !== null) {
      reportBackupPath = uniqueSibling(artifactsReal, '.pages-report-prev.');
      renameSync(reportPath, reportBackupPath);
    }
    try {
      renameSync(reportTempPath, reportPath);
      reportTempPath = null;
      reportInstalled = true;
    } catch (error) {
      if (reportBackupPath !== null) {
        try {
          renameSync(reportBackupPath, reportPath);
          reportBackupPath = null;
        } catch (restoreError) {
          throw new CheckError(
            'ERR_PUBLISH_ROLLBACK',
            `${error.message}; previous size report could not be restored (${fsCode(restoreError)})`,
          );
        }
      }
      throw error;
    }
    const installedInfo = lstatSync(reportPath, { bigint: true });
    installedReportIdentity = identityOf(installedInfo);
    const installedHash = sha256Text(readFileSync(reportPath, 'utf8'));
    if (installedHash !== reportHash) {
      throw new CheckError('ERR_PUBLISH_REPORT', 'installed size report content did not match the staged report');
    }

    hook('afterReportRename');

    // Commit: remove owned backups. Cleanup failures after a successful
    // installation are reported as warnings and never change the result.
    const cleanupWarnings = [];
    if (reportBackupPath !== null) {
      try {
        const backupInfo = lstatSync(reportBackupPath, { bigint: true });
        if (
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
        safeRemoveOwnedDirectory(backupDir, artifactsReal, ['.pages-prev.']);
        backupDir = null;
      } catch (error) {
        cleanupWarnings.push(`previous pages backup could not be removed (${error.code ?? 'error'}); left in artifacts for inspection`);
      }
    }
    return { report: finalResult.report, cleanupWarnings };
  } catch (error) {
    const rollbackErrors = [];
    restoreReport(rollbackErrors);

    if (newPagesInstalled) {
      try {
        renameSync(pagesPath, stageReal);
        newPagesInstalled = false;
      } catch {
        // Fallback: move the failed new bundle to an owned rollback directory
        // so the previous bundle can still be restored to artifacts/pages.
        try {
          const failedBundleDir = uniqueSibling(artifactsReal, '.pages-rollback.');
          renameSync(pagesPath, failedBundleDir);
          newPagesInstalled = false;
          try {
            safeRemoveOwnedDirectory(failedBundleDir, artifactsReal, ['.pages-rollback.']);
          } catch (cleanupError) {
            rollbackErrors.push(`failed new bundle retained at ${basename(failedBundleDir)} (${cleanupError.code ?? 'error'})`);
          }
        } catch (moveError) {
          rollbackErrors.push(`failed new bundle could not be moved out of artifacts/pages (${fsCode(moveError)})`);
        }
      }
    }
    if (backupDir !== null) {
      try {
        renameSync(backupDir, pagesPath);
        backupDir = null;
      } catch (restoreError) {
        rollbackErrors.push(
          `previous artifacts/pages could not be restored (${fsCode(restoreError)}; backup retained as ${basename(backupDir)})`,
        );
      }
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
