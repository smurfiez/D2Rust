// Semantic fixture schema/validator for Gate 0.
// Fixtures describe typed, evidenced expectations for D2 Survivors rules.
// They never compare legacy JavaScript world hashes or replay bytes.
import { readFileSync } from 'node:fs';
import { computeContentHash, recordHash } from '../../content-import/lib/content-hash.mjs';
import { isSha256Hex, sha256Hex } from '../../content-import/lib/hash.mjs';
import { resolveReferenceRoot, resolveUnderRoot } from '../../content-import/lib/paths.mjs';
import { REFERENCE_PIN, assertReferencePin } from '../../content-import/lib/pin.mjs';
import {
  PolicyError,
  assertNoUnknownKeys,
  assertSafeRelativeUri,
  decodeTextSource,
  scanForbiddenContent,
} from '../../content-import/lib/policy.mjs';
import { normalizeText } from '../../content-import/lib/wiki.mjs';

export const FIXTURE_SCHEMA = 'd2rust.semantic-fixture/1';
export const CONTENT_SCHEMA = 'd2rust.content/1';

export const FIXTURE_STATUSES = Object.freeze(['draft', 'proposed', 'accepted', 'superseded']);
export const VERIFICATION_MODES = Object.freeze([
  'full',
  'unverified-content',
  'schema-only',
  'schema-only+content-hash',
]);
// Typed outcome operators/surfaces and exact structural key lists are exported
// so tests can keep the documentation JSON Schema and docs from drifting away
// from the authoritative validator.
export const OUTCOME_OPS = Object.freeze(['equals', 'contains', 'count_equals']);
export const OUTCOME_SURFACES = Object.freeze(['visible', 'mechanic']);
export const FIXTURE_TOP_LEVEL_KEYS = Object.freeze([
  'schema', 'fixture_id', 'status', 'description', 'reference', 'content',
  'initial_state', 'seed_streams', 'commands', 'expected_outcomes', 'evidence', 'not_asserted',
]);
export const CONTENT_BINDING_KEYS = Object.freeze(['schema', 'content_hash', 'record_ids']);
export const SEED_STREAM_KEYS = Object.freeze(['name', 'seed', 'draws_asserted']);
export const COMMAND_KEYS = Object.freeze(['seq', 'tick', 'type', 'payload']);
export const OUTCOME_KEYS = Object.freeze(['id', 'surface', 'target', 'op', 'value', 'evidence']);
export const EVIDENCE_KEYS = Object.freeze(['id', 'path', 'sha256', 'bytes', 'claim', 'quote']);
export const NOT_ASSERTED_KEYS = Object.freeze(['topic', 'reason']);

export class FixtureValidationError extends Error {
  constructor(code, path, message) {
    super(message);
    this.name = 'FixtureValidationError';
    this.code = code;
    this.path = path;
  }
}

function fail(code, path, message) {
  throw new FixtureValidationError(code, path, message);
}

function requireObject(value, path, label) {
  if (value === null || typeof value !== 'object' || Array.isArray(value)) {
    fail('FIELD_INVALID', path, `${label} must be an object`);
  }
  return value;
}

function requireAllowedKeys(object, allowed, path, label) {
  try {
    assertNoUnknownKeys(object, allowed, label);
  } catch (error) {
    if (error instanceof PolicyError) fail(error.code, path, error.message);
    throw error;
  }
}

function requireString(value, path, label, { pattern = null, nonEmpty = true } = {}) {
  if (typeof value !== 'string') {
    fail('FIELD_INVALID', path, `${label} must be a string`);
  }
  if (nonEmpty && value.trim().length === 0) {
    fail('FIELD_INVALID', path, `${label} must be a non-empty string`);
  }
  if (pattern && !pattern.test(value)) {
    fail('FIELD_INVALID', path, `${label} ${JSON.stringify(value)} has an invalid format`);
  }
  return value;
}

/**
 * Require an exact safe integer for identity/counter fields (RNG seeds, command
 * seq/tick, source/evidence byte counts). Values above Number.MAX_SAFE_INTEGER
 * can silently alias each other in JS numbers, so they are rejected separately
 * from type, fractional and lower-bound errors.
 */
function requireSafeInteger(value, path, label, {
  min = 0, code = 'FIELD_INVALID', unsafeCode = 'INTEGER_UNSAFE',
} = {}) {
  if (typeof value !== 'number' || !Number.isFinite(value) || !Number.isInteger(value)) {
    fail(code, path, `${label} must be an integer`);
  }
  if (!Number.isSafeInteger(value)) {
    fail(
      unsafeCode,
      path,
      `${label} ${value} is outside the exact safe-integer range (|value| <= ${Number.MAX_SAFE_INTEGER}); numeric identity would be lost`,
    );
  }
  if (value < min) {
    fail(code, path, `${label} must be >= ${min}`);
  }
  return value;
}

const FIXTURE_ID_PATTERN = /^[a-z][a-z0-9]*(?:-[a-z0-9]+)*$/;
const RECORD_ID_PATTERN = /^[a-z][a-z0-9_]*(?:\.[a-z0-9_]+)+$/;
const EVIDENCE_ID_PATTERN = /^[a-z][a-z0-9_-]*(?:\.[a-z0-9_-]+)+$/;
const SEED_STREAM_PATTERN = /^[a-z][a-z0-9_]*(?:\.[a-z0-9_]+)*$/;
const COMMAND_TYPE_PATTERN = /^[a-z][a-z0-9_]*(?:\.[a-z0-9_]+)+$/;
const SOURCE_ID_PATTERN = /^[a-z][a-z0-9_-]*(?:\.[a-z0-9_-]+)+$/;

const TOP_LEVEL_KEYS = FIXTURE_TOP_LEVEL_KEYS;
const CONTENT_KEYS = CONTENT_BINDING_KEYS;

const MANIFEST_KEYS = ['schema', 'reference', 'sources', 'records', 'content_hash'];
const MANIFEST_SOURCE_KEYS = ['id', 'kind', 'uri', 'sha256', 'bytes', 'build', 'build_match'];
const MANIFEST_BUILD_KEYS = ['namespace', 'version', 'game_build', 'commit', 'match'];
const MANIFEST_RECORD_KEYS = ['id', 'type', 'source_refs', 'data', 'record_hash'];

function compareCodeUnits(a, b) {
  if (a < b) return -1;
  if (a > b) return 1;
  return 0;
}

function requireSafeRelativeUri(value, path, label, allowedExtensions) {
  const uri = requireString(value, path, label);
  try {
    return assertSafeRelativeUri(uri, label, { allowedExtensions });
  } catch (error) {
    if (error instanceof PolicyError) fail(error.code, path, error.message);
    throw error;
  }
}

function validateEvidence(fixture, options, evidenceIds) {
  if (!Array.isArray(fixture.evidence) || fixture.evidence.length === 0) {
    fail('EVIDENCE_REQUIRED', 'evidence', 'evidence must be a non-empty array of path+hash+claim entries');
  }
  const referenceRoot = options.referenceRoot ?? null;
  let verified = 0;
  fixture.evidence.forEach((entry, index) => {
    const path = `evidence[${index}]`;
    requireObject(entry, path, path);
    requireAllowedKeys(entry, EVIDENCE_KEYS, path, path);
    const id = requireString(entry.id, `${path}.id`, 'evidence id', { pattern: EVIDENCE_ID_PATTERN });
    if (evidenceIds.has(id)) fail('EVIDENCE_ID_DUPLICATE', `${path}.id`, `duplicate evidence id ${id}`);
    evidenceIds.add(id);
    const sourcePath = requireString(entry.path, `${path}.path`, 'evidence path');
    // Portable relative URI policy (also rejects machine paths/media/traversal).
    entry.path = checkEvidencePath(sourcePath, `${path}.path`);
    if (!isSha256Hex(entry.sha256)) {
      fail('EVIDENCE_HASH_INVALID', `${path}.sha256`, 'evidence sha256 must be 64 lowercase hex characters');
    }
    if (entry.bytes !== undefined) {
      requireSafeInteger(entry.bytes, `${path}.bytes`, 'evidence bytes');
    }
    requireString(entry.claim, `${path}.claim`, 'evidence claim');
    if (entry.quote !== undefined) {
      requireString(entry.quote, `${path}.quote`, 'evidence quote');
    }
    if (referenceRoot) {
      let resolved;
      try {
        resolved = resolveUnderRoot(referenceRoot, entry.path, `${path}.path`, {
          allowedExtensions: ['.html', '.htm', '.json', '.md', '.txt'],
        });
      } catch (error) {
        fail(error.code ?? 'EVIDENCE_PATH_INVALID', `${path}.path`, error.message);
      }
      let buffer;
      try {
        buffer = readFileSync(resolved.filePath);
      } catch (error) {
        fail('EVIDENCE_NOT_READABLE', `${path}.path`, `cannot read evidence file: ${error.code ?? error.message}`);
      }
      if (entry.bytes !== undefined && buffer.length !== entry.bytes) {
        fail(
          'EVIDENCE_SIZE_MISMATCH',
          `${path}.bytes`,
          `evidence ${entry.path} is ${buffer.length} bytes, declared ${entry.bytes}`,
        );
      }
      const actualHash = sha256Hex(buffer);
      if (actualHash !== entry.sha256) {
        fail(
          'EVIDENCE_HASH_MISMATCH',
          `${path}.sha256`,
          `evidence ${entry.path} sha256 is ${actualHash}, declared ${entry.sha256}`,
        );
      }
      let text;
      try {
        text = decodeTextSource(buffer, `evidence ${entry.path}`);
      } catch (error) {
        if (error instanceof PolicyError) fail(error.code, `${path}.path`, error.message);
        throw error;
      }
      if (entry.quote !== undefined) {
        const haystack = /\.html?$/i.test(entry.path)
          ? normalizeText(text)
          : text.replace(/\s+/g, ' ').trim();
        const needle = entry.quote.replace(/\s+/g, ' ').trim();
        if (!haystack.includes(needle)) {
          fail(
            'EVIDENCE_QUOTE_NOT_FOUND',
            `${path}.quote`,
            `evidence quote was not found in ${entry.path}: ${JSON.stringify(needle.slice(0, 120))}`,
          );
        }
      }
      verified += 1;
    }
  });
  return { verified, total: fixture.evidence.length };
}

function checkEvidencePath(value, path) {
  if (value.includes('Library/Application Support') || /^[A-Za-z]:/.test(value) || value.startsWith('/')) {
    fail('MACHINE_SPECIFIC_PATH', path, 'evidence path must be relative and machine-independent');
  }
  return requireSafeRelativeUri(value, path, path, ['.html', '.htm', '.json', '.md', '.txt']);
}

function validateSeedStreams(fixture) {
  if (!Array.isArray(fixture.seed_streams) || fixture.seed_streams.length === 0) {
    fail('SEED_STREAMS_REQUIRED', 'seed_streams', 'seed_streams must be a non-empty array of named streams');
  }
  const names = new Set();
  fixture.seed_streams.forEach((entry, index) => {
    const path = `seed_streams[${index}]`;
    requireObject(entry, path, path);
    requireAllowedKeys(entry, SEED_STREAM_KEYS, path, path);
    const name = requireString(entry.name, `${path}.name`, 'stream name', { pattern: SEED_STREAM_PATTERN });
    if (names.has(name)) fail('SEED_STREAM_DUPLICATE', `${path}.name`, `duplicate seed stream name ${name}`);
    names.add(name);
    if (entry.seed !== null) {
      requireSafeInteger(entry.seed, `${path}.seed`, 'seed', {
        min: 0,
        code: 'SEED_INVALID',
        unsafeCode: 'SEED_UNSAFE_INTEGER',
      });
    }
    if (typeof entry.draws_asserted !== 'boolean') {
      fail('FIELD_INVALID', `${path}.draws_asserted`, 'draws_asserted must be a boolean');
    }
    if (entry.seed === null && entry.draws_asserted === true) {
      fail(
        'SEED_STREAM_ASSERTED_WITHOUT_SEED',
        `${path}.seed`,
        'a seed stream cannot assert draws without a concrete integer seed',
      );
    }
  });
}

function validateCommands(fixture) {
  if (!Array.isArray(fixture.commands)) {
    fail('FIELD_INVALID', 'commands', 'commands must be an array of ordered typed command steps');
  }
  let previousTick = -1;
  fixture.commands.forEach((step, index) => {
    const path = `commands[${index}]`;
    requireObject(step, path, path);
    requireAllowedKeys(step, COMMAND_KEYS, path, path);
    requireSafeInteger(step.seq, `${path}.seq`, 'command seq');
    if (step.seq !== index) {
      fail('COMMAND_ORDER_INVALID', `${path}.seq`, `command seq must be ${index} (ordered contiguous steps), got ${step.seq}`);
    }
    requireSafeInteger(step.tick, `${path}.tick`, 'command tick');
    if (step.tick < previousTick) {
      fail('COMMAND_ORDER_INVALID', `${path}.tick`, `command tick ${step.tick} precedes previous tick ${previousTick}`);
    }
    previousTick = step.tick;
    requireString(step.type, `${path}.type`, 'command type', { pattern: COMMAND_TYPE_PATTERN });
    requireObject(step.payload, `${path}.payload`, `${path}.payload`);
  });
}

function validateContainsValue(value, path) {
  if (value === null || value === undefined) {
    fail('OUTCOME_CONTAINS_VALUE_INVALID', path, 'contains value must be a non-null member expectation');
  }
  if (typeof value === 'string') {
    if (value.length === 0) {
      fail('OUTCOME_CONTAINS_VALUE_INVALID', path, 'contains value string must not be empty');
    }
    return;
  }
  if (typeof value === 'number') {
    if (!Number.isFinite(value)) {
      fail('OUTCOME_CONTAINS_VALUE_INVALID', path, 'contains value number must be finite');
    }
    return;
  }
  if (typeof value === 'boolean') return;
  if (Array.isArray(value)) {
    if (value.length === 0) {
      fail('OUTCOME_CONTAINS_VALUE_INVALID', path, 'contains value array must not be empty');
    }
    return;
  }
  if (typeof value === 'object') {
    if (Object.keys(value).length === 0) {
      fail('OUTCOME_CONTAINS_VALUE_INVALID', path, 'contains value object must not be empty');
    }
    return;
  }
  fail('OUTCOME_CONTAINS_VALUE_INVALID', path, `contains value type ${typeof value} is not a JSON member expectation`);
}

function validateOutcomes(fixture, evidenceIds) {
  if (!Array.isArray(fixture.expected_outcomes) || fixture.expected_outcomes.length === 0) {
    fail('OUTCOMES_REQUIRED', 'expected_outcomes', 'expected_outcomes must be a non-empty array');
  }
  const ids = new Set();
  fixture.expected_outcomes.forEach((outcome, index) => {
    const path = `expected_outcomes[${index}]`;
    requireObject(outcome, path, path);
    requireAllowedKeys(outcome, OUTCOME_KEYS, path, path);
    const id = requireString(outcome.id, `${path}.id`, 'outcome id', { pattern: RECORD_ID_PATTERN });
    if (ids.has(id)) fail('OUTCOME_ID_DUPLICATE', `${path}.id`, `duplicate outcome id ${id}`);
    ids.add(id);
    if (!OUTCOME_SURFACES.includes(outcome.surface)) {
      fail('OUTCOME_SURFACE_INVALID', `${path}.surface`, `outcome surface must be one of ${OUTCOME_SURFACES.join(', ')}`);
    }
    requireString(outcome.target, `${path}.target`, 'outcome target', { pattern: RECORD_ID_PATTERN });
    if (!OUTCOME_OPS.includes(outcome.op)) {
      fail('OUTCOME_OP_INVALID', `${path}.op`, `outcome op must be one of ${OUTCOME_OPS.join(', ')}`);
    }
    if (!Object.prototype.hasOwnProperty.call(outcome, 'value')) {
      fail('FIELD_REQUIRED', `${path}.value`, 'expected outcome requires a value');
    }
    // Operator value typing:
    // - equals carries any stat/visible JSON value; legitimate non-integer
    //   stats (e.g. 1.5 life per level) stay allowed.
    // - contains is a positive membership expectation for a collection/string
    //   target: the expected member must be a non-null non-empty scalar/object
    //   (empty strings, arrays and objects would match everything).
    // - count_equals is an exact non-negative safe-integer count.
    if (outcome.op === 'count_equals') {
      requireSafeInteger(outcome.value, `${path}.value`, 'count_equals value', {
        min: 0,
        code: 'OUTCOME_COUNT_INVALID',
      });
    } else if (outcome.op === 'contains') {
      validateContainsValue(outcome.value, `${path}.value`);
    }
    if (outcome.evidence !== undefined) {
      if (!Array.isArray(outcome.evidence) || outcome.evidence.length === 0) {
        fail('FIELD_INVALID', `${path}.evidence`, 'outcome evidence must be a non-empty array of evidence ids');
      }
      for (const [refIndex, ref] of outcome.evidence.entries()) {
        if (typeof ref !== 'string' || !evidenceIds.has(ref)) {
          fail(
            'OUTCOME_EVIDENCE_MISSING',
            `${path}.evidence[${refIndex}]`,
            `outcome references unknown evidence id ${JSON.stringify(ref)}`,
          );
        }
      }
    }
  });
}

function validateNotAsserted(fixture) {
  if (!Array.isArray(fixture.not_asserted) || fixture.not_asserted.length === 0) {
    fail('NOT_ASSERTED_REQUIRED', 'not_asserted', 'not_asserted must be a non-empty array of explicit non-assertions');
  }
  const topics = new Set();
  fixture.not_asserted.forEach((entry, index) => {
    const path = `not_asserted[${index}]`;
    requireObject(entry, path, path);
    requireAllowedKeys(entry, NOT_ASSERTED_KEYS, path, path);
    const topic = requireString(entry.topic, `${path}.topic`, 'not_asserted topic');
    if (topics.has(topic)) fail('NOT_ASSERTED_DUPLICATE', `${path}.topic`, `duplicate not_asserted topic ${topic}`);
    topics.add(topic);
    requireString(entry.reason, `${path}.reason`, 'not_asserted reason');
  });
}

/**
 * Fully validate a normalized content manifest: exact keys, no unhashed
 * unapproved fields, portable source URIs, reference pin/build provenance,
 * canonical record ordering, per-record hashes, portable content hash,
 * fixture binding, and (when verifySources) source bytes/hash against the
 * reference root. All failures are FixtureValidationError.
 */
function verifyContentManifest(manifest, fixture, { referenceRoot = null, verifySources = false } = {}) {
  if (manifest === null || typeof manifest !== 'object' || Array.isArray(manifest)) {
    fail('CONTENT_MANIFEST_INVALID', 'content', 'content manifest must be an object');
  }
  try {
    scanForbiddenContent(manifest, 'content manifest', {
      allowBytes: (path) => /^sources\[\d+\]\.bytes$/.test(path),
    });
  } catch (error) {
    if (error instanceof PolicyError) fail(error.code, 'content', error.message);
    throw error;
  }
  requireAllowedKeys(manifest, MANIFEST_KEYS, 'content', 'content manifest');
  if (manifest.schema !== CONTENT_SCHEMA) {
    fail('CONTENT_SCHEMA_UNSUPPORTED', 'content.schema', `content manifest schema must be ${CONTENT_SCHEMA}`);
  }
  try {
    assertReferencePin(manifest.reference, 'content manifest reference');
  } catch (error) {
    fail(error.code ?? 'REFERENCE_PIN_INVALID', 'content.reference', error.message);
  }
  if (!Array.isArray(manifest.sources) || manifest.sources.length === 0) {
    fail('CONTENT_MANIFEST_INVALID', 'content.sources', 'content manifest must contain a non-empty sources array');
  }
  if (!Array.isArray(manifest.records) || manifest.records.length === 0) {
    fail('CONTENT_MANIFEST_INVALID', 'content.records', 'content manifest must contain a non-empty records array');
  }
  if (!isSha256Hex(manifest.content_hash)) {
    fail('CONTENT_HASH_INVALID', 'content.content_hash', 'content_hash must be 64 lowercase hex characters');
  }

  const sourceIds = new Set();
  const sourceOrder = [];
  manifest.sources.forEach((source, index) => {
    const path = `content.sources[${index}]`;
    requireObject(source, path, path);
    requireAllowedKeys(source, MANIFEST_SOURCE_KEYS, path, path);
    const id = requireString(source.id, `${path}.id`, 'source id', { pattern: SOURCE_ID_PATTERN });
    if (sourceIds.has(id)) fail('CONTENT_SOURCE_ID_DUPLICATE', `${path}.id`, `duplicate content source id ${id}`);
    sourceIds.add(id);
    sourceOrder.push(id);
    if (source.kind !== 'wiki-html') {
      fail(
        'CONTENT_SOURCE_KIND_UNSUPPORTED',
        `${path}.kind`,
        `normalized content manifests may only contain wiki-html semantic sources, got ${JSON.stringify(source.kind)}`,
      );
    }
    const uri = requireSafeRelativeUri(source.uri, `${path}.uri`, 'source uri', ['.html', '.htm']);
    if (!isSha256Hex(source.sha256)) {
      fail('CONTENT_SOURCE_HASH_INVALID', `${path}.sha256`, 'source sha256 must be 64 lowercase hex characters');
    }
    requireSafeInteger(source.bytes, `${path}.bytes`, 'source bytes');
    if (source.build_match !== true) {
      fail('CONTENT_BUILD_MISMATCH', `${path}.build_match`, 'normalized content manifest contains a non-build-matching source');
    }
    requireObject(source.build, `${path}.build`, `${path}.build`);
    requireAllowedKeys(source.build, MANIFEST_BUILD_KEYS, `${path}.build`, `${path}.build`);
    if (source.build.namespace !== 'game_build') {
      fail(
        'CONTENT_SOURCE_BUILD_INVALID',
        `${path}.build.namespace`,
        `wiki source build namespace must be "game_build", got ${JSON.stringify(source.build.namespace)}`,
      );
    }
    if (
      source.build.version !== REFERENCE_PIN.build
      || source.build.game_build !== REFERENCE_PIN.build
      || source.build.commit !== REFERENCE_PIN.commit
      || source.build.match !== true
    ) {
      fail(
        'CONTENT_SOURCE_BUILD_INVALID',
        `${path}.build`,
        `source build metadata must be pinned game build ${REFERENCE_PIN.build} / commit ${REFERENCE_PIN.commit}`,
      );
    }
    if (verifySources) {
      if (!referenceRoot) {
        fail('REFERENCE_ROOT_MISSING', 'content.sources', 'manifest source verification requires a reference root');
      }
      let resolved;
      try {
        resolved = resolveUnderRoot(referenceRoot, uri, `${path}.uri`, { allowedExtensions: ['.html', '.htm'] });
      } catch (error) {
        if (error instanceof PolicyError) fail(error.code, `${path}.uri`, error.message);
        if (error && error.code === 'SOURCE_NOT_FOUND') {
          fail('CONTENT_SOURCE_NOT_FOUND', `${path}.uri`, `content manifest source does not exist under the reference root: ${uri}`);
        }
        fail(error?.code ?? 'CONTENT_SOURCE_INVALID', `${path}.uri`, error?.message ?? String(error));
      }
      let buffer;
      try {
        buffer = readFileSync(resolved.filePath);
      } catch (error) {
        fail('CONTENT_SOURCE_NOT_READABLE', `${path}.uri`, `cannot read content source ${uri}: ${error.code ?? error.message}`);
      }
      if (buffer.length !== source.bytes) {
        fail(
          'CONTENT_SOURCE_SIZE_MISMATCH',
          `${path}.bytes`,
          `content source ${uri} is ${buffer.length} bytes, manifest declares ${source.bytes}`,
        );
      }
      const actualHash = sha256Hex(buffer);
      if (actualHash !== source.sha256) {
        fail(
          'CONTENT_SOURCE_HASH_MISMATCH',
          `${path}.sha256`,
          `content source ${uri} sha256 is ${actualHash}, manifest declares ${source.sha256}`,
        );
      }
      try {
        decodeTextSource(buffer, `content manifest source ${uri}`);
      } catch (error) {
        if (error instanceof PolicyError) fail(error.code, `${path}.uri`, error.message);
        throw error;
      }
    }
  });
  const sortedSources = [...sourceOrder].sort(compareCodeUnits);
  if (sourceOrder.some((id, index) => id !== sortedSources[index])) {
    fail('CONTENT_SOURCE_ORDER', 'content.sources', 'manifest sources must be sorted by id in canonical output');
  }

  const usedSources = new Set();
  const recordIds = [];
  const recordIdSet = new Set();
  manifest.records.forEach((record, index) => {
    const path = `content.records[${index}]`;
    requireObject(record, path, path);
    requireAllowedKeys(record, MANIFEST_RECORD_KEYS, path, path);
    const id = requireString(record.id, `${path}.id`, 'record id', { pattern: RECORD_ID_PATTERN });
    if (recordIdSet.has(id)) fail('CONTENT_RECORD_ID_DUPLICATE', `${path}.id`, `duplicate content record id ${id}`);
    recordIdSet.add(id);
    recordIds.push(id);
    requireString(record.type, `${path}.type`, 'record type', { pattern: RECORD_ID_PATTERN });
    if (!Array.isArray(record.source_refs) || record.source_refs.length === 0) {
      fail('CONTENT_RECORD_SOURCE_REFS_INVALID', `${path}.source_refs`, 'record source_refs must be a non-empty array');
    }
    const refs = [];
    for (const [refIndex, ref] of record.source_refs.entries()) {
      requireString(ref, `${path}.source_refs[${refIndex}]`, 'record source ref', { pattern: SOURCE_ID_PATTERN });
      if (!sourceIds.has(ref)) {
        fail('CONTENT_RECORD_SOURCE_MISSING', `${path}.source_refs[${refIndex}]`, `record references unknown source id ${ref}`);
      }
      if (refs.includes(ref)) {
        fail('CONTENT_RECORD_SOURCE_DUPLICATE', `${path}.source_refs[${refIndex}]`, `record lists source ${ref} twice`);
      }
      refs.push(ref);
    }
    const sortedRefs = [...refs].sort(compareCodeUnits);
    if (refs.some((ref, refIndex) => ref !== sortedRefs[refIndex])) {
      fail('CONTENT_RECORD_SOURCE_ORDER', `${path}.source_refs`, 'record source_refs must be sorted by id');
    }
    for (const ref of refs) usedSources.add(ref);
    requireObject(record.data, `${path}.data`, `${path}.data`);
    if (!isSha256Hex(record.record_hash)) {
      fail('CONTENT_RECORD_HASH_INVALID', `${path}.record_hash`, 'record_hash must be 64 lowercase hex characters');
    }
    const expectedHash = recordHash(record);
    if (record.record_hash !== expectedHash) {
      fail(
        'RECORD_HASH_MISMATCH',
        `${path}.record_hash`,
        `record ${record.id} record_hash ${JSON.stringify(record.record_hash)} does not match ${expectedHash}`,
      );
    }
  });
  for (const sourceId of sourceIds) {
    if (!usedSources.has(sourceId)) {
      fail('CONTENT_SOURCE_UNUSED', 'content.sources', `manifest source ${sourceId} is not referenced by any record`);
    }
  }
  const sortedRecordIds = [...recordIds].sort(compareCodeUnits);
  if (recordIds.some((id, index) => id !== sortedRecordIds[index])) {
    fail('CONTENT_RECORD_ORDER', 'content.records', 'manifest records must be sorted by id in canonical output');
  }

  const recomputed = computeContentHash(manifest);
  if (recomputed !== manifest.content_hash) {
    fail(
      'CONTENT_HASH_MISMATCH',
      'content.content_hash',
      `content manifest content_hash ${manifest.content_hash} does not match recomputed ${recomputed}`,
    );
  }
  if (fixture.content.content_hash !== manifest.content_hash) {
    fail(
      'FIXTURE_CONTENT_HASH_MISMATCH',
      'content.content_hash',
      `fixture content_hash ${fixture.content.content_hash} does not match manifest ${manifest.content_hash}`,
    );
  }
  for (const [index, recordId] of fixture.content.record_ids.entries()) {
    if (!recordIdSet.has(recordId)) {
      fail(
        'FIXTURE_CONTENT_RECORD_MISSING',
        `content.record_ids[${index}]`,
        `fixture references content record ${recordId} that is absent from the manifest`,
      );
    }
  }
  return true;
}

/**
 * Validate a semantic fixture object.
 * @param {object} fixture parsed fixture JSON
 * @param {{
 *   referenceRoot?: string|null,
 *   contentManifest?: object|null,
 *   schemaOnly?: boolean,
 *   allowUnverifiedContent?: boolean,
 * }} options
 */
export function validateFixture(fixture, options = {}) {
  if (options === null || typeof options !== 'object' || Array.isArray(options)) {
    fail('OPTION_INVALID', '$', 'validateFixture options must be an object');
  }
  if (options.allowUnverifiedContent !== undefined && typeof options.allowUnverifiedContent !== 'boolean') {
    fail('OPTION_INVALID', '$', 'allowUnverifiedContent must be a boolean');
  }
  const schemaOnly = options.schemaOnly === true;
  const allowUnverifiedContent = options.allowUnverifiedContent === true;
  const envRoot = process.env.D2S_REFERENCE_ROOT ?? null;
  const requestedReferenceRoot = schemaOnly
    ? null
    : (options.referenceRoot ?? envRoot);
  if (!schemaOnly && !requestedReferenceRoot) {
    fail(
      'REFERENCE_ROOT_MISSING',
      '$',
      'evidence verification requires --reference-root or D2S_REFERENCE_ROOT (or pass --schema-only for format-only validation)',
    );
  }
  // Resolve once to a real directory so evidence and manifest source checks
  // share identical root confinement (including symlinked temp roots).
  const effectiveReferenceRoot = requestedReferenceRoot
    ? resolveReferenceRoot(requestedReferenceRoot)
    : null;
  const effectiveOptions = { referenceRoot: effectiveReferenceRoot };
  requireObject(fixture, '$', 'fixture');
  try {
    scanForbiddenContent(fixture, 'fixture', {
      allowBytes: (path) => /^evidence\[\d+\]\.bytes$/.test(path),
    });
  } catch (error) {
    if (error instanceof PolicyError) fail(error.code, '$', error.message);
    throw error;
  }
  requireAllowedKeys(fixture, TOP_LEVEL_KEYS, '$', 'fixture');
  if (fixture.schema !== FIXTURE_SCHEMA) {
    fail('FIXTURE_SCHEMA_UNSUPPORTED', 'schema', `fixture schema must be ${FIXTURE_SCHEMA}`);
  }
  requireString(fixture.fixture_id, 'fixture_id', 'fixture_id', { pattern: FIXTURE_ID_PATTERN });
  if (!FIXTURE_STATUSES.includes(fixture.status)) {
    fail('FIXTURE_STATUS_INVALID', 'status', `status must be one of ${FIXTURE_STATUSES.join(', ')}`);
  }
  if (fixture.description !== undefined) {
    requireString(fixture.description, 'description', 'description');
  }
  try {
    assertReferencePin(fixture.reference, 'fixture reference');
  } catch (error) {
    fail(error.code ?? 'REFERENCE_PIN_INVALID', 'reference', error.message);
  }
  requireObject(fixture.content, 'content', 'content');
  requireAllowedKeys(fixture.content, CONTENT_KEYS, 'content', 'content');
  if (fixture.content.schema !== CONTENT_SCHEMA) {
    fail('CONTENT_SCHEMA_UNSUPPORTED', 'content.schema', `content schema must be ${CONTENT_SCHEMA}`);
  }
  if (!isSha256Hex(fixture.content.content_hash)) {
    fail('CONTENT_HASH_INVALID', 'content.content_hash', 'content.content_hash must be 64 lowercase hex characters');
  }
  if (!Array.isArray(fixture.content.record_ids) || fixture.content.record_ids.length === 0) {
    fail('FIELD_INVALID', 'content.record_ids', 'content.record_ids must be a non-empty array');
  }
  const recordIdSet = new Set();
  fixture.content.record_ids.forEach((recordId, index) => {
    const path = `content.record_ids[${index}]`;
    requireString(recordId, path, 'content record id', { pattern: RECORD_ID_PATTERN });
    if (recordIdSet.has(recordId)) fail('FIELD_INVALID', path, `duplicate content record id ${recordId}`);
    recordIdSet.add(recordId);
  });
  requireObject(fixture.initial_state, 'initial_state', 'initial_state');
  if (Object.keys(fixture.initial_state).length === 0) {
    fail('FIELD_INVALID', 'initial_state', 'initial_state must not be empty');
  }
  validateSeedStreams(fixture);
  validateCommands(fixture);
  const evidenceIds = new Set();
  const evidenceSummary = validateEvidence(fixture, effectiveOptions, evidenceIds);
  validateOutcomes(fixture, evidenceIds);
  validateNotAsserted(fixture);

  const hasManifest = options.contentManifest !== undefined && options.contentManifest !== null;
  let contentVerified = false;
  let verification;
  if (schemaOnly) {
    if (hasManifest) {
      contentVerified = verifyContentManifest(options.contentManifest, fixture, {
        verifySources: false,
      });
      verification = 'schema-only+content-hash';
    } else {
      verification = 'schema-only';
    }
  } else if (hasManifest) {
    contentVerified = verifyContentManifest(options.contentManifest, fixture, {
      referenceRoot: effectiveReferenceRoot,
      verifySources: true,
    });
    verification = 'full';
  } else if (allowUnverifiedContent) {
    verification = 'unverified-content';
  } else {
    fail(
      'CONTENT_MANIFEST_REQUIRED',
      'content',
      'non-schema validation requires --content <manifest.json> to verify the fixture content hash and records (or pass --allow-unverified-content for an explicitly unverified run)',
    );
  }
  return {
    ok: true,
    fixture_id: fixture.fixture_id,
    status: fixture.status,
    content_hash: fixture.content.content_hash,
    evidence_count: evidenceSummary.total,
    evidence_verified: evidenceSummary.verified,
    content_verified: contentVerified,
    verification,
  };
}

export function readFixtureFile(fixturePath) {
  let raw;
  try {
    raw = readFileSync(fixturePath);
  } catch (error) {
    fail('FIXTURE_NOT_READABLE', '$', `cannot read fixture ${fixturePath}: ${error.code ?? error.message}`);
  }
  let text;
  try {
    text = decodeTextSource(raw, `fixture ${fixturePath}`);
  } catch (error) {
    if (error instanceof PolicyError) fail(error.code, '$', error.message);
    throw error;
  }
  try {
    return JSON.parse(text);
  } catch (error) {
    fail('FIXTURE_JSON_INVALID', '$', `fixture is not valid JSON: ${error.message}`);
  }
}

export function readContentManifestFile(manifestPath) {
  let raw;
  try {
    raw = readFileSync(manifestPath);
  } catch (error) {
    fail('CONTENT_NOT_READABLE', '$', `cannot read content manifest ${manifestPath}: ${error.code ?? error.message}`);
  }
  let text;
  try {
    text = decodeTextSource(raw, `content manifest ${manifestPath}`);
  } catch (error) {
    if (error instanceof PolicyError) fail(error.code, '$', error.message);
    throw error;
  }
  try {
    return JSON.parse(text);
  } catch (error) {
    fail('CONTENT_JSON_INVALID', '$', `content manifest is not valid JSON: ${error.message}`);
  }
}

export { REFERENCE_PIN };
