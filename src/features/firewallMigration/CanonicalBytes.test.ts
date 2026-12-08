// Byte-handoff checks only: never parse/reserialize the canonical_utf8 payload.
import { webcrypto } from 'node:crypto';
import { TextEncoder } from 'node:util';
import { expect, test } from 'vitest';
import vectors from '../../../sidecar/tests/firewall_migration/fixtures/canonical_vectors.json';

test.each(vectors)('hashes supplied canonical UTF-8: $id', async (vector) => {
  const bytes = new TextEncoder().encode(vector.canonical_utf8);
  const digest = await webcrypto.subtle.digest('SHA-256', bytes);
  const hex = Array.from(new Uint8Array(digest), (byte) => byte.toString(16).padStart(2, '0')).join('');
  expect(hex).toBe(vector.sha256);
});
