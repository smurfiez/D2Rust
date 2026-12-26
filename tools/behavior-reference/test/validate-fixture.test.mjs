import test from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { normalizeContent } from '../../content-import/lib/normalize.mjs';
import { computeContentHash } from '../../content-import/lib/content-hash.mjs';
import { canonicalize } from '../../content-import/lib/canonical-json.mjs';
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
  assert.equal(result.verification, 'full');
  for (const recordId of ['run.first_hand', 'run.initial_skills']) {
    const record = manifest.records.find((entry) => entry.id === recordId);
    assert.ok(record, `manifest must contain ${recordId}`);
    assert.equal(record.type, recordId);
    assert.equal(Object.hasOwn(record.data, 'class_id'), false);
  }

  const schemaOnly = validateFixture(fixture, { schemaOnly: true });
  assert.equal(schemaOnly.ok, true);
  assert.equal(schemaOnly.evidence_verified, 0);
  assert.equal(schemaOnly.content_verified, false);
  assert.equal(schemaOnly.verification, 'schema-only');

  const withCommands = clone(fixture);
  withCommands.commands = [
    { seq: 0, tick: 0, type: 'run.start', payload: { class_id: 'barbarian' } },
    { seq: 1, tick: 12, type: 'select.card', payload: { choice: 0 } },
  ];
  const commandResult = validateFixture(withCommands, { schemaOnly: true, contentManifest: manifest });
  assert.equal(commandResult.content_verified, true);
  assert.equal(commandResult.verification, 'schema-only+content-hash');
});

test('committed draft fixture validates schema-only with generic run records and its pinned content hash', async (t) => {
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
  assert.equal(fixture.content.content_hash, 'e406c6ca4d02184802e4895c6439dbace1af39886cbf88e66fbadf9e260ce8d6');
  for (const outcome of fixture.expected_outcomes) {
    const serialized = JSON.stringify(outcome.value);
    if (outcome.id.startsWith('barbarian.first_hand') || outcome.id.startsWith('barbarian.learned_skills')) {
      assert.equal(serialized.includes('class_id'), false);
    }
  }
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
  assert.equal(result.verification, 'full');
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

test('rejects content manifest tampering, unhashed extra fields, nulls and modified source URIs', async (t) => {
  const { refRoot, sources, manifest } = await buildSyntheticContent(t);
  const base = makeFixture(sources, manifest);
  const schemaOpts = { schemaOnly: true };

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

  const expectTamper = (mutate, code, options = { schemaOnly: true, contentManifest: null }, hashUnchanged = false) => {
    const tampered = clone(manifest);
    mutate(tampered);
    if (hashUnchanged) {
      // Prove the portable content hash deliberately excludes this field, so
      // rejection must come from explicit manifest structure/policy checks.
      assert.equal(computeContentHash(tampered), manifest.content_hash);
    }
    assert.throws(
      () => validateFixture(base, { ...options, contentManifest: tampered }),
      (error) => {
        assert.ok(error instanceof FixtureValidationError, `expected FixtureValidationError, got ${error?.name}: ${error}`);
        assert.equal(error.code, code, `expected ${code}, got ${error.code}: ${error.message}`);
        return true;
      },
    );
  };

  // Unhashed unapproved fields must still be rejected explicitly.
  expectTamper((m) => { m.media = [{ path: 'x' }]; }, 'MEDIA_METADATA_REJECTED', undefined, true);
  expectTamper((m) => { m.raw_bytes = 'AAAA'; }, 'MEDIA_METADATA_REJECTED', undefined, true);
  expectTamper((m) => { m.local_path = 'private/source.json'; }, 'MEDIA_METADATA_REJECTED', undefined, true);
  expectTamper((m) => { m.extra = true; }, 'FIELD_UNKNOWN', undefined, true);
  expectTamper((m) => { m.sources[0].media = 'x'; }, 'MEDIA_METADATA_REJECTED', undefined, true);
  expectTamper((m) => { m.sources[0].raw_bytes = 'AAAA'; }, 'MEDIA_METADATA_REJECTED', undefined, true);
  expectTamper((m) => { m.sources[0].local_path = 'private/source.json'; }, 'MEDIA_METADATA_REJECTED', undefined, true);
  expectTamper((m) => { m.sources[0].extra = true; }, 'FIELD_UNKNOWN', undefined, true);
  expectTamper((m) => { m.records[0].data = { local_path: 'private/source.json' }; }, 'MEDIA_METADATA_REJECTED');
  expectTamper((m) => { m.records[0].data = { note: 'sprites/hero.png' }; }, 'MEDIA_METADATA_REJECTED');
  expectTamper((m) => { m.records[0].data = { note: '/Users/example/private' }; }, 'MACHINE_SPECIFIC_PATH');
  expectTamper((m) => { m.records[0].data = { note: 'x'.repeat(300) }; }, 'EMBEDDED_BINARY_REJECTED');
  expectTamper((m) => { m.records[0].raw_bytes = 10; }, 'MEDIA_METADATA_REJECTED', undefined, true);
  expectTamper((m) => { m.records[0].extra = true; }, 'FIELD_UNKNOWN', undefined, true);

  // Nulls/malformed structures must fail with FixtureValidationError, not TypeError.
  expectTamper((m) => { m.sources[0] = null; }, 'FIELD_INVALID');
  expectTamper((m) => { m.sources = [null]; }, 'FIELD_INVALID');
  expectTamper((m) => { m.records[0] = null; }, 'FIELD_INVALID');
  expectTamper((m) => { m.records[0].data = null; }, 'FIELD_INVALID');
  expectTamper((m) => { m.sources[0].build = null; }, 'FIELD_INVALID');
  expectTamper((m) => { m.sources = []; }, 'CONTENT_MANIFEST_INVALID');
  expectTamper((m) => { m.records = []; }, 'CONTENT_MANIFEST_INVALID');
  assert.throws(
    () => validateFixture(base, { referenceRoot: refRoot, contentManifest: [] }),
    (error) => error instanceof FixtureValidationError && error.code === 'CONTENT_MANIFEST_INVALID',
  );

  // Source URI changes: unhashed by design, so every relevant URI policy and
  // reference-root source check must reject them.
  expectTamper(
    (m) => { m.sources[0].uri = '/Users/example/private/wiki.html'; },
    'MACHINE_SPECIFIC_PATH',
    undefined,
    true,
  );
  expectTamper(
    (m) => { m.sources[0].uri = 'd2-survivors-web/extracted/desktop/dist/web/wiki/sprites/page.html'; },
    'MEDIA_PATH_REJECTED',
    { schemaOnly: true, contentManifest: null },
    true,
  );
  expectTamper(
    (m) => { m.sources[0].uri = 'd2-survivors-web/extracted/desktop/dist/web/wiki/../page.html'; },
    'PATH_INVALID',
    undefined,
    true,
  );
  expectTamper(
    (m) => { m.sources[0].uri = 'd2-survivors-web/extracted/desktop/dist/web/wiki/page.png'; },
    'MEDIA_METADATA_REJECTED',
    undefined,
    true,
  );
  expectTamper(
    (m) => { m.sources[0].uri = 'd2-survivors-web/extracted/desktop/dist/web/wiki/skill-systems/index.html'; },
    'CONTENT_SOURCE_SIZE_MISMATCH',
    { referenceRoot: refRoot, contentManifest: null },
    true,
  );
  expectTamper(
    (m) => { m.sources[0].uri = 'd2-survivors-web/extracted/desktop/dist/web/wiki/missing/index.html'; },
    'CONTENT_SOURCE_NOT_FOUND',
    { referenceRoot: refRoot, contentManifest: null },
    true,
  );

  // Other manifest identity/build/order mutations.
  expectTamper((m) => { m.sources[0].kind = 'stock-table'; }, 'CONTENT_SOURCE_KIND_UNSUPPORTED');
  expectTamper((m) => { m.sources[0].sha256 = '0'.repeat(64); }, 'CONTENT_HASH_MISMATCH');
  expectTamper((m) => { m.sources[0].bytes += 1; }, 'CONTENT_HASH_MISMATCH');
  expectTamper((m) => { m.sources[0].build.version = '20991231.1'; }, 'CONTENT_SOURCE_BUILD_INVALID');
  expectTamper((m) => { m.sources[0].build.match = false; }, 'CONTENT_SOURCE_BUILD_INVALID');
  expectTamper((m) => { m.sources[0].build.extra = 1; }, 'FIELD_UNKNOWN');
  expectTamper((m) => { m.sources.reverse(); }, 'CONTENT_SOURCE_ORDER');
  expectTamper((m) => { m.records.reverse(); }, 'CONTENT_RECORD_ORDER');
  expectTamper((m) => { m.records[0].source_refs = ['wiki.missing']; }, 'CONTENT_RECORD_SOURCE_MISSING');
  expectTamper((m) => { m.records[0].source_refs = []; }, 'CONTENT_RECORD_SOURCE_REFS_INVALID');
  expectTamper((m) => { m.records[0].record_hash = 'A'.repeat(64); }, 'CONTENT_RECORD_HASH_INVALID');
  expectTamper((m) => { m.records[0].id = 'Bad Id'; }, 'FIELD_INVALID');

  // Sanity: the untampered manifest verifies.
  assert.equal(computeContentHash(manifest), manifest.content_hash);
  assert.equal(validateFixture(base, schemaOpts).ok, true);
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


test('exact-integer identity fields accept MAX_SAFE_INTEGER and reject unsafe, fractional and negative forms separately', async (t) => {
  const { refRoot, sources, manifest } = await buildSyntheticContent(t);
  const base = makeFixture(sources, manifest);
  const opts = { schemaOnly: true };

  // RNG seeds: MAX_SAFE_INTEGER accepted; > MAX_SAFE rejected; ordinary bounds separate.
  let fixture = clone(base);
  fixture.seed_streams[0].seed = Number.MAX_SAFE_INTEGER;
  assert.equal(validateFixture(fixture, opts).ok, true);

  // Values above Number.MAX_SAFE_INTEGER alias each other in JS numbers and are rejected.
  assert.equal(9007199254740992 === 9007199254740993, true);
  for (const unsafeSeed of [Number.MAX_SAFE_INTEGER + 1, 9007199254740992, 9007199254740993, 2 ** 60]) {
    fixture = clone(base);
    fixture.seed_streams[0].seed = unsafeSeed;
    expectFixtureError(fixture, 'SEED_UNSAFE_INTEGER', opts);
  }
  for (const badSeed of [-1, 1.5, '1', true]) {
    fixture = clone(base);
    fixture.seed_streams[0].seed = badSeed;
    expectFixtureError(fixture, 'SEED_INVALID', opts);
  }

  // Command seq/tick: MAX_SAFE_INTEGER tick accepted; unsafe/fractional/negative rejected separately.
  fixture = clone(base);
  fixture.commands = [{ seq: 0, tick: Number.MAX_SAFE_INTEGER, type: 'run.start', payload: {} }];
  assert.equal(validateFixture(fixture, opts).ok, true);

  fixture = clone(base);
  fixture.commands = [{ seq: 0, tick: Number.MAX_SAFE_INTEGER + 1, type: 'run.start', payload: {} }];
  expectFixtureError(fixture, 'INTEGER_UNSAFE', opts);

  fixture = clone(base);
  fixture.commands = [{ seq: Number.MAX_SAFE_INTEGER + 1, tick: 0, type: 'run.start', payload: {} }];
  expectFixtureError(fixture, 'INTEGER_UNSAFE', opts);

  fixture = clone(base);
  fixture.commands = [{ seq: 0, tick: 1.5, type: 'run.start', payload: {} }];
  expectFixtureError(fixture, 'FIELD_INVALID', opts);

  fixture = clone(base);
  fixture.commands = [{ seq: 0, tick: -1, type: 'run.start', payload: {} }];
  expectFixtureError(fixture, 'FIELD_INVALID', opts);

  // Evidence byte counts are exact integers too.
  fixture = clone(base);
  fixture.evidence[0].bytes = Number.MAX_SAFE_INTEGER;
  assert.equal(validateFixture(fixture, opts).ok, true);

  fixture = clone(base);
  fixture.evidence[0].bytes = Number.MAX_SAFE_INTEGER + 1;
  expectFixtureError(fixture, 'INTEGER_UNSAFE', opts);

  fixture = clone(base);
  fixture.evidence[0].bytes = 1.5;
  expectFixtureError(fixture, 'FIELD_INVALID', opts);

  fixture = clone(base);
  fixture.evidence[0].bytes = -1;
  expectFixtureError(fixture, 'FIELD_INVALID', opts);

  // Legitimate non-integer stat values in expected outcomes remain allowed.
  fixture = clone(base);
  fixture.expected_outcomes[0].value = { strength: 30, life_per_level: 4, mana_per_energy: 1.5 };
  fixture.expected_outcomes.push({
    id: 'barbarian.mana_per_energy.visible',
    surface: 'visible',
    target: 'player.mana_per_energy',
    op: 'equals',
    value: 1.5,
  });
  assert.equal(validateFixture(fixture, opts).ok, true);
  void refRoot;
});

test('verification modes distinguish full, unverified-content and schema-only results', async (t) => {
  const { refRoot, sources, manifest } = await buildSyntheticContent(t);
  const fixture = makeFixture(sources, manifest);

  const full = validateFixture(fixture, { referenceRoot: refRoot, contentManifest: manifest });
  assert.equal(full.verification, 'full');
  assert.equal(full.content_verified, true);
  assert.equal(full.evidence_verified, 4);

  expectFixtureError(fixture, 'CONTENT_MANIFEST_REQUIRED', { referenceRoot: refRoot }, /--content|--allow-unverified-content/);

  const unverified = validateFixture(fixture, {
    referenceRoot: refRoot,
    allowUnverifiedContent: true,
  });
  assert.equal(unverified.ok, true);
  assert.equal(unverified.verification, 'unverified-content');
  assert.equal(unverified.content_verified, false);
  assert.equal(unverified.evidence_verified, 4);

  const schemaOnly = validateFixture(fixture, { schemaOnly: true });
  assert.equal(schemaOnly.verification, 'schema-only');
  assert.equal(schemaOnly.content_verified, false);
  assert.equal(schemaOnly.evidence_verified, 0);
  assert.equal(schemaOnly.ok, true);

  const schemaPlusHash = validateFixture(fixture, { schemaOnly: true, contentManifest: manifest });
  assert.equal(schemaPlusHash.verification, 'schema-only+content-hash');
  assert.equal(schemaPlusHash.content_verified, true);
  assert.equal(schemaPlusHash.evidence_verified, 0);

  // Mocked/fake content hash cannot pass schema-only as verified content.
  const fake = clone(fixture);
  fake.content.content_hash = 'f'.repeat(64);
  expectFixtureError(fake, 'FIXTURE_CONTENT_HASH_MISMATCH', { schemaOnly: true, contentManifest: manifest });
  const fakeSchema = validateFixture(fake, { schemaOnly: true });
  assert.equal(fakeSchema.verification, 'schema-only');
  assert.equal(fakeSchema.content_verified, false);
  void t;
});

test('validator CLI messages and statuses clearly report full, missing-content, unverified and schema-only modes', async (t) => {
  const { refRoot, sources, manifest } = await buildSyntheticContent(t);
  const fixture = makeFixture(sources, manifest);
  const cli = fileURLToPath(new URL('../validate-fixtures.mjs', import.meta.url));
  const fixturePath = writeFixtureTemp(t, fixture);
  const dir = tempDir('d2rust-cli-');
  t.after(() => cleanupDir(dir));
  const manifestPath = join(dir, 'manifest.json');
  writeFileSync(manifestPath, canonicalize(manifest), 'utf8');

  const envWithRoot = { ...process.env, D2S_REFERENCE_ROOT: refRoot };
  const envNoRoot = { ...process.env };
  delete envNoRoot.D2S_REFERENCE_ROOT;

  const full = spawnSync(process.execPath, [
    cli, '--fixture', fixturePath, '--content', manifestPath, '--reference-root', refRoot,
  ], { encoding: 'utf8', env: envWithRoot });
  assert.equal(full.status, 0, full.stderr);
  assert.match(full.stdout, /fixture VERIFIED \(full\) OK: barbarian-fresh-start \(draft\) evidence=4\/4 content=[0-9a-f]{64} sources=verified/);

  const missing = spawnSync(process.execPath, [
    cli, '--fixture', fixturePath, '--reference-root', refRoot,
  ], { encoding: 'utf8', env: envWithRoot });
  assert.equal(missing.status, 1);
  assert.equal(missing.stdout, '');
  assert.match(missing.stderr, /CONTENT_MANIFEST_REQUIRED/);
  assert.match(missing.stderr, /--content|--allow-unverified-content/);

  const unverified = spawnSync(process.execPath, [
    cli, '--fixture', fixturePath, '--reference-root', refRoot, '--allow-unverified-content',
  ], { encoding: 'utf8', env: envWithRoot });
  assert.equal(unverified.status, 0, unverified.stderr);
  assert.match(unverified.stdout, /fixture UNVERIFIED-CONTENT OK:/);
  assert.match(unverified.stdout, /unverified; --allow-unverified-content/);

  const schemaOnly = spawnSync(process.execPath, [
    cli, '--fixture', fixturePath, '--schema-only',
  ], { encoding: 'utf8', env: envNoRoot });
  assert.equal(schemaOnly.status, 0, schemaOnly.stderr);
  assert.match(schemaOnly.stdout, /fixture SCHEMA-ONLY OK:/);
  assert.match(schemaOnly.stdout, /\(unverified\)/);
  assert.equal(schemaOnly.stdout.includes('VERIFIED (full)'), false);

  const schemaPlusHash = spawnSync(process.execPath, [
    cli, '--fixture', fixturePath, '--content', manifestPath, '--schema-only',
  ], { encoding: 'utf8', env: envNoRoot });
  assert.equal(schemaPlusHash.status, 0, schemaPlusHash.stderr);
  assert.match(schemaPlusHash.stdout, /fixture SCHEMA-ONLY\+CONTENT-HASH OK:/);
  assert.match(schemaPlusHash.stdout, /manifest self-hash verified; evidence\/src not verified/);

  const conflicting = spawnSync(process.execPath, [
    cli, '--fixture', fixturePath, '--schema-only', '--allow-unverified-content',
  ], { encoding: 'utf8', env: envNoRoot });
  assert.equal(conflicting.status, 1);
  assert.match(conflicting.stderr, /mutually exclusive/);
});
