#!/usr/bin/env node
// Normalize permitted, build-pinned semantic content into canonical JSON.
// Output is written only to an explicit --out path under ignored artifacts/.
import { normalizeContent } from './lib/normalize.mjs';

function parseArgs(argv) {
  const options = {
    input: null,
    out: null,
    referenceRoot: null,
    stockRoot: null,
    requireBuildMatch: false,
  };
  const valueFlags = new Map([
    ['--input', 'input'],
    ['--out', 'out'],
    ['--reference-root', 'referenceRoot'],
    ['--stock-root', 'stockRoot'],
  ]);
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === '--help' || arg === '-h') {
      options.help = true;
      continue;
    }
    if (arg === '--require-build-match') {
      options.requireBuildMatch = true;
      continue;
    }
    if (valueFlags.has(arg)) {
      const value = argv[i + 1];
      if (value === undefined || value.startsWith('--')) {
        throw new Error(`${arg} requires a value`);
      }
      const key = valueFlags.get(arg);
      if (options[key] !== null) throw new Error(`${arg} was supplied more than once`);
      options[key] = value;
      i += 1;
      continue;
    }
    throw new Error(`unknown argument ${JSON.stringify(arg)}`);
  }
  return options;
}

const usage = `Usage:
  node tools/content-import/normalize-content.mjs \\
    --input <input-spec.json> --out artifacts/<path>.json \\
    [--reference-root <dir>] [--stock-root <dir>] [--require-build-match]

Environment alternatives:
  D2S_REFERENCE_ROOT  root containing read-only reference repos (e.g. d2-survivors-web)
  D2S_STOCK_ROOT      local D2 Survivors stock-table directory containing desktop-stamp.json

Output is written only to a .json path under the repository's ignored artifacts/ directory.
`;

let exitCode = 0;
try {
  const options = parseArgs(process.argv.slice(2));
  if (options.help) {
    process.stdout.write(usage);
  } else {
    if (!options.input) throw new Error('--input <input-spec.json> is required');
    if (!options.out) throw new Error('--out <artifacts/...json> is required');
    const { manifest, outPath } = await normalizeContent({
      inputPath: options.input,
      outPath: options.out,
      referenceRoot: options.referenceRoot,
      stockRoot: options.stockRoot,
      requireBuildMatch: options.requireBuildMatch,
    });
    const summary = manifest.schema === 'd2rust.source-report/1'
      ? `sources=${manifest.sources.length} any_build_mismatch=${manifest.any_build_mismatch}`
      : `records=${manifest.records.length} content_hash=${manifest.content_hash}`;
    process.stderr.write(`normalized ${options.input} -> ${options.out} (${summary})\n`);
  }
} catch (error) {
  const code = error?.code ?? 'ERROR';
  process.stderr.write(`content-import: ${code}: ${error?.message ?? String(error)}\n`);
  if (process.env.D2RUST_DEBUG && error?.stack) process.stderr.write(`${error.stack}\n`);
  exitCode = 1;
}
process.exitCode = exitCode;
