import { randomUUID } from 'node:crypto';

import { moduleRole, type Database } from '@bosco/db';
import { careerModule } from '@bosco/module-career';
import type { INestApplication } from '@nestjs/common';
import pg from 'pg';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';

import { api, blackBox, type AppUnderTest } from '../api-target.js';

import { WRITE_LIMIT } from '@/auth/write-limit.js';
import { createApp } from '@/app.factory.js';
import { startEnabledModules } from '@/modules/modules.module.js';

import { createMigratedDatabase } from '../auth/throwaway-database.js';
import { buildRightsFixture, type Actor, type RightsFixture } from '../rights/rights-fixture.js';

// Career module, slice 3: career paths shared by the install, their levels, competencies and the
// expected-level matrix. Any manager reads and edits them; every change records who and when.
// Every name below is fictitious (example.test).

const ORIGIN = 'http://localhost:3000';
const BASE = '/api/modules/career';

type Route =
  | 'list'
  | 'create'
  | 'read'
  | 'rename'
  | 'remove'
  | 'addLevel'
  | 'renameLevel'
  | 'reorderLevels'
  | 'removeLevel'
  | 'addCompetency'
  | 'renameCompetency'
  | 'reorderCompetencies'
  | 'removeCompetency'
  | 'readCell'
  | 'updateCell';
const ALLOWED: Record<Route, number> = {
  list: 200,
  create: 201,
  read: 200,
  rename: 204,
  remove: 204,
  addLevel: 201,
  renameLevel: 204,
  reorderLevels: 204,
  removeLevel: 204,
  addCompetency: 201,
  renameCompetency: 204,
  reorderCompetencies: 204,
  removeCompetency: 204,
  readCell: 200,
  updateCell: 200,
};
const ROUTES = Object.keys(ALLOWED) as Route[];

interface Seeded {
  readonly pathId: string;
  readonly levelIds: readonly string[];
  readonly competencyIds: readonly string[];
}

interface Traced {
  readonly editedBy: string;
  readonly editedAt: string;
}

interface PathDetail extends Traced {
  readonly id: string;
  readonly name: string;
  readonly levels: readonly ({ id: string; name: string } & Traced)[];
  readonly competencies: readonly ({ id: string; name: string; hint: string } & Traced)[];
  readonly cells: readonly ({
    levelId: string;
    competencyId: string;
    expectedLevel: number;
    description: string;
  } & Traced)[];
}

let url: string;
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
  const path = `/career-paths/${seeded.pathId}`;
  const [level, nextLevel] = seeded.levelIds;
  const [competency, nextCompetency] = seeded.competencyIds;
  switch (route) {
    case 'list':
      return client.get('/career-paths');
    case 'create':
      return client.post('/career-paths', { name: 'Engineering' });
    case 'read':
      return client.get(path);
    case 'rename':
      return client.patch(path, { name: 'Software engineering' });
    case 'remove':
      return client.delete(path);
    case 'addLevel':
      return client.post(`${path}/levels`, { name: 'Staff' });
    case 'renameLevel':
      return client.patch(`${path}/levels/${level}`, { name: 'Junior' });
    case 'reorderLevels':
      return client.put(`${path}/levels/order`, { levelIds: [nextLevel, level] });
    case 'removeLevel':
      return client.delete(`${path}/levels/${level}`);
    case 'addCompetency':
      return client.post(`${path}/competencies`, { name: 'Delivery', hint: 'Ships' });
    case 'renameCompetency':
      return client.patch(`${path}/competencies/${competency}`, { name: 'Craft' });
    case 'reorderCompetencies':
      return client.put(`${path}/competencies/order`, {
        competencyIds: [nextCompetency, competency],
      });
    case 'removeCompetency':
      return client.delete(`${path}/competencies/${competency}`);
    case 'readCell':
      return client.get(`${path}/cells/${level}/${competency}`);
    case 'updateCell':
      return client.put(`${path}/cells/${level}/${competency}`, {
        expectedLevel: 3,
        description: 'Owns a feature end to end.',
      });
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

/** A path with two levels, two competencies and one cell, written straight to the module schema. */
async function seed(editor: Actor): Promise<Seeded> {
  const by = idOf(editor);
  const pathId = randomUUID();
  const levelIds = [randomUUID(), randomUUID()];
  const competencyIds = [randomUUID(), randomUUID()];
  await asModuleRole(async (client) => {
    await client.query(
      'insert into career_path (id, name, edited_by, edited_at) values ($1, $2, $3, now())',
      [pathId, 'Seeded path', by],
    );
    for (const [position, id] of levelIds.entries()) {
      await client.query(
        `insert into career_level (id, path_id, position, name, edited_by, edited_at)
         values ($1, $2, $3, $4, $5, now())`,
        [id, pathId, position, `Level ${position}`, by],
      );
    }
    for (const [position, id] of competencyIds.entries()) {
      await client.query(
        `insert into career_competency (id, path_id, position, name, hint, edited_by, edited_at)
         values ($1, $2, $3, $4, '', $5, now())`,
        [id, pathId, position, `Competency ${position}`, by],
      );
    }
    await client.query(
      `insert into career_expectation
         (id, level_id, competency_id, expected_level, description, edited_by, edited_at)
       values ($1, $2, $3, 2, 'Learns the codebase.', $4, now())`,
      [randomUUID(), levelIds[0], competencyIds[0], by],
    );
  });
  return { pathId, levelIds, competencyIds };
}

async function detail(app: AppUnderTest, pathId: string): Promise<PathDetail> {
  const read = await as(app, 'current').get(`/career-paths/${pathId}`);
  expect(read.status).toBe(200);
  return read.body as PathDetail;
}

beforeAll(async () => {
  ({ url, db, drop } = await createMigratedDatabase());
  process.env['DATABASE_URL'] = url;
});

afterAll(async () => {
  for (const app of apps) await app.close();
  await drop?.();
});

describe('career paths rights', () => {
  let app: AppUnderTest;
  beforeAll(async () => {
    app = await startApp(['career']);
    fixture = await buildRightsFixture(db);
  });

  // Shared by the install: every manager reads and edits, whoever they manage.
  const ROWS = [
    ...(['current', 'previous', 'other', 'nPlus2'] as const).flatMap((actor) =>
      ROUTES.map((route) => ({ actor, route, status: ALLOWED[route] })),
    ),
    ...ROUTES.map((route) => ({ actor: 'unlinked' as const, route, status: 403 })),
    ...ROUTES.map((route) => ({ actor: 'anonymous' as const, route, status: 401 })),
  ];

  it.each(ROWS)('$actor × $route → $status', async ({ actor, route, status }) => {
    const response = await call(app, actor, route, await seed('current'));
    expect(response.status).toBe(status);
  });
});

describe('career paths', () => {
  let app: AppUnderTest;
  beforeAll(async () => {
    app = await startApp(['career']);
    fixture = await buildRightsFixture(db);
  });

  it('builds a path and its matrix, and reads it back in order', async () => {
    const client = as(app, 'current');
    const created = await client.post('/career-paths', { name: '  Engineering  ' });
    expect(created.status).toBe(201);
    const pathId = (created.body as PathDetail).id;
    expect(created.body).toMatchObject({ name: 'Engineering', editedBy: idOf('current') });
    const levelIds: string[] = [];
    for (const name of ['Junior', 'Senior']) {
      const added = await client.post(`/career-paths/${pathId}/levels`, { name });
      expect(added.status).toBe(201);
      levelIds.push((added.body as { id: string }).id);
    }
    const competency = await client.post(`/career-paths/${pathId}/competencies`, {
      name: 'Delivery',
    });
    expect(competency.status).toBe(201);
    const competencyId = (competency.body as { id: string }).id;
    const [junior, senior] = levelIds;
    const cell = await client.put(`/career-paths/${pathId}/cells/${senior}/${competencyId}`, {
      expectedLevel: 4,
      description: 'Leads delivery of a whole area.',
    });
    expect(cell.status).toBe(200);
    expect(
      (await client.put(`/career-paths/${pathId}/levels/order`, { levelIds: [senior, junior] }))
        .status,
    ).toBe(204);

    const read = await detail(app, pathId);
    expect(read.levels.map((level) => level.name)).toEqual(['Senior', 'Junior']);
    expect(read.competencies).toMatchObject([{ id: competencyId, name: 'Delivery', hint: '' }]);
    expect(read.cells).toMatchObject([
      {
        levelId: senior,
        competencyId,
        expectedLevel: 4,
        description: 'Leads delivery of a whole area.',
      },
    ]);
    const listed = await client.get('/career-paths');
    expect(listed.body).toContainEqual(
      expect.objectContaining({ id: pathId, name: 'Engineering', levelCount: 2 }),
    );
  });

  it('records who changed each row and the path, and when', async () => {
    const seeded = await seed('current');
    const [level] = seeded.levelIds;
    const [competency] = seeded.competencyIds;
    const before = await detail(app, seeded.pathId);
    expect(before.editedBy).toBe(idOf('current'));

    await as(app, 'other').patch(`/career-paths/${seeded.pathId}/levels/${level}`, {
      name: 'Associate',
    });
    const afterLevel = await detail(app, seeded.pathId);
    expect(afterLevel.levels[0]).toMatchObject({ name: 'Associate', editedBy: idOf('other') });
    expect(afterLevel.levels[1]?.editedBy).toBe(idOf('current'));
    expect(afterLevel.editedBy).toBe(idOf('other'));
    expect(Date.parse(afterLevel.editedAt)).toBeGreaterThan(Date.parse(before.editedAt));

    const cell = await as(app, 'nPlus2').put(
      `/career-paths/${seeded.pathId}/cells/${level}/${competency}`,
      { expectedLevel: 5, description: 'Sets the standard.' },
    );
    expect(cell.body).toMatchObject({ expectedLevel: 5, editedBy: idOf('nPlus2') });
    const afterCell = await detail(app, seeded.pathId);
    expect(afterCell.editedBy).toBe(idOf('nPlus2'));
    expect(afterCell.cells).toHaveLength(1);
    expect(afterCell.competencies[0]?.editedBy).toBe(idOf('current'));
  });

  it('removes the cells of a removed level or competency', async () => {
    const seeded = await seed('current');
    const [level] = seeded.levelIds;
    const client = as(app, 'previous');
    expect((await client.delete(`/career-paths/${seeded.pathId}/levels/${level}`)).status).toBe(
      204,
    );
    const read = await detail(app, seeded.pathId);
    expect(read.levels.map((row) => row.id)).toEqual([seeded.levelIds[1]]);
    expect(read.cells).toEqual([]);
    expect(read.editedBy).toBe(idOf('previous'));

    const again = await seed('current');
    const [competency] = again.competencyIds;
    const path = `/career-paths/${again.pathId}`;
    expect((await client.delete(`${path}/competencies/${competency}`)).status).toBe(204);
    const afterCompetency = await detail(app, again.pathId);
    expect(afterCompetency.competencies.map((row) => row.id)).toEqual([again.competencyIds[1]]);
    expect(afterCompetency.cells).toEqual([]);
  });

  it('removes a path with everything in it', async () => {
    const seeded = await seed('current');
    expect((await as(app, 'other').delete(`/career-paths/${seeded.pathId}`)).status).toBe(204);
    const read = await as(app, 'current').get(`/career-paths/${seeded.pathId}`);
    expect(read.status).toBe(404);
    expect(read.body).toMatchObject({ code: 'path_not_found' });
    const left = await asModuleRole((client) =>
      client.query('select count(*)::int as n from career_level where path_id = $1', [
        seeded.pathId,
      ]),
    );
    expect(left.rows[0]).toEqual({ n: 0 });
  });

  it('answers stable codes for what is missing or out of date', async () => {
    const seeded = await seed('current');
    const other = await seed('current');
    const client = as(app, 'current');
    const path = `/career-paths/${seeded.pathId}`;
    const [level, nextLevel] = seeded.levelIds;
    const [competency, nextCompetency] = seeded.competencyIds;
    const foreignLevel = other.levelIds[0];

    const cases = [
      [client.get(`/career-paths/${randomUUID()}`), 404, 'path_not_found'],
      [client.patch(`${path}/levels/${foreignLevel}`, { name: 'X' }), 404, 'level_not_found'],
      [client.delete(`${path}/competencies/${randomUUID()}`), 404, 'competency_not_found'],
      [client.get(`${path}/cells/${nextLevel}/${competency}`), 404, 'cell_not_found'],
      [
        client.put(`${path}/cells/${foreignLevel}/${competency}`, {
          expectedLevel: 1,
          description: '',
        }),
        404,
        'level_not_found',
      ],
      [client.put(`${path}/levels/order`, { levelIds: [level] }), 409, 'order_changed'],
      [
        client.put(`${path}/competencies/order`, {
          competencyIds: [nextCompetency, competency, competency],
        }),
        400,
        undefined,
      ],
    ] as const;
    for (const [pending, status, code] of cases) {
      const response = await pending;
      expect(response.status).toBe(status);
      if (code !== undefined) expect(response.body).toMatchObject({ code });
    }
  });

  it.each([
    ['an expected level of 0', { expectedLevel: 0, description: '' }],
    ['an expected level of 6', { expectedLevel: 6, description: '' }],
    ['a fractional level', { expectedLevel: 2.5, description: '' }],
    ['no description', { expectedLevel: 2 }],
    ['an unknown field', { expectedLevel: 2, description: '', editedBy: randomUUID() }],
  ])('refuses a cell with %s', async (_case, body) => {
    const seeded = await seed('current');
    const [level] = seeded.levelIds;
    const [competency] = seeded.competencyIds;
    const response = await as(app, 'current').put(
      `/career-paths/${seeded.pathId}/cells/${level}/${competency}`,
      body,
    );
    expect(response.status).toBe(400);
  });

  it('refuses a blank name and a non-uuid id', async () => {
    const client = as(app, 'current');
    expect((await client.post('/career-paths', { name: '   ' })).status).toBe(400);
    expect((await client.get('/career-paths/not-a-uuid')).status).toBe(400);
  });

  it('caps the levels of a path', async () => {
    const seeded = await seed('current');
    const client = as(app, 'nPlus2');
    let last = 0;
    for (let sent = 0; sent < 30 && last !== 409; sent += 1) {
      last = (await client.post(`/career-paths/${seeded.pathId}/levels`, { name: 'L' })).status;
    }
    expect(last).toBe(409);
    const refused = await client.post(`/career-paths/${seeded.pathId}/levels`, { name: 'L' });
    expect(refused.body).toMatchObject({ code: 'too_many_levels' });
  });

  it.each([
    [
      'rename',
      (pathId: string) => as(app, 'current').patch(`/career-paths/${pathId}`, { name: 'X' }),
    ],
    ['remove', (pathId: string) => as(app, 'current').delete(`/career-paths/${pathId}`)],
    [
      'add a level',
      (pathId: string) => as(app, 'current').post(`/career-paths/${pathId}/levels`, { name: 'X' }),
    ],
  ])(
    'gives up with 503 when another write holds the path (%s)',
    async (_case, write) => {
      const seeded = await seed('current');
      const response = await asModuleRole(async (holder) => {
        await holder.query('begin');
        try {
          await holder.query('select 1 from career_path where id = $1 for update', [seeded.pathId]);
          return await write(seeded.pathId);
        } finally {
          await holder.query('rollback');
        }
      });
      expect(response.status).toBe(503);
      expect(response.body).toMatchObject({ code: 'path_busy' });
      expect(response.headers['retry-after']).toBe('5');
    },
    20_000,
  );

  it("puts a manager's edit traces in their GDPR export", async () => {
    const seeded = await seed('current');
    const [level, nextLevel] = seeded.levelIds;
    const [competency] = seeded.competencyIds;
    await as(app, 'other').patch(`/career-paths/${seeded.pathId}/levels/${nextLevel}`, {
      name: 'Lead',
    });
    const exported = await api(app)
      .get(`/api/people/${idOf('current')}/export`)
      .set('Cookie', fixture.cookies.current);
    expect(exported.status).toBe(200);
    const traces = (exported.body as { modules: { career: Record<string, { id: string }[]> } })
      .modules.career;
    expect(traces['levels']?.map((row) => row.id)).toContain(level);
    expect(traces['levels']?.map((row) => row.id)).not.toContain(nextLevel);
    expect(traces['competencies']?.map((row) => row.id)).toContain(competency);
    expect(traces['cells']).toContainEqual(
      expect.objectContaining({ levelId: level, description: 'Learns the codebase.' }),
    );
    // The path itself was last edited by other.
    expect(traces['paths']?.map((row) => row.id)).not.toContain(seeded.pathId);
  });

  it('counts writes against the per-account write limit', async () => {
    const seeded = await seed('current');
    const client = as(app, 'other');
    let last = 0;
    for (let sent = 0; sent <= WRITE_LIMIT && last !== 429; sent += 1) {
      last = (await client.patch(`/career-paths/${seeded.pathId}`, { name: 'Renamed' })).status;
    }
    expect(last).toBe(429);
  });
});

// Restarts the in-process app with the module disabled, then enabled again.
describe.skipIf(blackBox)('module disabled', () => {
  it('answers 404 on its routes and keeps its rows for when it is enabled again', async () => {
    await startApp(['career']);
    fixture = await buildRightsFixture(db);
    const seeded = await seed('current');
    const disabled = await startApp([]);
    for (const route of ROUTES) {
      expect((await call(disabled, 'current', route, seeded)).status).toBe(404);
    }
    const again = await startApp(['career']);
    const read = await detail(again, seeded.pathId);
    expect(read.name).toBe('Seeded path');
  });
});
