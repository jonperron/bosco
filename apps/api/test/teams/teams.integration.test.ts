import { randomUUID } from 'node:crypto';

import { team, type Database } from '@bosco/db';
import type { INestApplication } from '@nestjs/common';
import pg from 'pg';
import request from 'supertest';
import { afterAll, beforeAll, beforeEach, describe, expect, it } from 'vitest';

import { createApp } from '@/app.factory.js';

import { holdPeopleLock } from '../auth/people-lock-holder.js';
import { createMigratedDatabase } from '../auth/throwaway-database.js';
import { buildRightsFixture, type RightsFixture } from '../rights/rights-fixture.js';

// Who may call what is the rights matrix (test/rights); this file covers what the routes do.

const ORIGIN = 'http://localhost:3000';

let app: INestApplication;
let db: Database;
let drop: () => Promise<void>;
let url: string;
let fixture: RightsFixture;

beforeAll(async () => {
  const database = await createMigratedDatabase();
  db = database.db;
  drop = database.drop;
  url = database.url;
  process.env['DATABASE_URL'] = database.url;
  app = await createApp();
});

afterAll(async () => {
  await app?.close();
  await drop?.();
});

beforeEach(async () => {
  fixture = await buildRightsFixture(db);
});

const as = (actor: 'current' | 'previous') => {
  const server = request(app.getHttpServer());
  const sign = (test: request.Test) =>
    test.set('Cookie', fixture.cookies[actor]).set('Origin', ORIGIN);
  return {
    get: (path: string) => sign(server.get(path)),
    post: (path: string, body: object) => sign(server.post(path).send(body)),
    patch: (path: string, body: object) => sign(server.patch(path).send(body)),
    delete: (path: string) => sign(server.delete(path)),
  };
};

async function newTeam(name = 'Team'): Promise<string> {
  const created = await as('current').post('/api/teams', { name });
  expect(created.status).toBe(201);
  return (created.body as { id: string }).id;
}

const memberIds = async (teamId: string): Promise<string[]> => {
  const read = await as('current').get(`/api/teams/${teamId}`);
  return (read.body as { members: { personId: string }[] }).members.map((row) => row.personId);
};

describe('team routes', () => {
  it('creates a team owned by the caller, trimmed, lists by name, renames', async () => {
    const created = await as('current').post('/api/teams', { name: '  Beta  ' });
    expect(created.body).toEqual({ id: expect.any(String), name: 'Beta' });
    await newTeam('Alpha');
    const [row] = await db.select({ owner: team.managerPersonId }).from(team).limit(1);
    expect(row?.owner).toBe(fixture.personIds.current);

    const list = await as('current').get('/api/teams');
    expect((list.body as { name: string }[]).map((item) => item.name)).toEqual(['Alpha', 'Beta']);

    const id = (created.body as { id: string }).id;
    const renamed = await as('current').patch(`/api/teams/${id}`, { name: 'Gamma' });
    expect(renamed.body).toEqual({ id, name: 'Gamma' });
  });

  it.each([
    { case: 'empty name', body: { name: '   ' } },
    { case: 'control character', body: { name: 'A‮B' } },
    { case: 'too long', body: { name: 'x'.repeat(201) } },
    { case: 'no letter or number', body: { name: '- \u200d -' } },
    { case: 'owner given (mass assignment)', body: { name: 'A', managerPersonId: randomUUID() } },
  ])('refuses a create with $case → 400', async ({ body }) => {
    expect((await as('current').post('/api/teams', body)).status).toBe(400);
  });

  it('refuses malformed ids and member bodies → 400', async () => {
    const id = await newTeam();
    expect((await as('current').get('/api/teams/not-a-uuid')).status).toBe(400);
    expect((await as('current').delete(`/api/teams/${id}/members/nope`)).status).toBe(400);
    expect((await as('current').post(`/api/teams/${id}/members`, { personId: 'x' })).status).toBe(
      400,
    );
    expect((await as('current').get(`/api/teams/${randomUUID()}`)).status).toBe(404);
  });

  it('adds a person the caller manages, once, and ends the membership', async () => {
    const id = await newTeam();
    const path = `/api/teams/${id}/members`;
    const added = await as('current').post(path, { personId: fixture.targetId });
    expect(added.status).toBe(201);
    expect(added.body).toEqual({
      personId: fixture.targetId,
      displayName: 'Target',
      startedAt: expect.any(String),
    });
    expect((await as('current').post(path, { personId: fixture.targetId })).status).toBe(409);
    expect(await memberIds(id)).toEqual([fixture.targetId]);

    expect((await as('current').delete(`${path}/${fixture.targetId}`)).status).toBe(204);
    expect((await as('current').delete(`${path}/${fixture.targetId}`)).status).toBe(404);
    expect(await memberIds(id)).toEqual([]);
    expect((await as('current').post(path, { personId: fixture.targetId })).status).toBe(201);
  });

  it('refuses a person the caller does not manage now → 404', async () => {
    const id = await newTeam();
    const path = `/api/teams/${id}/members`;
    const managerOfCaller = fixture.personIds.nPlus2 ?? '';
    expect((await as('current').post(path, { personId: managerOfCaller })).status).toBe(404);
    expect((await as('current').post(path, { personId: randomUUID() })).status).toBe(404);
  });

  it('hides a member handed over to another manager; the membership stays', async () => {
    const id = await newTeam();
    const path = `/api/teams/${id}/members`;
    await as('current').post(path, { personId: fixture.targetId });

    const handover = await as('current').post(`/api/people/${fixture.targetId}/handover`, {
      toManagerId: fixture.personIds.previous,
    });
    expect(handover.status).toBe(204);
    expect(await memberIds(id)).toEqual([]);
    expect((await as('current').delete(`${path}/${fixture.targetId}`)).status).toBe(404);

    await as('previous').post(`/api/people/${fixture.targetId}/handover`, {
      toManagerId: fixture.personIds.current,
    });
    expect(await memberIds(id)).toEqual([fixture.targetId]);
  });

  it('does not wait for the people-writes lock: team writes touch no person', async () => {
    const id = await newTeam();
    const release = await holdPeopleLock(url);
    try {
      const started = Date.now();
      expect((await as('current').post('/api/teams', { name: 'Other' })).status).toBe(201);
      const path = `/api/teams/${id}/members`;
      expect((await as('current').post(path, { personId: fixture.targetId })).status).toBe(201);
      expect(Date.now() - started).toBeLessThan(4_000);
    } finally {
      await release();
    }
  });

  it('answers 503 while a handover of the person holds its attachment past the bound', async () => {
    const id = await newTeam();
    const holder = new pg.Client({ connectionString: url });
    await holder.connect();
    try {
      await holder.query('begin');
      await holder.query(
        'update core.manager_attachment set updated_at = now() where person_id = $1',
        [fixture.targetId],
      );
      const response = await as('current').post(`/api/teams/${id}/members`, {
        personId: fixture.targetId,
      });
      expect(response.status).toBe(503);
      expect(response.headers['retry-after']).toBe('5');
    } finally {
      await holder.query('rollback');
      await holder.end();
    }
  });
});
