import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';

import { decrypt, generateMasterKey, masterKeyFingerprint, recoverManagerKey } from '@bosco/crypto';
import {
  findManagerKey,
  finishMasterKeyRotation,
  managerKey,
  switchMasterKey,
  type Database,
} from '@bosco/db';
import type { INestApplication } from '@nestjs/common';
import request from 'supertest';
import { afterAll, beforeAll, beforeEach, describe, expect, it } from 'vitest';

import { createApp } from '@/app.factory.js';
import { ManagerKeysService } from '@/crypto/manager-keys.service.js';

import { createMigratedDatabase } from '../auth/throwaway-database.js';
import { buildRightsFixture, type RightsFixture } from '../rights/rights-fixture.js';

const ORIGIN = 'http://localhost:3000';
const PURPOSE = 'test-note:1';

let app: INestApplication;
let db: Database;
let drop: () => Promise<void>;
let fixture: RightsFixture;
let keyDir: string;
let masterKey: Uint8Array;

beforeAll(async () => {
  const database = await createMigratedDatabase();
  db = database.db;
  drop = database.drop;
  process.env['DATABASE_URL'] = database.url;
  // A generated test key in a throwaway file, as an install mounts one.
  keyDir = mkdtempSync(path.join(tmpdir(), 'bosco-master-key-'));
  masterKey = await generateMasterKey();
  const keyFile = path.join(keyDir, 'master-key');
  writeFileSync(keyFile, Buffer.from(masterKey).toString('base64'));
  process.env['BOSCO_MASTER_KEY_FILE'] = keyFile;
  app = await createApp();
});

afterAll(async () => {
  await app?.close();
  await drop?.();
  delete process.env['BOSCO_MASTER_KEY_FILE'];
  if (keyDir) rmSync(keyDir, { recursive: true, force: true });
});

beforeEach(async () => {
  fixture = await buildRightsFixture(db);
});

const as = (actor: 'current' | 'other' | 'unlinked') => {
  const server = request(app.getHttpServer());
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

const storedKey = async (actor: 'current' | 'other') => {
  const row = await findManagerKey(db, personId(actor));
  if (row === null) throw new Error(`${actor} has no stored key`);
  return row;
};

describe('manager key routes', () => {
  it.each(['get', 'post'] as const)('refuses %s without a session → 401', async (method) => {
    const server = request(app.getHttpServer());
    const response = await server[method]('/api/manager-key').set('Origin', ORIGIN);
    expect(response.status).toBe(401);
  });

  it('refuses an account linked to no person → 403', async () => {
    expect((await as('unlinked').post()).status).toBe(403);
  });

  it('creates the key once and returns the recovery private key on that request only', async () => {
    expect((await as('current').get()).body).toEqual({ hasKey: false, encryptionAvailable: true });
    const created = await as('current').post();
    expect(created.status).toBe(201);
    expect(created.headers['cache-control']).toBe('no-store');
    const { recoveryKey } = created.body as { recoveryKey: string };
    expect(Buffer.from(recoveryKey, 'base64')).toHaveLength(32);
    expect((await as('current').get()).body).toEqual({ hasKey: true, encryptionAvailable: true });
    const again = await as('current').post();
    expect(again.status).toBe(409);
    expect(JSON.stringify(again.body)).not.toContain(recoveryKey);
  });

  it('creates exactly one key under concurrent first requests', async () => {
    const responses = await Promise.all(Array.from({ length: 6 }, () => as('current').post()));
    expect(responses.map((response) => response.status).sort()).toEqual([
      201, 409, 409, 409, 409, 409,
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

describe('ManagerKeysService', () => {
  const service = () => app.get(ManagerKeysService);
  const text = (bytes: Uint8Array) => Buffer.from(bytes).toString('utf8');

  it('round-trips for the owner; the stored key is useless without the master key', async () => {
    await as('current').post();
    const ciphertext = await service().encryptFor(personId('current'), 'a private note', PURPOSE);
    expect(Buffer.from(ciphertext).includes('a private note')).toBe(false);
    expect(text(await service().decryptFor(personId('current'), ciphertext, PURPOSE))).toBe(
      'a private note',
    );
    const row = await storedKey('current');
    const context = { ownerId: personId('current'), purpose: PURPOSE };
    await expect(
      decrypt(ciphertext, row.wrappedKey, await generateMasterKey(), context),
    ).rejects.toThrow();
    expect(text(await decrypt(ciphertext, row.wrappedKey, masterKey, context))).toBe(
      'a private note',
    );
  });

  it("does not decrypt with another manager's key, nor under another purpose", async () => {
    await as('current').post();
    await as('other').post();
    const ciphertext = await service().encryptFor(personId('current'), 'mine', PURPOSE);
    await expect(service().decryptFor(personId('other'), ciphertext, PURPOSE)).rejects.toThrow();
    await expect(
      service().decryptFor(personId('current'), ciphertext, 'test-note:2'),
    ).rejects.toThrow();
  });

  it('refuses to encrypt or decrypt for a manager with no key yet', async () => {
    await expect(service().encryptFor(personId('current'), 'x', PURPOSE)).rejects.toThrow(
      /no encryption key/,
    );
    await expect(
      service().decryptFor(personId('current'), new Uint8Array(64), PURPOSE),
    ).rejects.toThrow(/no encryption key/);
  });

  it('hands out a recovery private key that recovers the data key', async () => {
    const { recoveryKey } = (await as('current').post()).body as { recoveryKey: string };
    const ciphertext = await service().encryptFor(personId('current'), 'kept', PURPOSE);
    const row = await storedKey('current');
    const replacement = await generateMasterKey();
    const rewrapped = await recoverManagerKey(
      row.recoveryKey,
      personId('current'),
      Uint8Array.from(Buffer.from(recoveryKey, 'base64')),
      replacement,
      { ciphertext, purpose: PURPOSE },
    );
    const context = { ownerId: personId('current'), purpose: PURPOSE };
    expect(text(await decrypt(ciphertext, rewrapped, replacement, context))).toBe('kept');
  });
});
