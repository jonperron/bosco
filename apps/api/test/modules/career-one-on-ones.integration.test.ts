import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';

import { generateMasterKey } from '@bosco/crypto';
import { auditLog, moduleRole, type Database } from '@bosco/db';
import { careerModule } from '@bosco/module-career';
import type { INestApplication } from '@nestjs/common';
import pg from 'pg';
import { afterAll, beforeAll, beforeEach, describe, expect, it } from 'vitest';

import { api, blackBox, jobWorker, type AppUnderTest } from '../api-target.js';

import { WRITE_LIMIT } from '@/auth/write-limit.js';
import { createApp } from '@/app.factory.js';
import { startEnabledModules } from '@/modules/modules.module.js';

import { createMigratedDatabase } from '../auth/throwaway-database.js';
import { buildRightsFixture, type Actor, type RightsFixture } from '../rights/rights-fixture.js';

// Career module, slice 1: 1:1s with encrypted notes, summary, agenda and action items, under the
// core's rights; a manager change archives them, and ONE_ON_ONE_SHARING decides whether the next
// manager reads them. Every name below is fictitious (example.test).

const ORIGIN = 'http://localhost:3000';
const BASE = '/api/modules/career';
const NOTES = 'Private: talked about a health matter';

type Route =
  | 'list'
  | 'create'
  | 'read'
  | 'update'
  | 'addAgenda'
  | 'reorder'
  | 'removeAgenda'
  | 'addAction'
  | 'setAction';
const ROUTES: Route[] = [
  'list',
  'create',
  'read',
  'update',
  'addAgenda',
  'reorder',
  'removeAgenda',
  'addAction',
  'setAction',
];

interface Seeded {
  readonly id: string;
  readonly agendaIds: readonly string[];
  readonly actionId: string;
}

let url: string;
let db: Database;
let drop: () => Promise<void>;
let keyDir: string;
let fixture: RightsFixture;
const apps: INestApplication[] = [];

async function startApp(enabled: readonly string[], sharing: boolean): Promise<AppUnderTest> {
  if (blackBox) return undefined;
  process.env['ONE_ON_ONE_SHARING'] = String(sharing);
  try {
    const app = await createApp({ registeredModules: [careerModule], enabledModules: enabled });
    apps.push(app);
    await startEnabledModules(app);
    return app;
  } finally {
    delete process.env['ONE_ON_ONE_SHARING'];
  }
}

/** Closes an app once its tests are done: an idle app still holds its pools and pg-boss's. */
async function closeApp(app: INestApplication | undefined): Promise<void> {
  // Unknown or already closed (a beforeAll that failed leaves it unset): nothing to close.
  if (app === undefined || !apps.includes(app)) return;
  apps.splice(apps.indexOf(app), 1);
  await app.close();
}

function idOf(actor: Actor): string {
  const id = fixture.personIds[actor];
  if (id === null) throw new Error(`${actor} has no person`);
  return id;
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
    put: (route: string, body: object) =>
      server.put(`${BASE}${route}`).set('Cookie', cookie).set('Origin', ORIGIN).send(body),
    delete: (route: string) =>
      server.delete(`${BASE}${route}`).set('Cookie', cookie).set('Origin', ORIGIN),
  };
}

function call(app: AppUnderTest, actor: Actor | 'anonymous', route: Route, seeded: Seeded) {
  const client = as(app, actor);
  const one = `/one-on-ones/${seeded.id}`;
  switch (route) {
    case 'list':
      return client.get(`/people/${fixture.targetId}/one-on-ones`);
    case 'create':
      return client.post(`/people/${fixture.targetId}/one-on-ones`, {
        scheduledAt: '2026-12-01T09:00:00.000Z',
      });
    case 'read':
      return client.get(one);
    case 'update':
      return client.patch(one, { privateNotes: 'changed' });
    case 'addAgenda':
      return client.post(`${one}/agenda`, { text: 'Next topic' });
    case 'reorder':
      return client.put(`${one}/agenda/order`, { itemIds: [...seeded.agendaIds].reverse() });
    case 'removeAgenda':
      return client.delete(`${one}/agenda/${seeded.agendaIds[0]}`);
    case 'addAction':
      return client.post(`${one}/action-items`, { text: 'Send the link' });
    case 'setAction':
      return client.patch(`${one}/action-items/${seeded.actionId}`, { done: true });
  }
}

/** A 1:1 by `author` about the target, with notes, a summary, two agenda items and an action. */
async function seed(app: AppUnderTest, author: Actor): Promise<Seeded> {
  const client = as(app, author);
  const key = await api(app)
    .post('/api/manager-key')
    .set('Cookie', fixture.cookies[author])
    .set('Origin', ORIGIN);
  expect(key.status).toBe(204);
  const created = await client.post(`/people/${fixture.targetId}/one-on-ones`, {
    scheduledAt: '2026-11-30T09:00:00.000Z',
  });
  expect(created.status).toBe(201);
  const id = (created.body as { id: string }).id;
  const updated = await client.patch(`/one-on-ones/${id}`, {
    privateNotes: NOTES,
    sharedSummary: 'Summary to send',
  });
  expect(updated.status).toBe(204);
  const agendaIds: string[] = [];
  for (const text of ['Growth', 'Feedback']) {
    const added = await client.post(`/one-on-ones/${id}/agenda`, { text });
    expect(added.status).toBe(201);
    agendaIds.push((added.body as { id: string }).id);
  }
  const action = await client.post(`/one-on-ones/${id}/action-items`, { text: 'Book a course' });
  expect(action.status).toBe(201);
  return { id, agendaIds, actionId: (action.body as { id: string }).id };
}

async function handOver(app: AppUnderTest, from: Actor, toEmail: string, seeded: Seeded) {
  const response = await api(app)
    .post(`/api/people/${fixture.targetId}/handover`)
    .set('Cookie', fixture.cookies[from])
    .set('Origin', ORIGIN)
    .send({ toManagerEmail: toEmail });
  expect(response.status).toBe(204);
  // The archive runs from the core event, once the handover has committed.
  const deadline = Date.now() + 20_000;
  for (;;) {
    const read = await as(app, from).get(`/one-on-ones/${seeded.id}`);
    if ((read.body as { archivedAt: string | null }).archivedAt !== null) return;
    if (Date.now() > deadline) throw new Error('the 1:1 was never archived');
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
}

async function asModuleRole<T>(run: (client: pg.Client) => Promise<T>): Promise<T> {
  const client = new pg.Client({ connectionString: moduleRole(url, 'career').connectionString });
  await client.connect();
  try {
    return await run(client);
  } finally {
    await client.end();
  }
}

beforeAll(async () => {
  ({ url, db, drop } = await createMigratedDatabase());
  process.env['DATABASE_URL'] = url;
  keyDir = mkdtempSync(path.join(tmpdir(), 'bosco-career-key-'));
  const keyFile = path.join(keyDir, 'master-key');
  writeFileSync(keyFile, Buffer.from(await generateMasterKey()).toString('base64'));
  process.env['BOSCO_MASTER_KEY_FILE'] = keyFile;
});

afterAll(async () => {
  for (const app of [...apps]) await closeApp(app);
  await drop?.();
  delete process.env['BOSCO_MASTER_KEY_FILE'];
  if (keyDir) rmSync(keyDir, { recursive: true, force: true });
});

// Built with ONE_ON_ONE_SHARING on; the URL-mode server keeps the default (off).
describe.skipIf(blackBox)('active 1:1 of the current manager', () => {
  let app: AppUnderTest;
  let seeded: Seeded;
  beforeAll(async () => {
    app = await startApp(['career'], true);
  });
  afterAll(() => closeApp(app));
  beforeEach(async () => {
    fixture = await buildRightsFixture(db);
    seeded = await seed(app, 'current');
  });

  const ALLOWED: Record<Route, number> = {
    list: 200,
    create: 201,
    read: 200,
    update: 204,
    addAgenda: 201,
    reorder: 204,
    removeAgenda: 204,
    addAction: 201,
    setAction: 204,
  };
  const ROWS = [
    ...ROUTES.map((route) => ({ actor: 'current' as const, route, status: ALLOWED[route] })),
    // previous managed the target before current, and sharing is on: still not theirs.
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

  it('reads back what was written, decrypted, in agenda order', async () => {
    await as(app, 'current').put(`/one-on-ones/${seeded.id}/agenda/order`, {
      itemIds: [...seeded.agendaIds].reverse(),
    });
    await as(app, 'current').patch(`/one-on-ones/${seeded.id}/action-items/${seeded.actionId}`, {
      done: true,
    });
    const read = await as(app, 'current').get(`/one-on-ones/${seeded.id}`);
    expect(read.body).toMatchObject({
      id: seeded.id,
      personId: fixture.targetId,
      scheduledAt: '2026-11-30T09:00:00.000Z',
      archivedAt: null,
      readOnly: false,
      actionItemCount: 1,
      privateNotes: NOTES,
      sharedSummary: 'Summary to send',
      agenda: [
        { text: 'Feedback', source: 'manual' },
        { text: 'Growth', source: 'manual' },
      ],
      actionItems: [{ id: seeded.actionId, text: 'Book a course', doneAt: expect.any(String) }],
    });
    const list = await as(app, 'current').get(`/people/${fixture.targetId}/one-on-ones`);
    expect(list.body).toEqual([
      {
        id: seeded.id,
        personId: fixture.targetId,
        scheduledAt: '2026-11-30T09:00:00.000Z',
        archivedAt: null,
        readOnly: false,
        actionItemCount: 1,
      },
    ]);
  });

  it('removes an agenda item, and refuses a reorder that misses one', async () => {
    const client = as(app, 'current');
    const [first, second] = seeded.agendaIds;
    expect((await client.delete(`/one-on-ones/${seeded.id}/agenda/${first}`)).status).toBe(204);
    const stale = await client.put(`/one-on-ones/${seeded.id}/agenda/order`, {
      itemIds: seeded.agendaIds,
    });
    expect(stale.status).toBe(409);
    expect(stale.body).toMatchObject({ code: 'agenda_changed' });
    const read = await client.get(`/one-on-ones/${seeded.id}`);
    expect((read.body as { agenda: { id: string }[] }).agenda.map((item) => item.id)).toEqual([
      second,
    ]);
    const missing = await client.delete(`/one-on-ones/${seeded.id}/agenda/${first}`);
    expect(missing.status).toBe(404);
    expect(missing.body).toMatchObject({ code: 'item_not_found' });
  });

  it('validates bodies and ids', async () => {
    const client = as(app, 'current');
    const one = `/one-on-ones/${seeded.id}`;
    const bad = [
      await client.post(`/people/${fixture.targetId}/one-on-ones`, { scheduledAt: 'soon' }),
      await client.patch(one, { privateNotes: 'x'.repeat(20_001) }),
      await client.patch(one, { privateNotes: null }),
      await client.patch(one, { managerId: idOf('other') }),
      await client.post(`${one}/agenda`, { text: '   ' }),
      await client.put(`${one}/agenda/order`, { itemIds: ['not-a-uuid'] }),
      await client.patch(`${one}/action-items/${seeded.actionId}`, { done: 'yes' }),
      await client.get('/one-on-ones/not-a-uuid'),
    ];
    expect(bad.map((response) => response.status)).toEqual(Array(bad.length).fill(400));
  });

  it('answers a stable code when the manager has no encryption key yet', async () => {
    await api(app)
      .post(`/api/people/${fixture.targetId}/handover`)
      .set('Cookie', fixture.cookies.current)
      .set('Origin', ORIGIN)
      .send({ toManagerEmail: 'other@example.test' });
    const created = await as(app, 'other').post(`/people/${fixture.targetId}/one-on-ones`, {
      scheduledAt: '2026-12-01T09:00:00.000Z',
    });
    expect(created.status).toBe(201);
    const id = (created.body as { id: string }).id;
    const refused = await as(app, 'other').patch(`/one-on-ones/${id}`, { privateNotes: 'x' });
    expect(refused.status).toBe(409);
    expect(refused.body).toMatchObject({ code: 'no_manager_key' });
  });

  it('counts module writes against the per-account write limit', async () => {
    const client = as(app, 'current');
    let last = 0;
    // seed() already spent some of the window; one more than the limit is enough.
    for (let sent = 0; sent <= WRITE_LIMIT && last !== 429; sent += 1) {
      last = (await client.patch(`/one-on-ones/${seeded.id}`, { scheduledAt: undefined })).status;
    }
    expect(last).toBe(429);
  });
});

describe('stored data', () => {
  let app: AppUnderTest;
  beforeAll(async () => {
    app = await startApp(['career'], false);
  });
  afterAll(() => closeApp(app));
  beforeEach(async () => {
    fixture = await buildRightsFixture(db);
  });

  it('stores no plaintext; a ciphertext moved to another field or row does not open', async () => {
    const seeded = await seed(app, 'current');
    const second = await as(app, 'current').post(`/people/${fixture.targetId}/one-on-ones`, {
      scheduledAt: '2026-12-07T09:00:00.000Z',
    });
    const secondId = (second.body as { id: string }).id;
    await as(app, 'current').patch(`/one-on-ones/${secondId}`, { privateNotes: 'Second' });

    const stored = await asModuleRole((client) =>
      client.query<{ private_notes: Buffer; shared_summary: Buffer }>(
        'select private_notes, shared_summary from one_on_one where id = $1',
        [seeded.id],
      ),
    );
    const row = stored.rows[0];
    expect(row?.private_notes.includes(Buffer.from('health'))).toBe(false);
    const items = await asModuleRole((client) =>
      client.query<{ text: Buffer }>('select text from one_on_one_agenda_item'),
    );
    expect(items.rows.some((item) => item.text.includes(Buffer.from('Growth')))).toBe(false);
    expect(row?.shared_summary.includes(Buffer.from('Summary'))).toBe(false);
    const actions = await asModuleRole((client) =>
      client.query<{ text: Buffer }>('select text from one_on_one_action_item'),
    );
    expect(actions.rows.some((item) => item.text.includes(Buffer.from('course')))).toBe(false);

    // Same author, same key: only the purpose (field and row) tells the ciphertexts apart.
    await asModuleRole((client) =>
      client.query(
        `update one_on_one set shared_summary = (select private_notes from one_on_one
          where id = $1) where id = $1`,
        [secondId],
      ),
    );
    const movedField = await as(app, 'current').get(`/one-on-ones/${secondId}`);
    expect(movedField.status).toBe(409);
    expect(movedField.body).toMatchObject({ code: 'one_on_one_unreadable' });
    expect(JSON.stringify(movedField.body)).not.toContain('Second');

    await asModuleRole((client) =>
      client.query(
        `update one_on_one set private_notes = $1, shared_summary = null where id = $2`,
        [row?.private_notes, secondId],
      ),
    );
    const movedRow = await as(app, 'current').get(`/one-on-ones/${secondId}`);
    expect(movedRow.status).toBe(409);
    expect(movedRow.body).toMatchObject({ code: 'one_on_one_unreadable' });
    expect(JSON.stringify(movedRow.body)).not.toContain('health');
    // The original still opens.
    expect((await as(app, 'current').get(`/one-on-ones/${seeded.id}`)).status).toBe(200);

    // Same row, same author, another person: the core bound the person into the ciphertext.
    await asModuleRole((client) =>
      client.query('update one_on_one set person_id = $1 where id = $2', [
        idOf('other'),
        seeded.id,
      ]),
    );
    const movedPerson = await as(app, 'current').get(`/one-on-ones/${seeded.id}`);
    expect(movedPerson.status).toBe(409);
    expect(movedPerson.body).toMatchObject({ code: 'one_on_one_unreadable' });
  });

  it.skipIf(!jobWorker)(
    'keeps a first-tenure 1:1 read-only after a return, even if the event never ran',
    async () => {
      const seeded = await seed(app, 'current');
      await handOver(app, 'current', 'other@example.test', seeded);
      const back = await api(app)
        .post(`/api/people/${fixture.targetId}/handover`)
        .set('Cookie', fixture.cookies.other)
        .set('Origin', ORIGIN)
        .send({ toManagerEmail: 'current@example.test' });
      expect(back.status).toBe(204);
      // As if the archive event had been lost: only the core's attachment tells it apart.
      await asModuleRole((client) =>
        client.query('update one_on_one set archived_at = null where id = $1', [seeded.id]),
      );
      const client = as(app, 'current');
      const changed = await client.patch(`/one-on-ones/${seeded.id}`, { privateNotes: 'changed' });
      expect(changed.status).toBe(409);
      expect(changed.body).toMatchObject({ code: 'one_on_one_read_only' });
      const read = await client.get(`/one-on-ones/${seeded.id}`);
      expect(read.body).toMatchObject({ readOnly: true, privateNotes: NOTES });
      const list = await client.get(`/people/${fixture.targetId}/one-on-ones`);
      expect(list.body).toEqual([expect.objectContaining({ id: seeded.id, readOnly: true })]);
    },
  );

  it('audits every decryption under the career module', async () => {
    const seeded = await seed(app, 'current');
    await db.delete(auditLog);
    await as(app, 'current').get(`/one-on-ones/${seeded.id}`);
    const rows = await db.select().from(auditLog);
    // Notes, summary, two agenda items and one action item.
    expect(rows).toHaveLength(5);
    expect(new Set(rows.map((entry) => entry.module))).toEqual(new Set(['career']));
    // Who read, about whom, and whose note (the author, in the purpose).
    expect(new Set(rows.map((entry) => entry.subjectPersonId))).toEqual(
      new Set([fixture.targetId]),
    );
    expect(rows.map((entry) => entry.purpose)).toContain(
      `one-on-one:author:${idOf('current')}:one_on_one.private_notes:${seeded.id}`,
    );
  });

  it('is refused core reads by Postgres as the career role', async () => {
    await expect(
      asModuleRole((client) => client.query('select * from core.person')),
    ).rejects.toMatchObject({ code: '42501' });
  });
});

describe.skipIf(!jobWorker).each([
  { sharing: true, successor: 'read' },
  { sharing: false, successor: 'none' },
])('archived after a manager change, sharing $sharing', ({ sharing, successor }) => {
  // The URL-mode server keeps ONE_ON_ONE_SHARING at its default (off).
  const runs = blackBox && sharing ? it.skip : it;
  let app: AppUnderTest;
  let seeded: Seeded;
  // current writes the 1:1 then hands the target over to other: current is now the previous
  // manager and author, other the current manager.
  beforeAll(async () => {
    app = await startApp(['career'], sharing);
    fixture = await buildRightsFixture(db);
    seeded = await seed(app, 'current');
    await handOver(app, 'current', 'other@example.test', seeded);
  });
  afterAll(() => closeApp(app));

  const outcome = (actor: Actor, route: Route): number | 'listed' | 'not listed' => {
    if (actor === 'current') {
      // The author: reads, lists their own, changes nothing; no longer manages the target.
      if (route === 'list') return 'listed';
      if (route === 'read') return 200;
      return route === 'create' ? 404 : 409;
    }
    if (actor === 'other') {
      if (route === 'create') return 201;
      if (route === 'list') return successor === 'read' ? 'listed' : 'not listed';
      if (successor === 'none') return 404;
      return route === 'read' ? 200 : 409;
    }
    return 404;
  };
  const ROWS = (['current', 'other', 'nPlus2', 'previous'] as const).flatMap((actor) =>
    ROUTES.map((route) => ({ actor, route, expected: outcome(actor, route) })),
  );

  runs('exports the 1:1 decrypted to the current manager only under sharing', async () => {
    const exported = await api(app)
      .get(`/api/people/${fixture.targetId}/export`)
      .set('Cookie', fixture.cookies.other);
    expect(exported.status).toBe(200);
    const { oneOnOnes } = (exported.body as { modules: { career: { oneOnOnes: object[] } } })
      .modules.career;
    expect(oneOnOnes).toEqual(
      successor === 'read'
        ? [
            expect.objectContaining({
              id: seeded.id,
              privateNotes: NOTES,
              agenda: expect.any(Array),
            }),
          ]
        : [],
    );
  });

  runs.each(ROWS)('$actor × $route → $expected', async ({ actor, route, expected }) => {
    const response = await call(app, actor, route, seeded);
    if (expected === 'listed' || expected === 'not listed') {
      expect(response.status).toBe(200);
      const rows = response.body as { id: string; readOnly: boolean }[];
      const found = rows.find((row) => row.id === seeded.id);
      expect(found !== undefined).toBe(expected === 'listed');
      if (found !== undefined) expect(found.readOnly).toBe(true);
      return;
    }
    expect(response.status).toBe(expected);
    if (expected === 409) expect(response.body).toMatchObject({ code: 'one_on_one_read_only' });
    if (expected === 200) {
      // Decrypted with the author's key, whoever reads it.
      expect(response.body).toMatchObject({
        privateNotes: NOTES,
        readOnly: true,
        archivedAt: expect.any(String),
      });
    }
  });
});

// Restarts the in-process app with the module disabled, then enabled again.
describe.skipIf(blackBox)('module disabled', () => {
  it('answers 404 on its routes and keeps its rows for when it is enabled again', async () => {
    const enabled = await startApp(['career'], false);
    fixture = await buildRightsFixture(db);
    const seeded = await seed(enabled, 'current');
    const disabled = await startApp([], false);
    for (const route of ROUTES) {
      expect((await call(disabled, 'current', route, seeded)).status).toBe(404);
    }
    await closeApp(enabled);
    await closeApp(disabled);
    const again = await startApp(['career'], false);
    const read = await as(again, 'current').get(`/one-on-ones/${seeded.id}`);
    expect(read.status).toBe(200);
    expect(read.body).toMatchObject({ privateNotes: NOTES });
    await closeApp(again);
  });
});
