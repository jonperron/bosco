import { generateMasterKey, masterKeyFingerprint } from '@bosco/crypto';
import { masterKeyState, type Database } from '@bosco/db';
import { afterAll, beforeAll, beforeEach, describe, expect, it } from 'vitest';

import { assertMasterKeyMatchesState } from '@/crypto/master-key.js';

import { createMigratedDatabase } from '../auth/throwaway-database.js';

let db: Database;
let drop: () => Promise<void>;

beforeAll(async () => {
  ({ db, drop } = await createMigratedDatabase());
});

afterAll(async () => {
  await drop?.();
});

beforeEach(async () => {
  await db.delete(masterKeyState);
});

describe('master key against the stored state at startup', () => {
  it('accepts a key whose fingerprint is the stored one', async () => {
    const key = await generateMasterKey();
    await db.insert(masterKeyState).values({ fingerprint: await masterKeyFingerprint(key) });
    await expect(assertMasterKeyMatchesState(db, key)).resolves.toBeUndefined();
  });

  it('accepts any key while no state is stored yet', async () => {
    const key = await generateMasterKey();
    await expect(assertMasterKeyMatchesState(db, key)).resolves.toBeUndefined();
  });

  it('refuses a key that is not the stored one, with a clear message', async () => {
    const stored = await generateMasterKey();
    await db.insert(masterKeyState).values({ fingerprint: await masterKeyFingerprint(stored) });
    await expect(assertMasterKeyMatchesState(db, await generateMasterKey())).rejects.toThrow(
      /master key file does not match the database/,
    );
  });
});
