import { randomUUID } from 'node:crypto';

import { findOwnedTeam, teamMembership, type Database } from '@bosco/db';
import type { INestApplication } from '@nestjs/common';
import pg from 'pg';
import request from 'supertest';
import { afterAll, beforeAll, beforeEach, describe, expect, it } from 'vitest';

import { api, inProcess } from '../api-target.js';

import { createApp } from '@/app.factory.js';

import { holdPeopleLock } from '../auth/people-lock-holder.js';
import { createMigratedDatabase } from '../auth/throwaway-database.js';
import { buildRightsFixture, type RightsFixture } from '../rights/rights-fixture.js';

// Who may call what is the rights matrix (test/rights); this file covers what the routes do.

const ORIGIN = 'http://localhost:3000';

let app: INestApplication | undefined;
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
  app = await inProcess(() => createApp());
});

afterAll(async () => {
  await app?.close();
  await drop?.();
});

beforeEach(async () => {
  fixture = await buildRightsFixture(db);
});

const as = (actor: 'current' | 'previous') => {
  const server = api(app);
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
  it.each([
    { method: 'get', path: '/api/teams' },
    { method: 'post', path: '/api/teams' },
    { method: 'get', path: `/api/teams/${randomUUID()}` },
    { method: 'patch', path: `/api/teams/${randomUUID()}` },
    { method: 'post', path: `/api/teams/${randomUUID()}/members` },
    { method: 'delete', path: `/api/teams/${randomUUID()}/members/${randomUUID()}` },
  ] as const)('refuses $method $path without a session → 401', async ({ method, path }) => {
    const response = await api(app)[method](path).set('Origin', ORIGIN);
    expect(response.status).toBe(401);
  });

  it('creates a team owned by the caller, trimmed, lists by name, renames', async () => {
    const created = await as('current').post('/api/teams', { name: '  Beta  ' });
    expect(created.body).toEqual({ id: expect.any(String), name: 'Beta' });
    await newTeam('Alpha');
    const owned = await findOwnedTeam(
      db,
      fixture.personIds.current ?? '',
      (created.body as { id: string }).id,
    );
    expect(owned?.name).toBe('Beta');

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

  it("ends a handed-over member's membership in the old owner's team; the row stays", async () => {
    const id = await newTeam();
    const path = `/api/teams/${id}/members`;
    await as('current').post(path, { personId: fixture.targetId });

    const handover = await as('current').post(`/api/people/${fixture.targetId}/handover`, {
      toManagerEmail: 'previous@example.test',
    });
    expect(handover.status).toBe(204);
    expect(await memberIds(id)).toEqual([]);
    expect((await as('current').delete(`${path}/${fixture.targetId}`)).status).toBe(404);
    const rows = (await db.select().from(teamMembership)).filter((row) => row.teamId === id);
    expect(rows.map((row) => row.endedAt === null)).toEqual([false]);

    await as('previous').post(`/api/people/${fixture.targetId}/handover`, {
      toManagerEmail: 'current@example.test',
    });
    expect(await memberIds(id)).toEqual([]);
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
