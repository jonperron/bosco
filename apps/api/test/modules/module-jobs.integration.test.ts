import {
  createManagedPerson,
  handOverPerson,
  moduleRole,
  type Database,
  type PersonHandedOver,
} from '@bosco/db';
import {
  fixtureFailures,
  fixtureModule,
  fixtureRuns,
  type FixtureRun,
} from '@bosco/module-fixture';
import { Logger, type INestApplication } from '@nestjs/common';
import { sql } from 'drizzle-orm';
import pg from 'pg';
import { PgBoss } from 'pg-boss';
import request from 'supertest';
import { afterAll, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';

import { createApp } from '@/app.factory.js';
import { JOBS_SCHEMA, ModuleJobs, moduleQueue, type ModuleJob } from '@/modules/module-jobs.js';
import { startEnabledModules } from '@/modules/modules.module.js';

import { createMigratedDatabase } from '../auth/throwaway-database.js';
import { buildRightsFixture, type RightsFixture } from '../rights/rights-fixture.js';

// Core events and module jobs, through the test-only fixture module: delivered to enabled
// modules only, inside the core's transaction, and always with a contract bound to the manager
// the core recorded, never to an id the module put in the job's data.

const ORIGIN = 'http://localhost:3000';
const QUEUE = moduleQueue('fixture');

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

async function closeApp(app: INestApplication): Promise<void> {
  apps.splice(apps.indexOf(app), 1);
  await app.close();
}

async function waitFor<T>(find: () => T | undefined, timeoutMs = 20_000): Promise<T> {
  const deadline = Date.now() + timeoutMs;
  for (;;) {
    const found = find();
    if (found !== undefined) return found;
    if (Date.now() > deadline) throw new Error('waited in vain');
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
}

const runFor = (personId: string, kind: FixtureRun['kind']) => () =>
  fixtureRuns.find(
    (run) => run.kind === kind && (run.input as { personId?: unknown }).personId === personId,
  );

async function queuedFor(personId: string): Promise<{ state: string }[]> {
  const { rows } = await db.execute<{ state: string }>(
    sql`select state from ${sql.identifier(JOBS_SCHEMA)}.job
      where name = ${QUEUE} and data -> 'data' ->> 'personId' = ${personId}`,
  );
  return rows;
}

async function personOf(managerId: string, name: string): Promise<string> {
  const created = await createManagedPerson(db, managerId, {
    displayName: name,
    email: `${name.toLowerCase()}@example.test`,
  });
  return created.id;
}

const ids = (actor: 'current' | 'previous' | 'other'): string => {
  const id = fixture.personIds[actor];
  if (id === null) throw new Error(`${actor} has no person`);
  return id;
};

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
  fixtureRuns.length = 0;
  fixtureFailures.remaining = 0;
});

describe('module enabled', () => {
  let app: INestApplication;
  beforeAll(async () => {
    app = await startApp(['fixture']);
  });
  afterAll(async () => {
    await closeApp(app);
  });

  it('delivers person.handed-over once committed, with the previous manager contract', async () => {
    const kept = await personOf(ids('current'), 'Kept');
    const response = await request(app.getHttpServer())
      .post(`/api/people/${fixture.targetId}/handover`)
      .set('Cookie', fixture.cookies.current)
      .set('Origin', ORIGIN)
      .send({ toManagerEmail: 'other@example.test' });
    expect(response.status).toBe(204);
    const run = await waitFor(runFor(fixture.targetId, 'event'));
    expect(run.input).toEqual({
      personId: fixture.targetId,
      previousManagerId: ids('current'),
      newManagerId: ids('other'),
    });
    // The previous manager's contract: their other people, and no longer the person handed over.
    expect(run.listed).toEqual([kept]);
    expect(run.found).toBeNull();
  });

  it('queues nothing for a handover that rolls back', async () => {
    const jobs = app.get(ModuleJobs);
    const publish = (tx: Parameters<ModuleJobs['publish']>[0], event: PersonHandedOver) =>
      jobs.publish(tx, 'person.handed-over', event);
    await expect(
      handOverPerson(
        db,
        {
          personId: fixture.targetId,
          fromManagerId: ids('current'),
          toManagerEmail: 'other@example.test',
        },
        async (tx, event) => {
          await publish(tx, event);
          expect(await queuedFor(fixture.targetId)).toHaveLength(0);
          throw new Error('rolled back after the publish');
        },
      ),
    ).rejects.toThrow('rolled back after the publish');
    expect(await queuedFor(fixture.targetId)).toEqual([]);
    // The same publish, committed, queues the event.
    await handOverPerson(
      db,
      {
        personId: fixture.targetId,
        fromManagerId: ids('current'),
        toManagerEmail: 'other@example.test',
      },
      publish,
    );
    expect(await queuedFor(fixture.targetId)).toHaveLength(1);
  });

  it('runs a job with the queuing manager contract, whatever its data claims', async () => {
    const queued = await request(app.getHttpServer())
      .post(`/api/modules/fixture/jobs/${fixture.targetId}?claim=${ids('current')}`)
      .set('Cookie', fixture.cookies.previous)
      .set('Origin', ORIGIN);
    expect(queued.status).toBe(201);
    const run = await waitFor(runFor(fixture.targetId, 'job'));
    expect(run.input).toEqual({ personId: fixture.targetId, managerId: ids('current') });
    expect(run.listed).not.toContain(fixture.targetId);
    expect(run.found).toBeNull();

    fixtureRuns.length = 0;
    await request(app.getHttpServer())
      .post(`/api/modules/fixture/jobs/${fixture.targetId}`)
      .set('Cookie', fixture.cookies.current)
      .set('Origin', ORIGIN)
      .expect(201);
    expect((await waitFor(runFor(fixture.targetId, 'job'))).found).toBe(fixture.targetId);
  });

  it('retries a failed job and logs the failure', async () => {
    const warn = vi.spyOn(Logger.prototype, 'warn');
    fixtureFailures.remaining = 1;
    await request(app.getHttpServer())
      .post(`/api/modules/fixture/jobs/${fixture.targetId}`)
      .set('Cookie', fixture.cookies.current)
      .set('Origin', ORIGIN)
      .expect(201);
    await waitFor(runFor(fixture.targetId, 'job'), 30_000);
    expect(warn).toHaveBeenCalledWith(expect.stringMatching(/fixture.*record.*will retry/));
    warn.mockRestore();
  }, 40_000);

  it('refuses a job the manifest does not declare', async () => {
    const jobs = app.get(ModuleJobs);
    await expect(jobs.enqueue('fixture', ids('current'), 'undeclared', {})).rejects.toThrow(
      /undeclared/,
    );
    // Inherited object keys are not declared jobs either.
    await expect(jobs.enqueue('fixture', ids('current'), 'constructor', {})).rejects.toThrow(
      /declares no job "constructor"/,
    );
  });

  it('keeps the job tables out of the module role reach', async () => {
    const owner = new pg.Client({ connectionString: moduleRole(url, 'fixture').connectionString });
    await owner.connect();
    try {
      await expect(owner.query(`select * from ${JOBS_SCHEMA}.job`)).rejects.toMatchObject({
        code: '42501',
      });
    } finally {
      await owner.end();
    }
  });
});

describe('module disabled', () => {
  it('gets no event, and runs its queued jobs again once re-enabled', async () => {
    // A job the module queued while enabled, still waiting when it was disabled.
    const boss = new PgBoss({ connectionString: url, schema: JOBS_SCHEMA, supervise: false });
    await boss.start();
    const waiting: ModuleJob = {
      kind: 'job',
      name: 'record',
      managerId: ids('current'),
      data: { personId: fixture.targetId },
    };
    try {
      await boss.send(QUEUE, waiting);
    } finally {
      await boss.stop({ graceful: false });
    }

    const disabled = await startApp([]);
    const moved = await personOf(ids('current'), 'Moved');
    await request(disabled.getHttpServer())
      .post(`/api/people/${moved}/handover`)
      .set('Cookie', fixture.cookies.current)
      .set('Origin', ORIGIN)
      .send({ toManagerEmail: 'other@example.test' })
      .expect(204);
    await new Promise((resolve) => setTimeout(resolve, 3_000));
    expect(await queuedFor(moved)).toEqual([]);
    expect(await queuedFor(fixture.targetId)).toEqual([{ state: 'created' }]);
    expect(fixtureRuns).toEqual([]);
    await closeApp(disabled);

    await startApp(['fixture']);
    const run = await waitFor(runFor(fixture.targetId, 'job'));
    expect(run.found).toBe(fixture.targetId);
  }, 40_000);
});
