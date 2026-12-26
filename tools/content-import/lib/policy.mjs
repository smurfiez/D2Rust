// Permitted-content policy for the Gate 0 content/fixture tools.
//
// Source imports are limited to textual semantic references. Media assets,
// media metadata, embedded bytes, machine-specific paths and legacy JS world
// hashes are rejected explicitly. Numerical/statistical game content stays
// distinct from media bytes.

export class PolicyError extends Error {
  constructor(code, message) {
    super(message);
    this.name = 'PolicyError';
    this.code = code;
  }
}

export const MAX_SOURCE_BYTES = 8 * 1024 * 1024;

export const FORBIDDEN_MEDIA_EXTENSIONS = Object.freeze([
  '.png', '.jpg', '.jpeg', '.gif', '.webp', '.bmp', '.ico', '.tga', '.dds', '.ktx', '.ktx2',
  '.glb', '.gltf', '.pkfx', '.particles', '.casc', '.mpq', '.m4a', '.wav', '.mp3', '.ogg',
  '.opus', '.flac', '.aac', '.opfs', '.zip', '.gz', '.7z', '.rar', '.mp4', '.webm', '.mov',
  '.avi', '.ttf', '.otf', '.woff', '.woff2', '.svg', '.psd', '.exe', '.dll', '.dylib', '.so',
]);

const MEDIA_EXTENSION_PATTERN = new RegExp(
  `\\.(?:${FORBIDDEN_MEDIA_EXTENSIONS.map((ext) => ext.slice(1)).join('|')})(?=$|[\\s?#)"'\`])`,
  'i',
);

const FORBIDDEN_KEY_PATTERNS = [
  /^(?:base64|b64|data_?url|blob|raw_?bytes|raw_?data|binary|asset_?bytes|media_?bytes|file_?bytes)$/i,
  /^(?:media|asset_?metadata|sprite|sprites|texture|textures|image|images|audio|sound|sounds|music|video|videos|movie|movies|shader|shaders|font|fonts)$/i,
  /^(?:local|source|file|machine|absolute|abs|real|disk|host)[_-]?path$/i,
  /^(?:media|asset|image|audio|sprite|texture)[_-]?path$/i,
  /world[_-]?hash/i,
  /js[_-]?world/i,
  /legacy[_-]?(?:replay|verdict|world|hash)/i,
];

const MEDIA_DIRECTORIES = new Set([
  'sprites', 'sounds', 'music', 'audio', 'textures', 'images', 'animations', 'videos', 'movies',
  'fonts', 'shaders', 'gpucache', 'dawncache', 'graphitecache', 'webstorage', 'blob_storage',
]);

const FORBIDDEN_LOCAL_SEGMENTS = new Set(['assets', '.local', 'artifacts', '.git']);

const MACHINE_PATH_PATTERN =
  /(?:^|[\s"'`(])(?:\/(?:Users|home|Volumes|private|var|tmp|opt|mnt|media|root)\/|[A-Za-z]:\\|file:\/\/)|Library\/Application Support/i;

export function isForbiddenKey(key) {
  return FORBIDDEN_KEY_PATTERNS.some((pattern) => pattern.test(key));
}

/** Validate a portable relative URI (POSIX separators, no machine path). */
export function assertSafeRelativeUri(uri, label, { allowedExtensions = null } = {}) {
  if (typeof uri !== 'string' || uri.length === 0 || uri.length > 512) {
    throw new PolicyError('PATH_INVALID', `${label} must be a non-empty relative URI string`);
  }
  if (uri.includes('\0') || uri.includes('\\')) {
    throw new PolicyError('PATH_INVALID', `${label} must not contain NUL or backslashes: ${JSON.stringify(uri)}`);
  }
  if (uri.startsWith('/') || /^[A-Za-z]:/.test(uri) || uri.includes(':')) {
    throw new PolicyError(
      'MACHINE_SPECIFIC_PATH',
      `${label} must be a relative URI without drive/scheme/machine prefix: ${JSON.stringify(uri)}`,
    );
  }
  const segments = uri.split('/');
  if (segments.some((segment) => segment.length === 0 || segment === '.' || segment === '..')) {
    throw new PolicyError('PATH_INVALID', `${label} has empty, '.', or '..' path segments: ${JSON.stringify(uri)}`);
  }
  for (const segment of segments) {
    if (/[\u0000-\u001f\u007f]/.test(segment)) {
      throw new PolicyError('PATH_INVALID', `${label} contains control characters`);
    }
    const lower = segment.toLowerCase();
    if (FORBIDDEN_LOCAL_SEGMENTS.has(lower)) {
      throw new PolicyError('UNAPPROVED_LOCAL_PATH', `${label} points into unapproved local directory "${segment}"`);
    }
    if (MEDIA_DIRECTORIES.has(lower)) {
      throw new PolicyError('MEDIA_PATH_REJECTED', `${label} points into media directory "${segment}"`);
    }
  }
  const basename = segments[segments.length - 1];
  const dot = basename.lastIndexOf('.');
  const extension = dot > 0 ? basename.slice(dot).toLowerCase() : '';
  if (FORBIDDEN_MEDIA_EXTENSIONS.includes(extension)) {
    throw new PolicyError('MEDIA_PATH_REJECTED', `${label} references forbidden media extension ${extension}`);
  }
  if (allowedExtensions) {
    if (!allowedExtensions.includes(extension)) {
      throw new PolicyError(
        'PATH_EXTENSION_REJECTED',
        `${label} extension ${JSON.stringify(extension || '(none)')} is not in the allowed set ${allowedExtensions.join(', ')}`,
      );
    }
  }
  return segments.join('/');
}

/** Reject media/binary bytes even if a textual extension was used. */
export function decodeTextSource(buffer, label, { maxBytes = MAX_SOURCE_BYTES } = {}) {
  if (!Buffer.isBuffer(buffer) && !(buffer instanceof Uint8Array)) {
    throw new PolicyError('SOURCE_NOT_BUFFER', `${label} must be read as bytes`);
  }
  if (buffer.length > maxBytes) {
    throw new PolicyError(
      'SOURCE_TOO_LARGE',
      `${label} is ${buffer.length} bytes, above the ${maxBytes}-byte permitted-source limit`,
    );
  }
  if (buffer.includes(0)) {
    throw new PolicyError('BINARY_SOURCE_REJECTED', `${label} contains NUL bytes; media/binary sources are not permitted`);
  }
  const head = Buffer.from(buffer).subarray(0, 16);
  const ascii = head.toString('latin1');
  const binary =
    head[0] === 0x89 && ascii.slice(1, 4) === 'PNG' ||
    (head[0] === 0xff && head[1] === 0xd8) ||
    ascii.startsWith('GIF8') ||
    ascii.startsWith('RIFF') ||
    ascii.startsWith('OggS') ||
    ascii.startsWith('ID3') ||
    ascii.startsWith('glTF') ||
    ascii.startsWith('MPQ') ||
    ascii.startsWith('%PDF-') ||
    ascii.startsWith('SQLite format 3') ||
    (ascii.slice(4, 8) === 'ftyp') ||
    (head[0] === 0x50 && head[1] === 0x4b && head[2] === 0x03 && head[3] === 0x04);
  if (binary) {
    throw new PolicyError('BINARY_SOURCE_REJECTED', `${label} starts with a forbidden binary/media signature`);
  }
  try {
    return new TextDecoder('utf-8', { fatal: true }).decode(buffer);
  } catch {
    throw new PolicyError('NON_TEXT_SOURCE_REJECTED', `${label} is not valid UTF-8 text`);
  }
}

/** Reject legacy JS world hashes in any key position. */
export function assertNoLegacyWorldHashes(value, label, path = '$') {
  if (Array.isArray(value)) {
    value.forEach((entry, index) => assertNoLegacyWorldHashes(entry, label, `${path}[${index}]`));
    return;
  }
  if (value !== null && typeof value === 'object') {
    for (const key of Object.keys(value)) {
      if (/world[_-]?hash/i.test(key) || /js[_-]?world/i.test(key)) {
        throw new PolicyError(
          'LEGACY_WORLD_HASH_FORBIDDEN',
          `${label} contains forbidden legacy JS world-hash field ${path}.${key}`,
        );
      }
      if (/legacy[_-]?(?:replay|verdict|world|hash)/i.test(key)) {
        throw new PolicyError(
          'LEGACY_REPLAY_FIELD_FORBIDDEN',
          `${label} contains forbidden legacy replay/verdict field ${path}.${key}`,
        );
      }
      assertNoLegacyWorldHashes(value[key], label, `${path}.${key}`);
    }
  }
}

/**
 * Recursively reject unapproved media metadata, embedded bytes, legacy hashes
 * and machine-specific paths in tool input/output data.
 */
export function scanForbiddenContent(value, label, { allowBytes = () => false } = {}) {
  assertNoLegacyWorldHashes(value, label);
  const walk = (node, path) => {
    if (typeof node === 'string') {
      if (/(?:^|[\s"'`(=])data:[^\s"']*;base64,/i.test(node)) {
        throw new PolicyError('EMBEDDED_MEDIA_REJECTED', `${label} contains a data: base64 URI at ${path}`);
      }
      if (node.length >= 256 && /^[A-Za-z0-9+/]+={0,2}$/.test(node)) {
        throw new PolicyError('EMBEDDED_BINARY_REJECTED', `${label} contains a long base64-like string at ${path}`);
      }
      if (MACHINE_PATH_PATTERN.test(node)) {
        throw new PolicyError(
          'MACHINE_SPECIFIC_PATH',
          `${label} contains a machine-specific/absolute path at ${path}: ${JSON.stringify(node.slice(0, 120))}`,
        );
      }
      if (MEDIA_EXTENSION_PATTERN.test(node)) {
        throw new PolicyError(
          'MEDIA_METADATA_REJECTED',
          `${label} references a forbidden media path/extension at ${path}: ${JSON.stringify(node.slice(0, 120))}`,
        );
      }
      return;
    }
    if (Array.isArray(node)) {
      node.forEach((entry, index) => walk(entry, `${path}[${index}]`));
      return;
    }
    if (node !== null && typeof node === 'object') {
      for (const key of Object.keys(node)) {
        const childPath = path === '$' ? key : `${path}.${key}`;
        if (key === 'bytes') {
          if (!allowBytes(childPath)) {
            throw new PolicyError(
              'EMBEDDED_BYTES_REJECTED',
              `${label} contains unapproved "bytes" field at ${childPath}`,
            );
          }
          if (!Number.isInteger(node[key]) || node[key] < 0) {
            throw new PolicyError('FIELD_INVALID', `${label}.${childPath} must be a non-negative integer`);
          }
          continue;
        }
        if (isForbiddenKey(key)) {
          throw new PolicyError(
            'MEDIA_METADATA_REJECTED',
            `${label} contains unapproved media/asset field ${childPath}`,
          );
        }
        walk(node[key], childPath);
      }
    }
  };
  walk(value, '$');
}

export function assertNoUnknownKeys(object, allowedKeys, label) {
  if (object === null || typeof object !== 'object' || Array.isArray(object)) {
    throw new PolicyError('FIELD_INVALID', `${label} must be an object`);
  }
  const allowed = new Set(allowedKeys);
  for (const key of Object.keys(object)) {
    if (!allowed.has(key)) {
      throw new PolicyError('FIELD_UNKNOWN', `${label} has unknown field ${JSON.stringify(key)}`);
    }
  }
}
