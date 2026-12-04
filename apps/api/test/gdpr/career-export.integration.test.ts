import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';

import { generateMasterKey } from '@bosco/crypto';
import { careerModule } from '@bosco/module-career';
import { exampleNotesModule } from '@bosco/module-example-notes';
import type request from 'supertest';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';

import { api, inProcess, type AppUnderTest } from '../api-target.js';

import { createApp } from '@/app.factory.js';
import { startEnabledModules } from '@/modules/modules.module.js';

import { createMigratedDatabase } from '../auth/throwaway-database.js';
import { buildRightsFixture, type RightsFixture } from '../rights/rights-fixture.js';

// One person with a record in every career section, exported, compared with a snapshot written
// by the Nest run: the Rust API (black-box run, lot R5 step 4c) must give the same document.
// Ids and run times become placeholders. Every name below is fictitious.

const ORIGIN = 'http://localhost:3000';
const BASE = '/api/modules/career';
// Ids also sit inside strings (audit purposes).
const UUID = /[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/g;
// Written by the run, not by the requests: `2026-...T...Z` at millisecond precision.
const RUN_TIME = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.\d{3}Z$/;
const REQUESTED_TIMES = new Set(['2026-11-30T09:00:00.000Z']);

let drop: () => Promise<void>;
let keyDir: string;
let fixture: RightsFixture;
let app: AppUnderTest;

function as() {
  const server = api(app);
  const cookie = [fixture.cookies.current];
  return {
    post: (route: string, body: object = {}) =>
      server.post(`${BASE}${route}`).set('Cookie', cookie).set('Origin', ORIGIN).send(body),
    patch: (route: string, body: object) =>
      server.patch(`${BASE}${route}`).set('Cookie', cookie).set('Origin', ORIGIN).send(body),
    put: (route: string, body: object = {}) =>
      server.put(`${BASE}${route}`).set('Cookie', cookie).set('Origin', ORIGIN).send(body),
  };
}

function created(response: request.Response, status = 201): string {
  expect(response.status, JSON.stringify(response.body)).toBe(status);
  return (response.body as { id: string }).id;
}

const sortedKeys = (value: unknown): unknown => {
  if (Array.isArray(value)) return value.map(sortedKeys);
  if (value === null || typeof value !== 'object') return value;
  const fields = value as Record<string, unknown>;
  return Object.fromEntries(
    Object.keys(fields)
      .sort()
      .map((key) => [key, sortedKeys(fields[key])]),
  );
};

/** A row's content, keys sorted, every id and time blanked: what arrays are sorted on. */
const blanked = (value: unknown) =>
  JSON.stringify(sortedKeys(value))
    .replace(UUID, '<id>')
    .replace(/\d{4}-\d{2}-\d{2}T[\d:.]+Z/g, '<time>');

/**
 * Keys sorted; each id becomes `<id N>` in order of first appearance; run times `<time>`.
 * Arrays are sorted on their blanked rows first: both servers order rows by random ids
 * (`order by id`), which would otherwise number the placeholders differently on each run.
 */
function normalise(document: unknown): unknown {
  const ids = new Map<string, string>();
  const walk = (value: unknown): unknown => {
    if (Array.isArray(value)) {
      const keyed = value.map((row) => ({ key: blanked(row), row }));
      keyed.sort((left, right) => left.key.localeCompare(right.key));
      return keyed.map(({ row }) => walk(row));
    }
    if (value !== null && typeof value === 'object') {
      return Object.fromEntries(
        Object.keys(value)
          .sort()
          .map((key) => [key, walk((value as Record<string, unknown>)[key])]),
      );
    }
    if (typeof value === 'string' && value.match(UUID)) {
      return value.replace(UUID, (id) => {
        if (!ids.has(id)) ids.set(id, `<id ${ids.size}>`);
        return ids.get(id) ?? id;
      });
    }
    if (typeof value === 'string' && RUN_TIME.test(value) && !REQUESTED_TIMES.has(value)) {
      return '<time>';
    }
    // A date the server sets to the day of the run (an objective's setOn).
    if (value === new Date().toISOString().slice(0, 10)) return '<today>';
    return value;
  };
  return walk(document);
}

async function seed(): Promise<void> {
  const client = as();
  const person = `/people/${fixture.targetId}`;
  const key = await api(app)
    .post('/api/manager-key')
    .set('Cookie', fixture.cookies.current)
    .set('Origin', ORIGIN);
  expect(key.status).toBe(204);

  const oneOnOne = created(
    await client.post(`${person}/one-on-ones`, { scheduledAt: '2026-11-30T09:00:00.000Z' }),
  );
  const notes = { privateNotes: 'Private notes', sharedSummary: 'Summary to send' };
  expect((await client.patch(`/one-on-ones/${oneOnOne}`, notes)).status).toBe(204);
  created(await client.post(`/one-on-ones/${oneOnOne}/agenda`, { text: 'Feedback' }));
  created(await client.post(`/one-on-ones/${oneOnOne}/action-items`, { text: 'Book a course' }));

  const objective = created(
    await client.post(`${person}/objectives`, {
      year: 2026,
      title: 'Lead the search rewrite',
      dueOn: '2026-12-15',
    }),
  );
  created(await client.post(`/objectives/${objective}/key-results`, { text: 'Ship the index' }));
  expect((await client.put(`/objectives/${objective}/one-on-ones/${oneOnOne}`)).status).toBe(204);

  const pathId = created(await client.post('/career-paths', { name: 'Engineering' }));
  const junior = created(await client.post(`/career-paths/${pathId}/levels`, { name: 'Jr' }));
  const senior = created(await client.post(`/career-paths/${pathId}/levels`, { name: 'Sr' }));
  const design = created(
    await client.post(`/career-paths/${pathId}/competencies`, { name: 'System design' }),
  );
  const cell = await client.put(`/career-paths/${pathId}/cells/${senior}/${design}`, {
    expectedLevel: 4,
    description: 'Designs a whole area.',
  });
  expect(cell.status).toBe(200);
  const assessed = await client.put(`${person}/assessments/${design}`, {
    selfLevel: 2,
    managerLevel: 3,
    assessedOn: '2026-11-30',
  });
  expect(assessed.status).toBe(200);
  // Placement, a skill to grow, a training item and an agenda item, in one save.
  const saved = await client.post(`${person}/plan-builder`, {
    pathId,
    currentLevelId: junior,
    targetLevelId: senior,
    targetDate: '2027-06-30',
    competencyIds: [design],
    trainingItems: [
      { year: 2026, title: 'Architecture course', type: 'course', status: 'planned' },
    ],
    agendaText: 'Agree the growth plan',
  });
  expect(saved.status, JSON.stringify(saved.body)).toBe(201);
}

beforeAll(async () => {
  const database = await createMigratedDatabase();
  drop = database.drop;
  process.env['DATABASE_URL'] = database.url;
  keyDir = mkdtempSync(path.join(tmpdir(), 'bosco-career-export-key-'));
  const keyFile = path.join(keyDir, 'master-key');
  writeFileSync(keyFile, Buffer.from(await generateMasterKey()).toString('base64'));
  process.env['BOSCO_MASTER_KEY_FILE'] = keyFile;
  app = await inProcess(async () => {
    // The modules a built server enables (BOSCO_MODULES=career,example-notes).
    const built = await createApp({
      registeredModules: [careerModule, exampleNotesModule],
      enabledModules: ['career', 'example-notes'],
    });
    await startEnabledModules(built);
    return built;
  });
  fixture = await buildRightsFixture(database.db);
  await seed();
});

afterAll(async () => {
  await app?.close();
  await drop?.();
  delete process.env['BOSCO_MASTER_KEY_FILE'];
  if (keyDir) rmSync(keyDir, { recursive: true, force: true });
});

describe('GDPR export with a record in every career section', () => {
  it('gives the documents the Nest run wrote', async () => {
    // The person's records, and the manager's own export with their edit traces (paths).
    const exports: Record<string, unknown> = {};
    const filled = new Set<string>();
    for (const [name, id] of [
      ['person', fixture.targetId],
      ['manager', fixture.personIds.current ?? ''],
    ] as const) {
      const exported = await api(app)
        .get(`/api/people/${id}/export`)
        .set('Cookie', fixture.cookies.current);
      expect(exported.status, name).toBe(200);
      exports[name] = exported.body;
      const career = (exported.body as { modules: { career: Record<string, unknown> } }).modules
        .career;
      for (const [section, rows] of Object.entries(career)) {
        if (rows !== null && (!Array.isArray(rows) || rows.length > 0)) filled.add(section);
      }
    }
    // Not an empty snapshot: every section holds a record in one of them.
    expect([...filled].sort()).toEqual([
      'assessments',
      'cells',
      'competencies',
      'levels',
      'objectives',
      'oneOnOnes',
      'paths',
      'placement',
      'skillsToGrow',
      'trainingItems',
    ]);
    await expect(`${JSON.stringify(normalise(exports), null, 2)}\n`).toMatchFileSnapshot(
      './__snapshots__/career-export.json',
    );
  });
});
