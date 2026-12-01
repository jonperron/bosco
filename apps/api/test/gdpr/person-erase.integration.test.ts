import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';

import { generateMasterKey } from '@bosco/crypto';
import {
  account,
  addTeamMember,
  auditLog,
  createOwnedTeam,
  managerAttachment,
  managerKey,
  moduleRole,
  person,
  session,
  setUpModules,
  team,
  teamMembership,
  type Database,
} from '@bosco/db';
import { careerModule } from '@bosco/module-career';
import { exampleNotesModule } from '@bosco/module-example-notes';
import { fixtureModule } from '@bosco/module-fixture';
import type { ModuleManifest } from '@bosco/module-sdk';
import type { INestApplication } from '@nestjs/common';
import { eq, or } from 'drizzle-orm';
import pg from 'pg';
import request from 'supertest';
import { afterAll, beforeAll, beforeEach, describe, expect, it } from 'vitest';

import { createApp } from '@/app.factory.js';
import { ManagerKeysService } from '@/crypto/manager-keys.service.js';
import { startEnabledModules } from '@/modules/modules.module.js';

import { createMigratedDatabase } from '../auth/throwaway-database.js';
import { buildRightsFixture, type Actor, type RightsFixture } from '../rights/rights-fixture.js';

// GDPR erasure of one person (lot 8): their current manager, or the person themselves once they
// manage no one, deletes every row naming them, in the core and in every registered module,
// enabled or not; an erase audit entry stays. Career is registered but disabled, like the fixture.

const ORIGIN = 'http://localhost:3000';

// The fixture module is registered but disabled: its schema exists (set up once), it gets no
// routes. Its erase can be told to fail once, to prove a retry completes.
let failFixtureOnce = false;
const disabledFixture: ModuleManifest = {
  ...fixtureModule,
  gdprErase: async (personId, moduleDb) => {
    if (failFixtureOnce) {
      failFixtureOnce = false;
      throw new Error('simulated module failure');
    }
    await fixtureModule.gdprErase?.(personId, moduleDb);
  },
};
// Registered, never enabled, never set up: the erasure skips it.
const neverSetUp: ModuleManifest = {
  ...fixtureModule,
  name: 'never-set-up',
  gdprErase: () => Promise.reject(new Error('a module never set up must be skipped')),
};

let url: string;
let db: Database;
let drop: () => Promise<void>;
let off: INestApplication;
let on: INestApplication;
let fixture: RightsFixture;
let keyDir: string;

const personOf = (actor: Actor): string => {
  const id = fixture.personIds[actor];
  if (id === null) throw new Error(`${actor} has no person`);
  return id;
};

const server = (app: INestApplication = off) => request(app.getHttpServer());

const eraseAs = (actor: Actor, personId: string) =>
  server()
    .delete(`/api/people/${personId}`)
    .set('Cookie', fixture.cookies[actor])
    .set('Origin', ORIGIN);

const write = (actor: Actor, route: string, body: object) =>
  server().post(route).set('Cookie', fixture.cookies[actor]).set('Origin', ORIGIN).send(body);

const addNote = (actor: Actor, personId: string, text: string) =>
  write(actor, `/api/modules/example-notes/people/${personId}/notes`, { text }).expect(201);

async function newPerson(actor: Actor, name: string): Promise<string> {
  const response = await write(actor, '/api/people', {
    displayName: name,
    email: `${name.toLowerCase()}@example.test`,
  }).expect(201);
  return (response.body as { id: string }).id;
}

async function asModule(name: string, query: string, values: unknown[] = []) {
  const client = new pg.Client({ connectionString: moduleRole(url, name).connectionString });
  await client.connect();
  try {
    return (await client.query(query, values)).rows as unknown[];
  } finally {
    await client.end();
  }
}

const notesNaming = (id: string) =>
  asModule('example-notes', 'select id from note where person_id = $1 or author_manager_id = $1', [
    id,
  ]);
const fixtureNotesOf = (id: string) =>
  asModule('fixture', 'select id from note where person_id = $1', [id]);

/** Every core row with a foreign key to the person, table by table. */
async function coreRowsNaming(id: string): Promise<Record<string, number>> {
  const count = async (rows: Promise<unknown[]>) => (await rows).length;
  return {
    person: await count(db.select().from(person).where(eq(person.id, id))),
    account: await count(db.select().from(account).where(eq(account.personId, id))),
    managerAttachment: await count(
      db
        .select()
        .from(managerAttachment)
        .where(or(eq(managerAttachment.personId, id), eq(managerAttachment.managerId, id))),
    ),
    teamMembership: await count(
      db.select().from(teamMembership).where(eq(teamMembership.personId, id)),
    ),
    team: await count(db.select().from(team).where(eq(team.managerPersonId, id))),
    managerKey: await count(db.select().from(managerKey).where(eq(managerKey.managerPersonId, id))),
  };
}
const NONE = {
  person: 0,
  account: 0,
  managerAttachment: 0,
  teamMembership: 0,
  team: 0,
  managerKey: 0,
};

async function startApp(sharing: boolean): Promise<INestApplication> {
  process.env['ONE_ON_ONE_SHARING'] = String(sharing);
  try {
    const app = await createApp({
      registeredModules: [exampleNotesModule, disabledFixture, careerModule, neverSetUp],
      enabledModules: ['example-notes'],
    });
    await startEnabledModules(app);
    return app;
  } finally {
    delete process.env['ONE_ON_ONE_SHARING'];
  }
}

beforeAll(async () => {
  ({ url, db, drop } = await createMigratedDatabase());
  process.env['DATABASE_URL'] = url;
  keyDir = mkdtempSync(path.join(tmpdir(), 'bosco-erase-key-'));
  const keyFile = path.join(keyDir, 'master-key');
  writeFileSync(keyFile, Buffer.from(await generateMasterKey()).toString('base64'));
  process.env['BOSCO_MASTER_KEY_FILE'] = keyFile;
  await setUpModules(db, url, [fixtureModule, careerModule]);
  off = await startApp(false);
  on = await startApp(true);
});

afterAll(async () => {
  await off?.close();
  await on?.close();
  await drop?.();
  delete process.env['BOSCO_MASTER_KEY_FILE'];
  if (keyDir) rmSync(keyDir, { recursive: true, force: true });
});

beforeEach(async () => {
  await asModule('example-notes', 'delete from note');
  await asModule('fixture', 'delete from note');
  for (const table of ['training_item', 'skill_to_grow', 'assessment', 'career_placement']) {
    await asModule('career', `delete from ${table}`);
  }
  await asModule('career', 'delete from team_budget');
  await asModule('career', 'delete from career_path');
  await asModule('career', 'delete from one_on_one');
  await asModule('career', 'delete from objective');
  fixture = await buildRightsFixture(db);
  await db.delete(auditLog);
  const keys = off.get(ManagerKeysService);
  for (const actor of ['previous', 'current', 'other', 'nPlus2'] as const) {
    await keys.create(personOf(actor));
  }
});

describe('DELETE /api/people/:id', () => {
  const MATRIX: [Actor, 'target' | 'self' | 'current', number][] = [
    ['current', 'target', 204],
    ['previous', 'target', 404],
    ['other', 'target', 404],
    ['nPlus2', 'target', 404],
    ['unlinked', 'target', 403],
    ['other', 'self', 204],
    // current manages the target: no self-erasure, and no erasure by their own manager either.
    ['current', 'self', 409],
    ['nPlus2', 'current', 409],
  ];

  it.each(MATRIX)('rights: %s erases %s → %i', async (actor, whom, status) => {
    const subject =
      whom === 'target' ? fixture.targetId : whom === 'self' ? personOf(actor) : personOf(whom);
    const response = await eraseAs(actor, subject);
    expect(response.status).toBe(status);
    if (status === 409) expect(response.body).toMatchObject({ code: 'still_manages' });
    const erased = (await db.select().from(person).where(eq(person.id, subject))).length === 0;
    expect(erased).toBe(status === 204);
    const entries = await db.select().from(auditLog).where(eq(auditLog.action, 'erase'));
    expect(entries).toHaveLength(status === 204 ? 1 : 0);
  });

  it('answers 403 without the Origin of the app', async () => {
    const response = await server()
      .delete(`/api/people/${fixture.targetId}`)
      .set('Cookie', fixture.cookies.current);
    expect(response.status).toBe(403);
  });

  it('answers 404 for a person who does not exist', async () => {
    expect((await eraseAs('current', '00000000-0000-4000-8000-000000000000')).status).toBe(404);
  });

  it('deletes every row naming the person, core and modules, enabled or not', async () => {
    const current = personOf('current');
    const owned = await createOwnedTeam(db, current, 'Platform');
    await addTeamMember(db, { managerId: current, teamId: owned.id, personId: fixture.targetId });
    await addNote('current', fixture.targetId, 'about the target');
    await asModule(
      'fixture',
      'insert into note (person_id, purpose, ciphertext) values ($1, $2, $3)',
      [fixture.targetId, 'note:1', Buffer.from('opaque')],
    );

    expect((await eraseAs('current', fixture.targetId)).status).toBe(204);

    expect(await coreRowsNaming(fixture.targetId)).toEqual(NONE);
    expect(await notesNaming(fixture.targetId)).toEqual([]);
    expect(await fixtureNotesOf(fixture.targetId)).toEqual([]);
    const audit = await db.select().from(auditLog).where(eq(auditLog.action, 'erase'));
    expect(audit).toMatchObject([{ actorPersonId: current, subjectPersonId: fixture.targetId }]);
    const cookie = fixture.cookies.current;
    expect(
      (await server().get(`/api/people/${fixture.targetId}`).set('Cookie', cookie)).status,
    ).toBe(404);
    expect(
      (await server().get(`/api/people/${fixture.targetId}/export`).set('Cookie', cookie)).status,
    ).toBe(404);
    const people = await server().get('/api/people').set('Cookie', cookie).expect(200);
    expect(people.body).toEqual([]);
    const teams = await server().get('/api/teams').set('Cookie', cookie).expect(200);
    expect(JSON.stringify(teams.body)).not.toContain(fixture.targetId);
    // The current manager keeps everything of their own.
    expect((await coreRowsNaming(current)).managerKey).toBe(1);
  });

  it('erases a manager who asks for it, and signs them out', async () => {
    const other = personOf('other');
    // Sam: other's report once, handed over to current; other's note on Sam is archived.
    const sam = await newPerson('other', 'Sam');
    await addNote('other', sam, 'written by other');
    await write('other', `/api/people/${sam}/handover`, {
      toManagerEmail: 'current@example.test',
    }).expect(204);
    await createOwnedTeam(db, other, 'Empty team');

    const response = await eraseAs('other', other);
    expect(response.status).toBe(204);
    expect(String(response.headers['set-cookie'])).toMatch(/__Host-bosco_session=;/);

    expect(await coreRowsNaming(other)).toEqual(NONE);
    expect(await notesNaming(other)).toEqual([]);
    expect(await db.select().from(session)).toHaveLength(4);
    const me = await server().get('/api/auth/me').set('Cookie', fixture.cookies.other);
    expect(me.status).toBe(401);
    // Sam stays, managed by current; only the history row naming other is gone.
    const samRows = await db
      .select()
      .from(managerAttachment)
      .where(eq(managerAttachment.personId, sam));
    expect(samRows).toMatchObject([{ managerId: personOf('current'), endedAt: null }]);
    const audit = await db.select().from(auditLog).where(eq(auditLog.action, 'erase'));
    expect(audit).toMatchObject([{ actorPersonId: other, subjectPersonId: other }]);
  });

  it('keeps the career paths an erased manager edited, with no editor named', async () => {
    const other = personOf('other');
    const current = personOf('current');
    const paths = ['00000000-0000-4000-8000-0000000000a1', '00000000-0000-4000-8000-0000000000a2'];
    await asModule(
      'career',
      `insert into career_path (id, name, edited_by, edited_at)
       values ($1, 'Engineering', $3, now()), ($2, 'Product', $4, now())`,
      [...paths, other, current],
    );
    await asModule(
      'career',
      `insert into career_level (id, path_id, position, name, edited_by, edited_at)
       values ('00000000-0000-4000-8000-0000000000b1', $1, 0, 'Senior', $2, now())`,
      [paths[1], other],
    );
    await asModule(
      'career',
      `insert into career_competency (id, path_id, position, name, edited_by, edited_at)
       values ('00000000-0000-4000-8000-0000000000c1', $1, 0, 'Testing', $2, now())`,
      [paths[1], other],
    );
    await asModule(
      'career',
      `insert into career_expectation
         (id, level_id, competency_id, expected_level, description, edited_by, edited_at)
       values ('00000000-0000-4000-8000-0000000000d1', '00000000-0000-4000-8000-0000000000b1',
         '00000000-0000-4000-8000-0000000000c1', 3, 'Writes tests', $1, now())`,
      [other],
    );

    expect((await eraseAs('other', other)).status).toBe(204);

    const editors = (table: string) =>
      asModule('career', `select edited_by as "editedBy" from ${table} order by id`);
    expect(await editors('career_path')).toEqual([{ editedBy: null }, { editedBy: current }]);
    for (const table of ['career_level', 'career_competency', 'career_expectation']) {
      expect(await editors(table)).toEqual([{ editedBy: null }]);
    }
  });

  it('deletes the career 1:1s about the person, and moves the ones they wrote', async () => {
    const other = personOf('other');
    const current = personOf('current');
    const [byOther, aboutOther, unrelated] = [
      '00000000-0000-4000-8000-0000000000e1',
      '00000000-0000-4000-8000-0000000000e2',
      '00000000-0000-4000-8000-0000000000e3',
    ];
    await asModule(
      'career',
      `insert into one_on_one (id, person_id, manager_id, scheduled_at)
       values ($1, $4, $5, now()), ($2, $5, $6, now()), ($3, $4, $6, now())`,
      [byOther, aboutOther, unrelated, fixture.targetId, other, current],
    );
    await asModule(
      'career',
      `insert into one_on_one_agenda_item (id, one_on_one_id, position, text)
       values ('00000000-0000-4000-8000-0000000000f1', $1, 0, $2)`,
      [aboutOther, Buffer.from('opaque')],
    );

    expect((await eraseAs('other', other)).status).toBe(204);

    // Other's 1:1 on the target (no sealed field) now belongs to the target's manager.
    const left = await asModule('career', 'select id, manager_id from one_on_one order by id');
    expect(left).toEqual([
      { id: byOther, manager_id: current },
      { id: unrelated, manager_id: current },
    ]);
    expect(await asModule('career', 'select id from one_on_one_agenda_item')).toEqual([]);
  });

  it('deletes the career objectives of the person, with key results and links', async () => {
    const other = personOf('other');
    const current = personOf('current');
    const [theirs, kept, keyResult, keptKeyResult, linked] = [
      '00000000-0000-4000-8000-0000000000a1',
      '00000000-0000-4000-8000-0000000000a2',
      '00000000-0000-4000-8000-0000000000a3',
      '00000000-0000-4000-8000-0000000000a4',
      '00000000-0000-4000-8000-0000000000a5',
    ];
    const oneOnOne = '00000000-0000-4000-8000-0000000000a6';
    await asModule(
      'career',
      `insert into one_on_one (id, person_id, manager_id, scheduled_at)
       values ($1, $2, $3, now())`,
      [oneOnOne, fixture.targetId, current],
    );
    await asModule(
      'career',
      `insert into objective (id, person_id, year, title)
       values ($1, $3, 2026, 'theirs'), ($2, $4, 2026, 'kept')`,
      [theirs, kept, other, fixture.targetId],
    );
    await asModule(
      'career',
      `insert into objective_key_result (id, objective_id, position, text)
       values ($1, $3, 0, 'a'), ($2, $4, 0, 'b')`,
      [keyResult, keptKeyResult, theirs, kept],
    );
    await asModule(
      'career',
      `insert into objective_one_on_one (id, objective_id, one_on_one_id)
       values ($1, $2, $3)`,
      [linked, theirs, oneOnOne],
    );

    expect((await eraseAs('other', other)).status).toBe(204);

    expect(await asModule('career', 'select id from objective')).toEqual([{ id: kept }]);
    expect(await asModule('career', 'select id from objective_key_result')).toEqual([
      { id: keptKeyResult },
    ]);
    expect(await asModule('career', 'select id from objective_one_on_one')).toEqual([]);
  });

  it('deletes the career growth records about the person, and keeps team budgets', async () => {
    const other = personOf('other');
    const current = personOf('current');
    const [path, level, competency] = [
      '00000000-0000-4000-8000-0000000000a3',
      '00000000-0000-4000-8000-0000000000b3',
      '00000000-0000-4000-8000-0000000000c3',
    ];
    await asModule(
      'career',
      `insert into career_path (id, name, edited_by, edited_at) values ($1, 'Data', $2, now())`,
      [path, current],
    );
    await asModule(
      'career',
      `insert into career_level (id, path_id, position, name, edited_by, edited_at)
       values ($1, $2, 0, 'Senior', $3, now())`,
      [level, path, current],
    );
    await asModule(
      'career',
      `insert into career_competency (id, path_id, position, name, edited_by, edited_at)
       values ($1, $2, 0, 'Modelling', $3, now())`,
      [competency, path, current],
    );
    for (const personId of [other, current]) {
      await asModule(
        'career',
        `insert into career_placement (id, person_id, path_id, current_level_id)
         values (gen_random_uuid(), $1, $2, $3)`,
        [personId, path, level],
      );
      await asModule(
        'career',
        `insert into assessment
           (id, person_id, competency_id, self_level, manager_level, assessed_on)
         values (gen_random_uuid(), $1, $2, 2, 3, current_date)`,
        [personId, competency],
      );
      await asModule(
        'career',
        `insert into skill_to_grow (id, person_id, competency_id, now_level, target_level)
         values (gen_random_uuid(), $1, $2, 2, 3)`,
        [personId, competency],
      );
      await asModule(
        'career',
        `insert into training_item
           (id, person_id, year, title, type, cost_cents, budget_team_id, status)
         values (gen_random_uuid(), $1, 2026, 'Course', 'course', 100, $2, 'done')`,
        [personId, '00000000-0000-4000-8000-0000000000aa'],
      );
    }
    await asModule(
      'career',
      `insert into team_budget (id, team_id, year, allocated_cents)
       values (gen_random_uuid(), '00000000-0000-4000-8000-0000000000aa', 2026, 1000)`,
    );

    expect((await eraseAs('other', other)).status).toBe(204);

    for (const table of ['career_placement', 'assessment', 'skill_to_grow', 'training_item']) {
      const rows = await asModule('career', `select person_id as "personId" from ${table}`);
      expect(rows).toEqual([{ personId: current }]);
    }
    expect(await asModule('career', 'select year from team_budget')).toEqual([{ year: 2026 }]);
  });

  it('completes on retry after a module failed, and the core waits for it', async () => {
    await addNote('current', fixture.targetId, 'about the target');
    await asModule(
      'fixture',
      'insert into note (person_id, purpose, ciphertext) values ($1, $2, $3)',
      [fixture.targetId, 'note:1', Buffer.from('opaque')],
    );
    failFixtureOnce = true;

    const failed = await eraseAs('current', fixture.targetId);
    expect(failed.status).toBe(503);
    expect(failed.body).toMatchObject({ code: 'erasure_incomplete' });
    expect((await coreRowsNaming(fixture.targetId)).person).toBe(1);
    expect(await fixtureNotesOf(fixture.targetId)).toHaveLength(1);
    expect(await db.select().from(auditLog).where(eq(auditLog.action, 'erase'))).toEqual([]);

    expect((await eraseAs('current', fixture.targetId)).status).toBe(204);
    expect(await coreRowsNaming(fixture.targetId)).toEqual(NONE);
    expect(await notesNaming(fixture.targetId)).toEqual([]);
    expect(await fixtureNotesOf(fixture.targetId)).toEqual([]);
  });

  it('gives up on a locked module within a bound, and releases the people lock', async () => {
    await asModule(
      'fixture',
      'insert into note (person_id, purpose, ciphertext) values ($1, $2, $3)',
      [fixture.targetId, 'note:1', Buffer.from('opaque')],
    );
    const holder = new pg.Client({ connectionString: moduleRole(url, 'fixture').connectionString });
    await holder.connect();
    try {
      await holder.query('begin');
      await holder.query('select id from note for update');
      const started = Date.now();
      const response = await eraseAs('current', fixture.targetId);
      expect(response.status).toBe(503);
      expect(response.body).toMatchObject({ code: 'erasure_incomplete' });
      expect(Date.now() - started).toBeLessThan(15_000);
    } finally {
      await holder.query('rollback');
      await holder.end();
    }
    expect((await eraseAs('current', fixture.targetId)).status).toBe(204);
  }, 30_000);
});

describe('example-notes in the GDPR export', () => {
  it.each([
    [true, ['by previous', 'by current']],
    [false, ['by current']],
  ])('sharing %s: the current manager exports %j', async (sharing, texts) => {
    // Kim: previous writes a note, hands Kim to current, who writes one too.
    const kim = await newPerson('previous', 'Kim');
    await addNote('previous', kim, 'by previous');
    await write('previous', `/api/people/${kim}/handover`, {
      toManagerEmail: 'current@example.test',
    }).expect(204);
    await addNote('current', kim, 'by current');

    const response = await server(sharing ? on : off)
      .get(`/api/people/${kim}/export`)
      .set('Cookie', fixture.cookies.current)
      .expect(200);
    const exported = (response.body as { modules: Record<string, { notes: { text: string }[] }> })
      .modules['example-notes'];
    expect(exported?.notes.map((note) => note.text)).toEqual(texts);
  });
});
