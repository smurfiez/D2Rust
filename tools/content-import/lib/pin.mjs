// Gate 0 build/reference pin. Mirrors docs/BUILD-PIN.md.
// Moving to another game build is an explicit migration, not an implicit update.

export const REFERENCE_PIN = Object.freeze({
  product: 'D2 Survivors',
  build: '20261224.1',
  commit: 'b9cdbd537',
  kit_id: '20261224.1-b9cdbd537-2cb7169d4143',
  kit_sha256: '2cb7169d4143b226bd4b7f2990aecbb0a39fbad4cf5343d2d342413217ac7b98',
});

/**
 * Desktop app release that corresponds to the pinned game build.
 *
 * Game builds use the `YYYYMMDD.N` namespace (e.g. wiki footers:
 * `20261224.1 ·b9cdbd537`). Local Electron app stamps (`desktop-stamp.json`
 * `"app"`) use the separate `YYYY.MMDD.N` app-release namespace (for example
 * `2026.1224.1`). The two namespaces are never compared directly; an app
 * release is mapped to its game build before `build_match` is decided.
 */
export const REFERENCE_APP_RELEASE = '2026.1224.1';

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

const GAME_BUILD_PATTERN = /^(\d{4})(\d{2})(\d{2})\.(\d+)$/;
const APP_RELEASE_PATTERN = /^(\d{4})\.(\d{2})(\d{2})\.(\d+)$/;

/** Map a game build (`20261224.1`) to its desktop app release (`2026.1224.1`). */
export function gameBuildToAppRelease(gameBuild) {
  if (typeof gameBuild !== 'string') return null;
  const match = GAME_BUILD_PATTERN.exec(gameBuild);
  if (!match) return null;
  return `${match[1]}.${match[2]}${match[3]}.${match[4]}`;
}

/** Map a desktop app release (`2026.1224.1`) to its game build (`20261224.1`). */
export function appReleaseToGameBuild(appRelease) {
  if (typeof appRelease !== 'string') return null;
  const match = APP_RELEASE_PATTERN.exec(appRelease);
  if (!match) return null;
  return `${match[1]}${match[2]}${match[3]}.${match[4]}`;
}

if (appReleaseToGameBuild(REFERENCE_APP_RELEASE) !== REFERENCE_PIN.build) {
  throw new ReferencePinError(
    'REFERENCE_PIN_INCONSISTENT',
    `REFERENCE_APP_RELEASE ${REFERENCE_APP_RELEASE} does not map to pinned game build ${REFERENCE_PIN.build}`,
  );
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
