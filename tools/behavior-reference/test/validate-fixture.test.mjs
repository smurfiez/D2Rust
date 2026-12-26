import test from 'node:test';
import assert from 'node:assert/strict';
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { normalizeContent } from '../../content-import/lib/normalize.mjs';
import { computeContentHash } from '../../content-import/lib/content-hash.mjs';
import {
  FixtureValidationError,
  readContentManifestFile,
  readFixtureFile,
  validateFixture,
} from '../lib/validate-fixture.mjs';
import {
  buildSyntheticContent,
  cleanupDir,
  makeArtifactsOut,
  makeFixture,
  tempDir,
  writeFixtureTemp,
} from './helpers.mjs';

function clone(value) {
  return structuredClone(value);
}

function expectFixtureError(fixture, code, options = { schemaOnly: true }, pattern = null) {
  assert.throws(
    () => validateFixture(fixture, options),
    (error) => {
      assert.ok(error instanceof FixtureValidationError, `expected FixtureValidationError, got ${error}`);
      assert.equal(error.code, code, `expected ${code}, got ${error.code}: ${error.message}`);
      if (pattern) assert.match(error.message, pattern);
      return true;
    },
  );
}

test('valid synthetic fixture verifies evidence hashes, quotes and content binding', async (t) => {
  const { refRoot, sources, manifest } = await buildSyntheticContent(t);
  const fixture = makeFixture(sources, manifest);
  const result = validateFixture(fixture, { referenceRoot: refRoot, contentManifest: manifest });
  assert.equal(result.ok, true);
  assert.equal(result.fixture_id, 'barbarian-fresh-start');
  assert.equal(result.status, 'draft');
  assert.equal(result.evidence_count, 4);
  assert.equal(result.evidence_verified, 4);
  assert.equal(result.content_verified, true);
  assert.equal(result.content_hash, manifest.content_hash);

  const schemaOnly = validateFixture(fixture, { schemaOnly: true });
  assert.equal(schemaOnly.ok, true);
  assert.equal(schemaOnly.evidence_verified, 0);
  assert.equal(schemaOnly.content_verified, false);

  const withCommands = clone(fixture);
  withCommands.commands = [
    { seq: 0, tick: 0, type: 'run.start', payload: { class_id: 'barbarian' } },
    { seq: 1, tick: 12, type: 'select.card', payload: { choice: 0 } },
  ];
  const commandResult = validateFixture(withCommands, { schemaOnly: true, contentManifest: manifest });
  assert.equal(commandResult.content_verified, true);
});

test('committed draft fixture validates schema-only and against the real pinned reference when available', async (t) => {
  const fixturePath = fileURLToPath(
    new URL('../../../fixtures/semantic/barbarian-fresh-start.fixture.json', import.meta.url),
  );
  const fixture = readFixtureFile(fixturePath);
  const schemaOnly = validateFixture(fixture, { schemaOnly: true });
  assert.equal(schemaOnly.ok, true);
  assert.equal(schemaOnly.status, 'draft');
  assert.equal(fixture.evidence.length, 4);
  assert.equal(fixture.not_asserted.length > 0, true);
  const hasWorldHashKey = (value) => {
    if (Array.isArray(value)) return value.some(hasWorldHashKey);
    if (value !== null && typeof value === 'object') {
      return Object.keys(value).some((key) => /world[_\-]?hash/i.test(key) || hasWorldHashKey(value[key]));
    }
    return false;
  };
  assert.equal(hasWorldHashKey(fixture), false);
  assert.equal(fixture.content.content_hash, '7ed3e275ac8cdd15383e164211f5dd1d421e191df8790ad06f01bac4d1a0b4ee');
});

test('committed fixture matches real-reference normalization when D2S_REFERENCE_ROOT is set', async (t) => {
  const envRoot = process.env.D2S_REFERENCE_ROOT;
  if (!envRoot) {
    t.skip('D2S_REFERENCE_ROOT is not set; skipping machine-reference integration test');
    return;
  }
  const fixturePath = fileURLToPath(
    new URL('../../../fixtures/semantic/barbarian-fresh-start.fixture.json', import.meta.url),
  );
  const inputPath = fileURLToPath(
    new URL('../../../fixtures/content/barbarian-fresh-start.input.json', import.meta.url),
  );
  const out = makeArtifactsOut('integration-content.json');
  t.after(() => out.cleanup());
  const { manifest } = await normalizeContent({
    inputPath,
    outPath: out.outPath,
    referenceRoot: envRoot,
  });
  const fixture = readFixtureFile(fixturePath);
  assert.equal(fixture.content.content_hash, manifest.content_hash);
  const result = validateFixture(fixture, { referenceRoot: envRoot, contentManifest: manifest });
  assert.equal(result.ok, true);
  assert.equal(result.evidence_verified, 4);
  assert.equal(result.content_verified, true);
});

test('rejects malformed schema, status, provenance, content and initial state', async (t) => {
  const { sources, manifest } = await buildSyntheticContent(t);
  const base = makeFixture(sources, manifest);
  const opts = { schemaOnly: true };

  expectFixtureError({ ...clone(base), schema: 'd2rust.semantic-fixture/999' }, 'FIXTURE_SCHEMA_UNSUPPORTED', opts);
  expectFixtureError({ ...clone(base), fixture_id: 'Bad ID' }, 'FIELD_INVALID', opts);
  expectFixtureError({ ...clone(base), status: 'wip' }, 'FIXTURE_STATUS_INVALID', opts);
  expectFixtureError({ ...clone(base), description: '' }, 'FIELD_INVALID', opts);
  expectFixtureError({ ...clone(base), unknown_field: 1 }, 'FIELD_UNKNOWN', opts);

  let fixture = clone(base);
  fixture.reference.build = '20991231.1';
  expectFixtureError(fixture, 'REFERENCE_PIN_MISMATCH', opts, /build/);

  fixture = clone(base);
  fixture.reference.extra = 'nope';
  expectFixtureError(fixture, 'REFERENCE_PIN_INVALID', opts);

  fixture = clone(base);
  fixture.content.schema = 'd2rust.content/999';
  expectFixtureError(fixture, 'CONTENT_SCHEMA_UNSUPPORTED', opts);

  fixture = clone(base);
  fixture.content.content_hash = 'ABC';
  expectFixtureError(fixture, 'CONTENT_HASH_INVALID', opts);

  fixture = clone(base);
  fixture.content.record_ids = [];
  expectFixtureError(fixture, 'FIELD_INVALID', opts);

  fixture = clone(base);
  fixture.content.record_ids.push(fixture.content.record_ids[0]);
  expectFixtureError(fixture, 'FIELD_INVALID', opts);

  fixture = clone(base);
  fixture.initial_state = {};
  expectFixtureError(fixture, 'FIELD_INVALID', opts);

  fixture = clone(base);
  delete fixture.not_asserted;
  expectFixtureError(fixture, 'NOT_ASSERTED_REQUIRED', opts);

  fixture = clone(base);
  fixture.not_asserted = [];
  expectFixtureError(fixture, 'NOT_ASSERTED_REQUIRED', opts);

  fixture = clone(base);
  fixture.not_asserted.push(clone(fixture.not_asserted[0]));
  expectFixtureError(fixture, 'NOT_ASSERTED_DUPLICATE', opts);

  fixture = clone(base);
  delete fixture.not_asserted[0].reason;
  expectFixtureError(fixture, 'FIELD_INVALID', opts);
});

test('rejects malformed named seed streams and ordered typed command steps', async (t) => {
  const { sources, manifest } = await buildSyntheticContent(t);
  const base = makeFixture(sources, manifest);
  const opts = { schemaOnly: true };

  let fixture = clone(base);
  delete fixture.seed_streams;
  expectFixtureError(fixture, 'SEED_STREAMS_REQUIRED', opts);

  fixture = clone(base);
  fixture.seed_streams = [];
  expectFixtureError(fixture, 'SEED_STREAMS_REQUIRED', opts);

  fixture = clone(base);
  fixture.seed_streams[0].name = 'Bad Stream';
  expectFixtureError(fixture, 'FIELD_INVALID', opts);

  fixture = clone(base);
  fixture.seed_streams.push(clone(fixture.seed_streams[0]));
  expectFixtureError(fixture, 'SEED_STREAM_DUPLICATE', opts);

  fixture = clone(base);
  fixture.seed_streams[0].seed = -1;
  expectFixtureError(fixture, 'SEED_INVALID', opts);

  fixture = clone(base);
  fixture.seed_streams[0].seed = 'seed';
  expectFixtureError(fixture, 'SEED_INVALID', opts);

  fixture = clone(base);
  fixture.seed_streams[0].draws_asserted = true;
  expectFixtureError(fixture, 'SEED_STREAM_ASSERTED_WITHOUT_SEED', opts);

  fixture = clone(base);
  fixture.seed_streams[0].draws_asserted = 'no';
  expectFixtureError(fixture, 'FIELD_INVALID', opts);

  fixture = clone(base);
  fixture.commands = [{ seq: 1, tick: 0, type: 'run.start', payload: {} }];
  expectFixtureError(fixture, 'COMMAND_ORDER_INVALID', opts, /seq/);

  fixture = clone(base);
  fixture.commands = [
    { seq: 0, tick: 5, type: 'run.start', payload: {} },
    { seq: 1, tick: 4, type: 'select.card', payload: {} },
  ];
  expectFixtureError(fixture, 'COMMAND_ORDER_INVALID', opts, /tick/);

  fixture = clone(base);
  fixture.commands = [{ seq: 0, tick: 0, type: 'run', payload: {} }];
  expectFixtureError(fixture, 'FIELD_INVALID', opts);

  fixture = clone(base);
  fixture.commands = [{ seq: 0, tick: 0, type: 'run.start', payload: [] }];
  expectFixtureError(fixture, 'FIELD_INVALID', opts);

  fixture = clone(base);
  fixture.commands = [{ seq: 0, tick: 0, type: 'run.start', payload: {}, extra: 1 }];
  expectFixtureError(fixture, 'FIELD_UNKNOWN', opts);
});

test('rejects malformed expected outcomes and evidence declarations', async (t) => {
  const { refRoot, sources, manifest } = await buildSyntheticContent(t);
  const base = makeFixture(sources, manifest);
  const opts = { schemaOnly: true };

  let fixture = clone(base);
  fixture.expected_outcomes = [];
  expectFixtureError(fixture, 'OUTCOMES_REQUIRED', opts);

  fixture = clone(base);
  fixture.expected_outcomes[0].surface = 'cosmetic';
  expectFixtureError(fixture, 'OUTCOME_SURFACE_INVALID', opts);

  fixture = clone(base);
  fixture.expected_outcomes[0].op = 'less_than';
  expectFixtureError(fixture, 'OUTCOME_OP_INVALID', opts);

  fixture = clone(base);
  delete fixture.expected_outcomes[0].value;
  expectFixtureError(fixture, 'FIELD_REQUIRED', opts);

  fixture = clone(base);
  fixture.expected_outcomes[0].evidence = ['wiki.missing'];
  expectFixtureError(fixture, 'OUTCOME_EVIDENCE_MISSING', opts);

  fixture = clone(base);
  fixture.expected_outcomes[0].evidence = [];
  expectFixtureError(fixture, 'FIELD_INVALID', opts);

  fixture = clone(base);
  fixture.expected_outcomes[1].id = fixture.expected_outcomes[0].id;
  expectFixtureError(fixture, 'OUTCOME_ID_DUPLICATE', opts);

  fixture = clone(base);
  fixture.expected_outcomes[0].target = 'Bad Target';
  expectFixtureError(fixture, 'FIELD_INVALID', opts);

  fixture = clone(base);
  fixture.evidence = [];
  expectFixtureError(fixture, 'EVIDENCE_REQUIRED', opts);

  fixture = clone(base);
  delete fixture.evidence;
  expectFixtureError(fixture, 'EVIDENCE_REQUIRED', opts);

  fixture = clone(base);
  fixture.evidence.push(clone(fixture.evidence[0]));
  expectFixtureError(fixture, 'EVIDENCE_ID_DUPLICATE', opts);

  fixture = clone(base);
  fixture.evidence[0].sha256 = 'A'.repeat(64);
  expectFixtureError(fixture, 'EVIDENCE_HASH_INVALID', opts);

  fixture = clone(base);
  fixture.evidence[0].bytes = 'many';
  expectFixtureError(fixture, 'FIELD_INVALID', opts);

  fixture = clone(base);
  fixture.evidence[0].claim = ' ';
  expectFixtureError(fixture, 'FIELD_INVALID', opts);

  fixture = clone(base);
  fixture.evidence[0].quote = 5;
  expectFixtureError(fixture, 'FIELD_INVALID', opts);

  // Evidence verification against the synthetic reference root.
  const verifiedOpts = { referenceRoot: refRoot };
  fixture = clone(base);
  fixture.evidence[0].path = '/Users/example/gates/file.html';
  expectFixtureError(fixture, 'MACHINE_SPECIFIC_PATH', verifiedOpts);

  fixture = clone(base);
  fixture.evidence[0].path = 'd2-survivors-web/extracted/desktop/dist/web/wiki/sprites/page.html';
  expectFixtureError(fixture, 'MEDIA_PATH_REJECTED', verifiedOpts);

  fixture = clone(base);
  fixture.evidence[0].path = 'd2-survivors-web/extracted/desktop/dist/web/wiki/../page.html';
  expectFixtureError(fixture, 'PATH_INVALID', verifiedOpts);

  fixture = clone(base);
  fixture.evidence[0].sha256 = '0'.repeat(64);
  expectFixtureError(fixture, 'EVIDENCE_HASH_MISMATCH', verifiedOpts);

  fixture = clone(base);
  fixture.evidence[0].bytes += 1;
  expectFixtureError(fixture, 'EVIDENCE_SIZE_MISMATCH', verifiedOpts);

  fixture = clone(base);
  fixture.evidence[0].quote = 'This sentence is not in the page.';
  expectFixtureError(fixture, 'EVIDENCE_QUOTE_NOT_FOUND', verifiedOpts);

  fixture = clone(base);
  fixture.evidence[0].path = 'd2-survivors-web/extracted/desktop/dist/web/wiki/missing/index.html';
  expectFixtureError(fixture, 'SOURCE_NOT_FOUND', verifiedOpts);
});

test('rejects legacy world hashes, media metadata, embedded bytes and machine paths', async (t) => {
  const { sources, manifest } = await buildSyntheticContent(t);
  const base = makeFixture(sources, manifest);
  const opts = { schemaOnly: true };

  let fixture = clone(base);
  fixture.world_hash = 'deadbeef';
  expectFixtureError(fixture, 'LEGACY_WORLD_HASH_FORBIDDEN', opts);

  fixture = clone(base);
  fixture.initial_state.worldHash = 'deadbeef';
  expectFixtureError(fixture, 'LEGACY_WORLD_HASH_FORBIDDEN', opts);

  fixture = clone(base);
  fixture.commands = [{ seq: 0, tick: 0, type: 'run.start', payload: { js_world_hash: 'x' } }];
  expectFixtureError(fixture, 'LEGACY_WORLD_HASH_FORBIDDEN', opts);

  fixture = clone(base);
  fixture.legacy_replay_bytes = 'x';
  expectFixtureError(fixture, 'LEGACY_REPLAY_FIELD_FORBIDDEN', opts);

  fixture = clone(base);
  fixture.sprites = [];
  expectFixtureError(fixture, 'MEDIA_METADATA_REJECTED', opts);

  fixture = clone(base);
  fixture.description = 'Loaded from /Users/example/private/path';
  expectFixtureError(fixture, 'MACHINE_SPECIFIC_PATH', opts);

  fixture = clone(base);
  fixture.description = 'embedded data:image/png;base64,AAAA';
  expectFixtureError(fixture, 'EMBEDDED_MEDIA_REJECTED', opts);

  fixture = clone(base);
  fixture.description = 'A'.repeat(300);
  expectFixtureError(fixture, 'EMBEDDED_BINARY_REJECTED', opts);

  fixture = clone(base);
  fixture.initial_state.bytes = 10;
  expectFixtureError(fixture, 'EMBEDDED_BYTES_REJECTED', opts);
});

test('rejects content manifest tampering and fixture/content binding mismatches', async (t) => {
  const { sources, manifest } = await buildSyntheticContent(t);
  const base = makeFixture(sources, manifest);
  const opts = { schemaOnly: true };

  let fixture = clone(base);
  fixture.content.content_hash = 'a'.repeat(64);
  expectFixtureError(fixture, 'FIXTURE_CONTENT_HASH_MISMATCH', { schemaOnly: true, contentManifest: manifest });

  fixture = clone(base);
  fixture.content.record_ids.push('barbarian.missing_record');
  expectFixtureError(fixture, 'FIXTURE_CONTENT_RECORD_MISSING', { schemaOnly: true, contentManifest: manifest });

  const tamperedRecord = clone(manifest);
  tamperedRecord.records[0].data.strength = 31;
  expectFixtureError(base, 'RECORD_HASH_MISMATCH', { schemaOnly: true, contentManifest: tamperedRecord });

  const tamperedHash = clone(manifest);
  tamperedHash.content_hash = 'b'.repeat(64);
  expectFixtureError(base, 'CONTENT_HASH_MISMATCH', { schemaOnly: true, contentManifest: tamperedHash });

  const mismatchedBuild = clone(manifest);
  mismatchedBuild.sources[0].build_match = false;
  expectFixtureError(base, 'CONTENT_BUILD_MISMATCH', { schemaOnly: true, contentManifest: mismatchedBuild });

  const wrongSchema = clone(manifest);
  wrongSchema.schema = 'd2rust.content/999';
  expectFixtureError(base, 'CONTENT_SCHEMA_UNSUPPORTED', { schemaOnly: true, contentManifest: wrongSchema });

  const wrongRef = clone(manifest);
  wrongRef.reference.build = '20991231.1';
  expectFixtureError(base, 'REFERENCE_PIN_MISMATCH', { schemaOnly: true, contentManifest: wrongRef });

  // Sanity: the untampered manifest verifies.
  assert.equal(computeContentHash(manifest), manifest.content_hash);
  assert.equal(validateFixture(base, opts).ok, true);
});

test('malformed fixture and manifest files fail explicitly', async (t) => {
  const dir = tempDir('d2rust-badfiles-');
  t.after(() => cleanupDir(dir));
  mkdirSync(dir, { recursive: true });

  const invalidJson = join(dir, 'invalid.json');
  writeFileSync(invalidJson, '{oops', 'utf8');
  assert.throws(() => readFixtureFile(invalidJson), (error) => error.code === 'FIXTURE_JSON_INVALID');

  const binary = join(dir, 'binary.json');
  writeFileSync(binary, Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x00, 0x01]));
  assert.throws(() => readFixtureFile(binary), (error) => error.code === 'BINARY_SOURCE_REJECTED');

  assert.throws(
    () => readFixtureFile(join(dir, 'missing.json')),
    (error) => error.code === 'FIXTURE_NOT_READABLE',
  );
  assert.throws(
    () => readContentManifestFile(invalidJson),
    (error) => error.code === 'CONTENT_JSON_INVALID',
  );

  // A fixture written through the temp file helper round-trips validly.
  const { sources, manifest } = await buildSyntheticContent(t);
  const fixturePath = writeFixtureTemp(t, makeFixture(sources, manifest));
  const roundTrip = readFixtureFile(fixturePath);
  assert.equal(validateFixture(roundTrip, { schemaOnly: true }).ok, true);
});

test('documentation JSON Schema matches fixture schema id and parses', () => {
  const schemaPath = fileURLToPath(
    new URL('../schema/semantic-fixture.schema.json', import.meta.url),
  );
  const schema = JSON.parse(readFileSync(schemaPath, 'utf8'));
  assert.equal(schema.properties.schema.const, 'd2rust.semantic-fixture/1');
  assert.equal(schema.properties.reference.$ref, '#/$defs/reference');
  assert.ok(schema.properties.not_asserted);
  assert.ok(schema.properties.seed_streams);
  assert.ok(schema.properties.commands);
});

test('fixture validation without --schema-only requires a reference root', async (t) => {
  const { sources, manifest } = await buildSyntheticContent(t);
  const fixture = makeFixture(sources, manifest);
  const previous = process.env.D2S_REFERENCE_ROOT;
  delete process.env.D2S_REFERENCE_ROOT;
  try {
    expectFixtureError(fixture, 'REFERENCE_ROOT_MISSING', {});
  } finally {
    if (previous !== undefined) process.env.D2S_REFERENCE_ROOT = previous;
  }
});
