import { afterAll, beforeAll, describe, expect, it } from 'vitest';
import { upsertAccountFromOidc } from '../src/accounts.js';
import { createDatabase, type Database } from '../src/client.js';
import { findManagerKey, insertManagerKey } from '../src/manager-keys.js';
import { runMigrations } from '../src/migrate.js';
import { managerKey } from '../src/schema.js';
import { closeDatabase, createThrowawayDatabase } from './throwaway-database.js';

let db: Database;
let drop: () => Promise<void>;

beforeAll(async () => {
  const created = await createThrowawayDatabase();
  drop = created.drop;
  db = createDatabase(created.url);
  await runMigrations(db);
});

afterAll(async () => {
  if (db) await closeDatabase(db);
  await drop?.();
});

// Fictitious records on the reserved example.com domain (RFC 2606).
async function manager(name: string): Promise<string> {
  const signedIn = await upsertAccountFromOidc(db, {
    subject: `sub-${name}`,
    email: `${name}@example.com`,
    displayName: name,
  });
  if (!signedIn.personId) throw new Error('sign-in linked no person');
  return signedIn.personId;
}

const bytes = (seed: number) => Uint8Array.from({ length: 8 }, (_, index) => seed + index);

describe('manager keys', () => {
  it('stores the key bytes and reads them back; none before', async () => {
    const owner = await manager('key-owner');
    expect(await findManagerKey(db, owner)).toBeNull();
    const stored = { wrappedKey: bytes(1), recoveryKey: bytes(50) };
    expect(await insertManagerKey(db, owner, stored)).toBe(true);
    const found = await findManagerKey(db, owner);
    expect(found && Uint8Array.from(found.wrappedKey)).toEqual(stored.wrappedKey);
    expect(found && Uint8Array.from(found.recoveryKey)).toEqual(stored.recoveryKey);
  });

  it('keeps the first key when concurrent inserts race: one current key per manager', async () => {
    const owner = await manager('key-race');
    const results = await Promise.all(
      Array.from({ length: 8 }, (_, index) =>
        insertManagerKey(db, owner, { wrappedKey: bytes(index), recoveryKey: bytes(index) }),
      ),
    );
    expect(results.filter(Boolean)).toHaveLength(1);
    const winner = results.indexOf(true);
    const found = await findManagerKey(db, owner);
    expect(found && Uint8Array.from(found.wrappedKey)).toEqual(bytes(winner));
  });

  it('refuses at the database a second row for the same manager', async () => {
    const owner = await manager('key-unique');
    const row = { managerPersonId: owner, wrappedKey: bytes(1), recoveryKey: bytes(1) };
    await db.insert(managerKey).values(row);
    await expect(db.insert(managerKey).values(row)).rejects.toThrow();
  });

  it('refuses a key for no person', async () => {
    await expect(
      insertManagerKey(db, '00000000-0000-4000-8000-000000000000', {
        wrappedKey: bytes(1),
        recoveryKey: bytes(1),
      }),
    ).rejects.toThrow();
  });
});
