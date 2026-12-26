// SHA-256 helpers shared by content normalization and fixture validation.
import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { canonicalize } from './canonical-json.mjs';

export function sha256Hex(input) {
  if (typeof input !== 'string' && !(input instanceof Uint8Array)) {
    throw new TypeError('sha256Hex expects a string or Uint8Array');
  }
  return createHash('sha256').update(input).digest('hex');
}

export function hashCanonical(value) {
  return sha256Hex(canonicalize(value));
}

export function sha256File(filePath) {
  const buffer = readFileSync(filePath);
  return { sha256: sha256Hex(buffer), bytes: buffer.length, buffer };
}

export function isSha256Hex(value) {
  return typeof value === 'string' && /^[0-9a-f]{64}$/.test(value);
}
