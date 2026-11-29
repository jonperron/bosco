import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';

import type { Database } from '@bosco/db';
import type { INestApplication } from '@nestjs/common';
import request from 'supertest';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';

import { createApp } from '@/app.factory.js';
import { ManagerKeysService } from '@/crypto/manager-keys.service.js';
import { loadConfiguredMasterKey } from '@/crypto/master-key.js';

import { createMigratedDatabase } from '../auth/throwaway-database.js';
import { buildRightsFixture, type RightsFixture } from '../rights/rights-fixture.js';

const ORIGIN = 'http://localhost:3000';

let app: INestApplication;
let db: Database;
let drop: () => Promise<void>;
let fixture: RightsFixture;

beforeAll(async () => {
  const database = await createMigratedDatabase();
  db = database.db;
  drop = database.drop;
  process.env['DATABASE_URL'] = database.url;
  delete process.env['BOSCO_MASTER_KEY_FILE'];
  app = await createApp();
  fixture = await buildRightsFixture(db);
});

afterAll(async () => {
  await app?.close();
  await drop?.();
  delete process.env['BOSCO_MASTER_KEY_FILE'];
});

describe('without a master key file', () => {
  it('starts, reports encryption unavailable and answers 501 to key creation', async () => {
    const server = request(app.getHttpServer());
    const status = await server.get('/api/manager-key').set('Cookie', fixture.cookies.current);
    expect(status.body).toEqual({ hasKey: false, encryptionAvailable: false });
    const created = await server
      .post('/api/manager-key')
      .set('Cookie', fixture.cookies.current)
      .set('Origin', ORIGIN);
    expect(created.status).toBe(501);
  });

  it('fails encrypt and decrypt with a clear error', async () => {
    const service = app.get(ManagerKeysService);
    const managerId = fixture.personIds.current ?? '';
    await expect(service.encryptFor(managerId, 'x', 'test-note:1')).rejects.toThrow(
      /BOSCO_MASTER_KEY_FILE/,
    );
    await expect(service.decryptFor(managerId, new Uint8Array(64), 'test-note:1')).rejects.toThrow(
      /BOSCO_MASTER_KEY_FILE/,
    );
  });

  it('refuses to start when the variable names a file it cannot read (main.ts exits)', async () => {
    const dir = mkdtempSync(path.join(tmpdir(), 'bosco-master-key-'));
    try {
      await expect(loadConfiguredMasterKey(path.join(dir, 'missing'))).rejects.toThrow(
        /cannot read the master key file/,
      );
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});
