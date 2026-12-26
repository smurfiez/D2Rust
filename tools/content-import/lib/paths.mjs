// Path resolution and output-boundary checks for content tooling.
// Reference roots are supplied via --reference-root / D2S_REFERENCE_ROOT and
// --stock-root / D2S_STOCK_ROOT. Machine-specific roots never enter specs or
// manifests; only portable relative URIs do.
import {
  existsSync, mkdirSync, realpathSync, statSync,
} from 'node:fs';
import { dirname, isAbsolute, join, resolve, sep } from 'node:path';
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
  if (target !== rootReal && !target.startsWith(rootReal + sep)) {
    throw new PolicyError('PATH_ESCAPES_ROOT', `${label} escapes its reference root: ${normalizedUri}`);
  }
  if (!existsSync(target)) {
    throw new PathError('SOURCE_NOT_FOUND', `${label} does not exist under its root: ${normalizedUri}`);
  }
  const realTarget = realpathSync(target);
  if (!realTarget.startsWith(rootReal + sep)) {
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
 */
export function resolveOutputPath(outArg) {
  if (typeof outArg !== 'string' || outArg.trim().length === 0) {
    throw new PathError(
      'OUTPUT_PATH_REQUIRED',
      'an explicit --out <artifacts/...json> path is required; output is never written elsewhere',
    );
  }
  const candidate = isAbsolute(outArg) ? resolve(outArg) : resolve(REPO_ROOT_REAL, outArg);
  const artifactsPrefix = ARTIFACTS_DIR_REAL + sep;
  if (!candidate.startsWith(artifactsPrefix)) {
    throw new PathError(
      'OUTPUT_OUTSIDE_ARTIFACTS',
      `--out must resolve to a file under the ignored artifacts/ directory (relative artifacts/... .json); got ${JSON.stringify(outArg)}`,
    );
  }
  if (!candidate.toLowerCase().endsWith('.json')) {
    throw new PathError('OUTPUT_EXTENSION', '--out must be a .json file');
  }
  const relative = candidate.slice(artifactsPrefix.length);
  assertSafeRelativeUri(relative, '--out', { allowedExtensions: ['.json'] });
  return candidate;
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
  if (parentReal !== ARTIFACTS_DIR_REAL && !parentReal.startsWith(ARTIFACTS_DIR_REAL + sep)) {
    throw new PathError(
      'OUTPUT_OUTSIDE_ARTIFACTS',
      `output parent directory resolves outside ignored artifacts/: ${parent}`,
    );
  }
}
