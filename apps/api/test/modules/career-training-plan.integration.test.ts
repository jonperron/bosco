import { randomUUID } from 'node:crypto';

import { addTeamMember, createOwnedTeam, moduleRole, type Database } from '@bosco/db';
import { careerModule } from '@bosco/module-career';
import pg from 'pg';
import { afterAll, beforeAll, beforeEach, describe, expect, it } from 'vitest';

import { api, inProcess, type AppUnderTest } from '../api-target.js';

import { createApp } from '@/app.factory.js';
import { startEnabledModules } from '@/modules/modules.module.js';

import { createMigratedDatabase } from '../auth/throwaway-database.js';
import { buildRightsFixture, type Actor, type RightsFixture } from '../rights/rights-fixture.js';

// Career module, slice 4: a person's placement on a path, assessments, skills to grow and training
// items, which follow the person; and the team pools, which only the team's manager reads or
// sets, with spent and planned computed from the confirmed items. Every name is fictitious.

const ORIGIN = 'http://localhost:3000';
const BASE = '/api/modules/career';
const YEAR = 2026;

const ROUTES = [
  'readPlacement',
  'setPlacement',
  'removePlacement',
  'listAssessments',
  'setAssessment',
  'removeAssessment',
  'listSkills',
  'setSkill',
  'removeSkill',
  'listItems',
  'createItem',
  'updateItem',
  'removeItem',
  'readBudget',
  'setBudget',
] as const;
type Route = (typeof ROUTES)[number];

interface Path {
  readonly pathId: string;
  readonly levelIds: readonly string[];
  readonly competencyId: string;
}

interface Seeded {
  readonly teamId: string;
  readonly itemId: string;
}

let url: string;
let db: Database;
let drop: () => Promise<void>;
let fixture: RightsFixture;
let app: AppUnderTest;
let path: Path;

function idOf(actor: Actor): string {
  const id = fixture.personIds[actor];
  if (id === null) throw new Error(`${actor} has no person`);
  return id;
}

function as(actor: Actor | 'anonymous') {
  const server = api(app);
  const cookie = actor === 'anonymous' ? [] : [fixture.cookies[actor]];
  return {
    get: (route: string) => server.get(`${BASE}${route}`).set('Cookie', cookie),
    post: (route: string, body: object) =>
      server.post(`${BASE}${route}`).set('Cookie', cookie).set('Origin', ORIGIN).send(body),
    put: (route: string, body: object) =>
      server.put(`${BASE}${route}`).set('Cookie', cookie).set('Origin', ORIGIN).send(body),
    delete: (route: string) =>
      server.delete(`${BASE}${route}`).set('Cookie', cookie).set('Origin', ORIGIN),
  };
}

const person = () => `/people/${fixture.targetId}`;

const item = (fields: object = {}) => ({
  year: YEAR,
  title: 'Distributed systems course',
  type: 'course',
  status: 'planned',
  costCents: 120_000,
  ...fields,
});

function call(actor: Actor | 'anonymous', route: Route, seeded: Seeded) {
  const client = as(actor);
  const competency = `${person()}/assessments/${path.competencyId}`;
  const skill = `${person()}/skills/${path.competencyId}`;
  const budget = `/teams/${seeded.teamId}/budgets/${YEAR}`;
  switch (route) {
    case 'readPlacement':
      return client.get(`${person()}/placement`);
    case 'setPlacement':
      return client.put(`${person()}/placement`, {
        pathId: path.pathId,
        currentLevelId: path.levelIds[1],
      });
    case 'removePlacement':
      return client.delete(`${person()}/placement`);
    case 'listAssessments':
      return client.get(`${person()}/assessments`);
    case 'setAssessment':
      return client.put(competency, { selfLevel: 4, managerLevel: 3, assessedOn: '2026-11-30' });
    case 'removeAssessment':
      return client.delete(competency);
    case 'listSkills':
      return client.get(`${person()}/skills`);
    case 'setSkill':
      return client.put(skill, { nowLevel: 3, targetLevel: 4 });
    case 'removeSkill':
      return client.delete(skill);
    case 'listItems':
      return client.get(`${person()}/training-items`);
    case 'createItem':
      return client.post(`${person()}/training-items`, item());
    case 'updateItem':
      return client.put(`${person()}/training-items/${seeded.itemId}`, item({ status: 'done' }));
    case 'removeItem':
      return client.delete(`${person()}/training-items/${seeded.itemId}`);
    case 'readBudget':
      return client.get(budget);
    case 'setBudget':
      return client.put(budget, { allocatedCents: 500_000 });
  }
}

/** A path with two levels and one competency, shared by the install. */
async function createPath(): Promise<Path> {
  const client = as('current');
  const created = await client.post('/career-paths', { name: 'Engineering' });
  expect(created.status).toBe(201);
  const pathId = (created.body as { id: string }).id;
  const levelIds: string[] = [];
  for (const name of ['Junior', 'Senior']) {
    const level = await client.post(`/career-paths/${pathId}/levels`, { name });
    expect(level.status).toBe(201);
    levelIds.push((level.body as { id: string }).id);
  }
  const competency = await client.post(`/career-paths/${pathId}/competencies`, {
    name: 'System design',
  });
  expect(competency.status).toBe(201);
  return { pathId, levelIds, competencyId: (competency.body as { id: string }).id };
}

/** The target in one team of `current`, with every kind of record, as `current` wrote them. */
async function seed(): Promise<Seeded> {
  const managerId = idOf('current');
  const team = await createOwnedTeam(db, managerId, 'Platform');
  await addTeamMember(db, { managerId, teamId: team.id, personId: fixture.targetId });
  const seeded = { teamId: team.id, itemId: '' };
  for (const route of ['setPlacement', 'setAssessment', 'setSkill', 'setBudget'] as const) {
    expect((await call('current', route, seeded)).status).toBe(200);
  }
  const created = await call('current', 'createItem', seeded);
  expect(created.status).toBe(201);
  return { ...seeded, itemId: (created.body as { id: string }).id };
}

beforeAll(async () => {
  ({ url, db, drop } = await createMigratedDatabase());
  process.env['DATABASE_URL'] = url;
  process.env['BOSCO_CURRENCY'] = 'CHF';
  try {
    app = await inProcess(async () => {
      const built = await createApp({
        registeredModules: [careerModule],
        enabledModules: ['career'],
      });
      await startEnabledModules(built);
      return built;
    });
  } finally {
    delete process.env['BOSCO_CURRENCY'];
  }
});

afterAll(async () => {
  await app?.close();
  await drop?.();
});

describe('training plan rights', () => {
  let seeded: Seeded;
  beforeEach(async () => {
    fixture = await buildRightsFixture(db);
    path = await createPath();
    seeded = await seed();
  });

  const ALLOWED: Record<Route, number> = {
    readPlacement: 200,
    setPlacement: 200,
    removePlacement: 204,
    listAssessments: 200,
    setAssessment: 200,
    removeAssessment: 204,
    listSkills: 200,
    setSkill: 200,
    removeSkill: 204,
    listItems: 200,
    createItem: 201,
    updateItem: 200,
    removeItem: 204,
    readBudget: 200,
    setBudget: 200,
  };
  const ROWS = [
    ...ROUTES.map((route) => ({ actor: 'current' as const, route, status: ALLOWED[route] })),
    // previous managed the target before current: neither the person nor the team is theirs.
    ...(['previous', 'other', 'nPlus2'] as const).flatMap((actor) =>
      ROUTES.map((route) => ({ actor, route, status: 404 })),
    ),
    ...ROUTES.map((route) => ({ actor: 'unlinked' as const, route, status: 403 })),
    ...ROUTES.map((route) => ({ actor: 'anonymous' as const, route, status: 401 })),
  ];

  it.each(ROWS)('$actor × $route → $status', async ({ actor, route, status }) => {
    const response = await call(actor, route, seeded);
    expect(response.status).toBe(status);
  });
});

describe('training plan', () => {
  let seeded: Seeded;
  beforeEach(async () => {
    fixture = await buildRightsFixture(db);
    path = await createPath();
    seeded = await seed();
  });

  it('reads back what was written', async () => {
    const client = as('current');
    expect((await client.get(`${person()}/placement`)).body).toEqual({
      pathId: path.pathId,
      currentLevelId: path.levelIds[1],
      targetLevelId: null,
      targetDate: null,
    });
    expect((await client.get(`${person()}/assessments`)).body).toEqual([
      { competencyId: path.competencyId, selfLevel: 4, managerLevel: 3, assessedOn: '2026-11-30' },
    ]);
    expect((await client.get(`${person()}/skills`)).body).toEqual([
      { competencyId: path.competencyId, nowLevel: 3, targetLevel: 4, draft: false },
    ]);
    // The person is in exactly one of current's teams: the cost is charged to it by default.
    expect((await client.get(`${person()}/training-items`)).body).toEqual([
      {
        id: seeded.itemId,
        year: YEAR,
        title: 'Distributed systems course',
        type: 'course',
        competencyId: null,
        whenText: '',
        costCents: 120_000,
        budgetTeamId: seeded.teamId,
        status: 'planned',
        draft: false,
      },
    ]);
  });

  it('computes the team totals from confirmed items of the year, in BOSCO_CURRENCY', async () => {
    const client = as('current');
    const add = async (fields: object) =>
      expect((await client.post(`${person()}/training-items`, item(fields))).status).toBe(201);
    await add({ status: 'done', costCents: 1_000 });
    await add({ status: 'in_progress', costCents: 500 });
    await add({ status: 'done', costCents: 9_999, draft: true });
    await add({ status: 'done', costCents: 7_777, year: YEAR - 1 });
    await add({ status: 'done', costCents: null });
    const budget = await client.get(`/teams/${seeded.teamId}/budgets/${YEAR}`);
    expect(budget.body).toEqual({
      teamId: seeded.teamId,
      year: YEAR,
      currency: 'CHF',
      allocatedCents: 500_000,
      spentCents: 1_500,
      plannedCents: 120_000,
    });
    const unset = await client.get(`/teams/${seeded.teamId}/budgets/${YEAR + 1}`);
    expect(unset.body).toMatchObject({ allocatedCents: null, spentCents: 0, plannedCents: 0 });
  });

  it('asks for a team pool when a cost has none to default to', async () => {
    const client = as('current');
    const second = await createOwnedTeam(db, idOf('current'), 'Product');
    await addTeamMember(db, {
      managerId: idOf('current'),
      teamId: second.id,
      personId: fixture.targetId,
    });
    const ambiguous = await client.post(`${person()}/training-items`, item());
    expect(ambiguous.status).toBe(400);
    expect(ambiguous.body).toMatchObject({ code: 'budget_team_required' });
    const none = await client.post(`${person()}/training-items`, item({ budgetTeamId: null }));
    expect(none.body).toMatchObject({ code: 'budget_team_required' });
    const picked = await client.post(
      `${person()}/training-items`,
      item({ budgetTeamId: second.id }),
    );
    expect(picked.status).toBe(201);
    expect(picked.body).toMatchObject({ budgetTeamId: second.id });
    const free = await client.post(`${person()}/training-items`, item({ costCents: null }));
    expect(free.body).toMatchObject({ costCents: null, budgetTeamId: null });
  });

  it('caps a training plan at 500 items', async () => {
    const client = new pg.Client({ connectionString: moduleRole(url, 'career').connectionString });
    await client.connect();
    try {
      await client.query(
        `insert into training_item (id, person_id, year, title, type, status)
         select gen_random_uuid(), $1, 2026, 'Filler', 'course', 'planned'
         from generate_series(1, 498)`,
        [fixture.targetId],
      );
    } finally {
      await client.end();
    }
    const items = `${person()}/training-items`;
    expect((await as('current').post(items, item())).status).toBe(201);
    const full = await as('current').post(items, item());
    expect(full.status).toBe(409);
    expect(full.body).toMatchObject({ code: 'too_many_training_items' });
  });

  it('moves a charge only to a team of yours', async () => {
    const route = `${person()}/training-items/${seeded.itemId}`;
    const theirs = await createOwnedTeam(db, idOf('other'), 'Data');
    const refused = await as('current').put(route, item({ budgetTeamId: theirs.id }));
    expect(refused.body).toMatchObject({ code: 'team_not_found' });
    const mine = await createOwnedTeam(db, idOf('current'), 'Product');
    const moved = await as('current').put(route, item({ budgetTeamId: mine.id }));
    expect(moved.status).toBe(200);
    expect(moved.body).toMatchObject({ budgetTeamId: mine.id });
  });

  it("refuses to charge another manager's team", async () => {
    const theirs = await createOwnedTeam(db, idOf('other'), 'Data');
    const response = await as('current').post(
      `${person()}/training-items`,
      item({ budgetTeamId: theirs.id }),
    );
    expect(response.status).toBe(404);
    expect(response.body).toMatchObject({ code: 'team_not_found' });
  });

  it('refuses a level of another path, an unknown skill and a year out of range', async () => {
    const client = as('current');
    const elsewhere = await createPath();
    const placement = await client.put(`${person()}/placement`, {
      pathId: path.pathId,
      currentLevelId: path.levelIds[0],
      targetLevelId: elsewhere.levelIds[1],
    });
    expect(placement.status).toBe(404);
    expect(placement.body).toMatchObject({ code: 'level_not_found' });
    const skill = await client.put(`${person()}/skills/${randomUUID()}`, {
      nowLevel: 1,
      targetLevel: 2,
    });
    expect(skill.body).toMatchObject({ code: 'competency_not_found' });
    const year = await client.get(`/teams/${seeded.teamId}/budgets/1999`);
    expect(year.status).toBe(400);
    expect(year.body).toMatchObject({ code: 'invalid_year' });
  });

  it('refuses to delete a level, competency or path that people still use', async () => {
    const client = as('current');
    const pathUrl = `/career-paths/${path.pathId}`;
    const level = await client.delete(`${pathUrl}/levels/${path.levelIds[1]}`);
    expect(level.status).toBe(409);
    expect(level.body).toMatchObject({ code: 'level_in_use' });
    const competency = await client.delete(`${pathUrl}/competencies/${path.competencyId}`);
    expect(competency.body).toMatchObject({ code: 'competency_in_use' });
    expect((await client.delete(pathUrl)).body).toMatchObject({ code: 'path_in_use' });
    // Once nobody uses them, they go.
    for (const route of ['removePlacement', 'removeAssessment', 'removeSkill'] as const) {
      expect((await call('current', route, seeded)).status).toBe(204);
    }
    expect((await client.delete(`${pathUrl}/levels/${path.levelIds[1]}`)).status).toBe(204);
    expect((await client.delete(pathUrl)).status).toBe(204);
  });

  it("exports the person's growth records with the module's GDPR export", async () => {
    const exported = await api(app)
      .get(`/api/people/${fixture.targetId}/export`)
      .set('Cookie', fixture.cookies.current);
    expect(exported.status).toBe(200);
    const career = (exported.body as { modules: { career: Record<string, unknown> } }).modules
      .career;
    expect(career).toMatchObject({
      placement: { pathId: path.pathId, currentLevelId: path.levelIds[1] },
      assessments: [{ competencyId: path.competencyId, selfLevel: 4, managerLevel: 3 }],
      skillsToGrow: [{ competencyId: path.competencyId, nowLevel: 3, targetLevel: 4 }],
      trainingItems: [{ id: seeded.itemId, title: 'Distributed systems course' }],
    });
  });

  it('moves every record with the person to their new manager', async () => {
    const handover = await api(app)
      .post(`/api/people/${fixture.targetId}/handover`)
      .set('Cookie', fixture.cookies.current)
      .set('Origin', ORIGIN)
      .send({ toManagerEmail: 'other@example.test' });
    expect(handover.status).toBe(204);
    expect((await as('current').get(`${person()}/training-items`)).status).toBe(404);
    const next = as('other');
    expect((await next.get(`${person()}/placement`)).status).toBe(200);
    expect((await next.get(`${person()}/assessments`)).body).toHaveLength(1);
    expect((await next.get(`${person()}/skills`)).body).toHaveLength(1);
    // The item stays charged to the previous team; its wording stays the new manager's to edit.
    const renamed = await next.put(
      `${person()}/training-items/${seeded.itemId}`,
      item({ title: 'Renamed' }),
    );
    expect(renamed.status).toBe(200);
    expect(renamed.body).toMatchObject({ budgetTeamId: seeded.teamId, title: 'Renamed' });
    // The pool stays the team's: still current's to read, never the new manager's.
    const budget = await as('current').get(`/teams/${seeded.teamId}/budgets/${YEAR}`);
    expect(budget.body).toMatchObject({ spentCents: 0, plannedCents: 120_000 });
    expect((await next.get(`/teams/${seeded.teamId}/budgets/${YEAR}`)).status).toBe(404);
  });
});

/**
 * A charge to a team pool the caller does not manage (after a handover, the previous manager's
 * team) is locked: what counts in that team's totals cannot change. A planned item can move to
 * one of the caller's teams, or go; money spent stays on the team that spent it.
 */
describe('training charge to a team that is not yours', () => {
  type Owner = 'current' | 'next';
  let seeded: Seeded;
  let ownTeamId: string;

  const actor = (owner: Owner): Actor => (owner === 'current' ? 'current' : 'other');

  async function prepare(owner: Owner, spent: boolean): Promise<void> {
    fixture = await buildRightsFixture(db);
    path = await createPath();
    seeded = await seed();
    const route = `${person()}/training-items/${seeded.itemId}`;
    if (spent) expect((await as('current').put(route, item({ status: 'done' }))).status).toBe(200);
    if (owner === 'next') {
      const handover = await api(app)
        .post(`/api/people/${fixture.targetId}/handover`)
        .set('Cookie', fixture.cookies.current)
        .set('Origin', ORIGIN)
        .send({ toManagerEmail: 'other@example.test' });
      expect(handover.status).toBe(204);
    }
    ownTeamId = (await createOwnedTeam(db, idOf(actor(owner)), 'Own')).id;
  }

  const CHANGES = {
    title: () => item({ title: 'Renamed', whenText: 'Spring' }),
    sameTeam: () => item({ title: 'Renamed', budgetTeamId: seeded.teamId }),
    status: () => item({ status: 'done' }),
    cost: () => item({ costCents: 90_000 }),
    noCost: () => item({ costCents: null }),
    year: () => item({ year: YEAR + 1 }),
    draft: () => item({ draft: true }),
    recharge: () => item({ status: 'done', budgetTeamId: ownTeamId }),
  } as const;
  type Change = keyof typeof CHANGES;
  const LOCKED: readonly Change[] = ['status', 'cost', 'noCost', 'year', 'draft'];
  const ROWS = (['current', 'next'] as const).flatMap((owner) =>
    (Object.keys(CHANGES) as Change[]).map((change) => ({
      owner,
      change,
      status: owner === 'next' && LOCKED.includes(change) ? 409 : 200,
    })),
  );

  it.each(ROWS)('$owner × planned item × $change → $status', async ({ owner, change, status }) => {
    await prepare(owner, false);
    const response = await as(actor(owner)).put(
      `${person()}/training-items/${seeded.itemId}`,
      CHANGES[change](),
    );
    expect(response.status).toBe(status);
    if (status === 409) expect(response.body).toMatchObject({ code: 'training_charge_locked' });
    // The previous team's totals move only with its own manager or a planned item's re-charge.
    const totals = await as('current').get(`/teams/${seeded.teamId}/budgets/${YEAR}`);
    if (status === 409) expect(totals.body).toMatchObject({ spentCents: 0, plannedCents: 120_000 });
  });

  it.each([
    { owner: 'current', operation: 'recharge', status: 200 },
    { owner: 'current', operation: 'delete', status: 204 },
    { owner: 'next', operation: 'recharge', status: 409 },
    { owner: 'next', operation: 'delete', status: 409 },
  ] as const)(
    '$owner × spent item × $operation → $status',
    async ({ owner, operation, status }) => {
      await prepare(owner, true);
      const route = `${person()}/training-items/${seeded.itemId}`;
      const client = as(actor(owner));
      const response =
        operation === 'delete'
          ? await client.delete(route)
          : await client.put(route, item({ status: 'done', budgetTeamId: ownTeamId }));
      expect(response.status).toBe(status);
      if (status === 409) {
        expect(response.body).toMatchObject({ code: 'training_charge_locked' });
        const totals = await as('current').get(`/teams/${seeded.teamId}/budgets/${YEAR}`);
        expect(totals.body).toMatchObject({ spentCents: 120_000, plannedCents: 0 });
      }
    },
  );

  it('lets the new manager delete a planned item of the previous team', async () => {
    await prepare('next', false);
    const removed = await as('other').delete(`${person()}/training-items/${seeded.itemId}`);
    expect(removed.status).toBe(204);
  });
});
