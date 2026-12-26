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

function requireInteger(value, path, label, { min = 0 } = {}) {
  if (!Number.isInteger(value) || value < min) {
    fail('FIELD_INVALID', path, `${label} must be an integer >= ${min}`);
  }
  return value;
}

const FIXTURE_ID_PATTERN = /^[a-z][a-z0-9]*(?:-[a-z0-9]+)*$/;
const RECORD_ID_PATTERN = /^[a-z][a-z0-9_]*(?:\.[a-z0-9_]+)+$/;
const EVIDENCE_ID_PATTERN = /^[a-z][a-z0-9_-]*(?:\.[a-z0-9_-]+)+$/;
const SEED_STREAM_PATTERN = /^[a-z][a-z0-9_]*(?:\.[a-z0-9_]+)*$/;
const COMMAND_TYPE_PATTERN = /^[a-z][a-z0-9_]*(?:\.[a-z0-9_]+)+$/;

const TOP_LEVEL_KEYS = [
  'schema', 'fixture_id', 'status', 'description', 'reference', 'content',
  'initial_state', 'seed_streams', 'commands', 'expected_outcomes', 'evidence', 'not_asserted',
];
const CONTENT_KEYS = ['schema', 'content_hash', 'record_ids'];
const SEED_STREAM_KEYS = ['name', 'seed', 'draws_asserted'];
const COMMAND_KEYS = ['seq', 'tick', 'type', 'payload'];
const OUTCOME_KEYS = ['id', 'surface', 'target', 'op', 'value', 'evidence'];
const EVIDENCE_KEYS = ['id', 'path', 'sha256', 'bytes', 'claim', 'quote'];
const NOT_ASSERTED_KEYS = ['topic', 'reason'];

function validateEvidence(fixture, options, evidenceIds) {
  if (!Array.isArray(fixture.evidence) || fixture.evidence.length === 0) {
    fail('EVIDENCE_REQUIRED', 'evidence', 'evidence must be a non-empty array of path+hash+claim entries');
  }
  const referenceRoot = options.referenceRoot
    ? resolveReferenceRoot(options.referenceRoot)
    : null;
  let verified = 0;
  fixture.evidence.forEach((entry, index) => {
    const path = `evidence[${index}]`;
    requireObject(entry, path, path);
    requireAllowedKeys(entry, EVIDENCE_KEYS, path, path);
    const id = requireString(entry.id, `${path}.id`, 'evidence id', { pattern: EVIDENCE_ID_PATTERN });
    if (evidenceIds.has(id)) fail('EVIDENCE_ID_DUPLICATE', `${path}.id`, `duplicate evidence id ${id}`);
    evidenceIds.add(id);
    const sourcePath = requireString(entry.path, `${path}.path`, 'evidence path');
    try {
      // Validated again on resolution; reject machine paths/media before any read.
      const normalizedPath = checkEvidencePath(sourcePath, `${path}.path`);
      entry.path = normalizedPath;
    } catch (error) {
      if (error instanceof PolicyError) fail(error.code, `${path}.path`, error.message);
      throw error;
    }
    if (!isSha256Hex(entry.sha256)) {
      fail('EVIDENCE_HASH_INVALID', `${path}.sha256`, 'evidence sha256 must be 64 lowercase hex characters');
    }
    if (entry.bytes !== undefined) {
      requireInteger(entry.bytes, `${path}.bytes`, 'evidence bytes');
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
      let actualHash;
      try {
        actualHash = sha256Hex(buffer);
      } catch (error) {
        fail('EVIDENCE_HASH_INVALID', `${path}.sha256`, error.message);
      }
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
        fail(error.code ?? 'EVIDENCE_NOT_TEXT', `${path}.path`, error.message);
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
  // Reuse the shared relative-URI/path policy.
  return policyAssertSafeRelativeUri(value, path, ['.html', '.htm', '.json', '.md', '.txt']);
}

// Local wrapper so policy failures surface with the fixture path.
function policyAssertSafeRelativeUri(value, path, allowedExtensions) {
  try {
    return assertSafeRelativeUri(value, path, { allowedExtensions });
  } catch (error) {
    if (error instanceof PolicyError) fail(error.code, path, error.message);
    throw error;
  }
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
    if (entry.seed !== null && (!Number.isInteger(entry.seed) || entry.seed < 0)) {
      fail('SEED_INVALID', `${path}.seed`, 'seed must be a non-negative integer or null when unasserted');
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
    requireInteger(step.seq, `${path}.seq`, 'command seq');
    if (step.seq !== index) {
      fail('COMMAND_ORDER_INVALID', `${path}.seq`, `command seq must be ${index} (ordered contiguous steps), got ${step.seq}`);
    }
    requireInteger(step.tick, `${path}.tick`, 'command tick');
    if (step.tick < previousTick) {
      fail('COMMAND_ORDER_INVALID', `${path}.tick`, `command tick ${step.tick} precedes previous tick ${previousTick}`);
    }
    previousTick = step.tick;
    requireString(step.type, `${path}.type`, 'command type', { pattern: COMMAND_TYPE_PATTERN });
    requireObject(step.payload, `${path}.payload`, `${path}.payload`);
  });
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
    if (outcome.surface !== 'visible' && outcome.surface !== 'mechanic') {
      fail('OUTCOME_SURFACE_INVALID', `${path}.surface`, 'outcome surface must be "visible" or "mechanic"');
    }
    requireString(outcome.target, `${path}.target`, 'outcome target', { pattern: RECORD_ID_PATTERN });
    if (!['equals', 'contains', 'count_equals'].includes(outcome.op)) {
      fail('OUTCOME_OP_INVALID', `${path}.op`, 'outcome op must be equals, contains, or count_equals');
    }
    if (!Object.prototype.hasOwnProperty.call(outcome, 'value')) {
      fail('FIELD_REQUIRED', `${path}.value`, 'expected outcome requires a value');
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

function verifyContentManifest(manifest, fixture) {
  requireObject(manifest, 'content', 'content manifest');
  if (manifest.schema !== CONTENT_SCHEMA) {
    fail('CONTENT_SCHEMA_UNSUPPORTED', 'content', `content manifest schema must be ${CONTENT_SCHEMA}`);
  }
  try {
    assertReferencePin(manifest.reference, 'content manifest reference');
  } catch (error) {
    fail(error.code ?? 'REFERENCE_PIN_INVALID', 'content.reference', error.message);
  }
  if (!Array.isArray(manifest.sources) || !Array.isArray(manifest.records)) {
    fail('CONTENT_MANIFEST_INVALID', 'content', 'content manifest must contain sources and records arrays');
  }
  if (manifest.sources.some((source) => source.build_match !== true)) {
    fail('CONTENT_BUILD_MISMATCH', 'content.sources', 'normalized content manifest contains a non-build-matching source');
  }
  if (!isSha256Hex(manifest.content_hash)) {
    fail('CONTENT_HASH_INVALID', 'content.content_hash', 'content_hash must be 64 lowercase hex characters');
  }
  for (const [index, record] of manifest.records.entries()) {
    requireObject(record, `content.records[${index}]`, `record ${index}`);
    if (typeof record.id !== 'string' || typeof record.type !== 'string' || !Array.isArray(record.source_refs)
      || record.data === null || typeof record.data !== 'object') {
      fail('CONTENT_MANIFEST_INVALID', `content.records[${index}]`, 'record lacks id/type/source_refs/data');
    }
    const expectedHash = recordHash(record);
    if (record.record_hash !== expectedHash) {
      fail(
        'RECORD_HASH_MISMATCH',
        `content.records[${index}].record_hash`,
        `record ${record.id} record_hash ${JSON.stringify(record.record_hash)} does not match ${expectedHash}`,
      );
    }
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
  const manifestIds = new Set(manifest.records.map((record) => record.id));
  for (const [index, recordId] of fixture.content.record_ids.entries()) {
    if (!manifestIds.has(recordId)) {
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
 * @param {{referenceRoot?: string|null, contentManifest?: object|null, schemaOnly?: boolean}} options
 */
export function validateFixture(fixture, options = {}) {
  const schemaOnly = options.schemaOnly === true;
  const envRoot = process.env.D2S_REFERENCE_ROOT ?? null;
  const effectiveReferenceRoot = schemaOnly
    ? null
    : (options.referenceRoot ?? envRoot);
  if (!schemaOnly && !effectiveReferenceRoot) {
    fail(
      'REFERENCE_ROOT_MISSING',
      '$',
      'evidence verification requires --reference-root or D2S_REFERENCE_ROOT (or pass --schema-only for format-only validation)',
    );
  }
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
  let contentVerified = false;
  if (options.contentManifest) {
    contentVerified = verifyContentManifest(options.contentManifest, fixture);
  }
  return {
    ok: true,
    fixture_id: fixture.fixture_id,
    status: fixture.status,
    content_hash: fixture.content.content_hash,
    evidence_count: evidenceSummary.total,
    evidence_verified: evidenceSummary.verified,
    content_verified: contentVerified,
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
