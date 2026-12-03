import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';

import { generateMasterKey } from '@bosco/crypto';
import { auditLog, createManagedPerson, managerKey, type Database } from '@bosco/db';
import type { INestApplication } from '@nestjs/common';
import { eq, sql } from 'drizzle-orm';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';

import { api } from '../api-target.js';

import { createApp } from '@/app.factory.js';
import { ManagerKeysService } from '@/crypto/manager-keys.service.js';
import { startEnabledModules } from '@/modules/modules.module.js';

import { createMigratedDatabase } from '../auth/throwaway-database.js';
import { buildRightsFixture, type Actor, type RightsFixture } from '../rights/rights-fixture.js';

// The example module end to end: it reads people through the contract only, stores 1:1 notes
// encrypted, archives them on a handover, and ONE_ON_ONE_SHARING decides who reads archived ones.

const ORIGIN = 'http://localhost:3000';
const NOTES = (personId: string) => `/api/modules/example-notes/people/${personId}/notes`;

let db: Database;
let drop: () => Promise<void>;
let keyDir: string;
let fixture: RightsFixture;
const apps: INestApplication[] = [];

async function startApp(enabled: readonly string[], sharing = false): Promise<INestApplication> {
  process.env['ONE_ON_ONE_SHARING'] = String(sharing);
  try {
    const app = await createApp({ enabledModules: enabled });
    apps.push(app);
    await startEnabledModules(app);
    return app;
  } finally {
    delete process.env['ONE_ON_ONE_SHARING'];
  }
}

async function closeApp(app: INestApplication | undefined): Promise<void> {
  // Unknown or already closed (a beforeAll that failed leaves it unset): nothing to close.
  if (app === undefined || !apps.includes(app)) return;
  apps.splice(apps.indexOf(app), 1);
  await app.close();
}

const managerId = (actor: Actor): string => {
  const id = fixture.personIds[actor];
  if (id === null) throw new Error(`${actor} has no person`);
  return id;
};

const as = (app: INestApplication, actor: Actor) => {
  const server = api(app);
  return {
    list: (personId: string) => server.get(NOTES(personId)).set('Cookie', fixture.cookies[actor]),
    add: (personId: string, text: unknown) =>
      server
        .post(NOTES(personId))
        .set('Cookie', fixture.cookies[actor])
        .set('Origin', ORIGIN)
        .send({ text }),
    handOver: (personId: string, to: Actor) =>
      server
        .post(`/api/people/${personId}/handover`)
        .set('Cookie', fixture.cookies[actor])
        .set('Origin', ORIGIN)
        .send({ toManagerEmail: `${to}@example.test` })
        .expect(204),
  };
};

type StoredNote = {
  ciphertext: Buffer;
  archived_at: Date | null;
  author_manager_id: string;
};

async function stored(noteId: string): Promise<StoredNote> {
  const { rows } = await db.execute<StoredNote>(
    sql`select ciphertext, archived_at, author_manager_id from module_example_notes.note
      where id = ${noteId}`,
  );
  const row = rows[0];
  if (row === undefined) throw new Error(`note ${noteId} is not stored`);
  return row;
}

async function waitArchived(noteId: string): Promise<void> {
  const deadline = Date.now() + 20_000;
  while ((await stored(noteId)).archived_at === null) {
    if (Date.now() > deadline) throw new Error(`note ${noteId} was never archived`);
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
}

async function personOf(actor: Actor, name: string): Promise<string> {
  const created = await createManagedPerson(db, managerId(actor), {
    displayName: name,
    email: `${name.toLowerCase()}@example.test`,
  });
  return created.id;
}

beforeAll(async () => {
  const database = await createMigratedDatabase();
  db = database.db;
  drop = database.drop;
  process.env['DATABASE_URL'] = database.url;
  keyDir = mkdtempSync(path.join(tmpdir(), 'bosco-example-notes-'));
  const keyFile = path.join(keyDir, 'master-key');
  writeFileSync(keyFile, Buffer.from(await generateMasterKey()).toString('base64'));
  process.env['BOSCO_MASTER_KEY_FILE'] = keyFile;
  fixture = await buildRightsFixture(db);
});

afterAll(async () => {
  for (const app of [...apps]) await closeApp(app);
  await drop?.();
  delete process.env['BOSCO_MASTER_KEY_FILE'];
  if (keyDir) rmSync(keyDir, { recursive: true, force: true });
});

describe('example-notes enabled', () => {
  let off: INestApplication;
  let on: INestApplication;
  // Pat: previous writes note A, hands Pat to current, who writes note B and hands Pat to other.
  let pat: string;
  let noteA: string;
  let noteB: string;

  beforeAll(async () => {
    off = await startApp(['example-notes']);
    on = await startApp(['example-notes'], true);
    const keys = off.get(ManagerKeysService);
    for (const actor of ['previous', 'current', 'other'] as const) {
      await keys.create(managerId(actor));
    }
    pat = await personOf('previous', 'Pat');
    noteA = (await as(off, 'previous').add(pat, 'Note A from previous').expect(201)).body.id;
    await as(off, 'previous').handOver(pat, 'current');
    await waitArchived(noteA);
    noteB = (await as(off, 'current').add(pat, 'Note B from current').expect(201)).body.id;
    await as(off, 'current').handOver(pat, 'other');
    await waitArchived(noteB);
  }, 60_000);
  afterAll(async () => {
    await closeApp(on);
    await closeApp(off);
  });

  it('lists the enabled modules for the app', async () => {
    const response = await api(off)
      .get('/api/modules')
      .set('Cookie', fixture.cookies.current)
      .expect(200);
    expect(response.body).toEqual({ enabled: ['example-notes'] });
  });

  it('adds a note for a managed person, found through the contract only', async () => {
    const kim = await personOf('current', 'Kim');
    const added = await as(off, 'current').add(kim, 'Kim wants a mentor').expect(201);
    expect(added.body).toMatchObject({ text: 'Kim wants a mentor', archived: false, mine: true });
    const listed = await as(off, 'current').list(kim).expect(200);
    expect(listed.body).toEqual([added.body]);
    // Not their manager: the core refuses to seal the note; the module answers 404.
    for (const actor of ['other', 'nPlus2', 'previous'] as const) {
      await as(off, actor).add(kim, 'intrusion').expect(404);
      expect((await as(off, actor).list(kim).expect(200)).body).toEqual([]);
    }
    await as(off, 'unlinked').add(kim, 'intrusion').expect(403);
    await as(off, 'current').add(kim, '').expect(400);
    await as(off, 'current').add(kim, 'x'.repeat(10_001)).expect(400);
    await as(off, 'current').list('not-a-uuid').expect(400);
  });

  it('asks a manager without an encryption key to create one first', async () => {
    const sam = await personOf('nPlus2', 'Sam');
    await as(off, 'nPlus2').add(sam, 'no key yet').expect(409);
  });

  it('stores ciphertext only, which another manager key does not open', async () => {
    const row = await stored(noteA);
    expect(row.author_manager_id).toBe(managerId('previous'));
    expect(row.ciphertext.includes(Buffer.from('Note A from previous'))).toBe(false);
    const keys = off.get(ManagerKeysService);
    const purpose = `module:example-notes:one-on-one:${pat}:note:${noteA}`;
    const opened = await keys.decryptFor(managerId('previous'), row.ciphertext, purpose);
    expect(Buffer.from(opened).toString()).toBe('Note A from previous');
    for (const actor of ['current', 'other'] as const) {
      await expect(keys.decryptFor(managerId(actor), row.ciphertext, purpose)).rejects.toThrow();
    }
    // The person is bound in the ciphertext: claimed for another person, the note does not open.
    const elsewhere = purpose.replace(pat, managerId('other'));
    await expect(
      keys.decryptFor(managerId('previous'), row.ciphertext, elsewhere),
    ).rejects.toThrow();
  });

  // Readers of Pat's notes once Pat went previous → current → other. Each cell: the notes the
  // reader gets, as text (mine, archived).
  type Seen = [string, boolean, boolean][];
  const A_MINE: Seen = [['Note A from previous', true, true]];
  const B_MINE: Seen = [['Note B from current', true, true]];
  const BOTH_SHARED: Seen = [
    ['Note A from previous', false, true],
    ['Note B from current', false, true],
  ];
  const MATRIX: { sharing: boolean; reader: Actor; seen: Seen }[] = [
    { sharing: false, reader: 'previous', seen: A_MINE },
    { sharing: false, reader: 'current', seen: B_MINE },
    { sharing: false, reader: 'other', seen: [] },
    { sharing: false, reader: 'nPlus2', seen: [] },
    { sharing: true, reader: 'previous', seen: A_MINE },
    // A previous manager who did not write note A still does not read it.
    { sharing: true, reader: 'current', seen: B_MINE },
    { sharing: true, reader: 'other', seen: BOTH_SHARED },
    { sharing: true, reader: 'nPlus2', seen: [] },
  ];

  it.each(MATRIX)('sharing $sharing: $reader reads $seen', async ({ sharing, reader, seen }) => {
    const response = await as(sharing ? on : off, reader)
      .list(pat)
      .expect(200);
    const notes = response.body as { text: string; mine: boolean; archived: boolean }[];
    expect(notes.map((note) => [note.text, note.mine, note.archived])).toEqual(seen);
  });

  it('audits each note it opens: reader, person and author', async () => {
    await db.delete(auditLog);
    await as(on, 'other').list(pat).expect(200);
    const rows = await db
      .select({
        actor: auditLog.actorPersonId,
        subject: auditLog.subjectPersonId,
        module: auditLog.module,
        purpose: auditLog.purpose,
      })
      .from(auditLog);
    const entry = (author: Actor, noteId: string) => ({
      actor: managerId('other'),
      subject: pat,
      module: 'example-notes',
      purpose: `one-on-one:author:${managerId(author)}:note:${noteId}`,
    });
    expect(rows).toEqual([entry('previous', noteA), entry('current', noteB)]);
    // A refused note leaves no entry.
    await db.delete(auditLog);
    await as(off, 'other').list(pat).expect(200);
    expect(await db.select().from(auditLog)).toEqual([]);
  });

  it('skips a shared note whose author has no key any more, and lists the others', async () => {
    const keyless = await personOf('previous', 'Ray');
    await as(off, 'previous').add(keyless, 'Ray note').expect(201);
    await as(off, 'previous').handOver(keyless, 'other');
    await as(on, 'other').add(keyless, 'Other note').expect(201);
    // Runs after the tests that read previous's notes: their key is gone for good.
    await db.delete(managerKey).where(eq(managerKey.managerPersonId, managerId('previous')));
    const listed = await as(on, 'other').list(keyless).expect(200);
    expect(listed.body.map((note: { text: string }) => note.text)).toEqual(['Other note']);
    // Their own note: the author is told to create a key.
    await as(off, 'previous').list(keyless).expect(409);
  });

  it('keeps archived notes read-only: no route edits or deletes a note', async () => {
    const server = api(off);
    for (const method of ['patch', 'put', 'delete'] as const) {
      await server[method](`${NOTES(pat)}/${noteA}`)
        .set('Cookie', fixture.cookies.previous)
        .set('Origin', ORIGIN)
        .expect(404);
    }
  });
});

describe('example-notes disabled', () => {
  it('answers 404, keeps its notes, archives nothing, lists them again once enabled', async () => {
    const enabled = await startApp(['example-notes']);
    const lee = await personOf('current', 'Lee');
    const added = await as(enabled, 'current').add(lee, 'Lee note').expect(201);
    await closeApp(enabled);

    const disabled = await startApp([]);
    await as(disabled, 'current').list(lee).expect(404);
    await as(disabled, 'current').add(lee, 'refused').expect(404);
    const modules = await api(disabled)
      .get('/api/modules')
      .set('Cookie', fixture.cookies.current)
      .expect(200);
    expect(modules.body).toEqual({ enabled: [] });
    await as(disabled, 'current').handOver(lee, 'other');
    await new Promise((resolve) => setTimeout(resolve, 2_000));
    // No event reached the disabled module: the row is kept as it was.
    expect((await stored(added.body.id)).archived_at).toBeNull();
    await closeApp(disabled);

    const again = await startApp(['example-notes']);
    // The author no longer manages Lee: their note reads as archived all the same.
    const listed = await as(again, 'current').list(lee).expect(200);
    expect(listed.body).toEqual([{ ...added.body, archived: true }]);
    await as(again, 'current').add(lee, 'too late').expect(404);
    await closeApp(again);
  }, 40_000);
});

describe('example-notes tenures', () => {
  const textsByState = (body: { text: string; archived: boolean }[]) =>
    body.map((entry) => [entry.text, entry.archived]);

  it('archives a first-tenure note after a return A to B to A, whatever the events did', async () => {
    const app = await startApp(['example-notes']);
    const ana = await personOf('current', 'Ona');
    const first = (await as(app, 'current').add(ana, 'First tenure').expect(201)).body.id;
    await as(app, 'current').handOver(ana, 'other');
    await waitArchived(first);
    await as(app, 'other').handOver(ana, 'current');
    // The handover window and a missed event: the row says active, the core's tenure says not.
    await db.execute(sql`update module_example_notes.note set archived_at = null
      where id = ${first}`);
    const second = await as(app, 'current').add(ana, 'Second tenure').expect(201);
    expect(second.body.archived).toBe(false);
    const listed = await as(app, 'current').list(ana).expect(200);
    expect(textsByState(listed.body)).toEqual([
      ['First tenure', true],
      ['Second tenure', false],
    ]);
    await closeApp(app);
  }, 60_000);

  it('archives notes handed over twice while the module is disabled', async () => {
    const enabled = await startApp(['example-notes']);
    const ben = await personOf('current', 'Ben');
    await as(enabled, 'current').add(ben, 'Before').expect(201);
    await closeApp(enabled);
    const disabled = await startApp([]);
    await as(disabled, 'current').handOver(ben, 'other');
    await as(disabled, 'other').handOver(ben, 'current');
    await closeApp(disabled);
    const again = await startApp(['example-notes']);
    const listed = await as(again, 'current').list(ben).expect(200);
    expect(textsByState(listed.body)).toEqual([['Before', true]]);
    await closeApp(again);
  }, 60_000);
});
