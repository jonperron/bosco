import { readFile, writeFile } from 'node:fs/promises';
import { describe, expect, it } from 'vitest';
import { buildVectors, type CryptoVectors } from './vectors/build-vectors.js';
import { checkVectors } from './vectors/check-vectors.js';

const VECTORS_PATH = new URL('../vectors/crypto-v3.json', import.meta.url);
if (process.env.UPDATE_CRYPTO_VECTORS) {
  // A stray variable in CI would turn the drift check into a rewrite that always passes.
  if (process.env.CI) throw new Error('UPDATE_CRYPTO_VECTORS must not be set in CI');
  await writeFile(VECTORS_PATH, `${JSON.stringify(await buildVectors(), null, 2)}\n`);
}
const committed = JSON.parse(await readFile(VECTORS_PATH, 'utf8')) as CryptoVectors;

describe('crypto test vectors', () => {
  it('match what the generator builds (regenerate: pnpm vectors:generate)', async () => {
    expect(committed).toEqual(await buildVectors());
  });

  checkVectors(committed);

  it('cover every wrapped key with an opening decrypt case', () => {
    const opened = committed.decrypt.filter((vector) => vector.expect.ok);
    for (const { wrappedKey } of committed.wrappedManagerKeys.filter(
      ({ name }) => name !== 'owner-b-under-master-a',
    )) {
      expect(opened.some((vector) => vector.wrappedKey === wrappedKey)).toBe(true);
    }
  });
});
