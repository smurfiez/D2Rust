// Typed extractors for the Gate 0 barbarian fresh-start evidence.
// Extractors read only hash-verified semantic wiki pages and fail explicitly
// when the expected wiki layout or rule sentence is absent.
import { parseSectionTables } from './wiki.mjs';

export class ExtractorError extends Error {
  constructor(code, message) {
    super(message);
    this.name = 'ExtractorError';
    this.code = code;
  }
}

const CLASS_ID_PATTERN = /^[a-z][a-z0-9-]*$/;

function requireArgsObject(args) {
  if (!args || typeof args !== 'object' || Array.isArray(args)) {
    throw new ExtractorError('EXTRACTOR_ARGS_INVALID', 'extractor args must be an object');
  }
  return args;
}

function requireClassId(args) {
  const keys = Object.keys(requireArgsObject(args));
  for (const key of keys) {
    if (key !== 'class_id') {
      throw new ExtractorError('EXTRACTOR_ARGS_INVALID', `unknown extractor arg ${JSON.stringify(key)}`);
    }
  }
  if (typeof args.class_id !== 'string' || !CLASS_ID_PATTERN.test(args.class_id)) {
    throw new ExtractorError('EXTRACTOR_ARGS_INVALID', 'args.class_id must be a lowercase class id');
  }
  return args.class_id;
}

// Class-generic run extractors take no arguments: their wiki evidence is not
// per-class, so callers must not pass (or pretend) a class scope here.
function requireNoArgs(args) {
  const keys = Object.keys(requireArgsObject(args));
  if (keys.length > 0) {
    throw new ExtractorError(
      'EXTRACTOR_ARGS_INVALID',
      `this class-generic extractor takes no args; got ${keys.join(', ')}`,
    );
  }
}

function parseIntegerCell(value, label) {
  if (!/^\d+$/.test(value)) {
    throw new ExtractorError('EXTRACTOR_VALUE_NOT_INTEGER', `${label} is not an integer: ${JSON.stringify(value)}`);
  }
  const number = Number.parseInt(value, 10);
  if (!Number.isSafeInteger(number) || number < 0) {
    throw new ExtractorError('EXTRACTOR_VALUE_OUT_OF_RANGE', `${label} is out of range`);
  }
  return number;
}

function findClassRow(tables, headerPrefix, classId, label) {
  const normalizedHeader = headerPrefix.map((cell) => cell.toLowerCase());
  let matches = null;
  for (const rows of tables) {
    const header = rows[0];
    if (!header || header.length < headerPrefix.length) continue;
    const headOk = normalizedHeader.every((expected, index) => (
      header[index] !== undefined && header[index].toLowerCase() === expected
    ));
    if (!headOk) continue;
    const found = rows.slice(1).filter((row) => row[0] && row[0].toLowerCase() === classId);
    if (found.length > 0) {
      if (matches !== null) {
        throw new ExtractorError('EXTRACTOR_ROW_AMBIGUOUS', `${label}: multiple rows found for ${classId}`);
      }
      matches = found;
    }
  }
  if (matches === null) {
    throw new ExtractorError('EXTRACTOR_ROW_NOT_FOUND', `${label}: no class row found for ${classId}`);
  }
  if (matches.length !== 1) {
    throw new ExtractorError('EXTRACTOR_ROW_AMBIGUOUS', `${label}: expected one row for ${classId}, found ${matches.length}`);
  }
  return matches[0];
}

function extractClassAttributes({ sources, args }) {
  const classId = requireClassId(args);
  const source = sources[0];
  const tables = parseSectionTables(source.html, 'classes', source.id);
  const row = findClassRow(
    tables,
    ['Class', 'Strength', 'Dexterity', 'Vitality', 'Energy'],
    classId,
    source.id,
  );
  if (row.length < 5) {
    throw new ExtractorError('EXTRACTOR_LAYOUT_UNSUPPORTED', `${source.id}: attribute row has ${row.length} cells`);
  }
  return {
    class_id: classId,
    strength: parseIntegerCell(row[1], `${source.id}: strength`),
    dexterity: parseIntegerCell(row[2], `${source.id}: dexterity`),
    vitality: parseIntegerCell(row[3], `${source.id}: vitality`),
    energy: parseIntegerCell(row[4], `${source.id}: energy`),
  };
}

function extractClassStartingLife({ sources, args }) {
  const classId = requireClassId(args);
  const source = sources[0];
  const tables = parseSectionTables(source.html, 'classes', source.id);
  const row = findClassRow(
    tables,
    ['Class', 'Life at level 1'],
    classId,
    source.id,
  );
  if (row.length < 2) {
    throw new ExtractorError('EXTRACTOR_LAYOUT_UNSUPPORTED', `${source.id}: life row has ${row.length} cells`);
  }
  return {
    class_id: classId,
    max_life: parseIntegerCell(row[1], `${source.id}: life at level 1`),
  };
}

const NUMBER_WORDS = new Map([
  ['one', 1], ['two', 2], ['three', 3], ['four', 4], ['five', 5],
  ['six', 6], ['seven', 7], ['eight', 8], ['nine', 9], ['ten', 10],
]);

function requireSentence(text, pattern, label, description) {
  const match = pattern.exec(text);
  if (!match) {
    throw new ExtractorError(
      'EXTRACTOR_CLAIM_NOT_FOUND',
      `${label}: expected evidence sentence not found: ${description}`,
    );
  }
  return match;
}

function combinedText(sources) {
  return sources.map((source) => source.text).join(' \u0001 ');
}

function extractFirstHand({ sources, args }) {
  requireNoArgs(args);
  const text = combinedText(sources);
  const skillMatch = requireSentence(
    text,
    /one card for each of your class[’']s (one|two|three|four|five|six|seven|eight|nine|ten|\d+) trees/,
    sources.map((s) => s.id).join('+'),
    'one card for each of the class three trees',
  );
  requireSentence(
    text,
    /A new run starts with no skill/,
    sources.map((s) => s.id).join('+'),
    'a new run starts with no skill',
  );
  requireSentence(
    text,
    /Your first card comes at once: one first skill of each tree\./,
    sources.map((s) => s.id).join('+'),
    'one first skill of each tree',
  );
  const rawCount = skillMatch[1];
  const treeCount = /^\d+$/.test(rawCount)
    ? Number.parseInt(rawCount, 10)
    : NUMBER_WORDS.get(rawCount);
  if (treeCount === undefined || treeCount < 1) {
    throw new ExtractorError('EXTRACTOR_VALUE_UNSUPPORTED', `unsupported tree count ${JSON.stringify(rawCount)}`);
  }
  return {
    hand_size: treeCount,
    one_per_tree: true,
    tree_count: treeCount,
  };
}

function extractInitialSkills({ sources, args }) {
  requireNoArgs(args);
  const text = combinedText(sources);
  const label = sources.map((s) => s.id).join('+');
  requireSentence(text, /A new run starts with no skill/, label, 'a new run starts with no skill');
  requireSentence(text, /starts at level 1 with no skill/, label, 'a new hero starts at level 1 with no skill');
  return {
    learned_skill_count: 0,
  };
}

export const EXTRACTORS = Object.freeze({
  'wiki.class_table.attributes': {
    outputType: 'class.base_attributes',
    classScoped: true,
    sourceKinds: ['wiki-html'],
    sourceCount: 1,
    run: extractClassAttributes,
  },
  'wiki.class_table.starting_life': {
    outputType: 'class.starting_life',
    classScoped: true,
    sourceKinds: ['wiki-html'],
    sourceCount: 1,
    run: extractClassStartingLife,
  },
  'wiki.run.first_hand': {
    outputType: 'run.first_hand',
    classScoped: false,
    sourceKinds: ['wiki-html'],
    sourceCount: 2,
    run: extractFirstHand,
  },
  'wiki.run.initial_skills': {
    outputType: 'run.initial_skills',
    classScoped: false,
    sourceKinds: ['wiki-html'],
    sourceCount: 2,
    run: extractInitialSkills,
  },
});
