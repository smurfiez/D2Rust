#!/usr/bin/env node
// Validate semantic fixtures against the Gate 0 schema, evidence hashes and
// a normalized content manifest produced by tools/content-import.
//
// Verification modes are explicit and never implied:
//   full                  reference root + --content manifest (evidence + content + sources verified)
//   schema-only           format checks only; evidence and content hash unverified
//   schema-only+content-hash  format checks + content manifest self-consistency only
//   unverified-content    evidence verified, content manifest explicitly skipped (--allow-unverified-content)
import { resolve } from 'node:path';
import { validateFixture, readFixtureFile, readContentManifestFile } from './lib/validate-fixture.mjs';

function parseArgs(argv) {
  const options = {
    fixtures: [],
    content: null,
    referenceRoot: null,
    schemaOnly: false,
    allowUnverifiedContent: false,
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
    if (arg === '--allow-unverified-content') {
      options.allowUnverifiedContent = true;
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
    [--content artifacts/<content>.json] [--reference-root <dir>] \\
    [--schema-only | --allow-unverified-content]

Modes (printed explicitly in each result):
  full                       reference root + --content: evidence files/quotes, manifest structure,
                             content hash, record hashes and manifest source bytes/hashes verified.
  schema-only                format checks only; evidence and content hash are NOT verified.
  schema-only+content-hash   format checks + manifest self-consistency only (no reference file reads).
  unverified-content         evidence verified; content manifest explicitly skipped via
                             --allow-unverified-content.

Without --schema-only, a reference root (--reference-root or D2S_REFERENCE_ROOT) and a real
--content manifest are required. Omitting --content fails unless --allow-unverified-content
is passed explicitly. No mode prints a verified claim for something it did not verify.
`;

let exitCode = 0;
try {
  const options = parseArgs(process.argv.slice(2));
  if (options.help) {
    process.stdout.write(usage);
  } else {
    if (options.fixtures.length === 0) throw new Error('at least one --fixture <fixture.json> is required');
    if (options.schemaOnly && options.allowUnverifiedContent) {
      throw new Error('--schema-only and --allow-unverified-content are mutually exclusive; choose the verification mode explicitly');
    }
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
        allowUnverifiedContent: options.allowUnverifiedContent,
      });
      let line;
      if (result.verification === 'full') {
        line = `fixture VERIFIED (full) OK: ${result.fixture_id} (${result.status}) evidence=${result.evidence_verified}/${result.evidence_count} content=${result.content_hash} sources=verified`;
      } else if (result.verification === 'schema-only+content-hash') {
        line = `fixture SCHEMA-ONLY+CONTENT-HASH OK: ${result.fixture_id} (${result.status}) evidence=0/${result.evidence_count} (unverified) content=${result.content_hash} (manifest self-hash verified; evidence/src not verified)`;
      } else if (result.verification === 'schema-only') {
        line = `fixture SCHEMA-ONLY OK: ${result.fixture_id} (${result.status}) evidence=0/${result.evidence_count} (unverified) content=${result.content_hash} (unverified)`;
      } else {
        line = `fixture UNVERIFIED-CONTENT OK: ${result.fixture_id} (${result.status}) evidence=${result.evidence_verified}/${result.evidence_count} content=${result.content_hash} (unverified; --allow-unverified-content)`;
      }
      process.stdout.write(`${line}\n`);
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
