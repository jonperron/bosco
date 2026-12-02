import type { Database } from '@bosco/db';
import { careerModule } from '@bosco/module-career';
import type { INestApplication } from '@nestjs/common';
import { sql } from 'drizzle-orm';
import request from 'supertest';
import { afterAll, beforeAll, beforeEach, describe, expect, it } from 'vitest';

import { api, blackBox, type AppUnderTest } from '../api-target.js';

import { createApp } from '@/app.factory.js';
import { startEnabledModules } from '@/modules/modules.module.js';

import { createMigratedDatabase } from '../auth/throwaway-database.js';
import { buildRightsFixture, type Actor, type RightsFixture } from '../rights/rights-fixture.js';

// Career module, slice 6: the career section of a person's profile. It stores nothing: it counts
// the person's 1:1s, objectives and training items and lists the objectives they completed.
// Every name below is fictitious (example.test).

const ORIGIN = 'http://localhost:3000';
const BASE = '/api/modules/career';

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

function as(app: AppUnderTest, actor: Actor | 'anonymous') {
  const server = api(app);
  const cookie = actor === 'anonymous' ? [] : [fixture.cookies[actor]];
  return {
    get: (route: string) => server.get(`${BASE}${route}`).set('Cookie', cookie),
    post: (route: string, body: object) =>
      server.post(`${BASE}${route}`).set('Cookie', cookie).set('Origin', ORIGIN).send(body),
  };
}

const profile = () => `/people/${fixture.targetId}/profile`;

async function created(response: Promise<request.Response>): Promise<string> {
  const answer = await response;
  expect(answer.status).toBe(201);
  return (answer.body as { id: string }).id;
}

/** Two 1:1s, three objectives over two years (two done), one training item. */
async function seed(app: AppUnderTest): Promise<void> {
  const client = as(app, 'current');
  const person = `/people/${fixture.targetId}`;
  for (const scheduledAt of ['2026-10-01T09:00:00.000Z', '2026-11-01T09:00:00.000Z']) {
    await created(client.post(`${person}/one-on-ones`, { scheduledAt }));
  }
  await created(client.post(`${person}/objectives`, { year: 2025, title: 'Ship the importer' }));
  await created(
    client.post(`${person}/objectives`, { year: 2026, title: 'Mentor a joiner', status: 'done' }),
  );
  await created(client.post(`${person}/objectives`, { year: 2026, title: 'Lead the rewrite' }));
  await created(
    client.post(`${person}/objectives`, {
      year: 2026,
      title: 'Kept for next year',
      status: 'carried_over',
    }),
  );
  await created(
    client.post(`${person}/training-items`, {
      year: 2026,
      title: 'Distributed systems course',
      type: 'course',
      status: 'planned',
      costCents: null,
    }),
  );
}

beforeAll(async () => {
  let url: string;
  ({ url, db, drop } = await createMigratedDatabase());
  process.env['DATABASE_URL'] = url;
});

afterAll(async () => {
  for (const app of apps) await app.close();
  await drop?.();
});

describe('career profile of a person', () => {
  let app: AppUnderTest;
  beforeAll(async () => {
    app = await startApp(['career']);
  });
  beforeEach(async () => {
    fixture = await buildRightsFixture(db);
    await seed(app);
  });

  const ROWS = [
    { actor: 'current' as const, status: 200 },
    // previous managed the target before current: the profile follows the person.
    { actor: 'previous' as const, status: 404 },
    { actor: 'other' as const, status: 404 },
    { actor: 'nPlus2' as const, status: 404 },
    { actor: 'unlinked' as const, status: 403 },
    { actor: 'anonymous' as const, status: 401 },
  ];

  it.each(ROWS)('$actor → $status', async ({ actor, status }) => {
    expect((await as(app, actor).get(profile())).status).toBe(status);
  });

  it('counts the records and lists the objectives done, newest first', async () => {
    const answer = await as(app, 'current').get(profile());
    expect(answer.status).toBe(200);
    expect(answer.body).toEqual({
      counts: { oneOnOnes: 2, objectives: 4, trainingItems: 1 },
      history: [
        {
          kind: 'objective_done',
          on: expect.stringMatching(/^\d{4}-\d{2}-\d{2}$/),
          title: 'Mentor a joiner',
          year: 2026,
        },
      ],
    });
  });

  it('orders the history newest first, then by title, and serves at most 50 lines', async () => {
    const client = as(app, 'current');
    const person = `/people/${fixture.targetId}`;
    for (const title of ['Older one', 'Another older one']) {
      await created(client.post(`${person}/objectives`, { year: 2025, title, status: 'done' }));
    }
    await db.execute(sql`
      UPDATE module_career.objective SET closed_on = '2025-06-01'
        WHERE person_id = ${fixture.targetId} AND title IN ('Older one', 'Another older one')
    `);
    const answer = await client.get(profile());
    const titles = (answer.body as { history: { title: string }[] }).history.map(
      (line) => line.title,
    );
    expect(titles).toEqual(['Mentor a joiner', 'Another older one', 'Older one']);
    await db.execute(sql`
      INSERT INTO module_career.objective (id, person_id, year, title, status, closed_on)
        SELECT gen_random_uuid(), ${fixture.targetId}, 2024, 'Bulk ' || n, 'done', '2024-01-01'
        FROM generate_series(1, 60) AS n
    `);
    const capped = await client.get(profile());
    const body = capped.body as { counts: { objectives: number }; history: unknown[] };
    expect(body.history).toHaveLength(50);
    expect(body.counts.objectives).toBe(66);
  });

  it('answers zeros and no history for a person with no career data', async () => {
    fixture = await buildRightsFixture(db);
    const answer = await as(app, 'current').get(profile());
    expect(answer.body).toEqual({
      counts: { oneOnOnes: 0, objectives: 0, trainingItems: 0 },
      history: [],
    });
  });

  it('answers 400 on an id that is not a uuid', async () => {
    expect((await as(app, 'current').get('/people/not-a-uuid/profile')).status).toBe(400);
  });
});

// Restarts the in-process app with the module disabled, then enabled again.
describe.skipIf(blackBox)('module disabled', () => {
  it('answers 404', async () => {
    await startApp(['career']);
    fixture = await buildRightsFixture(db);
    const disabled = await startApp([]);
    expect((await as(disabled, 'current').get(profile())).status).toBe(404);
  });
});
