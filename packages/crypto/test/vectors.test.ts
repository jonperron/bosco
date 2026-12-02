import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';
import { decrypt, loadMasterKeyFromFile, masterKeyFingerprint } from '../src/index.js';
import { buildVectors, type CryptoVectors } from './vectors/build-vectors.js';

const VECTORS_PATH = new URL('../vectors/crypto-v3.json', import.meta.url);
if (process.env.UPDATE_CRYPTO_VECTORS) {
  // A stray variable in CI would turn the drift check into a rewrite that always passes.
  if (process.env.CI) throw new Error('UPDATE_CRYPTO_VECTORS must not be set in CI');
  await writeFile(VECTORS_PATH, `${JSON.stringify(await buildVectors(), null, 2)}\n`);
}
const committed = JSON.parse(await readFile(VECTORS_PATH, 'utf8')) as CryptoVectors;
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

describe('crypto test vectors', () => {
  it('match what the generator builds (regenerate: pnpm vectors:generate)', async () => {
    expect(committed).toEqual(await buildVectors());
  });

  it.each(committed.masterKeyFingerprints)('fingerprint $name', async (vector) => {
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

    it.each(committed.masterKeyFiles)('$name', async (vector) => {
      const path = join(directory, vector.name);
      await writeFile(path, vector.content);
      const result = await outcome(() => loadMasterKeyFromFile({ BOSCO_MASTER_KEY_FILE: path }));
      const expected = vector.expect.ok
        ? { ok: true, value: vector.expect.masterKey }
        : { ...vector.expect, message: vector.expect.message.replace('{path}', path) };
      expect(result).toEqual(expected);
    });
  });

  it.each(committed.decrypt)('decrypt $name', async (vector) => {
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

  it('cover every wrapped key and ciphertext with an opening decrypt case', () => {
    const opened = committed.decrypt.filter((vector) => vector.expect.ok);
    for (const { wrappedKey } of committed.wrappedManagerKeys.filter(
      ({ name }) => name !== 'owner-b-under-master-a',
    )) {
      expect(opened.some((vector) => vector.wrappedKey === wrappedKey)).toBe(true);
    }
    for (const { ciphertext } of committed.ciphertexts) {
      expect(opened.some((vector) => vector.ciphertext === ciphertext)).toBe(true);
    }
  });
});
