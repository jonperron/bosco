import { isManagedBy, type Database } from '@bosco/db';
import type { INestApplication } from '@nestjs/common';
import request from 'supertest';
import { afterAll, beforeAll, beforeEach, describe, expect, it } from 'vitest';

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

type Route = 'list' | 'read' | 'update' | 'hand over' | 'create';
type Outcome = 'listed' | 'not listed' | 201 | 200 | 204 | 403 | 404;

const NOT_MANAGER: Record<Route, Outcome> = {
  list: 'not listed',
  read: 404,
  update: 404,
  'hand over': 404,
  create: 201,
};

const MATRIX: Record<Actor, Record<Route, Outcome>> = {
  current: { list: 'listed', read: 200, update: 200, 'hand over': 204, create: 201 },
  previous: NOT_MANAGER,
  other: NOT_MANAGER,
  nPlus2: NOT_MANAGER,
  unlinked: { list: 403, read: 403, update: 403, 'hand over': 403, create: 403 },
};

const ROWS = Object.entries(MATRIX).flatMap(([actor, routes]) =>
  Object.entries(routes).map(([route, outcome]) => ({
    actor: actor as Actor,
    route: route as Route,
    outcome,
  })),
);

let app: INestApplication;
let db: Database;
let drop: () => Promise<void>;
let fixture: RightsFixture;

beforeAll(async () => {
  const database = await createMigratedDatabase();
  db = database.db;
  drop = database.drop;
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

function call(actor: Actor, route: Route): request.Test {
  const server = request(app.getHttpServer());
  const target = `/api/people/${fixture.targetId}`;
  const sent = {
    list: () => server.get('/api/people'),
    read: () => server.get(target),
    update: () => server.patch(target).send({ displayName: 'Renamed' }),
    'hand over': () =>
      server.post(`${target}/handover`).send({ toManagerId: fixture.personIds.nPlus2 }),
    create: () =>
      server.post('/api/people').send({ displayName: 'New', email: 'new@example.test' }),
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
    if (route === 'hand over') {
      // A refused handover leaves the target with its manager.
      const current = fixture.personIds.current ?? '';
      expect(await isManagedBy(db, fixture.targetId, current)).toBe(outcome !== 204);
    }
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

  it('reads the setting from ONE_ON_ONE_SHARING, off by default', async () => {
    const rights = app.get(RightsService);
    expect(
      await rights.canReadArchivedOneOnOne({
        readerId: fixture.personIds.current ?? '',
        authorId: fixture.personIds.previous ?? '',
        personId: fixture.targetId,
      }),
    ).toBe(false);
  });
});
