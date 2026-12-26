// Path resolution and output-boundary checks for content tooling.
// Reference roots are supplied via --reference-root / D2S_REFERENCE_ROOT and
// --stock-root / D2S_STOCK_ROOT. Machine-specific roots never enter specs or
// manifests; only portable relative URIs do.
import {
  existsSync, mkdirSync, realpathSync, statSync,
} from 'node:fs';
import {
  dirname, isAbsolute, join, relative, resolve, sep,
} from 'node:path';
import { fileURLToPath } from 'node:url';
import { assertSafeRelativeUri, PolicyError } from './policy.mjs';

export class PathError extends Error {
  constructor(code, message) {
    super(message);
    this.name = 'PathError';
    this.code = code;
  }
}

export const REPO_ROOT = fileURLToPath(new URL('../../../', import.meta.url));
export const REPO_ROOT_REAL = realpathSync(REPO_ROOT);
export const ARTIFACTS_DIR_REAL = join(REPO_ROOT_REAL, 'artifacts');

const CASE_INSENSITIVE_PATHS = process.platform === 'win32';

/** Compare a resolved absolute path's containment case-correctly per platform. */
function pathContainmentKey(value) {
  return CASE_INSENSITIVE_PATHS ? value.toLowerCase() : value;
}

function isWithinDirectory(target, directory) {
  const targetKey = pathContainmentKey(target);
  const directoryKey = pathContainmentKey(directory);
  if (targetKey === directoryKey) return true;
  const prefix = directoryKey.endsWith(sep) ? directoryKey : directoryKey + sep;
  return targetKey.startsWith(prefix);
}

/**
 * Normalize a platform relative path under artifacts/ into a portable
 * POSIX-style relative URI and validate it (no '..', no absolute/drive/UNC
 * escape, .json only, portable segments). Accepts either '/' or '\' as the
 * platform separator so Windows-produced relative paths validate portably.
 */
export function normalizeArtifactRelative(relativePath) {
  if (typeof relativePath !== 'string' || relativePath.length === 0) {
    throw new PathError('OUTPUT_OUTSIDE_ARTIFACTS', 'output path is not a relative file under artifacts/');
  }
  if (relativePath.includes('\0')) {
    throw new PathError('OUTPUT_OUTSIDE_ARTIFACTS', 'output relative path contains NUL');
  }
  const segments = relativePath.split(/[\\/]/);
  if (segments.some((segment) => segment === '..')) {
    throw new PathError('OUTPUT_OUTSIDE_ARTIFACTS', `output path escapes artifacts/: ${JSON.stringify(relativePath)}`);
  }
  if (segments.some((segment) => segment.length === 0)) {
    throw new PathError('OUTPUT_OUTSIDE_ARTIFACTS', `output path has an empty segment: ${JSON.stringify(relativePath)}`);
  }
  const portable = segments.join('/');
  if (portable.length === 0) {
    throw new PathError('OUTPUT_OUTSIDE_ARTIFACTS', 'output path must name a file under artifacts/');
  }
  try {
    return assertSafeRelativeUri(portable, '--out', { allowedExtensions: ['.json'] });
  } catch (error) {
    if (error instanceof PolicyError) throw new PathError(error.code, error.message);
    throw error;
  }
}

export function requireDirectory(pathValue, label) {
  if (typeof pathValue !== 'string' || pathValue.length === 0) {
    throw new PathError('ROOT_MISSING', `${label} is required (pass an explicit flag or environment variable)`);
  }
  const resolved = resolve(pathValue);
  let stat;
  try {
    stat = statSync(resolved);
  } catch {
    throw new PathError('ROOT_NOT_FOUND', `${label} directory does not exist: ${resolved}`);
  }
  if (!stat.isDirectory()) {
    throw new PathError('ROOT_NOT_DIRECTORY', `${label} is not a directory: ${resolved}`);
  }
  return realpathSync(resolved);
}

export function resolveReferenceRoot(explicit) {
  const value = explicit ?? process.env.D2S_REFERENCE_ROOT;
  return requireDirectory(value, 'reference root (--reference-root or D2S_REFERENCE_ROOT)');
}

export function resolveStockRoot(explicit) {
  const value = explicit ?? process.env.D2S_STOCK_ROOT;
  return requireDirectory(value, 'stock root (--stock-root or D2S_STOCK_ROOT)');
}

/** Resolve a portable relative URI under a real root without following escapes. */
export function resolveUnderRoot(rootReal, uri, label, { allowedExtensions = null } = {}) {
  const normalizedUri = assertSafeRelativeUri(uri, label, { allowedExtensions });
  const target = resolve(rootReal, ...normalizedUri.split('/'));
  if (!isWithinDirectory(target, rootReal)) {
    throw new PolicyError('PATH_ESCAPES_ROOT', `${label} escapes its reference root: ${normalizedUri}`);
  }
  if (!existsSync(target)) {
    throw new PathError('SOURCE_NOT_FOUND', `${label} does not exist under its root: ${normalizedUri}`);
  }
  const realTarget = realpathSync(target);
  if (!isWithinDirectory(realTarget, rootReal) || realTarget === rootReal) {
    throw new PolicyError('PATH_ESCAPES_ROOT', `${label} resolves outside its reference root: ${normalizedUri}`);
  }
  const stat = statSync(realTarget);
  if (!stat.isFile()) {
    throw new PathError('SOURCE_NOT_FILE', `${label} is not a regular file: ${normalizedUri}`);
  }
  return { normalizedUri, filePath: realTarget, stat };
}

/**
 * Require --out to be an explicit .json file under the ignored artifacts/
 * directory of this repository. Returns the resolved absolute path.
 *
 * Confinement is proved on the resolved absolute path BEFORE any Windows
 * separator normalization is used for portable validation. Relative
 * arguments are split into platform segments only after rejecting traversal,
 * drive/UNC/absolute alternates and empty segments; the resolved candidate is
 * then proven inside the real artifacts/ directory, and only afterwards is
 * the portable POSIX relative URI validated. On Windows-produced paths
 * (`artifacts\\content\\x.json`) the separators normalize to
 * `artifacts/content/x.json` for validation.
 */
export function resolveOutputPath(outArg) {
  if (typeof outArg !== 'string' || outArg.trim().length === 0) {
    throw new PathError(
      'OUTPUT_PATH_REQUIRED',
      'an explicit --out <artifacts/...json> path is required; output is never written elsewhere',
    );
  }
  if (outArg.includes('\0')) {
    throw new PathError('OUTPUT_OUTSIDE_ARTIFACTS', '--out contains NUL');
  }
  const rejectRawSegments = (value, absoluteForm) => {
    const rawSegments = value.split(/[\\/]/);
    if (absoluteForm) {
      if (/^[A-Za-z]:$/.test(rawSegments[0] ?? '')) rawSegments.shift();
      if (rawSegments[0] === '') rawSegments.shift();
    }
    for (const segment of rawSegments) {
      if (segment.length === 0 || segment === '.' || segment === '..') {
        throw new PathError(
          'OUTPUT_OUTSIDE_ARTIFACTS',
          `--out must be a canonical relative path under artifacts/ without empty, '.', or '..' segments; got ${JSON.stringify(outArg)}`,
        );
      }
      if (segment.includes(':') || /[\u0000-\u001f\u007f]/.test(segment)) {
        throw new PathError(
          'OUTPUT_OUTSIDE_ARTIFACTS',
          `--out contains a drive/scheme or control segment: ${JSON.stringify(outArg)}`,
        );
      }
    }
  };

  const finish = (candidate, portableRelative) => {
    if (!candidate.toLowerCase().endsWith('.json')) {
      throw new PathError('OUTPUT_EXTENSION', '--out must be a .json file');
    }
    let portable;
    try {
      portable = normalizeArtifactRelative(portableRelative);
    } catch (error) {
      if (error instanceof PathError) throw error;
      throw new PathError('OUTPUT_OUTSIDE_ARTIFACTS', `invalid output path ${JSON.stringify(outArg)}: ${error.message}`);
    }
    // The portable relative path must address the exact same file.
    const reconstructed = resolve(ARTIFACTS_DIR_REAL, ...portable.split('/'));
    if (pathContainmentKey(reconstructed) !== pathContainmentKey(candidate)) {
      throw new PathError(
        'OUTPUT_OUTSIDE_ARTIFACTS',
        `--out must resolve to the same file as its portable artifacts/ relative path; got ${JSON.stringify(outArg)}`,
      );
    }
    return candidate;
  };

  const absoluteByPlatform = isAbsolute(outArg);
  const windowsDrive = /^[A-Za-z]:/.test(outArg);
  const uncOrRootedBackslash = outArg.startsWith('\\');
  if (absoluteByPlatform || windowsDrive || uncOrRootedBackslash) {
    // Drive-letter absolute paths are platform absolute only on Windows; on
    // POSIX they are machine-specific aliases and must never be reinterpreted
    // as a relative artifact path.
    if (windowsDrive && !absoluteByPlatform) {
      throw new PathError(
        'OUTPUT_OUTSIDE_ARTIFACTS',
        `--out must resolve to a file under the ignored artifacts/ directory; drive-letter paths are not accepted here: ${JSON.stringify(outArg)}`,
      );
    }
    if (uncOrRootedBackslash && !absoluteByPlatform) {
      throw new PathError(
        'OUTPUT_OUTSIDE_ARTIFACTS',
        `--out must resolve to a file under the ignored artifacts/ directory; got ${JSON.stringify(outArg)}`,
      );
    }
    rejectRawSegments(outArg, true);
    const candidate = resolve(outArg);
    if (!isWithinDirectory(candidate, ARTIFACTS_DIR_REAL) || pathContainmentKey(candidate) === pathContainmentKey(ARTIFACTS_DIR_REAL)) {
      throw new PathError(
        'OUTPUT_OUTSIDE_ARTIFACTS',
        `--out must resolve to a file under the ignored artifacts/ directory (relative artifacts/... .json); got ${JSON.stringify(outArg)}`,
      );
    }
    const platformRelative = relative(ARTIFACTS_DIR_REAL, candidate);
    return finish(candidate, platformRelative);
  }

  // Relative argument: split platform separators ('/' and Windows '\').
  rejectRawSegments(outArg, false);
  const segments = outArg.split(/[\\/]/);
  const candidate = resolve(REPO_ROOT_REAL, ...segments);
  if (!isWithinDirectory(candidate, ARTIFACTS_DIR_REAL)) {
    throw new PathError(
      'OUTPUT_OUTSIDE_ARTIFACTS',
      `--out must resolve to a file under the ignored artifacts/ directory (relative artifacts/... .json); got ${JSON.stringify(outArg)}`,
    );
  }
  // Confinement is now proved; normalize separators only for portable validation.
  const portableRelative = relative(ARTIFACTS_DIR_REAL, candidate);
  return finish(candidate, portableRelative);
}

/** Create/verify the ignored artifacts directory and parent directories. */
export function ensureOutputParent(outPath) {
  const artifactsExists = existsSync(ARTIFACTS_DIR_REAL);
  if (!artifactsExists) {
    mkdirSync(ARTIFACTS_DIR_REAL, { recursive: true });
  }
  const artifactsReal = realpathSync(ARTIFACTS_DIR_REAL);
  if (artifactsReal !== ARTIFACTS_DIR_REAL) {
    throw new PathError(
      'OUTPUT_OUTSIDE_ARTIFACTS',
      'artifacts/ must be a real directory inside the repository, not a symlink',
    );
  }
  const parent = dirname(outPath);
  if (!existsSync(parent)) {
    mkdirSync(parent, { recursive: true });
  }
  const parentReal = realpathSync(parent);
  if (!isWithinDirectory(parentReal, ARTIFACTS_DIR_REAL)) {
    throw new PathError(
      'OUTPUT_OUTSIDE_ARTIFACTS',
      `output parent directory resolves outside ignored artifacts/: ${parent}`,
    );
  }
}
