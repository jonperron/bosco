import {
  addTeamMember,
  createManagedPerson,
  createOwnedTeam,
  findOwnedTeam,
  isManagedBy,
  listVisibleMembers,
  person,
  teamMembership,
  type Database,
} from '@bosco/db';
import type { INestApplication } from '@nestjs/common';
import request from 'supertest';
import { afterAll, beforeAll, beforeEach, describe, expect, it } from 'vitest';

import { api, blackBox, inProcess, required } from '../api-target.js';

import { createApp } from '@/app.factory.js';
import { canReadArchivedOneOnOne } from '@/rights/one-on-one.js';
import { RightsService } from '@/rights/rights.service.js';

import { createMigratedDatabase } from '../auth/throwaway-database.js';
import { buildRightsFixture, type Actor, type RightsFixture } from './rights-fixture.js';

// The rights matrix of lot 5: every route of a person, for every actor seen from the target
// person. Each row is named actor × route → outcome, so a flipped right names itself. A person
// the actor does not manage answers 404, never 403, so the route does not reveal it exists; 403
// is for an account linked to no person, which has no access to any person route.

const ORIGIN = 'http://localhost:3000';

type Route = 'list' | 'read' | 'update' | 'hand over' | 'create' | 'import';
type Outcome = 'listed' | 'not listed' | 201 | 200 | 204 | 403 | 404 | 422;

const NOT_MANAGER: Record<Route, Outcome> = {
  list: 'not listed',
  read: 404,
  update: 404,
  'hand over': 404,
  create: 201,
  // A CSV row naming someone else's report refuses the whole file, never re-attaches them.
  import: 422,
};

const MATRIX: Record<Actor, Record<Route, Outcome>> = {
  current: { list: 'listed', read: 200, update: 200, 'hand over': 204, create: 201, import: 200 },
  previous: NOT_MANAGER,
  other: NOT_MANAGER,
  nPlus2: NOT_MANAGER,
  unlinked: {
    list: 403,
    read: 403,
    update: 403,
    'hand over': 403,
    create: 403,
    import: 403,
  },
};

const ROWS = Object.entries(MATRIX).flatMap(([actor, routes]) =>
  Object.entries(routes).map(([route, outcome]) => ({
    actor: actor as Actor,
    route: route as Route,
    outcome,
  })),
);

let app: INestApplication | undefined;
let db: Database;
let drop: () => Promise<void>;
let fixture: RightsFixture;

beforeAll(async () => {
  const database = await createMigratedDatabase();
  db = database.db;
  drop = database.drop;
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

function call(actor: Actor, route: Route): request.Test {
  const server = api(app);
  const target = `/api/people/${fixture.targetId}`;
  const sent = {
    list: () => server.get('/api/people'),
    read: () => server.get(target),
    update: () => server.patch(target).send({ displayName: 'Renamed' }),
    'hand over': () =>
      server.post(`${target}/handover`).send({ toManagerEmail: 'nplus2@example.test' }),
    create: () =>
      server.post('/api/people').send({ displayName: 'New', email: 'new@example.test' }),
    import: () =>
      server
        .post('/api/people/import')
        .set('Content-Type', 'text/csv')
        .send('display_name,email\nImported,target@example.test\n'),
  }[route]();
  return sent.set('Cookie', fixture.cookies[actor]).set('Origin', ORIGIN);
}

describe('rights matrix: person routes', () => {
  it.each(ROWS)('$actor × $route → $outcome', async ({ actor, route, outcome }) => {
    const response = await call(actor, route);

    if (outcome === 'listed' || outcome === 'not listed') {
      expect(response.status).toBe(200);
      const ids = (response.body as { id: string }[]).map((row) => row.id);
      expect(ids.includes(fixture.targetId)).toBe(outcome === 'listed');
      return;
    }
    expect(response.status).toBe(outcome);
    if (route === 'create' && outcome === 201) {
      // The new person is attached to whoever created it.
      const created = (response.body as { id: string }).id;
      expect(await isManagedBy(db, created, fixture.personIds[actor] ?? '')).toBe(true);
    }
    if (route === 'import') {
      // Only the current manager's import renames the target; a refused one changes nothing.
      const row = (await db.select().from(person)).find(({ id }) => id === fixture.targetId);
      expect(row?.displayName).toBe(outcome === 200 ? 'Imported' : 'Target');
      expect(await isManagedBy(db, fixture.targetId, fixture.personIds.current ?? '')).toBe(true);
    }
    if (route === 'hand over') {
      // A refused handover leaves the target with its manager.
      const current = fixture.personIds.current ?? '';
      expect(await isManagedBy(db, fixture.targetId, current)).toBe(outcome !== 204);
    }
  });

  it('no session × import → 401', async () => {
    const response = await api(app)
      .post('/api/people/import')
      .set('Origin', ORIGIN)
      .set('Content-Type', 'text/csv')
      .send('display_name,email\nImported,target@example.test\n');
    expect(response.status).toBe(401);
  });
});

// The team rows: `current` owns a team whose member is the target, and manages `newcomer`, who is
// in no team. Only the owner reaches the team; the others get 404 whatever they manage, so N+2
// and the target's previous manager see nothing of it.

type TeamRoute = 'list' | 'read' | 'rename' | 'add member' | 'end membership' | 'create';

const NOT_OWNER: Record<TeamRoute, Outcome> = {
  list: 'not listed',
  read: 404,
  rename: 404,
  'add member': 404,
  'end membership': 404,
  create: 201,
};

const TEAM_MATRIX: Record<Actor, Record<TeamRoute, Outcome>> = {
  current: {
    list: 'listed',
    read: 200,
    rename: 200,
    'add member': 201,
    'end membership': 204,
    create: 201,
  },
  previous: NOT_OWNER,
  other: NOT_OWNER,
  nPlus2: NOT_OWNER,
  unlinked: {
    list: 403,
    read: 403,
    rename: 403,
    'add member': 403,
    'end membership': 403,
    create: 403,
  },
};

const TEAM_ROWS = Object.entries(TEAM_MATRIX).flatMap(([actor, routes]) =>
  Object.entries(routes).map(([route, outcome]) => ({
    actor: actor as Actor,
    route: route as TeamRoute,
    outcome,
  })),
);

describe('rights matrix: team routes', () => {
  let teamId: string;
  let newcomerId: string;

  beforeEach(async () => {
    const owner = fixture.personIds.current ?? '';
    teamId = (await createOwnedTeam(db, owner, 'Team')).id;
    await addTeamMember(db, { managerId: owner, teamId, personId: fixture.targetId });
    newcomerId = (
      await createManagedPerson(db, owner, {
        displayName: 'Newcomer',
        email: 'newcomer@example.test',
      })
    ).id;
  });

  function callTeam(actor: Actor, route: TeamRoute): request.Test {
    const server = api(app);
    const target = `/api/teams/${teamId}`;
    const sent = {
      list: () => server.get('/api/teams'),
      read: () => server.get(target),
      rename: () => server.patch(target).send({ name: 'Renamed' }),
      'add member': () => server.post(`${target}/members`).send({ personId: newcomerId }),
      'end membership': () => server.delete(`${target}/members/${fixture.targetId}`),
      create: () => server.post('/api/teams').send({ name: 'New' }),
    }[route]();
    return sent.set('Cookie', fixture.cookies[actor]).set('Origin', ORIGIN);
  }

  it.each(TEAM_ROWS)('$actor × $route → $outcome', async ({ actor, route, outcome }) => {
    const response = await callTeam(actor, route);

    if (outcome === 'listed' || outcome === 'not listed') {
      expect(response.status).toBe(200);
      const ids = (response.body as { id: string }[]).map((row) => row.id);
      expect(ids.includes(teamId)).toBe(outcome === 'listed');
      return;
    }
    expect(response.status).toBe(outcome);
    if (route === 'read' && outcome === 200) {
      const members = (response.body as { members: { personId: string }[] }).members;
      expect(members.map((member) => member.personId)).toEqual([fixture.targetId]);
    }
    if (route === 'add member' || route === 'end membership') {
      // A refused write leaves the members as they were.
      const owner = fixture.personIds.current ?? '';
      const members = (await listVisibleMembers(db, owner, teamId)).map((row) => row.personId);
      const expected = {
        'add member': outcome === 201 ? [newcomerId, fixture.targetId] : [fixture.targetId],
        'end membership': outcome === 204 ? [] : [fixture.targetId],
      }[route];
      expect(members.sort()).toEqual(expected.sort());
    }
  });

  it('previous × add the target to their own team → 404 (no longer their report)', async () => {
    const own = await api(app)
      .post('/api/teams')
      .send({ name: 'Own' })
      .set('Cookie', fixture.cookies.previous)
      .set('Origin', ORIGIN);
    const ownId = (own.body as { id: string }).id;
    // The 404 must come from the lost attachment, not from a team the caller does not own.
    expect(await findOwnedTeam(db, fixture.personIds.previous ?? '', ownId)).not.toBeNull();
    const response = await api(app)
      .post(`/api/teams/${ownId}/members`)
      .send({ personId: fixture.targetId })
      .set('Cookie', fixture.cookies.previous)
      .set('Origin', ORIGIN);
    expect(response.status).toBe(404);
  });

  it('current × hand over the target → their membership of the team ends', async () => {
    const handover = await call('current', 'hand over');
    expect(handover.status).toBe(204);
    const owner = fixture.personIds.current ?? '';
    expect(await listVisibleMembers(db, owner, teamId)).toEqual([]);
    expect((await callTeam('nPlus2', 'read')).status).toBe(404);
    const rows = (await db.select().from(teamMembership)).filter((row) => row.teamId === teamId);
    expect(rows.map((row) => row.endedAt === null)).toEqual([false]);
  });
});

// Notes of 1:1 arrive with a module; the right is here. `previous` wrote the note, then handed
// the target over to `current`: the note is archived.
const ONE_ON_ONE: { reader: Exclude<Actor, 'unlinked'>; sharing: boolean; readable: boolean }[] = [
  { reader: 'previous', sharing: false, readable: true },
  { reader: 'previous', sharing: true, readable: true },
  { reader: 'current', sharing: false, readable: false },
  { reader: 'current', sharing: true, readable: true },
  { reader: 'other', sharing: false, readable: false },
  { reader: 'other', sharing: true, readable: false },
  { reader: 'nPlus2', sharing: false, readable: false },
  { reader: 'nPlus2', sharing: true, readable: false },
];

describe('rights matrix: archived 1:1 notes written by the previous manager', () => {
  it.each(ONE_ON_ONE)(
    '$reader × sharing $sharing → readable $readable',
    async ({ reader, sharing, readable }) => {
      const readerId = fixture.personIds[reader] ?? '';
      const authorId = fixture.personIds.previous ?? '';
      expect(
        await canReadArchivedOneOnOne(db, sharing, {
          readerId,
          authorId,
          personId: fixture.targetId,
        }),
      ).toBe(readable);
    },
  );

  it('current × sharing true × author who never managed the target → readable false', async () => {
    expect(
      await canReadArchivedOneOnOne(db, true, {
        readerId: fixture.personIds.current ?? '',
        authorId: fixture.personIds.other ?? '',
        personId: fixture.targetId,
      }),
    ).toBe(false);
  });

  // Reads RightsService from the DI container of the in-process app.
  it.skipIf(blackBox)('reads the setting from ONE_ON_ONE_SHARING, off by default', async () => {
    const rights = required(app).get(RightsService);
    expect(
      await rights.canReadArchivedOneOnOne({
        readerId: fixture.personIds.current ?? '',
        authorId: fixture.personIds.previous ?? '',
        personId: fixture.targetId,
      }),
    ).toBe(false);
  });
});
