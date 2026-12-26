// Deterministic canonical JSON for content manifests and fixtures.
// No third-party dependencies; Node builtins only.

export class CanonicalJsonError extends Error {
  constructor(message) {
    super(message);
    this.name = 'CanonicalJsonError';
    this.code = 'CANONICAL_JSON_INVALID';
  }
}

function assertPlainJson(value, path) {
  if (value === null) return;
  const kind = typeof value;
  if (kind === 'string' || kind === 'boolean') return;
  if (kind === 'number') {
    if (!Number.isFinite(value)) {
      throw new CanonicalJsonError(`${path}: non-finite numbers are not valid canonical JSON`);
    }
    return;
  }
  if (Array.isArray(value)) {
    for (let i = 0; i < value.length; i += 1) {
      if (!(i in value)) {
        throw new CanonicalJsonError(`${path}[${i}]: sparse arrays are not valid canonical JSON`);
      }
      assertPlainJson(value[i], `${path}[${i}]`);
    }
    return;
  }
  if (kind === 'object') {
    const proto = Object.getPrototypeOf(value);
    if (proto !== Object.prototype && proto !== null) {
      throw new CanonicalJsonError(`${path}: only plain objects are valid canonical JSON`);
    }
    for (const key of Object.keys(value)) {
      assertPlainJson(value[key], `${path}.${key}`);
    }
    return;
  }
  throw new CanonicalJsonError(`${path}: ${kind} is not valid canonical JSON`);
}

function encode(value) {
  if (value === null) return 'null';
  const kind = typeof value;
  if (kind === 'string') return JSON.stringify(value);
  if (kind === 'boolean') return value ? 'true' : 'false';
  if (kind === 'number') return JSON.stringify(Object.is(value, -0) ? 0 : value);
  if (Array.isArray(value)) {
    return `[${value.map((entry) => encode(entry)).join(',')}]`;
  }
  const keys = Object.keys(value).sort();
  const entries = [];
  for (const key of keys) {
    const entry = value[key];
    if (entry === undefined) {
      throw new CanonicalJsonError(`object key ${JSON.stringify(key)} has undefined value`);
    }
    entries.push(`${JSON.stringify(key)}:${encode(entry)}`);
  }
  return `{${entries.join(',')}}`;
}

/**
 * Canonical JSON: object keys sorted by UTF-16 code units, arrays in original
 * order, no insignificant whitespace. Values must be plain JSON data.
 */
export function canonicalize(value) {
  assertPlainJson(value, '$');
  return encode(value);
}
