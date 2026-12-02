import { account, auditLog, person, type Database } from '@bosco/db';
import type { INestApplication } from '@nestjs/common';
import { eq } from 'drizzle-orm';
import request from 'supertest';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';

import { api } from '../api-target.js';

import { createApp } from '@/app.factory.js';
import { AuthService } from '@/auth/auth.service.js';

import { createMigratedDatabase } from '../auth/throwaway-database.js';

// Local mode caches its one manager for the whole process: erasing it would break the install
// until a restart, so the API refuses it. Google-mode self-erasure stays (person-erase tests).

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
  await app.get(AuthService).localAccount();
});

afterAll(async () => {
  await app?.close();
  await drop?.();
});

describe('DELETE /api/people/:id in local mode', () => {
  it.each([
    ['its id', (id: string) => id],
    ['its id in uppercase', (id: string) => id.toUpperCase()],
  ])('refuses to erase the local manager by %s with 409, deleting nothing', async (_case, as) => {
    const { personId } = await app.get(AuthService).localAccount();
    if (personId === null) throw new Error('the local manager has no person');

    const response = await api(app).delete(`/api/people/${as(personId)}`);

    expect(response.status).toBe(409);
    expect(response.body).toMatchObject({ code: 'local_self_erasure' });
    expect(await db.select().from(person).where(eq(person.id, personId))).toHaveLength(1);
    expect(await db.select().from(account).where(eq(account.personId, personId))).toHaveLength(1);
    expect(await db.select().from(auditLog).where(eq(auditLog.action, 'erase'))).toEqual([]);
    expect((await api(app).get('/api/auth/me')).status).toBe(200);
  });

  it('still erases a person the local manager manages', async () => {
    const server = app.getHttpServer();
    const created = await request(server)
      .post('/api/people')
      .send({ displayName: 'Robin', email: 'robin@example.test' })
      .expect(201);
    const id = (created.body as { id: string }).id;

    expect((await request(server).delete(`/api/people/${id}`)).status).toBe(204);

    expect(await db.select().from(person).where(eq(person.id, id))).toEqual([]);
    expect(await db.select().from(auditLog).where(eq(auditLog.action, 'erase'))).toHaveLength(1);
  });
});
