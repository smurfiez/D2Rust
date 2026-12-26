// Minimal dependency-free extraction of semantic facts from the pinned
// D2 Survivors wiki HTML pages. Only the build-pin semantic pages are read;
// no media files or game bundles are touched.

export class WikiExtractionError extends Error {
  constructor(code, message) {
    super(message);
    this.name = 'WikiExtractionError';
    this.code = code;
  }
}

const NAMED_ENTITIES = new Map([
  ['amp', '&'],
  ['lt', '<'],
  ['gt', '>'],
  ['quot', '"'],
  ['apos', "'"],
  ['nbsp', ' '],
]);

export function decodeEntities(text) {
  return text.replace(/&(#x[0-9a-fA-F]+|#\d+|[a-zA-Z]+);/g, (match, entity) => {
    if (entity[0] === '#') {
      const code = entity[1] === 'x' || entity[1] === 'X'
        ? Number.parseInt(entity.slice(2), 16)
        : Number.parseInt(entity.slice(1), 10);
      if (Number.isFinite(code) && code > 0 && code <= 0x10ffff) {
        try {
          return String.fromCodePoint(code);
        } catch {
          return match;
        }
      }
      return match;
    }
    const named = NAMED_ENTITIES.get(entity.toLowerCase());
    return named === undefined ? match : named;
  });
}

export function stripTags(html) {
  return decodeEntities(html.replace(/<[^>]*>/g, ' '));
}

export function normalizeText(html) {
  const withoutCode = html.replace(/<(script|style)\b[^>]*>[\s\S]*?<\/\1>/gi, ' ');
  return stripTags(withoutCode).replace(/\s+/g, ' ').trim();
}

/** Extract the English text of the first <span data-in="en"> inside a cell. */
function cellText(cellHtml) {
  const match = /<span\b[^>]*\bdata-in="en"[^>]*>([\s\S]*?)<\/span>/i.exec(cellHtml);
  const raw = match ? match[1] : cellHtml;
  return stripTags(raw).replace(/\s+/g, ' ').trim();
}

function findSection(html, sectionId, label) {
  const pattern = new RegExp(`<section\\b[^>]*\\bid="${sectionId}"[^>]*>([\\s\\S]*?)<\\/section>`, 'i');
  const match = pattern.exec(html);
  if (!match) {
    throw new WikiExtractionError(
      'WIKI_SECTION_NOT_FOUND',
      `${label}: section #${sectionId} was not found; page layout is unsupported`,
    );
  }
  if (match[1].includes(`<section id="${sectionId}"`)) {
    throw new WikiExtractionError('WIKI_SECTION_AMBIGUOUS', `${label}: duplicate section #${sectionId}`);
  }
  return match[1];
}

/** Parse all tables in a wiki section as rows of English cell text. */
export function parseSectionTables(html, sectionId, label) {
  const section = findSection(html, sectionId, label);
  const tables = [];
  const tablePattern = /<table\b[^>]*>([\s\S]*?)<\/table>/gi;
  let tableMatch;
  while ((tableMatch = tablePattern.exec(section)) !== null) {
    const rows = [];
    const rowPattern = /<tr\b[^>]*>([\s\S]*?)<\/tr>/gi;
    let rowMatch;
    while ((rowMatch = rowPattern.exec(tableMatch[1])) !== null) {
      const cells = [];
      const cellPattern = /<(?:td|th)\b[^>]*>([\s\S]*?)<\/(?:td|th)>/gi;
      let cellMatch;
      while ((cellMatch = cellPattern.exec(rowMatch[1])) !== null) {
        cells.push(cellText(cellMatch[1]));
      }
      if (cells.length > 0) rows.push(cells);
    }
    if (rows.length > 0) tables.push(rows);
  }
  if (tables.length === 0) {
    throw new WikiExtractionError('WIKI_TABLE_NOT_FOUND', `${label}: no tables found in section #${sectionId}`);
  }
  return tables;
}

/** Extract the build/commit stamp embedded in a pinned semantic wiki page. */
export function extractBuildPin(html, label) {
  const text = normalizeText(html);
  const pattern = /(\d{8}\.\d+)\s*·\s*([0-9a-f]{7,40})/g;
  const seen = new Map();
  let match;
  while ((match = pattern.exec(text)) !== null) {
    const key = `${match[1]}|${match[2]}`;
    seen.set(key, { build: match[1], commit: match[2] });
  }
  if (seen.size === 0) {
    throw new WikiExtractionError(
      'WIKI_BUILD_PIN_MISSING',
      `${label}: no embedded build/commit stamp was found`,
    );
  }
  if (seen.size > 1) {
    throw new WikiExtractionError(
      'WIKI_BUILD_PIN_AMBIGUOUS',
      `${label}: multiple conflicting build stamps found: ${[...seen.keys()].join(', ')}`,
    );
  }
  return [...seen.values()][0];
}
