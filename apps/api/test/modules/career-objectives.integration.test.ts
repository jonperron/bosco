import { createManagedPerson, type Database } from '@bosco/db';
import { careerModule } from '@bosco/module-career';
import type { INestApplication } from '@nestjs/common';
import { sql } from 'drizzle-orm';
import { afterAll, beforeAll, beforeEach, describe, expect, it } from 'vitest';

import { api, blackBox, jobWorker, type AppUnderTest } from '../api-target.js';

import { createApp } from '@/app.factory.js';
import { startEnabledModules } from '@/modules/modules.module.js';

import { createMigratedDatabase } from '../auth/throwaway-database.js';
import { buildRightsFixture, type Actor, type RightsFixture } from '../rights/rights-fixture.js';

// Career module, slice 2: objectives per person and year, with key results and links to 1:1s.
// Not encrypted, and they follow the person to their next manager. Every name below is
// fictitious (example.test).

const ORIGIN = 'http://localhost:3000';
const BASE = '/api/modules/career';

type Route =
  | 'list'
  | 'create'
  | 'update'
  | 'addKeyResult'
  | 'updateKeyResult'
  | 'removeKeyResult'
  | 'link'
  | 'unlink';
const ROUTES: Route[] = [
  'list',
  'create',
  'update',
  'addKeyResult',
  'updateKeyResult',
  'removeKeyResult',
  'link',
  'unlink',
];

interface Seeded {
  readonly id: string;
  readonly keyResultId: string;
  /** Linked to the objective. */
  readonly linkedId: string;
  /** Another 1:1 of the same author and person, not linked. */
  readonly freeId: string;
}

let db: Database;
let drop: () => Promise<void>;
let fixture: RightsFixture;
const apps: INestApplication[] = [];

async function startApp(enabled: readonly string[]): Promise<AppUnderTest> {
  if (blackBox) return undefined;
  const app = await createApp({ registeredModules: [careerModule], enabledModules: enabled });
  apps.push(app);
  await startEnabledModules(app);
  return app;
}

/** Closes an app once its tests are done: an idle app still holds its pools and pg-boss's. */
async function closeApp(app: INestApplication | undefined): Promise<void> {
  // Unknown or already closed (a beforeAll that failed leaves it unset): nothing to close.
  if (app === undefined || !apps.includes(app)) return;
  apps.splice(apps.indexOf(app), 1);
  await app.close();
}

function as(app: AppUnderTest, actor: Actor | 'anonymous') {
  const server = api(app);
  const cookie = actor === 'anonymous' ? [] : [fixture.cookies[actor]];
  return {
    get: (route: string) => server.get(`${BASE}${route}`).set('Cookie', cookie),
    post: (route: string, body: object = {}) =>
      server.post(`${BASE}${route}`).set('Cookie', cookie).set('Origin', ORIGIN).send(body),
    patch: (route: string, body: object) =>
      server.patch(`${BASE}${route}`).set('Cookie', cookie).set('Origin', ORIGIN).send(body),
    put: (route: string) =>
      server.put(`${BASE}${route}`).set('Cookie', cookie).set('Origin', ORIGIN),
    delete: (route: string) =>
      server.delete(`${BASE}${route}`).set('Cookie', cookie).set('Origin', ORIGIN),
  };
}

function call(app: AppUnderTest, actor: Actor | 'anonymous', route: Route, seeded: Seeded) {
  const client = as(app, actor);
  const objective = `/objectives/${seeded.id}`;
  switch (route) {
    case 'list':
      return client.get(`/people/${fixture.targetId}/objectives?year=2026`);
    case 'create':
      return client.post(`/people/${fixture.targetId}/objectives`, {
        year: 2026,
        title: 'Mentor a new joiner',
      });
    case 'update':
      return client.patch(objective, { progress: 60, status: 'at_risk' });
    case 'addKeyResult':
      return client.post(`${objective}/key-results`, { text: 'Two pairing sessions a week' });
    case 'updateKeyResult':
      return client.patch(`${objective}/key-results/${seeded.keyResultId}`, { text: 'Changed' });
    case 'removeKeyResult':
      return client.delete(`${objective}/key-results/${seeded.keyResultId}`);
    case 'link':
      return client.put(`${objective}/one-on-ones/${seeded.freeId}`);
    case 'unlink':
      return client.delete(`${objective}/one-on-ones/${seeded.linkedId}`);
  }
}

async function createOneOnOne(app: AppUnderTest, author: Actor, personId: string) {
  const created = await as(app, author).post(`/people/${personId}/one-on-ones`, {
    scheduledAt: '2026-11-30T09:00:00.000Z',
  });
  expect(created.status).toBe(201);
  return (created.body as { id: string }).id;
}

/** An objective by `author` about the target, with a key result and a linked 1:1. */
async function seed(app: AppUnderTest, author: Actor): Promise<Seeded> {
  const client = as(app, author);
  const created = await client.post(`/people/${fixture.targetId}/objectives`, {
    year: 2026,
    title: 'Lead the search rewrite',
    dueOn: '2026-12-15',
  });
  expect(created.status).toBe(201);
  const id = (created.body as { id: string }).id;
  const keyResult = await client.post(`/objectives/${id}/key-results`, {
    text: 'Index rebuilt under ten minutes',
  });
  expect(keyResult.status).toBe(201);
  const linkedId = await createOneOnOne(app, author, fixture.targetId);
  const freeId = await createOneOnOne(app, author, fixture.targetId);
  expect((await client.put(`/objectives/${id}/one-on-ones/${linkedId}`)).status).toBe(204);
  return { id, keyResultId: (keyResult.body as { id: string }).id, linkedId, freeId };
}

async function handOver(app: AppUnderTest, from: Actor, toEmail: string) {
  const response = await api(app)
    .post(`/api/people/${fixture.targetId}/handover`)
    .set('Cookie', fixture.cookies[from])
    .set('Origin', ORIGIN)
    .send({ toManagerEmail: toEmail });
  expect(response.status).toBe(204);
}

/** The archive of a handed-over 1:1 runs from the core event, after the handover commits. */
async function archived(app: AppUnderTest, author: Actor, oneOnOneId: string) {
  const deadline = Date.now() + 20_000;
  for (;;) {
    const read = await as(app, author).get(`/one-on-ones/${oneOnOneId}`);
    if ((read.body as { archivedAt: string | null }).archivedAt !== null) return;
    if (Date.now() > deadline) throw new Error('the 1:1 was never archived');
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
}

beforeAll(async () => {
  let url: string;
  ({ url, db, drop } = await createMigratedDatabase());
  process.env['DATABASE_URL'] = url;
});

afterAll(async () => {
  for (const app of [...apps]) await closeApp(app);
  await drop?.();
});

describe('objectives of a person the caller manages', () => {
  let app: AppUnderTest;
  let seeded: Seeded;
  beforeAll(async () => {
    app = await startApp(['career']);
  });
  afterAll(() => closeApp(app));
  beforeEach(async () => {
    fixture = await buildRightsFixture(db);
    seeded = await seed(app, 'current');
  });

  const ALLOWED: Record<Route, number> = {
    list: 200,
    create: 201,
    update: 204,
    addKeyResult: 201,
    updateKeyResult: 204,
    removeKeyResult: 204,
    link: 204,
    unlink: 204,
  };
  const ROWS = [
    ...ROUTES.map((route) => ({ actor: 'current' as const, route, status: ALLOWED[route] })),
    // previous managed the target before current: objectives moved with the target.
    ...(['previous', 'other', 'nPlus2'] as const).flatMap((actor) =>
      ROUTES.map((route) => ({ actor, route, status: 404 })),
    ),
    ...ROUTES.map((route) => ({ actor: 'unlinked' as const, route, status: 403 })),
    ...ROUTES.map((route) => ({ actor: 'anonymous' as const, route, status: 401 })),
  ];

  it.each(ROWS)('$actor × $route → $status', async ({ actor, route, status }) => {
    const response = await call(app, actor, route, seeded);
    expect(response.status).toBe(status);
  });

  it('lists the year with key results in order and linked 1:1s', async () => {
    const client = as(app, 'current');
    await client.post(`/objectives/${seeded.id}/key-results`, { text: 'Second result' });
    await client.patch(`/objectives/${seeded.id}`, { progress: 100, status: 'done' });
    await client.post(`/people/${fixture.targetId}/objectives`, { year: 2025, title: 'Old one' });
    const list = await client.get(`/people/${fixture.targetId}/objectives?year=2026`);
    expect(list.status).toBe(200);
    expect(list.body).toEqual([
      {
        id: seeded.id,
        personId: fixture.targetId,
        year: 2026,
        title: 'Lead the search rewrite',
        dueOn: '2026-12-15',
        setOn: expect.stringMatching(/^\d{4}-\d{2}-\d{2}$/),
        closedOn: expect.stringMatching(/^\d{4}-\d{2}-\d{2}$/),
        status: 'done',
        progress: 100,
        keyResults: [
          { id: seeded.keyResultId, text: 'Index rebuilt under ten minutes' },
          { id: expect.any(String), text: 'Second result' },
        ],
        oneOnOneIds: [seeded.linkedId],
        updatedAt: expect.any(String),
      },
    ]);
    const reopened = await client.patch(`/objectives/${seeded.id}`, { status: 'on_track' });
    expect(reopened.status).toBe(204);
    const again = await client.get(`/people/${fixture.targetId}/objectives?year=2026`);
    expect(again.body).toMatchObject([{ closedOn: null, dueOn: '2026-12-15' }]);
    const cleared = await client.patch(`/objectives/${seeded.id}`, { dueOn: null });
    expect(cleared.status).toBe(204);
    const old = await client.get(`/people/${fixture.targetId}/objectives?year=2025`);
    expect(old.body).toMatchObject([{ title: 'Old one', status: 'on_track', progress: 0 }]);
  });

  it("puts the person's objectives of every year in their GDPR export", async () => {
    const client = as(app, 'current');
    await client.post(`/people/${fixture.targetId}/objectives`, { year: 2025, title: 'Old one' });
    const exported = await api(app)
      .get(`/api/people/${fixture.targetId}/export`)
      .set('Cookie', fixture.cookies.current);
    expect(exported.status).toBe(200);
    const career = (
      exported.body as { modules: { career: { objectives: { id: string; year: number }[] } } }
    ).modules.career;
    expect(career.objectives.map((row) => row.year).sort()).toEqual([2025, 2026]);
    expect(career.objectives.map((row) => row.id)).toContain(seeded.id);
  });

  it('erases the objectives, key results and links of an erased person', async () => {
    const erased = await api(app)
      .delete(`/api/people/${fixture.targetId}`)
      .set('Cookie', fixture.cookies.current)
      .set('Origin', ORIGIN);
    expect(erased.status).toBe(204);
    // Earlier tests leave rows of other people: look at this person's, and at cascade orphans.
    const own = await db.execute(
      sql`SELECT 1 FROM module_career.objective WHERE person_id = ${fixture.targetId}`,
    );
    expect(own.rows).toEqual([]);
    const orphans = await db.execute(sql`
      SELECT 1 FROM module_career.objective_key_result
        WHERE objective_id NOT IN (SELECT id FROM module_career.objective)
      UNION ALL
      SELECT 1 FROM module_career.objective_one_on_one
        WHERE objective_id NOT IN (SELECT id FROM module_career.objective)`);
    expect(orphans.rows).toEqual([]);
  });

  it('links a 1:1 once, and unlinks it', async () => {
    const client = as(app, 'current');
    const link = `/objectives/${seeded.id}/one-on-ones/${seeded.freeId}`;
    expect((await client.put(link)).status).toBe(204);
    expect((await client.put(link)).status).toBe(204);
    const list = await client.get(`/people/${fixture.targetId}/objectives?year=2026`);
    const [objective] = list.body as { oneOnOneIds: string[] }[];
    expect([...(objective?.oneOnOneIds ?? [])].sort()).toEqual(
      [seeded.linkedId, seeded.freeId].sort(),
    );
    expect((await client.delete(link)).status).toBe(204);
    const missing = await client.delete(link);
    expect(missing.status).toBe(404);
    expect(missing.body).toMatchObject({ code: 'item_not_found' });
  });

  it("refuses to link another person's 1:1 or one that does not exist", async () => {
    const otherPerson = await createManagedPerson(db, fixture.personIds.current ?? '', {
      displayName: 'Second',
      email: 'second@example.test',
    });
    const elsewhere = await createOneOnOne(app, 'current', otherPerson.id);
    const refused = await as(app, 'current').put(
      `/objectives/${seeded.id}/one-on-ones/${elsewhere}`,
    );
    expect(refused.status).toBe(409);
    expect(refused.body).toMatchObject({ code: 'one_on_one_not_linkable' });
    const unknown = await as(app, 'current').put(
      `/objectives/${seeded.id}/one-on-ones/00000000-0000-4000-8000-000000000000`,
    );
    expect(unknown.status).toBe(404);
    expect(unknown.body).toMatchObject({ code: 'one_on_one_not_found' });
    // nPlus2's active 1:1 about current: not current's, so not even said to exist.
    const theirs = await createOneOnOne(app, 'nPlus2', fixture.personIds.current ?? '');
    const hidden = await as(app, 'current').put(`/objectives/${seeded.id}/one-on-ones/${theirs}`);
    expect(hidden.status).toBe(404);
    expect(hidden.body).toMatchObject({ code: 'one_on_one_not_found' });
  });

  it('keeps the day an objective closed while it stays closed', async () => {
    const client = as(app, 'current');
    expect((await client.patch(`/objectives/${seeded.id}`, { status: 'done' })).status).toBe(204);
    await db.execute(
      sql`update module_career.objective set closed_on = '2026-01-15' where id = ${seeded.id}`,
    );
    await client.patch(`/objectives/${seeded.id}`, { status: 'carried_over', progress: 80 });
    const list = await client.get(`/people/${fixture.targetId}/objectives?year=2026`);
    expect(list.body).toMatchObject([{ status: 'carried_over', closedOn: '2026-01-15' }]);
  });

  it('removes a key result and answers 404 for one it no longer has', async () => {
    const client = as(app, 'current');
    const route = `/objectives/${seeded.id}/key-results/${seeded.keyResultId}`;
    const second = await client.post(`/people/${fixture.targetId}/objectives`, {
      year: 2026,
      title: 'Second',
    });
    const secondId = (second.body as { id: string }).id;
    const crossed = await client.patch(
      `/objectives/${secondId}/key-results/${seeded.keyResultId}`,
      { text: 'Through the wrong objective' },
    );
    expect(crossed.status).toBe(404);
    expect((await client.delete(route)).status).toBe(204);
    const missing = await client.patch(route, { text: 'Too late' });
    expect(missing.status).toBe(404);
    expect(missing.body).toMatchObject({ code: 'item_not_found' });
  });

  it('validates bodies, ids and the year', async () => {
    const client = as(app, 'current');
    const people = `/people/${fixture.targetId}/objectives`;
    const objective = `/objectives/${seeded.id}`;
    const bad = [
      await client.get(`${people}?year=soon`),
      await client.get(`${people}?year=1999`),
      await client.get(people),
      await client.post(people, { year: 2026, title: '   ' }),
      await client.post(people, { year: 2026, title: 'x'.repeat(201) }),
      await client.post(people, { year: 2026, title: 'Due', dueOn: '15/12/2026' }),
      await client.post(people, { year: 2026, title: 'Mine', personId: fixture.targetId }),
      await client.patch(objective, { progress: 101 }),
      await client.patch(objective, { progress: 1.5 }),
      await client.patch(objective, { status: 'late' }),
      await client.patch(objective, { title: null }),
      await client.post(`${objective}/key-results`, { text: '' }),
      await client.put(`${objective}/one-on-ones/not-a-uuid`),
      await client.get(`/people/not-a-uuid/objectives?year=2026`),
    ];
    expect(bad.map((response) => response.status)).toEqual(Array(bad.length).fill(400));
  });
});

describe('manager change', () => {
  let app: AppUnderTest;
  beforeAll(async () => {
    app = await startApp(['career']);
  });
  afterAll(() => closeApp(app));
  beforeEach(async () => {
    fixture = await buildRightsFixture(db);
  });

  it('moves objectives, key results and links to the new manager', async () => {
    const seeded = await seed(app, 'current');
    await handOver(app, 'current', 'other@example.test');
    const before = await as(app, 'other').get(`/people/${fixture.targetId}/objectives?year=2026`);
    expect(before.status).toBe(200);
    expect(before.body).toMatchObject([
      {
        id: seeded.id,
        title: 'Lead the search rewrite',
        keyResults: [{ id: seeded.keyResultId }],
        oneOnOneIds: [seeded.linkedId],
      },
    ]);
    const outcome: Record<Route, number> = {
      list: 200,
      create: 201,
      update: 204,
      addKeyResult: 201,
      updateKeyResult: 204,
      removeKeyResult: 204,
      // The previous manager's 1:1: not the new manager's to link.
      link: 404,
      // A link to an archived 1:1 can still be removed.
      unlink: 204,
    };
    for (const route of ROUTES) {
      expect({ route, status: (await call(app, 'other', route, seeded)).status }).toEqual({
        route,
        status: outcome[route],
      });
    }
    for (const route of ROUTES) {
      expect({ route, status: (await call(app, 'current', route, seeded)).status }).toEqual({
        route,
        status: 404,
      });
    }
  });

  it.skipIf(!jobWorker)('refuses to link a 1:1 archived by a manager change', async () => {
    const seeded = await seed(app, 'current');
    await handOver(app, 'current', 'other@example.test');
    await archived(app, 'current', seeded.freeId);
    await handOver(app, 'other', 'current@example.test');
    // current manages the target again; their old 1:1 stays archived.
    const refused = await as(app, 'current').put(
      `/objectives/${seeded.id}/one-on-ones/${seeded.freeId}`,
    );
    expect(refused.status).toBe(409);
    expect(refused.body).toMatchObject({ code: 'one_on_one_not_linkable' });
  });
});

// Restarts the in-process app with the module disabled, then enabled again.
describe.skipIf(blackBox)('module disabled', () => {
  it('answers 404 on its routes and keeps its rows for when it is enabled again', async () => {
    const enabled = await startApp(['career']);
    fixture = await buildRightsFixture(db);
    const seeded = await seed(enabled, 'current');
    const disabled = await startApp([]);
    for (const route of ROUTES) {
      expect((await call(disabled, 'current', route, seeded)).status).toBe(404);
    }
    await closeApp(enabled);
    await closeApp(disabled);
    const again = await startApp(['career']);
    const list = await as(again, 'current').get(`/people/${fixture.targetId}/objectives?year=2026`);
    expect(list.body).toMatchObject([{ id: seeded.id }]);
    await closeApp(again);
  });
});
