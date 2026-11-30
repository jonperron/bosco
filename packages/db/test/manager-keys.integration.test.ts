import { sql } from 'drizzle-orm';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';
import { upsertAccountFromOidc } from '../src/accounts.js';
import { createDatabase, type Database } from '../src/client.js';
import {
  findManagerKey,
  finishMasterKeyRotation,
  insertManagerKey,
  listManagerKeysAfter,
  MasterKeyBusyError,
  MasterKeyMismatchError,
  replaceWrappedKey,
  switchMasterKey,
} from '../src/manager-keys.js';
import { runMigrations } from '../src/migrate.js';
import { managerKey, masterKeyState } from '../src/schema.js';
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
// Stand-ins for @bosco/crypto master key fingerprints: the database only compares bytes.
const FINGERPRINT = bytes(200);
const OTHER_FINGERPRINT = bytes(100);

async function storedFingerprint(): Promise<Uint8Array | undefined> {
  const [row] = await db.select().from(masterKeyState);
  return row && Uint8Array.from(row.fingerprint);
}

describe('manager keys', () => {
  it('stores the key bytes and reads them back; none before', async () => {
    const owner = await manager('key-owner');
    expect(await findManagerKey(db, owner)).toBeNull();
    const stored = { wrappedKey: bytes(1) };
    expect(await insertManagerKey(db, owner, stored, FINGERPRINT)).toBe(true);
    const found = await findManagerKey(db, owner);
    expect(found && Uint8Array.from(found.wrappedKey)).toEqual(stored.wrappedKey);
    expect(found && Object.keys(found)).toEqual(['wrappedKey']);
  });

  it('keeps only the wrapped key: the recovery key column is gone', async () => {
    const result = await db.execute(
      sql`select column_name from information_schema.columns
        where table_schema = 'core' and table_name = 'manager_key' order by column_name`,
    );
    expect(result.rows.map((row) => row.column_name)).toEqual([
      'created_at',
      'manager_person_id',
      'updated_at',
      'wrapped_key',
    ]);
  });

  it('keeps the first key when concurrent inserts race: one current key per manager', async () => {
    const owner = await manager('key-race');
    const results = await Promise.all(
      Array.from({ length: 8 }, (_, index) =>
        insertManagerKey(db, owner, { wrappedKey: bytes(index) }, FINGERPRINT),
      ),
    );
    expect(results.filter(Boolean)).toHaveLength(1);
    const winner = results.indexOf(true);
    const found = await findManagerKey(db, owner);
    expect(found && Uint8Array.from(found.wrappedKey)).toEqual(bytes(winner));
  });

  it('refuses at the database a second row for the same manager', async () => {
    const owner = await manager('key-unique');
    const row = { managerPersonId: owner, wrappedKey: bytes(1) };
    await db.insert(managerKey).values(row);
    await expect(db.insert(managerKey).values(row)).rejects.toThrow();
  });

  it('refuses a key for no person', async () => {
    await expect(
      insertManagerKey(
        db,
        '00000000-0000-4000-8000-000000000000',
        { wrappedKey: bytes(1) },
        FINGERPRINT,
      ),
    ).rejects.toThrow();
  });
});

describe('master key state', () => {
  it('records the first fingerprint, then refuses a writer under another master key', async () => {
    const first = await manager('fingerprint-first');
    await insertManagerKey(db, first, { wrappedKey: bytes(1) }, FINGERPRINT);
    expect(await storedFingerprint()).toEqual(FINGERPRINT);

    const stale = await manager('fingerprint-stale');
    await expect(
      insertManagerKey(db, stale, { wrappedKey: bytes(2) }, OTHER_FINGERPRINT),
    ).rejects.toThrow(MasterKeyMismatchError);
    expect(await findManagerKey(db, stale)).toBeNull();
  });

  it('switches from the old fingerprint, resumes a switch, refuses an unknown one', async () => {
    await db.delete(masterKeyState);
    await switchMasterKey(db, OTHER_FINGERPRINT, FINGERPRINT);
    expect(await storedFingerprint()).toEqual(FINGERPRINT);

    await switchMasterKey(db, FINGERPRINT, OTHER_FINGERPRINT);
    expect(await storedFingerprint()).toEqual(OTHER_FINGERPRINT);
    await switchMasterKey(db, FINGERPRINT, OTHER_FINGERPRINT);
    expect(await storedFingerprint()).toEqual(OTHER_FINGERPRINT);

    await expect(switchMasterKey(db, bytes(7), bytes(9))).rejects.toThrow(MasterKeyMismatchError);
    expect(await storedFingerprint()).toEqual(OTHER_FINGERPRINT);
    await switchMasterKey(db, OTHER_FINGERPRINT, FINGERPRINT);
    await finishMasterKeyRotation(db, FINGERPRINT);
  });

  it('refuses key creation from the switch until the rotation finishes', async () => {
    const owner = await manager('key-mid-rotation');
    const key = { wrappedKey: bytes(1) };
    await switchMasterKey(db, FINGERPRINT, OTHER_FINGERPRINT);
    await expect(insertManagerKey(db, owner, key, OTHER_FINGERPRINT)).rejects.toThrow(
      MasterKeyBusyError,
    );
    await finishMasterKeyRotation(db, FINGERPRINT);
    await expect(insertManagerKey(db, owner, key, OTHER_FINGERPRINT)).rejects.toThrow(
      MasterKeyBusyError,
    );
    await finishMasterKeyRotation(db, OTHER_FINGERPRINT);
    expect(await insertManagerKey(db, owner, key, OTHER_FINGERPRINT)).toBe(true);
    await switchMasterKey(db, OTHER_FINGERPRINT, FINGERPRINT);
    await finishMasterKeyRotation(db, FINGERPRINT);
  });

  it('pages through the keys in manager order', async () => {
    const all = await listManagerKeysAfter(db, null, 1000);
    const ids = all.map((row) => row.managerPersonId);
    expect(ids).toEqual([...ids].sort());
    const firstPage = await listManagerKeysAfter(db, null, 1);
    const secondPage = await listManagerKeysAfter(db, ids[0] ?? null, 1);
    expect(firstPage.map((row) => row.managerPersonId)).toEqual(ids.slice(0, 1));
    expect(secondPage.map((row) => row.managerPersonId)).toEqual(ids.slice(1, 2));
  });

  it('replaces a wrapped key only while it holds the bytes read (compare-and-swap)', async () => {
    const owner = await manager('key-cas');
    await insertManagerKey(db, owner, { wrappedKey: bytes(1) }, FINGERPRINT);

    expect(await replaceWrappedKey(db, owner, bytes(3), bytes(4))).toBe(false);
    expect(await replaceWrappedKey(db, owner, bytes(1), bytes(2))).toBe(true);
    expect(await replaceWrappedKey(db, owner, bytes(1), bytes(5))).toBe(false);
    const found = await findManagerKey(db, owner);
    expect(found && Uint8Array.from(found.wrappedKey)).toEqual(bytes(2));
  });

  it('gives up after a bounded wait while a rotation holds the state row', async () => {
    const owner = await manager('key-busy');
    let release = () => {};
    const held = new Promise<void>((resolve) => (release = resolve));
    let locked = () => {};
    const isLocked = new Promise<void>((resolve) => (locked = resolve));
    const rotation = db.transaction(async (tx) => {
      await tx.select().from(masterKeyState).for('update');
      locked();
      await held;
    });
    try {
      await isLocked;
      await expect(
        insertManagerKey(db, owner, { wrappedKey: bytes(1) }, FINGERPRINT),
      ).rejects.toThrow(MasterKeyBusyError);
    } finally {
      release();
      await rotation;
    }
    expect(await findManagerKey(db, owner)).toBeNull();
  });
});
