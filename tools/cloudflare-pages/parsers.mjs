// Pinned maintained parser dependencies for the Cloudflare Pages static tooling.
//
// parse5 (HTML5 tree construction/tokenizer, version 8.1.1) and acorn
// (syntax-only ECMAScript parsing for inline page module reference
// extraction, version 8.19.2) are installed locally with exact
// versions and recorded integrity hashes in package-lock.json under
// `tools/cloudflare-pages/node_modules` (ignored by git). The tooling never
// executes scanned HTML/JS and never downloads anything at scan time; missing
// or version-mismatched packages fail with a typed ERR_PARSER_DEP error.
//
// Provision in this directory (no scripts run, lockfile-pinned):
//   npm --prefix tools/cloudflare-pages ci --ignore-scripts

import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const HERE = dirname(fileURLToPath(import.meta.url));

export const EXPECTED_PARSERS = Object.freeze({
  parse5: '8.1.1',
  acorn: '8.19.2',
  entities: '9.0.0',
});

export const PARSER_PROVISION_COMMAND =
  'npm --prefix tools/cloudflare-pages ci --ignore-scripts';

export class ParserDependencyError extends Error {
  constructor(message) {
    super(message);
    this.name = 'ParserDependencyError';
    this.code = 'ERR_PARSER_DEP';
  }
}

let loaded = null;
let loadFailure = null;

function readPackageVersion(name) {
  const packageJson = join(HERE, 'node_modules', name, 'package.json');
  let raw;
  try {
    raw = readFileSync(packageJson, 'utf8');
  } catch {
    throw new ParserDependencyError(
      `pinned parser dependency ${name} is not installed under tools/cloudflare-pages/node_modules; provision with: ${PARSER_PROVISION_COMMAND}`,
    );
  }
  let parsed;
  try {
    parsed = JSON.parse(raw);
  } catch {
    throw new ParserDependencyError(
      `pinned parser dependency ${name} has an unreadable package.json; provision with: ${PARSER_PROVISION_COMMAND}`,
    );
  }
  if (parsed.version !== EXPECTED_PARSERS[name]) {
    throw new ParserDependencyError(
      `pinned parser dependency ${name} version mismatch: expected ${EXPECTED_PARSERS[name]}, found ${String(parsed.version)}; provision with: ${PARSER_PROVISION_COMMAND}`,
    );
  }
  return parsed.version;
}

export async function loadParsers() {
  if (loaded !== null) return loaded;
  if (loadFailure !== null) throw loadFailure;
  try {
    for (const name of Object.keys(EXPECTED_PARSERS)) readPackageVersion(name);
    const parse5 = await import('parse5');
    const acorn = await import('acorn');
    if (typeof parse5.parse !== 'function' || typeof acorn.parse !== 'function') {
      throw new ParserDependencyError(
        `pinned parser dependencies did not expose parse(); provision with: ${PARSER_PROVISION_COMMAND}`,
      );
    }
    loaded = {
      parse5,
      acorn,
      versions: {
        parse5: readPackageVersion('parse5'),
        acorn: readPackageVersion('acorn'),
        entities: readPackageVersion('entities'),
      },
    };
    return loaded;
  } catch (error) {
    loadFailure =
      error instanceof ParserDependencyError
        ? error
        : new ParserDependencyError(
            `pinned parser dependencies could not be loaded; provision with: ${PARSER_PROVISION_COMMAND}`,
          );
    throw loadFailure;
  }
}

/** Synchronous accessor for code paths that already awaited loadParsers(). */
export function parsersSync() {
  if (loaded === null) {
    loadFailure = new ParserDependencyError(
      `pinned parser dependencies were not initialized; provision with: ${PARSER_PROVISION_COMMAND}`,
    );
    throw loadFailure;
  }
  return loaded;
}

export function parserVersions() {
  for (const name of Object.keys(EXPECTED_PARSERS)) readPackageVersion(name);
  return { ...EXPECTED_PARSERS };
}
