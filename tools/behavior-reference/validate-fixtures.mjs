#!/usr/bin/env node
// Validate semantic fixtures against the Gate 0 schema, evidence hashes and
// (optionally) a normalized content manifest produced by tools/content-import.
import { resolve } from 'node:path';
import { validateFixture, readFixtureFile, readContentManifestFile } from './lib/validate-fixture.mjs';

function parseArgs(argv) {
  const options = {
    fixtures: [],
    content: null,
    referenceRoot: null,
    schemaOnly: false,
    help: false,
  };
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === '--help' || arg === '-h') {
      options.help = true;
      continue;
    }
    if (arg === '--schema-only') {
      options.schemaOnly = true;
      continue;
    }
    if (arg === '--fixture') {
      const value = argv[i + 1];
      if (!value || value.startsWith('--')) throw new Error('--fixture requires a path');
      options.fixtures.push(value);
      i += 1;
      continue;
    }
    if (arg === '--content') {
      const value = argv[i + 1];
      if (!value || value.startsWith('--')) throw new Error('--content requires a path');
      if (options.content !== null) throw new Error('--content was supplied more than once');
      options.content = value;
      i += 1;
      continue;
    }
    if (arg === '--reference-root') {
      const value = argv[i + 1];
      if (!value || value.startsWith('--')) throw new Error('--reference-root requires a directory');
      if (options.referenceRoot !== null) throw new Error('--reference-root was supplied more than once');
      options.referenceRoot = value;
      i += 1;
      continue;
    }
    throw new Error(`unknown argument ${JSON.stringify(arg)}`);
  }
  return options;
}

const usage = `Usage:
  node tools/behavior-reference/validate-fixtures.mjs \\
    --fixture <fixture.json> [--fixture <fixture2.json> ...] \\
    [--content artifacts/<content>.json] [--reference-root <dir>] [--schema-only]

Environment alternative:
  D2S_REFERENCE_ROOT  root containing read-only reference repos (e.g. d2-survivors-web)

Without --schema-only, evidence path+hash+bytes+quote are verified against the reference root.
--content additionally verifies the fixture's content hash and record ids against a normalized manifest.
`;

let exitCode = 0;
try {
  const options = parseArgs(process.argv.slice(2));
  if (options.help) {
    process.stdout.write(usage);
  } else {
    if (options.fixtures.length === 0) throw new Error('at least one --fixture <fixture.json> is required');
    const referenceRoot = options.referenceRoot
      ?? (options.schemaOnly ? null : process.env.D2S_REFERENCE_ROOT ?? null);
    if (!options.schemaOnly && referenceRoot === null) {
      throw new Error('--reference-root or D2S_REFERENCE_ROOT is required for evidence verification (or pass --schema-only)');
    }
    const resolvedRoot = referenceRoot ? resolve(referenceRoot) : null;
    const contentManifest = options.content ? readContentManifestFile(resolve(options.content)) : null;
    for (const fixtureArg of options.fixtures) {
      const fixture = readFixtureFile(resolve(fixtureArg));
      const result = validateFixture(fixture, {
        referenceRoot: resolvedRoot,
        contentManifest,
        schemaOnly: options.schemaOnly,
      });
      const contentPart = result.content_verified
        ? ` content=${result.content_hash}`
        : ` content_hash=${result.content_hash}`;
      process.stdout.write(
        `fixture OK: ${result.fixture_id} (${result.status}) evidence=${result.evidence_verified}/${result.evidence_count}${contentPart}\n`,
      );
    }
  }
} catch (error) {
  const code = error?.code ?? 'ERROR';
  const location = error?.path ? ` at ${error.path}` : '';
  process.stderr.write(`fixture-validate: ${code}${location}: ${error?.message ?? String(error)}\n`);
  if (process.env.D2RUST_DEBUG && error?.stack) process.stderr.write(`${error.stack}\n`);
  exitCode = 1;
}
process.exitCode = exitCode;
