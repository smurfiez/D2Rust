#!/usr/bin/env node
// Preflight for the pinned HTML5/ECMAScript parser dependencies used by the
// Cloudflare Pages static tooling. Prints one JSON line on success and exits
// non-zero with a typed ERR_PARSER_DEP line on failure. Never downloads.

import { loadParsers, PARSER_PROVISION_COMMAND } from './parsers.mjs';

try {
  const parsers = await loadParsers();
  process.stdout.write(`${JSON.stringify({ ok: true, ...parsers.versions })}\n`);
} catch (error) {
  process.stderr.write(
    `parser-preflight: [${error?.code ?? 'ERR_PARSER_DEP'}] ${error?.message ?? 'parser dependency failure'}\n`,
  );
  process.stderr.write(`parser-preflight: provision with: ${PARSER_PROVISION_COMMAND}\n`);
  process.exit(1);
}
