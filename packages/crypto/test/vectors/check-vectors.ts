// Runs a vector file (ours or the Rust crate's) through the production code.
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';
import { decrypt, loadMasterKeyFromFile, masterKeyFingerprint } from '../../src/index.js';
import {
  contentData,
  managerKeyData,
  sealAead,
  sodiumReady,
  wrapManagerKey,
} from '../../src/format.js';
import type { CryptoVectors } from './build-vectors.js';

const bytes = (hex: string) => Uint8Array.from(Buffer.from(hex, 'hex'));
const hex = (value: Uint8Array) => Buffer.from(value).toString('hex');

async function outcome(run: () => Promise<Uint8Array>) {
  try {
    return { ok: true, value: hex(await run()) };
  } catch (error) {
    if (!(error instanceof Error)) throw error;
    return { ok: false, error: error.name, message: error.message };
  }
}

export function checkVectors(vectors: CryptoVectors): void {
  beforeAll(sodiumReady);

  it.each(vectors.masterKeyFingerprints)('fingerprint $name', async (vector) => {
    expect(hex(await masterKeyFingerprint(bytes(vector.masterKey)))).toBe(vector.fingerprint);
  });

  describe('master key files', () => {
    let directory = '';
    beforeAll(async () => {
      directory = await mkdtemp(join(tmpdir(), 'bosco-vectors-'));
    });
    afterAll(async () => {
      await rm(directory, { recursive: true, force: true });
    });

    it.each(vectors.masterKeyFiles)('$name', async (vector) => {
      const path = join(directory, vector.name);
      await writeFile(path, vector.content);
      const result = await outcome(() => loadMasterKeyFromFile({ BOSCO_MASTER_KEY_FILE: path }));
      const expected = vector.expect.ok
        ? { ok: true, value: vector.expect.masterKey }
        : { ...vector.expect, message: vector.expect.message.replace('{path}', path) };
      expect(result).toEqual(expected);
    });
  });

  // The same key, context and nonce give the same bytes, whichever side sealed them.
  it.each(vectors.wrappedManagerKeys)('wrapped key $name', (vector) => {
    expect(managerKeyData(vector.ownerId)).toBe(vector.associatedData);
    const wrapped = wrapManagerKey(
      bytes(vector.managerKey),
      vector.ownerId,
      bytes(vector.masterKey),
      bytes(vector.nonce),
    );
    expect(hex(wrapped)).toBe(vector.wrappedKey);
  });

  it.each(vectors.ciphertexts)('ciphertext $name', (vector) => {
    const associatedData = contentData({ ownerId: vector.ownerId, purpose: vector.purpose });
    expect(associatedData).toBe(vector.associatedData);
    const sealed = sealAead(
      bytes(vector.plaintext),
      associatedData,
      bytes(vector.managerKey),
      bytes(vector.nonce),
    );
    expect(hex(sealed)).toBe(vector.ciphertext);
  });

  it.each(vectors.decrypt)('decrypt $name', async (vector) => {
    const result = await outcome(() =>
      decrypt(bytes(vector.ciphertext), bytes(vector.wrappedKey), bytes(vector.masterKey), {
        ownerId: vector.ownerId,
        purpose: vector.purpose,
      }),
    );
    const expected = vector.expect.ok
      ? { ok: true, value: vector.expect.plaintext }
      : vector.expect;
    expect(result).toEqual(expected);
  });

  it('cover every ciphertext with an opening decrypt case', () => {
    const opened = vectors.decrypt.filter((vector) => vector.expect.ok);
    for (const { ciphertext } of vectors.ciphertexts) {
      expect(opened.some((vector) => vector.ciphertext === ciphertext)).toBe(true);
    }
  });
}
