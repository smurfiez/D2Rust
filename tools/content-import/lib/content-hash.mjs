// Portable content hashing.
//
// content_hash covers:
//   - the pinned reference provenance
//   - source content hashes/sizes/build flags (never source paths or timestamps)
//   - canonical typed records (id, type, source_refs, data, record_hash)
//
// Relative source URIs stay in the manifest for audit, but are deliberately
// excluded from the portable content hash so a relocated reference root hashes
// identically.
import { hashCanonical } from './hash.mjs';

/** Hash of one typed record, excluding record_hash itself. */
export function recordHash(record) {
  return hashCanonical({
    id: record.id,
    type: record.type,
    source_refs: record.source_refs,
    data: record.data,
  });
}

function compareByKey(a, b) {
  if (a < b) return -1;
  if (a > b) return 1;
  return 0;
}

/** Portable content hash: reference + canonical typed records + source content hashes. */
export function computeContentHash(manifest) {
  const sources = [...manifest.sources]
    .map((source) => ({
      id: source.id,
      kind: source.kind,
      sha256: source.sha256,
      bytes: source.bytes,
      build: source.build,
      build_match: source.build_match,
    }))
    .sort((a, b) => compareByKey(a.id, b.id));
  const records = [...manifest.records]
    .map((record) => ({
      id: record.id,
      type: record.type,
      source_refs: [...record.source_refs].sort(compareByKey),
      data: record.data,
      record_hash: record.record_hash,
    }))
    .sort((a, b) => compareByKey(a.id, b.id));
  return hashCanonical({
    reference: manifest.reference,
    sources,
    records,
  });
}
