import test from 'node:test';
import assert from 'node:assert/strict';
import { canonicalize, CanonicalJsonError } from '../lib/canonical-json.mjs';
import { hashCanonical, sha256Hex, isSha256Hex } from '../lib/hash.mjs';

test('canonical JSON sorts object keys and preserves array order', () => {
  const a = { b: 1, a: [3, 2, 1], nested: { z: 'x', y: true } };
  const b = { nested: { y: true, z: 'x' }, a: [3, 2, 1], b: 1 };
  assert.equal(canonicalize(a), '{"a":[3,2,1],"b":1,"nested":{"y":true,"z":"x"}}');
  assert.equal(canonicalize(a), canonicalize(b));
  assert.equal(hashCanonical(a), hashCanonical(b));
});

test('canonical JSON normalizes -0, escapes strings and uses lowercase literals', () => {
  assert.equal(canonicalize({ v: -0, s: 'a"b\n' }), '{"s":"a\\"b\\n","v":0}');
  assert.equal(canonicalize([null, true, false, 1.5]), '[null,true,false,1.5]');
});

test('canonical JSON rejects non-JSON values', () => {
  for (const bad of [undefined, Number.NaN, Number.POSITIVE_INFINITY, 10n, () => {}, Symbol('s')]) {
    assert.throws(() => canonicalize({ bad }), CanonicalJsonError);
  }
  assert.throws(() => canonicalize(new Map()), CanonicalJsonError);
  assert.throws(() => canonicalize({ a: undefined }), CanonicalJsonError);
});

test('sha256 helpers are strict', () => {
  assert.equal(
    sha256Hex('abc'),
    'ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad',
  );
  assert.equal(isSha256Hex('a'.repeat(64)), true);
  assert.equal(isSha256Hex('A'.repeat(64)), false);
  assert.equal(isSha256Hex('a'.repeat(63)), false);
});
