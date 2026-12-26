// Gate 0 build/reference pin. Mirrors docs/BUILD-PIN.md.
// Moving to another game build is an explicit migration, not an implicit update.

export const REFERENCE_PIN = Object.freeze({
  product: 'D2 Survivors',
  build: '20261224.1',
  commit: 'b9cdbd537',
  kit_id: '20261224.1-b9cdbd537-2cb7169d4143',
  kit_sha256: '2cb7169d4143b226bd4b7f2990aecbb0a39fbad4cf5343d2d342413217ac7b98',
});

export const REFERENCE_PIN_KEYS = Object.freeze([
  'product',
  'build',
  'commit',
  'kit_id',
  'kit_sha256',
]);

export class ReferencePinError extends Error {
  constructor(code, message) {
    super(message);
    this.name = 'ReferencePinError';
    this.code = code;
  }
}

/** Require an object to be exactly the pinned reference provenance. */
export function assertReferencePin(value, label = 'reference') {
  if (value === null || typeof value !== 'object' || Array.isArray(value)) {
    throw new ReferencePinError('REFERENCE_PIN_INVALID', `${label} must be an object`);
  }
  const keys = Object.keys(value).sort();
  const expectedKeys = [...REFERENCE_PIN_KEYS].sort();
  if (keys.length !== expectedKeys.length || keys.some((key, i) => key !== expectedKeys[i])) {
    throw new ReferencePinError(
      'REFERENCE_PIN_INVALID',
      `${label} keys must be exactly ${expectedKeys.join(', ')}; got ${keys.join(', ')}`,
    );
  }
  for (const key of REFERENCE_PIN_KEYS) {
    if (value[key] !== REFERENCE_PIN[key]) {
      throw new ReferencePinError(
        'REFERENCE_PIN_MISMATCH',
        `${label}.${key} is ${JSON.stringify(value[key])}, expected pinned value ${JSON.stringify(REFERENCE_PIN[key])}`,
      );
    }
  }
  return REFERENCE_PIN;
}
