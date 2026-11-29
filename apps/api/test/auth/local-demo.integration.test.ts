import {
  account,
  demoData,
  isTeamOwner,
  listManagedPersons,
  seedDemoData,
  type Database,
} from '@bosco/db';
import type { INestApplication } from '@nestjs/common';
import request from 'supertest';
import { afterAll, afterEach, beforeAll, describe, expect, it } from 'vitest';

import { createApp } from '@/app.factory.js';
import { AuthService } from '@/auth/auth.service.js';

import { createMigratedDatabase } from './throwaway-database.js';

const apps: INestApplication[] = [];
const drops: (() => Promise<void>)[] = [];
// Each test points DATABASE_URL at its own database; the next one is created from the base.
const baseUrl = process.env['DATABASE_URL'] ?? '';

beforeAll(() => {
  // Local mode is the default: no flag and no Google variable (TEST_ENV sets Google mode).
  for (const key of [
    'GOOGLE_AUTH_ENABLED',
    'GOOGLE_CLIENT_ID',
    'GOOGLE_CLIENT_SECRET',
    'GOOGLE_WORKSPACE_DOMAIN',
    'PUBLIC_URL',
  ]) {
    delete process.env[key];
  }
});

afterEach(async () => {
  for (const app of apps.splice(0)) await app.close();
});

afterAll(async () => {
  try {
    for (const drop of drops) await drop();
  } finally {
    process.env['DATABASE_URL'] = baseUrl;
  }
});

async function freshDatabase(): Promise<Database> {
  process.env['DATABASE_URL'] = baseUrl;
  const database = await createMigratedDatabase();
  drops.push(database.drop);
  process.env['DATABASE_URL'] = database.url;
  return database.db;
}

/** Starts the API in local mode as main.ts does; returns it with the local manager's person id. */
async function startLocalMode(): Promise<{ app: INestApplication; managerId: string }> {
  const app = await createApp();
  apps.push(app);
  const account = await app.get(AuthService).localAccount();
  if (account.personId === null) throw new Error('the local account has no person');
  return { app, managerId: account.personId };
}

describe('demo data in local mode', () => {
  const data = demoData();

  it('attaches the demo people and teams to the local manager seeded first', async () => {
    const db = await freshDatabase();
    await seedDemoData(db);

    const { app, managerId } = await startLocalMode();

    expect(managerId).toBe(data.manager.id);
    // Through the routes, as the web app reads them.
    const me = await request(app.getHttpServer()).get('/api/auth/me');
    expect(me.status).toBe(200);
    expect(me.body).toMatchObject({ email: data.manager.email, mode: 'local' });
    const listed = await request(app.getHttpServer()).get('/api/people');
    expect(listed.status).toBe(200);
    expect(Array.isArray(listed.body)).toBe(true);
    expect((listed.body as { id: string }[]).map((member) => member.id).sort()).toEqual(
      data.people.map((member) => member.id).sort(),
    );
    const managed = await listManagedPersons(db, managerId);
    expect(managed.map((member) => member.id).sort()).toEqual(
      data.people.map((member) => member.id).sort(),
    );
    for (const demoTeam of data.teams) {
      expect(await isTeamOwner(db, demoTeam.id, managerId)).toBe(true);
    }
  });

  it('lets the seed rerun after a local-mode start: the local account is demo data', async () => {
    const db = await freshDatabase();
    await seedDemoData(db);
    await startLocalMode();

    const before = await listManagedPersons(db, data.manager.id);

    await expect(seedDemoData(db)).resolves.toBeUndefined();
    expect(await listManagedPersons(db, data.manager.id)).toEqual(before);
  });

  it('refuses to rerun the seed once any other account exists', async () => {
    const db = await freshDatabase();
    await seedDemoData(db);
    await startLocalMode();
    await db
      .insert(account)
      .values({ oidcSubject: '1234567890', email: 'someone@example.org', displayName: 'Someone' });

    await expect(seedDemoData(db)).rejects.toThrow(/Refusing to seed/);
  });

  it('refuses to seed after a local-mode start on an empty database', async () => {
    const db = await freshDatabase();
    await startLocalMode();

    await expect(seedDemoData(db)).rejects.toThrow(/before the first start/);
  });
});
