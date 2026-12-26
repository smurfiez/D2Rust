// Gate 0 content normalization: verified semantic sources -> typed records
// with per-record hashes and a portable content hash.
import {
  readFileSync, renameSync, writeFileSync, unlinkSync,
} from 'node:fs';
import { resolve } from 'node:path';
import { canonicalize } from './canonical-json.mjs';
import { computeContentHash, recordHash } from './content-hash.mjs';
import { EXTRACTORS } from './extractors.mjs';
import { isSha256Hex, sha256Hex } from './hash.mjs';
import {
  ensureOutputParent,
  resolveOutputPath,
  resolveReferenceRoot,
  resolveStockRoot,
  resolveUnderRoot,
} from './paths.mjs';
import {
  REFERENCE_APP_RELEASE,
  REFERENCE_PIN,
  appReleaseToGameBuild,
  assertReferencePin,
} from './pin.mjs';
import {
  MAX_SOURCE_BYTES,
  PolicyError,
  assertNoUnknownKeys,
  decodeTextSource,
  scanForbiddenContent,
} from './policy.mjs';
import { WikiExtractionError, extractBuildPin, normalizeText } from './wiki.mjs';

export class ContentImportError extends Error {
  constructor(code, message) {
    super(message);
    this.name = 'ContentImportError';
    this.code = code;
  }
}

export const INPUT_SCHEMA = 'd2rust.content-input/1';
export const CONTENT_SCHEMA = 'd2rust.content/1';
export const SOURCE_REPORT_SCHEMA = 'd2rust.source-report/1';

const SOURCE_ID_PATTERN = /^[a-z][a-z0-9_-]*(?:\.[a-z0-9_-]+)+$/;
const RECORD_ID_PATTERN = /^[a-z][a-z0-9_]*(?:\.[a-z0-9_]+)+$/;
const CLASS_ID_PATTERN = /^[a-z][a-z0-9-]*$/;

const INPUT_KEYS = ['schema', 'mode', 'description', 'reference', 'require_build_match', 'sources', 'records'];
const WIKI_SOURCE_KEYS = ['id', 'kind', 'uri', 'sha256', 'bytes'];
const STOCK_SOURCE_KEYS = ['id', 'kind', 'stamp_uri', 'sha256', 'bytes'];
const RECORD_KEYS = ['id', 'type', 'extractor', 'sources', 'args'];

function requireObject(value, label) {
  if (value === null || typeof value !== 'object' || Array.isArray(value)) {
    throw new ContentImportError('INPUT_INVALID', `${label} must be an object`);
  }
  return value;
}

function loadInput(inputPath) {
  let raw;
  try {
    raw = readFileSync(inputPath);
  } catch (error) {
    throw new ContentImportError('INPUT_NOT_READABLE', `cannot read input spec ${inputPath}: ${error.code ?? error.message}`);
  }
  const text = decodeTextSource(raw, `input spec ${inputPath}`);
  try {
    return JSON.parse(text);
  } catch (error) {
    throw new ContentImportError('INPUT_JSON_INVALID', `input spec is not valid JSON: ${error.message}`);
  }
}

function verifyDeclaredFile(buffer, declared, label) {
  if (typeof declared.bytes !== 'number' || !Number.isSafeInteger(declared.bytes)) {
    throw new ContentImportError(
      'FIELD_INVALID',
      `${label}.bytes must be an exact safe non-negative integer (<= Number.MAX_SAFE_INTEGER)`,
    );
  }
  if (declared.bytes < 0) {
    throw new ContentImportError('FIELD_INVALID', `${label}.bytes must be a non-negative integer`);
  }
  if (!isSha256Hex(declared.sha256)) {
    throw new ContentImportError('FIELD_INVALID', `${label}.sha256 must be 64 lowercase hex characters`);
  }
  if (buffer.length !== declared.bytes) {
    throw new ContentImportError(
      'SOURCE_SIZE_MISMATCH',
      `${label}: expected ${declared.bytes} bytes, read ${buffer.length}`,
    );
  }
  const actual = sha256Hex(buffer);
  if (actual !== declared.sha256) {
    throw new ContentImportError(
      'SOURCE_HASH_MISMATCH',
      `${label}: expected sha256 ${declared.sha256}, computed ${actual}`,
    );
  }
  return actual;
}

function readSourceFile(filePath, label, maxBytes) {
  let buffer;
  try {
    buffer = readFileSync(filePath);
  } catch (error) {
    throw new ContentImportError('SOURCE_NOT_READABLE', `${label}: cannot read source: ${error.code ?? error.message}`);
  }
  if (buffer.length > maxBytes) {
    throw new PolicyError(
      'SOURCE_TOO_LARGE',
      `${label}: ${buffer.length} bytes exceeds the ${maxBytes}-byte permitted-source limit`,
    );
  }
  return buffer;
}

async function loadSource(spec, index, context) {
  const label = `sources[${index}]`;
  requireObject(spec, label);
  if (typeof spec.id !== 'string' || !SOURCE_ID_PATTERN.test(spec.id)) {
    throw new ContentImportError('FIELD_INVALID', `${label}.id must be a typed source id`);
  }
  if (spec.kind === 'wiki-html') {
    assertNoUnknownKeys(spec, WIKI_SOURCE_KEYS, label);
    if (!context.referenceRoot) {
      throw new ContentImportError(
        'REFERENCE_ROOT_MISSING',
        'wiki-html sources require --reference-root or D2S_REFERENCE_ROOT',
      );
    }
    const { normalizedUri, filePath } = resolveUnderRoot(
      context.referenceRoot,
      spec.uri,
      `${label}.uri`,
      { allowedExtensions: ['.html', '.htm'] },
    );
    const buffer = readSourceFile(filePath, `${label} (${normalizedUri})`, MAX_SOURCE_BYTES);
    verifyDeclaredFile(buffer, spec, label);
    const html = decodeTextSource(buffer, `${label} (${normalizedUri})`);
    let build = {
      namespace: 'game_build',
      version: null,
      game_build: null,
      commit: null,
      match: false,
    };
    try {
      const pin = extractBuildPin(html, `${label} (${normalizedUri})`);
      build = {
        namespace: 'game_build',
        version: pin.build,
        game_build: pin.build,
        commit: pin.commit,
        match: pin.build === REFERENCE_PIN.build && pin.commit === REFERENCE_PIN.commit,
      };
    } catch (error) {
      if (error instanceof WikiExtractionError && error.code === 'WIKI_BUILD_PIN_MISSING') {
        build = {
          namespace: 'game_build',
          version: null,
          game_build: null,
          commit: null,
          match: false,
        };
      } else {
        throw error;
      }
    }
    return {
      id: spec.id,
      kind: 'wiki-html',
      uri: normalizedUri,
      sha256: spec.sha256,
      bytes: buffer.length,
      build,
      build_match: build.match,
      html,
      text: normalizeText(html),
    };
  }
  if (spec.kind === 'stock-table') {
    assertNoUnknownKeys(spec, STOCK_SOURCE_KEYS, label);
    if (!context.stockRoot) {
      throw new ContentImportError(
        'STOCK_ROOT_MISSING',
        'stock-table sources require --stock-root or D2S_STOCK_ROOT',
      );
    }
    const normalizedStamp = typeof spec.stamp_uri === 'string' ? spec.stamp_uri.toLowerCase() : '';
    if (!normalizedStamp.endsWith('/desktop-stamp.json') && normalizedStamp !== 'desktop-stamp.json') {
      throw new ContentImportError(
        'UNAPPROVED_STOCK_METADATA',
        `${label}.stamp_uri may only reference desktop-stamp.json for read-only build inspection; itemstats.json/skills and other Diablo II metadata are not Survivors rule content`,
      );
    }
    const { normalizedUri, filePath } = resolveUnderRoot(
      context.stockRoot,
      spec.stamp_uri,
      `${label}.stamp_uri`,
      { allowedExtensions: ['.json'] },
    );
    const buffer = readSourceFile(filePath, `${label} (${normalizedUri})`, MAX_SOURCE_BYTES);
    verifyDeclaredFile(buffer, spec, label);
    const text = decodeTextSource(buffer, `${label} (${normalizedUri})`);
    let stamp;
    try {
      stamp = JSON.parse(text);
    } catch (error) {
      throw new ContentImportError('SOURCE_JSON_INVALID', `${label}: desktop-stamp.json is not valid JSON: ${error.message}`);
    }
    if (stamp === null || typeof stamp !== 'object' || Array.isArray(stamp) || typeof stamp.app !== 'string' || stamp.app.length === 0) {
      throw new ContentImportError('STAMP_INVALID', `${label}: desktop-stamp.json must contain a non-empty "app" string`);
    }
    // desktop-stamp.json "app" is an Electron app release (YYYY.MMDD.N), a
    // different namespace from the game build (YYYYMMDD.N). Map it before
    // comparing with the pinned game build; never compare the namespaces raw.
    const mappedGameBuild = appReleaseToGameBuild(stamp.app);
    if (mappedGameBuild === null) {
      throw new ContentImportError(
        'STAMP_INVALID',
        `${label}: desktop-stamp.json "app" ${JSON.stringify(stamp.app)} is not a recognisable app release (expected YYYY.MMDD.N such as ${REFERENCE_APP_RELEASE}); refusing to guess build_match`,
      );
    }
    const build = {
      namespace: 'app_release',
      version: stamp.app,
      game_build: mappedGameBuild,
      commit: null,
      match: mappedGameBuild === REFERENCE_PIN.build,
    };
    return {
      id: spec.id,
      kind: 'stock-table',
      uri: normalizedUri,
      sha256: spec.sha256,
      bytes: buffer.length,
      build,
      build_match: build.match,
    };
  }
  throw new ContentImportError(
    'SOURCE_KIND_UNSUPPORTED',
    `${label}.kind ${JSON.stringify(spec.kind)} is not allowed; permitted kinds are wiki-html and stock-table`,
  );
}

function formatMismatch(source) {
  const { build } = source;
  const namespaceLabel = build.namespace === 'app_release' ? 'app release' : 'game build';
  const actualVersion = build.version === null
    ? 'unknown version'
    : `${namespaceLabel} ${build.version}`;
  const mapped = build.namespace === 'app_release' && build.game_build !== null
    ? ` (maps to game build ${build.game_build})`
    : '';
  const actualCommit = build.commit === null ? 'unknown commit' : `commit ${build.commit}`;
  return `${JSON.stringify(source.id)} (${source.uri}) is ${actualVersion}${mapped} / ${actualCommit} (build_match=false)`;
}

function publicSource(source) {
  return {
    id: source.id,
    kind: source.kind,
    uri: source.uri,
    sha256: source.sha256,
    bytes: source.bytes,
    build: source.build,
    build_match: source.build_match,
  };
}

function compareByKey(a, b) {
  if (a < b) return -1;
  if (a > b) return 1;
  return 0;
}

function validateRecordSpec(record, index, sourceMap, usedSourceIds) {
  const label = `records[${index}]`;
  requireObject(record, label);
  assertNoUnknownKeys(record, RECORD_KEYS, label);
  if (typeof record.id !== 'string' || !RECORD_ID_PATTERN.test(record.id)) {
    throw new ContentImportError(
      'RECORD_ID_INVALID',
      `${label}.id ${JSON.stringify(record.id)} must be a typed lowercase record id (e.g. barbarian.base_attributes)`,
    );
  }
  if (typeof record.type !== 'string' || !RECORD_ID_PATTERN.test(record.type)) {
    throw new ContentImportError(
      'RECORD_TYPE_INVALID',
      `${label}.type ${JSON.stringify(record.type)} must be a typed lowercase record type (e.g. class.base_attributes)`,
    );
  }
  if (typeof record.extractor !== 'string' || !(record.extractor in EXTRACTORS)) {
    throw new ContentImportError(
      'EXTRACTOR_UNSUPPORTED',
      `${label}.extractor ${JSON.stringify(record.extractor)} is not a supported extractor`,
    );
  }
  const extractor = EXTRACTORS[record.extractor];
  if (record.type !== extractor.outputType) {
    throw new ContentImportError(
      'RECORD_TYPE_MISMATCH',
      `${label}.type ${JSON.stringify(record.type)} does not match extractor ${record.extractor} output type ${JSON.stringify(extractor.outputType)}`,
    );
  }
  if (!Array.isArray(record.sources) || record.sources.length !== extractor.sourceCount) {
    throw new ContentImportError(
      'RECORD_SOURCES_INVALID',
      `${label}.sources must list exactly ${extractor.sourceCount} source id(s) for extractor ${record.extractor}`,
    );
  }
  const seen = new Set();
  for (const sourceId of record.sources) {
    if (typeof sourceId !== 'string' || !sourceMap.has(sourceId)) {
      throw new ContentImportError(
        'RECORD_SOURCE_MISSING',
        `${label}.sources references unknown source id ${JSON.stringify(sourceId)}`,
      );
    }
    if (seen.has(sourceId)) {
      throw new ContentImportError('RECORD_SOURCES_INVALID', `${label}.sources lists ${sourceId} twice`);
    }
    seen.add(sourceId);
    const source = sourceMap.get(sourceId);
    if (!extractor.sourceKinds.includes(source.kind)) {
      throw new ContentImportError(
        'SOURCE_NOT_AUTHORITATIVE',
        `${label}.sources references ${sourceId} of kind ${source.kind}; extractor ${record.extractor} requires ${extractor.sourceKinds.join('/')} input`,
      );
    }
    usedSourceIds.add(sourceId);
  }
  const args = record.args ?? {};
  requireObject(args, `${label}.args`);
  return { record, extractor, args, label };
}

const CLASS_SCOPED_TYPES = new Set(['class.base_attributes', 'class.starting_life']);

function validateExtractedData(recordId, type, data) {
  if (data === null || typeof data !== 'object' || Array.isArray(data)) {
    throw new ContentImportError('EXTRACTOR_OUTPUT_INVALID', `${recordId}: extractor did not return an object`);
  }
  if (CLASS_SCOPED_TYPES.has(type)) {
    if (typeof data.class_id !== 'string' || !CLASS_ID_PATTERN.test(data.class_id)) {
      throw new ContentImportError('EXTRACTOR_OUTPUT_INVALID', `${recordId}: extractor output lacks a valid class_id`);
    }
  } else if (Object.prototype.hasOwnProperty.call(data, 'class_id')) {
    throw new ContentImportError(
      'EXTRACTOR_OUTPUT_INVALID',
      `${recordId}: ${type} records are class-generic and must not carry class_id`,
    );
  }
  if (type === 'class.base_attributes') {
    for (const key of ['strength', 'dexterity', 'vitality', 'energy']) {
      if (!Number.isSafeInteger(data[key]) || data[key] < 0) {
        throw new ContentImportError('EXTRACTOR_OUTPUT_INVALID', `${recordId}: ${key} must be a non-negative integer`);
      }
    }
  } else if (type === 'class.starting_life') {
    if (!Number.isSafeInteger(data.max_life) || data.max_life < 0) {
      throw new ContentImportError('EXTRACTOR_OUTPUT_INVALID', `${recordId}: max_life must be a non-negative integer`);
    }
  } else if (type === 'run.first_hand') {
    if (!Number.isSafeInteger(data.hand_size) || !Number.isSafeInteger(data.tree_count) || data.hand_size < 1 || data.tree_count < 1 || data.one_per_tree !== true) {
      throw new ContentImportError('EXTRACTOR_OUTPUT_INVALID', `${recordId}: malformed first-hand record`);
    }
  } else if (type === 'run.initial_skills') {
    if (!Number.isSafeInteger(data.learned_skill_count) || data.learned_skill_count !== 0) {
      throw new ContentImportError('EXTRACTOR_OUTPUT_INVALID', `${recordId}: learned_skill_count must be 0`);
    }
  } else {
    throw new ContentImportError('EXTRACTOR_OUTPUT_INVALID', `${recordId}: unsupported output type ${type}`);
  }
}

function writeCanonicalJson(outArg, value) {
  const outPath = resolveOutputPath(outArg);
  ensureOutputParent(outPath);
  const payload = `${canonicalize(value)}\n`;
  const tempPath = `${outPath}.${process.pid}.tmp`;
  try {
    writeFileSync(tempPath, payload, 'utf8');
    renameSync(tempPath, outPath);
  } catch (error) {
    try {
      unlinkSync(tempPath);
    } catch {
      // Ignore cleanup failure; the original error is reported.
    }
    throw error;
  }
  return outPath;
}

/**
 * Normalize a content input spec into canonical permissioned content.
 * @returns {{manifest: object, outPath: string}}
 */
export async function normalizeContent({
  inputPath,
  outPath,
  referenceRoot = null,
  stockRoot = null,
  requireBuildMatch = false,
}) {
  if (typeof inputPath !== 'string' || inputPath.length === 0) {
    throw new ContentImportError('INPUT_REQUIRED', 'input spec path is required');
  }
  // Guard the output path early, before reading reference content.
  resolveOutputPath(outPath);
  const input = loadInput(resolve(inputPath));
  requireObject(input, 'input spec');
  scanForbiddenContent(input, 'input spec', {
    allowBytes: (path) => /^sources\[\d+\]\.bytes$/.test(path),
  });
  assertNoUnknownKeys(input, INPUT_KEYS, 'input spec');
  if (input.schema !== INPUT_SCHEMA) {
    throw new ContentImportError(
      'INPUT_SCHEMA_UNSUPPORTED',
      `input spec schema must be ${JSON.stringify(INPUT_SCHEMA)}, got ${JSON.stringify(input.schema)}`,
    );
  }
  if (input.mode !== 'normalize' && input.mode !== 'source-report') {
    throw new ContentImportError(
      'INPUT_MODE_INVALID',
      `input spec mode must be "normalize" or "source-report", got ${JSON.stringify(input.mode)}`,
    );
  }
  if (input.description !== undefined && (typeof input.description !== 'string' || input.description.length === 0)) {
    throw new ContentImportError('FIELD_INVALID', 'input spec description must be a non-empty string when present');
  }
  assertReferencePin(input.reference, 'input spec reference');
  if (typeof input.require_build_match !== 'boolean') {
    throw new ContentImportError('FIELD_INVALID', 'input spec require_build_match must be a boolean');
  }
  if (!Array.isArray(input.sources) || input.sources.length === 0) {
    throw new ContentImportError('FIELD_INVALID', 'input spec sources must be a non-empty array');
  }
  if (!Array.isArray(input.records)) {
    throw new ContentImportError('FIELD_INVALID', 'input spec records must be an array');
  }
  if (typeof requireBuildMatch !== 'boolean') {
    throw new ContentImportError('FIELD_INVALID', 'requireBuildMatch override must be a boolean');
  }
  const enforceBuildMatch = input.require_build_match || requireBuildMatch;
  if (input.mode === 'normalize' && input.records.length === 0) {
    throw new ContentImportError('RECORDS_REQUIRED', 'normalize mode requires at least one record spec');
  }
  if (input.mode === 'source-report' && input.records.length !== 0) {
    throw new ContentImportError('RECORDS_NOT_ALLOWED', 'source-report mode must not declare records');
  }

  const resolvedReferenceRoot = referenceRoot ?? process.env.D2S_REFERENCE_ROOT ?? null;
  const resolvedStockRoot = stockRoot ?? process.env.D2S_STOCK_ROOT ?? null;
  const context = {
    referenceRoot: resolvedReferenceRoot ? resolveReferenceRoot(resolvedReferenceRoot) : null,
    stockRoot: resolvedStockRoot ? resolveStockRoot(resolvedStockRoot) : null,
  };

  const sources = [];
  const sourceMap = new Map();
  for (let i = 0; i < input.sources.length; i += 1) {
    const source = await loadSource(input.sources[i], i, context);
    if (sourceMap.has(source.id)) {
      throw new ContentImportError('SOURCE_ID_DUPLICATE', `duplicate source id ${JSON.stringify(source.id)}`);
    }
    sourceMap.set(source.id, source);
    sources.push(source);
  }

  const mismatched = sources.filter((source) => !source.build_match);
  if (enforceBuildMatch && mismatched.length > 0) {
    throw new ContentImportError(
      'BUILD_MISMATCH',
      `build-identical input required for reference game build ${REFERENCE_PIN.build} / app release ${REFERENCE_APP_RELEASE} (${REFERENCE_PIN.commit}); refusing non-matching source(s): ${mismatched.map(formatMismatch).join('; ')}`,
    );
  }

  if (input.mode === 'source-report') {
    const report = {
      schema: SOURCE_REPORT_SCHEMA,
      reference: REFERENCE_PIN,
      reference_app_release: REFERENCE_APP_RELEASE,
      sources: sources.map(publicSource).sort((a, b) => compareByKey(a.id, b.id)),
      any_build_mismatch: mismatched.length > 0,
    };
    const written = writeCanonicalJson(outPath, report);
    return { manifest: report, outPath: written };
  }

  const usedSourceIds = new Set();
  const recordIds = new Set();
  const manifestRecords = [];
  for (let i = 0; i < input.records.length; i += 1) {
    const { record, extractor, args, label } = validateRecordSpec(input.records[i], i, sourceMap, usedSourceIds);
    if (recordIds.has(record.id)) {
      throw new ContentImportError('RECORD_ID_DUPLICATE', `duplicate record id ${JSON.stringify(record.id)}`);
    }
    recordIds.add(record.id);
    const recordSources = record.sources.map((sourceId) => sourceMap.get(sourceId));
    for (const source of recordSources) {
      if (!source.build_match) {
        throw new ContentImportError(
          'BUILD_MISMATCH',
          `records may not be derived from non-build-identical source ${label}: ${formatMismatch(source)}`,
        );
      }
    }
    let data;
    try {
      data = extractor.run({ sources: recordSources, args });
    } catch (error) {
      if (error && error.name === 'ExtractorError') {
        throw new ContentImportError(error.code, `${label} (${record.id}): ${error.message}`);
      }
      throw error;
    }
    validateExtractedData(record.id, record.type, data);
    const manifestRecord = {
      id: record.id,
      type: record.type,
      source_refs: [...record.sources].sort(compareByKey),
      data,
    };
    manifestRecord.record_hash = recordHash(manifestRecord);
    manifestRecords.push(manifestRecord);
  }
  for (const source of sources) {
    if (!usedSourceIds.has(source.id)) {
      throw new ContentImportError(
        'SOURCE_UNUSED',
        `source ${JSON.stringify(source.id)} is not referenced by any record; remove it or add its record`,
      );
    }
  }
  manifestRecords.sort((a, b) => compareByKey(a.id, b.id));
  scanForbiddenContent(
    manifestRecords.map((record) => ({ id: record.id, type: record.type, data: record.data })),
    'extracted records',
  );
  const manifest = {
    schema: CONTENT_SCHEMA,
    reference: REFERENCE_PIN,
    sources: sources.map(publicSource).sort((a, b) => compareByKey(a.id, b.id)),
    records: manifestRecords,
  };
  manifest.content_hash = computeContentHash(manifest);
  const written = writeCanonicalJson(outPath, manifest);
  return { manifest, outPath: written };
}
