import { generateMasterKey, loadMasterKeyFromFile, masterKeyFingerprint } from '@bosco/crypto';
import {
  findManagerKey,
  finishMasterKeyRotation,
  managerKey,
  switchMasterKey,
  type Database,
} from '@bosco/db';
import { afterAll, beforeAll, beforeEach, describe, expect, it } from 'vitest';

import { api } from '../api-target.js';

import { createMigratedDatabase } from '../auth/throwaway-database.js';
import { buildRightsFixture, type RightsFixture } from '../rights/rights-fixture.js';

const ORIGIN = 'http://localhost:3000';

let db: Database;
let drop: () => Promise<void>;
let fixture: RightsFixture;
let masterKey: Uint8Array;

beforeAll(async () => {
  const database = await createMigratedDatabase();
  db = database.db;
  drop = database.drop;
  // The key of the server under test, from the same BOSCO_MASTER_KEY_FILE.
  masterKey = await loadMasterKeyFromFile();
});

afterAll(async () => {
  await drop?.();
});

beforeEach(async () => {
  fixture = await buildRightsFixture(db);
});

const as = (actor: 'current' | 'other' | 'unlinked') => {
  const server = api();
  return {
    get: () => server.get('/api/manager-key').set('Cookie', fixture.cookies[actor]),
    post: () =>
      server.post('/api/manager-key').set('Cookie', fixture.cookies[actor]).set('Origin', ORIGIN),
  };
};

const personId = (actor: 'current' | 'other'): string => {
  const id = fixture.personIds[actor];
  if (id === null) throw new Error(`${actor} has no person`);
  return id;
};

describe('manager key routes', () => {
  it.each(['get', 'post'] as const)('refuses %s without a session → 401', async (method) => {
    const server = api();
    const response = await server[method]('/api/manager-key').set('Origin', ORIGIN);
    expect(response.status).toBe(401);
  });

  it('refuses an account linked to no person → 403', async () => {
    expect((await as('unlinked').post()).status).toBe(403);
  });

  it('creates the key once and returns no key material', async () => {
    expect((await as('current').get()).body).toEqual({ hasKey: false, encryptionAvailable: true });
    const created = await as('current').post();
    expect(created.status).toBe(204);
    expect(created.text).toBe('');
    expect((await as('current').get()).body).toEqual({ hasKey: true, encryptionAvailable: true });
    expect((await as('current').post()).status).toBe(409);
  });

  it('creates exactly one key under concurrent first requests', async () => {
    const responses = await Promise.all(Array.from({ length: 6 }, () => as('current').post()));
    expect(responses.map((response) => response.status).sort()).toEqual([
      204, 409, 409, 409, 409, 409,
    ]);
    expect(await db.$count(managerKey)).toBe(1);
  });

  it('answers 503 and stores nothing once the install moved to another master key', async () => {
    await as('other').post();
    const current = await masterKeyFingerprint(masterKey);
    const rotated = await masterKeyFingerprint(await generateMasterKey());
    await switchMasterKey(db, current, rotated);
    try {
      const response = await as('current').post();
      expect(response.status).toBe(503);
      expect(response.headers['retry-after']).toBe('5');
      expect(response.body).toMatchObject({ code: 'master_key_mismatch' });
      expect(await findManagerKey(db, personId('current'))).toBeNull();
    } finally {
      await switchMasterKey(db, rotated, current);
      await finishMasterKeyRotation(db, current);
    }
  });
});
