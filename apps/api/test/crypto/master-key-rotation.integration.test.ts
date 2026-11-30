import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';

import {
  decrypt,
  encrypt,
  generateManagerKey,
  generateMasterKey,
  masterKeyFingerprint,
} from '@bosco/crypto';
import {
  findManagerKey,
  insertManagerKey,
  listManagerKeysAfter,
  managerKey,
  MasterKeyBusyError,
  MasterKeyMismatchError,
  masterKeyState,
  replaceWrappedKey,
  upsertAccountFromOidc,
  type Database,
} from '@bosco/db';
import { afterAll, beforeAll, beforeEach, describe, expect, it } from 'vitest';

import { MasterKeyRotationError, rotateMasterKey } from '@/crypto/master-key-rotation.js';
import { runRotateMasterKey } from '@/crypto/rotate-master-key.command.js';

import { createMigratedDatabase } from '../auth/throwaway-database.js';

const PURPOSE = 'test-note:1';

let db: Database;
let url: string;
let drop: () => Promise<void>;
let managerCount = 0;

beforeAll(async () => {
  ({ db, url, drop } = await createMigratedDatabase());
});

afterAll(async () => {
  await drop?.();
});

beforeEach(async () => {
  await db.delete(managerKey);
  await db.delete(masterKeyState);
});

// Fictitious records on the reserved example.com domain (RFC 2606).
async function newManager(): Promise<string> {
  managerCount += 1;
  const name = `rotation-${managerCount}`;
  const signedIn = await upsertAccountFromOidc(db, {
    subject: `sub-${name}`,
    email: `${name}@example.com`,
    displayName: name,
  });
  if (!signedIn.personId) throw new Error('sign-in linked no person');
  return signedIn.personId;
}

/** A manager with a key under `masterKey`, created as the API does, and one ciphertext of theirs. */
async function managerWithKey(masterKey: Uint8Array) {
  const id = await newManager();
  const { wrappedKey, recoveryKey, recoveryPrivateKey } = await generateManagerKey(masterKey, id);
  recoveryPrivateKey.fill(0);
  const stored = await insertManagerKey(
    db,
    id,
    { wrappedKey, recoveryKey },
    await masterKeyFingerprint(masterKey),
  );
  if (!stored) throw new Error('key not stored');
  const ciphertext = await encrypt(`note of ${id}`, wrappedKey, masterKey, {
    ownerId: id,
    purpose: PURPOSE,
  });
  return { id, ciphertext };
}

async function readsUnder(masterKey: Uint8Array, id: string, ciphertext: Uint8Array) {
  const row = await findManagerKey(db, id);
  if (row === null) throw new Error(`${id} has no key`);
  const plain = await decrypt(ciphertext, row.wrappedKey, masterKey, {
    ownerId: id,
    purpose: PURPOSE,
  });
  return Buffer.from(plain).toString('utf8');
}

async function storedFingerprint(): Promise<Uint8Array | undefined> {
  const [row] = await db.select().from(masterKeyState);
  return row && Uint8Array.from(row.fingerprint);
}

describe('master key rotation over the stored keys', () => {
  it('rewraps every key in batches; data then reads under the new key only', async () => {
    const oldKey = await generateMasterKey();
    const newKey = await generateMasterKey();
    const managers = [];
    for (let index = 0; index < 5; index += 1) managers.push(await managerWithKey(oldKey));

    const result = await rotateMasterKey(db, oldKey, newKey, 2);

    expect(result).toEqual({ rewrapped: 5, alreadyCurrent: 0 });
    expect(await storedFingerprint()).toEqual(await masterKeyFingerprint(newKey));
    for (const { id, ciphertext } of managers) {
      expect(await readsUnder(newKey, id, ciphertext)).toBe(`note of ${id}`);
      await expect(readsUnder(oldKey, id, ciphertext)).rejects.toThrow();
    }
  });

  it('resumes an interrupted run: done batches are skipped, never rewrapped twice', async () => {
    const oldKey = await generateMasterKey();
    const newKey = await generateMasterKey();
    const managers = [];
    for (let index = 0; index < 5; index += 1) managers.push(await managerWithKey(oldKey));
    const ids = (await listManagerKeysAfter(db, null, 100)).map((row) => row.managerPersonId);
    // The fourth key opens under neither master key: batch 2 fails after rewrapping the third.
    const brokenId = ids[3] ?? '';
    const original = await findManagerKey(db, brokenId);
    const stranger = await generateManagerKey(await generateMasterKey(), brokenId);
    stranger.recoveryPrivateKey.fill(0);
    if (!original) throw new Error('fixture');
    expect(await replaceWrappedKey(db, brokenId, original.wrappedKey, stranger.wrappedKey)).toBe(
      true,
    );

    await expect(rotateMasterKey(db, oldKey, newKey, 2)).rejects.toThrow(brokenId);

    const byId = new Map(managers.map((manager) => [manager.id, manager.ciphertext]));
    const ciphertextOf = (id: string) => byId.get(id) ?? new Uint8Array();
    const firstBatch = [];
    for (const id of ids.slice(0, 2)) {
      expect(await readsUnder(newKey, id, ciphertextOf(id))).toBe(`note of ${id}`);
      firstBatch.push((await findManagerKey(db, id))?.wrappedKey);
    }
    // Batch 2 rolled back as a whole, the third key with it; batch 3 never ran.
    for (const id of [ids[2] ?? '', ids[4] ?? '']) {
      expect(await readsUnder(oldKey, id, ciphertextOf(id))).toBe(`note of ${id}`);
    }

    // Until a run finishes, no key can be created, not even under the new key.
    const waiting = await newManager();
    const late = await generateManagerKey(newKey, waiting);
    late.recoveryPrivateKey.fill(0);
    await expect(
      insertManagerKey(db, waiting, late, await masterKeyFingerprint(newKey)),
    ).rejects.toThrow(MasterKeyBusyError);

    await replaceWrappedKey(db, brokenId, stranger.wrappedKey, original.wrappedKey);
    expect(await rotateMasterKey(db, oldKey, newKey, 2)).toEqual({
      rewrapped: 3,
      alreadyCurrent: 2,
    });

    for (const [index, id] of ids.slice(0, 2).entries()) {
      expect((await findManagerKey(db, id))?.wrappedKey).toEqual(firstBatch[index]);
    }
    for (const id of ids) {
      expect(await readsUnder(newKey, id, ciphertextOf(id))).toBe(`note of ${id}`);
    }
  });

  it('refuses an old key file that is not the stored master key, changing nothing', async () => {
    const oldKey = await generateMasterKey();
    const { id, ciphertext } = await managerWithKey(oldKey);
    const stored = await findManagerKey(db, id);
    if (!stored) throw new Error('fixture');

    await expect(
      rotateMasterKey(db, await generateMasterKey(), await generateMasterKey()),
    ).rejects.toThrow(MasterKeyRotationError);
    await expect(rotateMasterKey(db, oldKey, oldKey)).rejects.toThrow(/same/);
    // With no key to check, the stored fingerprint still refuses a wrong old key file.
    await db.delete(managerKey);
    await expect(
      rotateMasterKey(db, await generateMasterKey(), await generateMasterKey()),
    ).rejects.toThrow(MasterKeyMismatchError);
    await db.insert(managerKey).values({ managerPersonId: id, ...stored });

    expect(await readsUnder(oldKey, id, ciphertext)).toBe(`note of ${id}`);
    expect(await storedFingerprint()).toEqual(await masterKeyFingerprint(oldKey));
  });
});

// Repeated rounds per .claude/rules/testing.md: a race that loses an update must fail one of them.
describe('master key rotation under concurrent key writes', () => {
  const ROUNDS = 10;

  it.each(Array.from({ length: ROUNDS }, (_, round) => round + 1))(
    'round %i: two rotations, stale and current key creations lose no key',
    async () => {
      const oldKey = await generateMasterKey();
      const newKey = await generateMasterKey();
      const existing = [];
      for (let index = 0; index < 6; index += 1) existing.push(await managerWithKey(oldKey));
      const staleIds = [await newManager(), await newManager(), await newManager()];
      const currentIds = [await newManager(), await newManager()];

      const create = async (id: string, masterKey: Uint8Array) => {
        const key = await generateManagerKey(masterKey, id);
        key.recoveryPrivateKey.fill(0);
        const fingerprint = await masterKeyFingerprint(masterKey);
        try {
          await insertManagerKey(db, id, key, fingerprint);
          return 'stored';
        } catch (error) {
          if (error instanceof MasterKeyMismatchError) return 'refused';
          if (error instanceof MasterKeyBusyError) return 'refused';
          throw error;
        }
      };
      const [first, second, ...created] = await Promise.all([
        rotateMasterKey(db, oldKey, newKey, 2),
        rotateMasterKey(db, oldKey, newKey, 3),
        ...staleIds.map((id) => create(id, oldKey)),
        ...currentIds.map((id) => create(id, newKey)),
      ]);

      // Every stored key, the stale creations that won the race included, opens under the new key.
      const rows = await listManagerKeysAfter(db, null, 100);
      for (const row of rows) {
        const ownerId = row.managerPersonId;
        const sealed = await encrypt('probe', row.wrappedKey, newKey, {
          ownerId,
          purpose: PURPOSE,
        });
        expect(sealed.length).toBeGreaterThan(0);
      }
      for (const { id, ciphertext } of existing) {
        expect(await readsUnder(newKey, id, ciphertext)).toBe(`note of ${id}`);
      }
      const stored = [...staleIds, ...currentIds].filter((_, index) => created[index] === 'stored');
      for (const id of stored) expect(await findManagerKey(db, id)).not.toBeNull();
      // A refusal is loud (the API answers 503), never a silently unreadable key.
      expect(created.every((outcome) => outcome === 'stored' || outcome === 'refused')).toBe(true);
      expect(rows).toHaveLength(existing.length + stored.length);
      // Each key under the old master key is rewrapped exactly once over both runs: the loser of
      // a compare-and-swap re-reads the row and finds it current.
      const staleStored = created.slice(0, staleIds.length).filter((c) => c === 'stored').length;
      expect(first.rewrapped + second.rewrapped).toBe(existing.length + staleStored);
    },
  );
});

describe('rotate-master-key command', () => {
  let keyDir: string;
  const keyFile = (name: string, key: Uint8Array) => {
    const file = path.join(keyDir, name);
    writeFileSync(file, Buffer.from(key).toString('base64'));
    return file;
  };
  const silent = { log: () => {}, error: () => {} };

  beforeAll(() => {
    keyDir = mkdtempSync(path.join(tmpdir(), 'bosco-rotation-'));
  });

  afterAll(() => {
    if (keyDir) rmSync(keyDir, { recursive: true, force: true });
  });

  it('rotates the install from the old key file to the new one', async () => {
    const oldKey = await generateMasterKey();
    const newKey = await generateMasterKey();
    const { id, ciphertext } = await managerWithKey(oldKey);
    const lines: string[] = [];
    const argv = [
      '--old-key-file',
      keyFile('old', oldKey),
      '--new-key-file',
      keyFile('new', newKey),
    ];

    const code = await runRotateMasterKey(
      argv,
      { DATABASE_URL: url },
      {
        log: (line) => lines.push(line),
        error: () => {},
      },
    );

    expect(code).toBe(0);
    expect(lines.join('\n')).toMatch(/1 rewrapped, 0 already/);
    expect(await readsUnder(newKey, id, ciphertext)).toBe(`note of ${id}`);
  });

  it('exits 2 on bad arguments and 1 on a failure, printing no key', async () => {
    const oldFile = keyFile('old-2', await generateMasterKey());
    const errors: string[] = [];
    const out = { log: () => {}, error: (line: string) => errors.push(line) };
    expect(await runRotateMasterKey(['--old-key-file', oldFile], { DATABASE_URL: url }, out)).toBe(
      2,
    );
    expect(await runRotateMasterKey(['--bogus'], { DATABASE_URL: url }, silent)).toBe(2);
    const both = ['--old-key-file', oldFile, '--new-key-file', oldFile];
    expect(await runRotateMasterKey(both, {}, out)).toBe(2);
    expect(
      await runRotateMasterKey(['--batch-size', '0', ...both], { DATABASE_URL: url }, out),
    ).toBe(2);
    const missing = ['--old-key-file', path.join(keyDir, 'none'), '--new-key-file', oldFile];
    expect(await runRotateMasterKey(missing, { DATABASE_URL: url }, out)).toBe(1);
    expect(await runRotateMasterKey(both, { DATABASE_URL: url }, out)).toBe(1);
    await db.insert(masterKeyState).values({ fingerprint: new Uint8Array(32) });
    const unknown = [
      '--old-key-file',
      oldFile,
      '--new-key-file',
      keyFile('new-2', await generateMasterKey()),
    ];
    expect(await runRotateMasterKey(unknown, { DATABASE_URL: url }, out)).toBe(1);
    expect(errors.join('\n')).toContain('the old key file is not the master key');
    expect(errors.join('\n')).not.toContain(Buffer.from(oldFile).toString('base64'));
  });

  it('prints only the Postgres code of a database error, never the query parameters', async () => {
    const errors: string[] = [];
    const out = { log: () => {}, error: (line: string) => errors.push(line) };
    // A database without the bosco schema: the first query fails at Postgres.
    const bare = new URL(url);
    bare.pathname = '/postgres';
    const argv = [
      '--old-key-file',
      keyFile('old-3', await generateMasterKey()),
      '--new-key-file',
      keyFile('new-3', await generateMasterKey()),
    ];
    expect(await runRotateMasterKey(argv, { DATABASE_URL: bare.toString() }, out)).toBe(1);
    expect(errors.join('\n')).toContain('error (code 42P01)');
    expect(errors.join('\n')).not.toMatch(/params|select/i);
  });
});
