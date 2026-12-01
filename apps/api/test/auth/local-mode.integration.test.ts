import { account, session, type Database } from '@bosco/db';
import type { INestApplication } from '@nestjs/common';
import request from 'supertest';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';

import { createApp } from '@/app.factory.js';
import { AuthService } from '@/auth/auth.service.js';
import { WRITE_LIMIT, WRITE_WINDOW_MS } from '@/auth/write-limit.js';

import { createMigratedDatabase } from './throwaway-database.js';

let app: INestApplication;
let db: Database;
let drop: () => Promise<void>;

beforeAll(async () => {
  const database = await createMigratedDatabase();
  db = database.db;
  drop = database.drop;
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
  process.env['DATABASE_URL'] = database.url;
  app = await createApp();
  // What main.ts does after the migrations.
  await app.get(AuthService).localAccount();
});

afterAll(async () => {
  await app?.close();
  await drop?.();
});

describe('local mode', () => {
  it('creates the one local manager once, across calls and restarts', async () => {
    await app.get(AuthService).localAccount();
    const restarted = await createApp();
    await restarted.get(AuthService).localAccount();
    await restarted.close();

    const rows = await db.select().from(account);
    expect(rows).toHaveLength(1);
    expect(rows[0]).toMatchObject({ oidcSubject: 'local', email: 'manager@localhost' });
  });

  it.each([
    ['no cookie', ''],
    ['a stray session cookie', '__Host-bosco_session=not-a-session'],
  ])('resolves /auth/me to the local manager with %s', async (_case, cookie) => {
    const [row] = await db.select().from(account);

    const me = await request(app.getHttpServer()).get('/api/auth/me').set('Cookie', cookie);

    expect(me.status).toBe(200);
    expect(me.body).toEqual({
      id: row?.id,
      email: 'manager@localhost',
      displayName: 'Local manager',
      mode: 'local',
      personId: row?.personId,
    });
    expect(row?.personId).toEqual(expect.any(String));
    expect(await db.select().from(session)).toEqual([]);
  });

  it.each([
    ['a rebound DNS name (Host)', { Host: 'evil.example:3000' }],
    ['another website (Origin)', { Origin: 'https://evil.example' }],
    ['a sandboxed frame (Origin null)', { Origin: 'null' }],
    ['a cross-site load without Origin', { 'Sec-Fetch-Site': 'cross-site' }],
    [
      'another loopback web app (other port)',
      { Host: 'localhost:3000', Origin: 'http://localhost:5173' },
    ],
    [
      'another loopback name (other origin)',
      { Host: 'localhost:3000', Origin: 'http://127.0.0.1:3000' },
    ],
    ['a proxy (X-Forwarded-For)', { 'X-Forwarded-For': '192.0.2.10' }],
    ['a proxy (Forwarded)', { Forwarded: 'for=192.0.2.10' }],
    ['a proxy (Via)', { Via: '1.1 proxy.example' }],
  ])(
    'refuses %s with 403: no browser page but the app may act as the manager',
    async (_case, headers) => {
      const me = await request(app.getHttpServer()).get('/api/auth/me').set(headers);

      expect(me.status).toBe(403);
    },
  );

  it.each([
    { Host: 'localhost:3000', Origin: 'http://localhost:3000' },
    { Host: '[::1]:3000', Origin: 'http://[::1]:3000' },
    { Host: '127.0.0.1:3000', Origin: 'http://127.0.0.1:3000' },
  ])('serves the app on its loopback origin %o', async (headers) => {
    const me = await request(app.getHttpServer()).get('/api/auth/me').set(headers);

    expect(me.status).toBe(200);
  });

  it.each([
    ['get', '/api/auth/login'],
    ['get', '/api/auth/callback?code=x&state=y'],
    ['post', '/api/auth/logout'],
    ['post', '/api/auth/logout-everywhere'],
  ] as const)('answers 404 to %s %s: there is no sign-in', async (method, path) => {
    const response = await request(app.getHttpServer())[method](path);

    expect(response.status).toBe(404);
    expect(response.headers['set-cookie']).toBeUndefined();
  });

  it('answers 429 with Retry-After past the write limit, and still serves reads', async () => {
    const server = app.getHttpServer();
    // The guard counts the write before validation: an invalid body writes nothing to the database.
    for (let write = 0; write < WRITE_LIMIT; write++) {
      expect((await request(server).post('/api/people').send({})).status).not.toBe(429);
    }

    const refused = await request(server).post('/api/people').send({});

    expect(refused.status).toBe(429);
    expect(refused.headers['retry-after']).toMatch(/^\d+$/);
    expect(Number(refused.headers['retry-after'])).toBeGreaterThan(0);
    expect(Number(refused.headers['retry-after'])).toBeLessThanOrEqual(WRITE_WINDOW_MS / 1000);
    expect((await request(server).get('/api/auth/me')).status).toBe(200);
  });
});
