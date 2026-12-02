import { randomUUID } from 'node:crypto';

import { isManagedBy, managerAttachment, type Database } from '@bosco/db';
import type { INestApplication } from '@nestjs/common';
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

const asCurrent = () => {
  const server = api(app);
  const sign = (test: request.Test) =>
    test.set('Cookie', fixture.cookies.current).set('Origin', ORIGIN);
  return {
    get: (path: string) => sign(server.get(path)),
    post: (path: string, body: object) => sign(server.post(path).send(body)),
    patch: (path: string, body: object) => sign(server.patch(path).send(body)),
  };
};

describe('people routes', () => {
  it('creates a person managed by the caller, trimmed, and lists them by name', async () => {
    const created = await asCurrent().post('/api/people', {
      displayName: '  Alpha  ',
      email: 'alpha@example.test',
    });
    expect(created.status).toBe(201);
    expect(created.body).toEqual({
      id: expect.any(String),
      displayName: 'Alpha',
      email: 'alpha@example.test',
    });

    const list = await asCurrent().get('/api/people');
    expect((list.body as { displayName: string }[]).map((row) => row.displayName)).toEqual([
      'Alpha',
      'Target',
    ]);
  });

  it('updates only the fields given', async () => {
    const target = `/api/people/${fixture.targetId}`;
    const renamed = await asCurrent().patch(target, { displayName: 'Renamed' });
    expect(renamed.body).toMatchObject({ displayName: 'Renamed', email: 'target@example.test' });
    const empty = await asCurrent().patch(target, {});
    expect(empty.status).toBe(200);
    expect(empty.body).toMatchObject({ displayName: 'Renamed' });
  });

  it.each([
    ['an unknown field (mass assignment)', { displayName: 'X', email: 'x@example.test', id: 'y' }],
    ['a malformed email', { displayName: 'X', email: 'not-an-email' }],
    ['a blank name', { displayName: '   ', email: 'x@example.test' }],
    ['a control character in the name', { displayName: 'X\u0007', email: 'x@example.test' }],
    ['a bidi override in the name', { displayName: 'X\u202e', email: 'x@example.test' }],
    ['a right-to-left mark in the name', { displayName: 'X\u200f', email: 'x@example.test' }],
    ['a tag character in the name', { displayName: 'X\u{E0041}', email: 'x@example.test' }],
    ['a line separator in the name', { displayName: 'X\u2028Y', email: 'x@example.test' }],
    ['a name of only a joiner', { displayName: '\u200d', email: 'x@example.test' }],
    ['a name of only a blank braille pattern', { displayName: '\u2800', email: 'x@example.test' }],
    ['a non-ASCII email', { displayName: 'X', email: 'jürgen@example.test' }],
    ['a name over 200 characters', { displayName: 'x'.repeat(201), email: 'x@example.test' }],
  ])('refuses %s with 400', async (_case, body) => {
    expect((await asCurrent().post('/api/people', body)).status).toBe(400);
  });

  it('accepts a zero-width non-joiner in a name: some scripts need it', async () => {
    const body = { displayName: 'Mi\u200cAlpha', email: 'zwnj@example.test' };
    expect((await asCurrent().post('/api/people', body)).status).toBe(201);
  });

  it.each([
    ['a name of only a joiner', '‍'],
    ['a right-to-left mark in the name', 'X‏'],
  ])('refuses %s on update with 400', async (_case, displayName) => {
    const response = await asCurrent().patch(`/api/people/${fixture.targetId}`, { displayName });
    expect(response.status).toBe(400);
  });

  it('refuses a null field on update with 400, not a database error', async () => {
    const response = await asCurrent().patch(`/api/people/${fixture.targetId}`, {
      displayName: null,
    });
    expect(response.status).toBe(400);
  });

  it('answers 409 for an email another person holds, on create and update', async () => {
    const body = { displayName: 'Copy', email: 'TARGET@example.test' };
    expect((await asCurrent().post('/api/people', body)).status).toBe(409);
    const created = await asCurrent().post('/api/people', {
      displayName: 'Other',
      email: 'other.person@example.test',
    });
    const id = (created.body as { id: string }).id;
    expect((await asCurrent().patch(`/api/people/${id}`, { email: body.email })).status).toBe(409);
  });

  it('answers 409 to a change of email of a person who signs in, so no one can squat it', async () => {
    const response = await api(app)
      .patch(`/api/people/${fixture.personIds.current ?? ''}`)
      .send({ email: 'squat@example.test' })
      .set('Cookie', fixture.cookies.nPlus2)
      .set('Origin', ORIGIN);
    expect(response.status).toBe(409);
  });

  it('answers 400 for a malformed id and 404 for an unknown one', async () => {
    expect((await asCurrent().get('/api/people/not-a-uuid')).status).toBe(400);
    expect((await asCurrent().get(`/api/people/${randomUUID()}`)).status).toBe(404);
    const handover = await asCurrent().post(`/api/people/${randomUUID()}/handover`, {
      toManagerEmail: 'other@example.test',
    });
    expect(handover.status).toBe(404);
  });

  it('hands over to a manager named by email in any case: the caller loses them', async () => {
    const target = `/api/people/${fixture.targetId}`;
    const response = await asCurrent().post(`${target}/handover`, {
      toManagerEmail: ' Other@Example.TEST ',
    });
    expect(response.status).toBe(204);
    expect(await isManagedBy(db, fixture.targetId, fixture.personIds.other ?? '')).toBe(true);
    expect((await asCurrent().get(target)).status).toBe(404);
  });

  it.each([
    ['the person handed over, who has no account', 'target@example.test'],
    ['an account linked to no person', 'unlinked@example.test'],
    ['an unknown email', 'nobody@example.test'],
    ['the caller themselves', 'CURRENT@example.test'],
  ])('refuses a handover to %s with 422 and one stable code', async (_case, toManagerEmail) => {
    const response = await asCurrent().post(`/api/people/${fixture.targetId}/handover`, {
      toManagerEmail,
    });
    expect(response.status).toBe(422);
    // The same body for every case: it tells nothing more about accounts.
    expect(response.body).toEqual({
      statusCode: 422,
      code: 'new_manager_not_eligible',
      message: 'No manager who can take over has this email.',
    });
    expect(await isManagedBy(db, fixture.targetId, fixture.personIds.current ?? '')).toBe(true);
  });

  it('refuses with 409 a handover to a manager who reports to the person', async () => {
    const other = fixture.personIds.other ?? '';
    await db.insert(managerAttachment).values({ personId: other, managerId: fixture.targetId });
    const response = await asCurrent().post(`/api/people/${fixture.targetId}/handover`, {
      toManagerEmail: 'other@example.test',
    });
    expect(response.status).toBe(409);
    expect(await isManagedBy(db, fixture.targetId, fixture.personIds.current ?? '')).toBe(true);
  });

  it('answers 503 with Retry-After while another people write holds the lock', async () => {
    const release = await holdPeopleLock(url);
    try {
      const response = await asCurrent().patch(`/api/people/${fixture.targetId}`, {
        displayName: 'Blocked',
      });
      expect(response.status).toBe(503);
      expect(response.headers['retry-after']).toBe('5');
      expect(response.body).toEqual({
        statusCode: 503,
        code: 'people_writes_busy',
        message: 'Another people write is in progress; try again shortly.',
      });
    } finally {
      await release();
    }
  });

  it.each([
    ['a malformed email', { toManagerEmail: 'nope' }],
    ['a non-ASCII email', { toManagerEmail: 'zoé@example.test' }],
    ['a manager id instead of an email', { toManagerId: randomUUID() }],
  ])('refuses %s with 400', async (_case, body) => {
    const response = await asCurrent().post(`/api/people/${fixture.targetId}/handover`, body);
    expect(response.status).toBe(400);
  });
});
