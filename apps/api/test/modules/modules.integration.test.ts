import { moduleRole, type Database } from '@bosco/db';
import { fixtureModule } from '@bosco/module-fixture';
import { MODULE_DATABASE, type ModuleDatabase } from '@bosco/module-sdk';
import type { INestApplication } from '@nestjs/common';
import { sql } from 'drizzle-orm';
import pg from 'pg';
import request from 'supertest';
import { afterAll, beforeAll, beforeEach, describe, expect, it } from 'vitest';

import { createApp } from '@/app.factory.js';
import { EnvValidationError } from '@/config/env.js';
import { startEnabledModules } from '@/modules/modules.module.js';
import { buildOpenapiDocument } from '@/openapi.js';

import { createMigratedDatabase } from '../auth/throwaway-database.js';
import { buildRightsFixture, type Actor, type RightsFixture } from '../rights/rights-fixture.js';

// The module framework, through the test-only fixture module: its routes sit behind the manager
// guard, the contract answers for the current manager only, its data lives in its own schema, and
// BOSCO_MODULES decides whether its routes exist at all.

type Route = 'list' | 'read';
type Outcome = 'listed' | 'not listed' | 200 | 403 | 404;

const NOT_MANAGER: Record<Route, Outcome> = { list: 'not listed', read: 404 };
const MATRIX: Record<Actor, Record<Route, Outcome>> = {
  current: { list: 'listed', read: 200 },
  previous: NOT_MANAGER,
  other: NOT_MANAGER,
  nPlus2: NOT_MANAGER,
  unlinked: { list: 403, read: 403 },
};
const ROWS = Object.entries(MATRIX).flatMap(([actor, routes]) =>
  Object.entries(routes).map(([route, outcome]) => ({
    actor: actor as Actor,
    route: route as Route,
    outcome,
  })),
);

let url: string;
let db: Database;
let drop: () => Promise<void>;
let fixture: RightsFixture;
const apps: INestApplication[] = [];

async function startApp(enabledModules: readonly string[]): Promise<INestApplication> {
  const app = await createApp({ registeredModules: [fixtureModule], enabledModules });
  apps.push(app);
  await startEnabledModules(app);
  return app;
}

beforeAll(async () => {
  ({ url, db, drop } = await createMigratedDatabase());
  process.env['DATABASE_URL'] = url;
});

afterAll(async () => {
  for (const app of apps) await app.close();
  await drop?.();
});

beforeEach(async () => {
  fixture = await buildRightsFixture(db);
});

describe('module enabled', () => {
  let app: INestApplication;
  beforeAll(async () => {
    app = await startApp(['fixture']);
  });

  it.each(ROWS)('contract: $actor × $route → $outcome', async ({ actor, route, outcome }) => {
    const path =
      route === 'list'
        ? '/api/modules/fixture/people'
        : `/api/modules/fixture/people/${fixture.targetId}`;
    const response = await request(app.getHttpServer())
      .get(path)
      .set('Cookie', fixture.cookies[actor]);
    if (outcome === 'listed' || outcome === 'not listed') {
      expect(response.status).toBe(200);
      const ids = (response.body as { id: string }[]).map((row) => row.id);
      expect(ids.includes(fixture.targetId)).toBe(outcome === 'listed');
      return;
    }
    expect(response.status).toBe(outcome);
    if (outcome === 200) {
      // No email, no attachment history: only what the contract promises.
      expect(response.body).toEqual({
        id: fixture.targetId,
        displayName: 'Target',
        managedSince: expect.any(String),
      });
    }
  });

  it('answers 401 without a session', async () => {
    const response = await request(app.getHttpServer()).get('/api/modules/fixture/people');
    expect(response.status).toBe(401);
  });

  it('finds no one for an id that is not a uuid', async () => {
    const response = await request(app.getHttpServer())
      .get('/api/modules/fixture/people/not-a-uuid')
      .set('Cookie', fixture.cookies.current);
    expect(response.status).toBe(404);
  });

  it('reads its own table, created by its migrations in its own schema', async () => {
    const owner = new pg.Client({ connectionString: moduleRole(url, 'fixture').connectionString });
    await owner.connect();
    try {
      await owner.query(`insert into module_fixture.item (label) values ('kept')`);
    } finally {
      await owner.end();
    }
    const response = await request(app.getHttpServer())
      .get('/api/modules/fixture/items')
      .set('Cookie', fixture.cookies.current);
    expect(response.status).toBe(200);
    expect(response.body).toEqual([{ label: 'kept' }]);
  });

  it('hands the module a database client that Postgres refuses core reads', async () => {
    const moduleDb = app.get<ModuleDatabase>(MODULE_DATABASE, { strict: false });
    await expect(moduleDb.execute(sql`select * from core.person`)).rejects.toMatchObject({
      cause: { code: '42501' },
    });
    await expect(moduleDb.execute(sql`reset role`)).resolves.toBeDefined();
    await expect(moduleDb.execute(sql`select * from core.person`)).rejects.toMatchObject({
      cause: { code: '42501' },
    });
  });
});

describe('module disabled', () => {
  it('answers 404 on its routes, then serves its kept rows again once re-enabled', async () => {
    const disabled = await startApp([]);
    for (const path of ['/api/modules/fixture/people', '/api/modules/fixture/items']) {
      const response = await request(disabled.getHttpServer())
        .get(path)
        .set('Cookie', fixture.cookies.current);
      expect(response.status).toBe(404);
    }
    const enabled = await startApp(['fixture']);
    const response = await request(enabled.getHttpServer())
      .get('/api/modules/fixture/items')
      .set('Cookie', fixture.cookies.current);
    expect(response.status).toBe(200);
    expect(response.body).toEqual([{ label: 'kept' }]);
  });
});

describe('BOSCO_MODULES', () => {
  it('refuses to start with a module name nobody registered', async () => {
    await expect(
      createApp({ registeredModules: [fixtureModule], enabledModules: ['nope'] }),
    ).rejects.toBeInstanceOf(EnvValidationError);
  });
});

describe('OpenAPI contract', () => {
  it('declares an enabled module route under /api/modules/<name>, behind the session', async () => {
    const app = await createApp({
      registeredModules: [fixtureModule],
      enabledModules: ['fixture'],
    });
    apps.push(app);
    const route = buildOpenapiDocument(app).paths['/api/modules/fixture/people']?.get;
    expect(route?.tags).toEqual(['module: fixture']);
    expect(route?.security).toEqual([{ cookie: [] }]);
    expect(Object.keys(route?.responses ?? {})).toEqual(expect.arrayContaining(['401', '403']));
  });
});
