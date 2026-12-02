import { randomUUID } from 'node:crypto';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';

import { generateMasterKey } from '@bosco/crypto';
import { createOwnedTeam, type Database } from '@bosco/db';
import { careerModule } from '@bosco/module-career';
import pg from 'pg';
import request from 'supertest';
import { afterAll, beforeAll, beforeEach, describe, expect, it } from 'vitest';

import { api, inProcess, type AppUnderTest } from '../api-target.js';

import { createApp } from '@/app.factory.js';
import { startEnabledModules } from '@/modules/modules.module.js';

import { createMigratedDatabase } from '../auth/throwaway-database.js';
import { buildRightsFixture, type Actor, type RightsFixture } from '../rights/rights-fixture.js';

// Career module, slice 5: the plan builder. The gap analysis is computed server-side from the
// assessments and the path's expectations; saving writes draft skills and training items and one
// encrypted agenda item to the person's current or next 1:1, all in one transaction. Every name
// below is fictitious.

const ORIGIN = 'http://localhost:3000';
const BASE = '/api/modules/career';
const AGENDA = 'Agree the growth plan';
const TARGET_DATE = '2027-06-30';

const ROUTES = ['gap', 'save'] as const;
type Route = (typeof ROUTES)[number];

/** A path with two levels and three competencies: A and B assessed, C not. */
interface Path {
  readonly pathId: string;
  readonly levelIds: readonly [string, string];
  readonly a: string;
  readonly b: string;
  readonly c: string;
}

interface Saved {
  readonly oneOnOneId: string;
  readonly agendaItemId: string;
}

let url: string;
let db: Database;
let drop: () => Promise<void>;
let keyDir: string;
let fixture: RightsFixture;
let app: AppUnderTest;
let career: Path;

function as(actor: Actor | 'anonymous') {
  const server = api(app);
  const cookie = actor === 'anonymous' ? [] : [fixture.cookies[actor]];
  return {
    get: (route: string) => server.get(`${BASE}${route}`).set('Cookie', cookie),
    post: (route: string, body: object = {}) =>
      server.post(`${BASE}${route}`).set('Cookie', cookie).set('Origin', ORIGIN).send(body),
    put: (route: string, body: object) =>
      server.put(`${BASE}${route}`).set('Cookie', cookie).set('Origin', ORIGIN).send(body),
  };
}

const person = () => `/people/${fixture.targetId}`;

const gapQuery = (fields: Record<string, string> = {}) =>
  new URLSearchParams({
    pathId: career.pathId,
    currentLevelId: career.levelIds[0],
    targetLevelId: career.levelIds[1],
    ...fields,
  }).toString();

const plan = (fields: object = {}) => ({
  pathId: career.pathId,
  currentLevelId: career.levelIds[0],
  targetLevelId: career.levelIds[1],
  targetDate: TARGET_DATE,
  competencyIds: [career.a],
  trainingItems: [{ year: 2026, title: 'Architecture course', type: 'course', status: 'planned' }],
  agendaText: AGENDA,
  ...fields,
});

function call(actor: Actor | 'anonymous', route: Route) {
  const client = as(actor);
  switch (route) {
    case 'gap':
      return client.get(`${person()}/plan-builder/gap?${gapQuery()}`);
    case 'save':
      return client.post(`${person()}/plan-builder`, plan());
  }
}

async function createKey(actor: Actor): Promise<void> {
  const key = await api(app)
    .post('/api/manager-key')
    .set('Cookie', fixture.cookies[actor])
    .set('Origin', ORIGIN);
  expect(key.status).toBe(204);
}

function created(response: request.Response): string {
  expect(response.status).toBe(201);
  return (response.body as { id: string }).id;
}

/** The path, its expectations at the target level, and the target's assessments of A and B. */
async function createPath(): Promise<Path> {
  const client = as('current');
  const pathId = created(await client.post('/career-paths', { name: 'Engineering' }));
  const junior = created(await client.post(`/career-paths/${pathId}/levels`, { name: 'Jr' }));
  const senior = created(await client.post(`/career-paths/${pathId}/levels`, { name: 'Sr' }));
  const ids: string[] = [];
  for (const name of ['System design', 'Testing', 'Mentoring']) {
    ids.push(created(await client.post(`/career-paths/${pathId}/competencies`, { name })));
  }
  const [a = '', b = '', c = ''] = ids;
  for (const [competencyId, expectedLevel] of [
    [a, 4],
    [b, 3],
    [c, 4],
  ] as const) {
    const cell = await client.put(`/career-paths/${pathId}/cells/${senior}/${competencyId}`, {
      expectedLevel,
      description: '',
    });
    expect(cell.status).toBe(200);
  }
  for (const [competencyId, selfLevel, managerLevel] of [
    [a, 2, 3],
    [b, 3, 3],
  ] as const) {
    const assessed = await client.put(`${person()}/assessments/${competencyId}`, {
      selfLevel,
      managerLevel,
      assessedOn: '2026-11-30',
    });
    expect(assessed.status).toBe(200);
  }
  return { pathId, levelIds: [junior, senior], a, b, c };
}

async function agendaOf(oneOnOneId: string) {
  const read = await as('current').get(`/one-on-ones/${oneOnOneId}`);
  expect(read.status).toBe(200);
  return (read.body as { agenda: { id: string; text: string; source: string }[] }).agenda;
}

async function placementOf() {
  return (await as('current').get(`${person()}/placement`)).body as unknown;
}

const PLACEMENT_NOT_FOUND = expect.objectContaining({ code: 'placement_not_found' });

async function nothingWritten(): Promise<void> {
  const client = as('current');
  expect(await placementOf()).toEqual(PLACEMENT_NOT_FOUND);
  expect((await client.get(`${person()}/skills`)).body).toEqual([]);
  expect((await client.get(`${person()}/training-items`)).body).toEqual([]);
  expect((await client.get(`${person()}/one-on-ones`)).body).toEqual([]);
}

beforeAll(async () => {
  ({ url, db, drop } = await createMigratedDatabase());
  process.env['DATABASE_URL'] = url;
  keyDir = mkdtempSync(path.join(tmpdir(), 'bosco-plan-builder-key-'));
  const keyFile = path.join(keyDir, 'master-key');
  writeFileSync(keyFile, Buffer.from(await generateMasterKey()).toString('base64'));
  process.env['BOSCO_MASTER_KEY_FILE'] = keyFile;
  app = await inProcess(async () => {
    const built = await createApp({
      registeredModules: [careerModule],
      enabledModules: ['career'],
    });
    await startEnabledModules(built);
    return built;
  });
});

afterAll(async () => {
  await app?.close();
  await drop?.();
  delete process.env['BOSCO_MASTER_KEY_FILE'];
  if (keyDir) rmSync(keyDir, { recursive: true, force: true });
});

describe('plan builder rights', () => {
  beforeEach(async () => {
    fixture = await buildRightsFixture(db);
    career = await createPath();
    for (const actor of ['current', 'previous', 'other'] as const) await createKey(actor);
  });

  const ALLOWED: Record<Route, number> = { gap: 200, save: 201 };
  const ROWS = [
    ...ROUTES.map((route) => ({ actor: 'current' as const, route, status: ALLOWED[route] })),
    // previous managed the target before current; other and nPlus2 never did directly.
    ...(['previous', 'other', 'nPlus2'] as const).flatMap((actor) =>
      ROUTES.map((route) => ({ actor, route, status: 404 })),
    ),
    ...ROUTES.map((route) => ({ actor: 'unlinked' as const, route, status: 403 })),
    ...ROUTES.map((route) => ({ actor: 'anonymous' as const, route, status: 401 })),
  ];

  it.each(ROWS)('$actor × $route → $status', async ({ actor, route, status }) => {
    const response = await call(actor, route);
    expect(response.status).toBe(status);
  });
});

describe('plan builder', () => {
  beforeEach(async () => {
    fixture = await buildRightsFixture(db);
    career = await createPath();
  });

  it('computes the gap from the assessments and the expectations at the target', async () => {
    const response = await call('current', 'gap');
    expect(response.status).toBe(200);
    expect(response.body).toEqual({
      pathId: career.pathId,
      currentLevelId: career.levelIds[0],
      targetLevelId: career.levelIds[1],
      rows: [
        {
          competencyId: career.a,
          name: 'System design',
          selfLevel: 2,
          managerLevel: 3,
          assessedOn: '2026-11-30',
          expectedLevel: 4,
          gap: 2,
          talkItThrough: true,
        },
        {
          competencyId: career.b,
          name: 'Testing',
          selfLevel: 3,
          managerLevel: 3,
          assessedOn: '2026-11-30',
          expectedLevel: 3,
          gap: 0,
          talkItThrough: false,
        },
        // Not assessed: no gap, so it cannot be picked until it is.
        {
          competencyId: career.c,
          name: 'Mentoring',
          selfLevel: null,
          managerLevel: null,
          assessedOn: null,
          expectedLevel: 4,
          gap: null,
          talkItThrough: false,
        },
      ],
    });
  });

  it('refuses levels of another path', async () => {
    const other = created(await as('current').post('/career-paths', { name: 'Design' }));
    const response = await as('current').get(
      `${person()}/plan-builder/gap?${gapQuery({ pathId: other })}`,
    );
    expect(response.status).toBe(404);
    expect(response.body).toMatchObject({ code: 'level_not_found' });
  });

  it('saves draft skills and items, and adds one agenda item to a new 1:1', async () => {
    await createKey('current');
    const client = as('current');
    const response = await call('current', 'save');
    expect(response.status).toBe(201);
    const saved = response.body as Saved & { skills: unknown };
    expect(saved.skills).toEqual([
      { competencyId: career.a, nowLevel: 2, targetLevel: 4, draft: true },
    ]);
    expect((await client.get(`${person()}/skills`)).body).toEqual(saved.skills);
    expect((await client.get(`${person()}/training-items`)).body).toEqual([
      expect.objectContaining({ title: 'Architecture course', draft: true, status: 'planned' }),
    ]);
    expect(await agendaOf(saved.oneOnOneId)).toEqual([
      { id: saved.agendaItemId, text: AGENDA, source: 'plan_builder' },
    ]);
    expect(await placementOf()).toEqual({
      pathId: career.pathId,
      currentLevelId: career.levelIds[0],
      targetLevelId: career.levelIds[1],
      targetDate: TARGET_DATE,
    });

    // A second save the same day goes to the same 1:1 (today's counts as the next one).
    const again = await client.post(`${person()}/plan-builder`, plan({ trainingItems: [] }));
    expect(again.status).toBe(201);
    expect((again.body as Saved).oneOnOneId).toBe(saved.oneOnOneId);
    expect(await agendaOf(saved.oneOnOneId)).toHaveLength(2);
    expect((await client.get(`${person()}/one-on-ones`)).body).toHaveLength(1);
  });

  it("replaces the person's placement with the one submitted", async () => {
    await createKey('current');
    const client = as('current');
    const placed = await client.put(`${person()}/placement`, {
      pathId: career.pathId,
      currentLevelId: career.levelIds[1],
      targetLevelId: null,
      targetDate: '2030-01-01',
    });
    expect(placed.status).toBe(200);
    const response = await client.post(`${person()}/plan-builder`, plan({ targetDate: null }));
    expect(response.status).toBe(201);
    expect(await placementOf()).toEqual({
      pathId: career.pathId,
      currentLevelId: career.levelIds[0],
      targetLevelId: career.levelIds[1],
      targetDate: null,
    });
  });

  it.each([
    ['without a target date', { targetDate: undefined }],
    ['with a target date that is not a day', { targetDate: '2027-06-30T00:00:00Z' }],
  ])('refuses a plan %s and writes nothing', async (_name, fields) => {
    await createKey('current');
    const response = await as('current').post(`${person()}/plan-builder`, plan(fields));
    expect(response.status).toBe(400);
    await nothingWritten();
  });

  it('adds the agenda item to the next scheduled 1:1', async () => {
    await createKey('current');
    const client = as('current');
    const ids: string[] = [];
    for (const scheduledAt of ['2099-03-01T09:00:00.000Z', '2099-01-01T09:00:00.000Z']) {
      ids.push(created(await client.post(`${person()}/one-on-ones`, { scheduledAt })));
    }
    const response = await client.post(`${person()}/plan-builder`, plan());
    expect(response.status).toBe(201);
    expect((response.body as Saved).oneOnOneId).toBe(ids[1]);
    expect(await agendaOf(ids[0] ?? '')).toEqual([]);
    expect(await agendaOf(ids[1] ?? '')).toEqual([
      { id: (response.body as Saved).agendaItemId, text: AGENDA, source: 'plan_builder' },
    ]);
  });

  it('accepts a competency id in uppercase and counts a differently cased repeat as a duplicate', async () => {
    await createKey('current');
    const client = as('current');
    const upper = career.a.toUpperCase();
    const saved = await client.post(`${person()}/plan-builder`, plan({ competencyIds: [upper] }));
    expect(saved.status).toBe(201);
    expect((await as('current').get(`${person()}/skills`)).body).toHaveLength(1);
    const repeated = await client.post(
      `${person()}/plan-builder`,
      plan({ competencyIds: [career.a, upper] }),
    );
    expect(repeated.status).toBe(400);
  });

  it('reports an unpickable competency before a missing key', async () => {
    const response = await as('current').post(
      `${person()}/plan-builder`,
      plan({ competencyIds: [career.b] }),
    );
    expect(response.status).toBe(409);
    expect(response.body).toMatchObject({ code: 'skill_not_pickable' });
  });

  it.each([
    ['a row with no gap', () => [career.b]],
    ['a row with no assessment', () => [career.c]],
    ['a competency of no path', () => [randomUUID()]],
  ])('refuses %s and writes nothing', async (_name, picks) => {
    await createKey('current');
    const response = await as('current').post(
      `${person()}/plan-builder`,
      plan({ competencyIds: picks() }),
    );
    expect(response.status).toBe(409);
    expect(response.body).toMatchObject({ code: 'skill_not_pickable' });
    await nothingWritten();
  });

  it("refuses an item charged to another manager's team and writes nothing", async () => {
    await createKey('current');
    const otherId = fixture.personIds.other ?? '';
    const team = await createOwnedTeam(db, otherId, 'Elsewhere');
    const charged = { year: 2026, title: 'Conference', type: 'conference', status: 'planned' };
    const response = await as('current').post(
      `${person()}/plan-builder`,
      plan({ trainingItems: [{ ...charged, costCents: 50_000, budgetTeamId: team.id }] }),
    );
    expect(response.status).toBe(404);
    expect(response.body).toMatchObject({ code: 'team_not_found' });
    await nothingWritten();
  });

  it('saves a confirmed skill picked again as a draft with the new levels', async () => {
    await createKey('current');
    const client = as('current');
    const skill = `${person()}/skills/${career.a}`;
    const confirmed = await client.put(skill, { nowLevel: 1, targetLevel: 2, draft: false });
    expect(confirmed.status).toBe(200);
    expect((await call('current', 'save')).status).toBe(201);
    expect((await client.get(`${person()}/skills`)).body).toEqual([
      { competencyId: career.a, nowLevel: 2, targetLevel: 4, draft: true },
    ]);
  });

  it('picks from the assessments as they are when the skills are written', async () => {
    await createKey('current');
    const locker = new pg.Client({ connectionString: url });
    await locker.connect();
    try {
      // Holds the save in its 1:1 lookup, which comes before its transaction.
      await locker.query('BEGIN');
      await locker.query('LOCK TABLE module_career.one_on_one IN ACCESS EXCLUSIVE MODE');
      // A supertest request is sent when it is awaited, so start it now.
      const saving = Promise.resolve(call('current', 'save'));
      let blocked = 0;
      for (let waited = 0; waited < 100 && blocked === 0; waited += 1) {
        await new Promise((resolve) => setTimeout(resolve, 50));
        const waiting = await locker.query(
          "SELECT 1 FROM pg_stat_activity WHERE wait_event_type = 'Lock' " +
            'AND datname = current_database()',
        );
        blocked = waiting.rowCount ?? 0;
      }
      expect(blocked).toBeGreaterThan(0);
      await locker.query(
        'UPDATE module_career.assessment SET self_level = 4, manager_level = 4 ' +
          'WHERE competency_id = $1',
        [career.a],
      );
      await locker.query('COMMIT');
      const response = await saving;
      expect(response.status).toBe(409);
      expect(response.body).toMatchObject({ code: 'skill_not_pickable' });
      await nothingWritten();
    } finally {
      await locker.end();
    }
  });

  it('saves two plans picking the same skills in opposite orders', async () => {
    await createKey('current');
    const client = as('current');
    const assessed = await client.put(`${person()}/assessments/${career.c}`, {
      selfLevel: 1,
      managerLevel: 1,
      assessedOn: '2026-11-30',
    });
    expect(assessed.status).toBe(200);
    for (let round = 0; round < 5; round += 1) {
      const responses = await Promise.all([
        client.post(`${person()}/plan-builder`, plan({ competencyIds: [career.a, career.c] })),
        client.post(`${person()}/plan-builder`, plan({ competencyIds: [career.c, career.a] })),
      ]);
      expect(responses.map((response) => response.status)).toEqual([201, 201]);
    }
  });

  it('refuses more than four picks', async () => {
    await createKey('current');
    const ids = [career.a, career.b, career.c, randomUUID(), randomUUID()];
    const response = await as('current').post(
      `${person()}/plan-builder`,
      plan({ competencyIds: ids }),
    );
    expect(response.status).toBe(400);
    await nothingWritten();
  });

  it('refuses without an encryption key and writes nothing', async () => {
    const response = await call('current', 'save');
    expect(response.status).toBe(409);
    expect(response.body).toMatchObject({ code: 'no_manager_key' });
    await nothingWritten();
  });

  it('writes nothing when the agenda of the next 1:1 is full', async () => {
    await createKey('current');
    const client = as('current');
    const oneOnOneId = created(
      await client.post(`${person()}/one-on-ones`, { scheduledAt: '2099-01-01T09:00:00.000Z' }),
    );
    // Filled past the write limit's reach: the rows need not open, only count.
    const sql = new pg.Client({ connectionString: url });
    await sql.connect();
    let agendaRows = 0;
    try {
      await sql.query(
        'INSERT INTO module_career.one_on_one_agenda_item (id, one_on_one_id, position, text) ' +
          "SELECT gen_random_uuid(), $1, g, '\\x00' FROM generate_series(0, 99) AS g",
        [oneOnOneId],
      );
      const response = await client.post(`${person()}/plan-builder`, plan());
      expect(response.status).toBe(409);
      expect(response.body).toMatchObject({ code: 'too_many_items' });
      const counted = await sql.query(
        'SELECT count(*)::int AS n FROM module_career.one_on_one_agenda_item ' +
          'WHERE one_on_one_id = $1',
        [oneOnOneId],
      );
      agendaRows = (counted.rows[0] as { n: number }).n;
    } finally {
      await sql.end();
    }
    expect(agendaRows).toBe(100);
    expect(await placementOf()).toEqual(PLACEMENT_NOT_FOUND);
    expect((await client.get(`${person()}/skills`)).body).toEqual([]);
    expect((await client.get(`${person()}/training-items`)).body).toEqual([]);
  });
});
