import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';

import { generateMasterKey } from '@bosco/crypto';
import {
  auditLog,
  managerAttachment,
  managerKey,
  moduleRole,
  person,
  setUpModules,
  type Database,
} from '@bosco/db';
import { careerModule, PURPOSES } from '@bosco/module-career';
import { exampleNotesModule } from '@bosco/module-example-notes';
import { fixtureModule } from '@bosco/module-fixture';
import type { ModuleManifest } from '@bosco/module-sdk';
import type { INestApplication } from '@nestjs/common';
import { and, eq, isNull } from 'drizzle-orm';
import pg from 'pg';
import request from 'supertest';
import { afterAll, beforeAll, beforeEach, describe, expect, it } from 'vitest';

import { createApp } from '@/app.factory.js';
import { ManagerKeysService } from '@/crypto/manager-keys.service.js';
import { startEnabledModules } from '@/modules/modules.module.js';

import { createMigratedDatabase } from '../auth/throwaway-database.js';
import { buildRightsFixture, type Actor, type RightsFixture } from '../rights/rights-fixture.js';

// Erasing a manager (plan, "Suppression d'un manager"): the 1:1 notes they wrote about other
// people are not deleted but re-encrypted for each person's current manager, still archived.
// example-notes is enabled; career (and the fixture, which can fail once) are disabled.

const ORIGIN = 'http://localhost:3000';
const CAREER_1ON1 = '00000000-0000-4000-8000-0000000000e1';
const AGENDA_ITEM = '00000000-0000-4000-8000-0000000000f1';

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
// Career runs after example-notes: it can drop the new owner's key once the check has passed.
let dropOwnerKeyInCareer = false;
const careerHandover = careerModule.gdprNoteHandover;
const disabledCareer: ModuleManifest = {
  ...careerModule,
  gdprNoteHandover: careerHandover && {
    subjects: careerHandover.subjects,
    reencrypt: async (authorId, moduleDb, reseal) => {
      if (dropOwnerKeyInCareer) {
        await db.delete(managerKey).where(eq(managerKey.managerPersonId, personOf('current')));
      }
      await careerHandover.reencrypt(authorId, moduleDb, reseal);
    },
  },
};

let url: string;
let db: Database;
let drop: () => Promise<void>;
let app: INestApplication;
let fixture: RightsFixture;
let keyDir: string;
let keys: ManagerKeysService;
let sam: string;

const personOf = (actor: Actor): string => {
  const id = fixture.personIds[actor];
  if (id === null) throw new Error(`${actor} has no person`);
  return id;
};
const server = () => request(app.getHttpServer());
const write = (actor: Actor, route: string, body: object) =>
  server().post(route).set('Cookie', fixture.cookies[actor]).set('Origin', ORIGIN).send(body);
const eraseAs = (actor: Actor, personId: string) =>
  server()
    .delete(`/api/people/${personId}`)
    .set('Cookie', fixture.cookies[actor])
    .set('Origin', ORIGIN);

async function asModule(name: string, query: string, values: unknown[] = []) {
  const client = new pg.Client({ connectionString: moduleRole(url, name).connectionString });
  await client.connect();
  try {
    return (await client.query(query, values)).rows as Record<string, unknown>[];
  } finally {
    await client.end();
  }
}

/** The purpose the core binds a module's 1:1 field to. */
const bound = (module: string, personId: string, purpose: string) =>
  `module:${module}:one-on-one:${personId}:${purpose}`;

const opened = async (owner: string, ciphertext: Uint8Array, purpose: string) =>
  new TextDecoder().decode(await keys.decryptFor(owner, ciphertext, purpose));

interface StoredNote {
  id: string;
  author: string;
  ciphertext: Buffer;
  archivedAt: Date | null;
}
const storedNotes = async () =>
  (await asModule(
    'example-notes',
    `select id, author_manager_id as author, ciphertext, archived_at as "archivedAt" from note`,
  )) as unknown as StoredNote[];

interface StoredOneOnOne {
  managerId: string;
  privateNotes: Buffer;
  archivedAt: Date | null;
  agenda: Buffer;
}
const storedOneOnOne = async () =>
  (
    (await asModule(
      'career',
      `select o.manager_id as "managerId", o.private_notes as "privateNotes",
              o.archived_at as "archivedAt", a.text as agenda
       from one_on_one o join one_on_one_agenda_item a on a.one_on_one_id = o.id`,
    )) as unknown as StoredOneOnOne[]
  )[0];

beforeAll(async () => {
  ({ url, db, drop } = await createMigratedDatabase());
  process.env['DATABASE_URL'] = url;
  keyDir = mkdtempSync(path.join(tmpdir(), 'bosco-reencrypt-key-'));
  const keyFile = path.join(keyDir, 'master-key');
  writeFileSync(keyFile, Buffer.from(await generateMasterKey()).toString('base64'));
  process.env['BOSCO_MASTER_KEY_FILE'] = keyFile;
  await setUpModules(db, url, [fixtureModule, careerModule]);
  app = await createApp({
    registeredModules: [exampleNotesModule, disabledFixture, disabledCareer],
    enabledModules: ['example-notes'],
  });
  await startEnabledModules(app);
  keys = app.get(ManagerKeysService);
});

afterAll(async () => {
  await app?.close();
  await drop?.();
  delete process.env['BOSCO_MASTER_KEY_FILE'];
  if (keyDir) rmSync(keyDir, { recursive: true, force: true });
});

// Sam: other's report, with an example note and a career 1:1 by other, then handed to current.
beforeEach(async () => {
  await asModule('example-notes', 'delete from note');
  await asModule('fixture', 'delete from note');
  await asModule('career', 'delete from one_on_one');
  fixture = await buildRightsFixture(db);
  await db.delete(auditLog);
  for (const actor of ['previous', 'current', 'other', 'nPlus2'] as const) {
    await keys.create(personOf(actor));
  }
  const other = personOf('other');
  const created = await write('other', '/api/people', {
    displayName: 'Sam',
    email: 'sam@example.test',
  }).expect(201);
  sam = (created.body as { id: string }).id;
  await write('other', `/api/modules/example-notes/people/${sam}/notes`, {
    text: 'note by other',
  }).expect(201);
  const career = (purpose: string, text: string) =>
    keys.encryptFor(other, text, bound('career', sam, purpose));
  await asModule(
    'career',
    `insert into one_on_one (id, person_id, manager_id, scheduled_at, private_notes)
     values ($1, $2, $3, now(), $4)`,
    [CAREER_1ON1, sam, other, await career(PURPOSES.privateNotes(CAREER_1ON1), 'private by other')],
  );
  await asModule(
    'career',
    `insert into one_on_one_agenda_item (id, one_on_one_id, position, text) values ($1, $2, 0, $3)`,
    [
      AGENDA_ITEM,
      CAREER_1ON1,
      await career(PURPOSES.agendaItem(CAREER_1ON1, AGENDA_ITEM), 'agenda by other'),
    ],
  );
  await write('other', `/api/people/${sam}/handover`, {
    toManagerEmail: 'current@example.test',
  }).expect(204);
  await db.delete(auditLog);
});

describe('erasing a manager re-encrypts their 1:1 notes', () => {
  it('for the current manager only, still archived, with a new ciphertext', async () => {
    const [before] = await storedNotes();
    const careerBefore = await storedOneOnOne();

    expect((await eraseAs('other', personOf('other'))).status).toBe(204);

    const current = personOf('current');
    const [after] = await storedNotes();
    expect(after).toMatchObject({ id: before?.id, author: current });
    expect(after?.archivedAt).not.toBeNull();
    expect(after?.ciphertext.equals(before?.ciphertext ?? Buffer.alloc(0))).toBe(false);
    const notePurpose = bound('example-notes', sam, `note:${after?.id}`);
    expect(await opened(current, after?.ciphertext ?? Buffer.alloc(0), notePurpose)).toBe(
      'note by other',
    );
    for (const stranger of ['previous', 'nPlus2'] as const) {
      await expect(
        keys.decryptFor(personOf(stranger), after?.ciphertext ?? Buffer.alloc(0), notePurpose),
      ).rejects.toThrow();
    }
    // The current manager reads it through the module, as their own archived note.
    const listed = await server()
      .get(`/api/modules/example-notes/people/${sam}/notes`)
      .set('Cookie', fixture.cookies.current)
      .expect(200);
    expect(listed.body).toMatchObject([{ text: 'note by other', archived: true, mine: true }]);

    // Career is disabled: its 1:1 moves too, every field re-encrypted.
    const careerAfter = await storedOneOnOne();
    expect(careerAfter?.managerId).toBe(current);
    expect(careerAfter?.archivedAt).not.toBeNull();
    expect(careerAfter?.privateNotes.equals(careerBefore?.privateNotes ?? Buffer.alloc(0))).toBe(
      false,
    );
    const privatePurpose = bound('career', sam, PURPOSES.privateNotes(CAREER_1ON1));
    const agendaPurpose = bound('career', sam, PURPOSES.agendaItem(CAREER_1ON1, AGENDA_ITEM));
    expect(
      await opened(current, careerAfter?.privateNotes ?? Buffer.alloc(0), privatePurpose),
    ).toBe('private by other');
    expect(await opened(current, careerAfter?.agenda ?? Buffer.alloc(0), agendaPurpose)).toBe(
      'agenda by other',
    );
    await expect(
      keys.decryptFor(personOf('nPlus2'), careerAfter?.agenda ?? Buffer.alloc(0), agendaPurpose),
    ).rejects.toThrow();

    // One audit row per field moved, naming who erased, the person, the module.
    const audit = await db
      .select()
      .from(auditLog)
      .where(eq(auditLog.action, 'reencrypt'))
      .orderBy(auditLog.module);
    expect(audit).toHaveLength(3);
    for (const entry of audit) {
      expect(entry).toMatchObject({ actorPersonId: personOf('other'), subjectPersonId: sam });
    }
    expect(audit.map((entry) => entry.module)).toEqual(['career', 'career', 'example-notes']);
  });

  it('refuses with 409 when a person the notes are about has no manager, deleting nothing', async () => {
    await db
      .update(managerAttachment)
      .set({ endedAt: new Date() })
      .where(and(eq(managerAttachment.personId, sam), isNull(managerAttachment.endedAt)));
    const before = await storedNotes();

    const response = await eraseAs('other', personOf('other'));
    expect(response.status).toBe(409);
    expect(response.body).toMatchObject({ code: 'notes_subject_unmanaged' });

    expect(
      await db
        .select()
        .from(person)
        .where(eq(person.id, personOf('other'))),
    ).toHaveLength(1);
    expect(await storedNotes()).toEqual(before);
    expect((await storedOneOnOne())?.managerId).toBe(personOf('other'));
    expect(await db.select().from(auditLog)).toEqual([]);
  });

  it('refuses with 409 when the current manager has no key yet, deleting nothing', async () => {
    await db.delete(managerKey).where(eq(managerKey.managerPersonId, personOf('current')));
    const before = await storedNotes();

    const response = await eraseAs('other', personOf('other'));
    expect(response.status).toBe(409);
    expect(response.body).toMatchObject({ code: 'notes_owner_no_key' });

    expect(
      await db
        .select()
        .from(person)
        .where(eq(person.id, personOf('other'))),
    ).toHaveLength(1);
    expect(await storedNotes()).toEqual(before);
    expect(await db.select().from(auditLog)).toEqual([]);
  });

  it('completes on retry after a module failed, keeping the erased key until then', async () => {
    failFixtureOnce = true;
    const failed = await eraseAs('other', personOf('other'));
    expect(failed.status).toBe(503);
    expect(failed.body).toMatchObject({ code: 'erasure_incomplete' });
    const other = personOf('other');
    expect(
      await db.select().from(managerKey).where(eq(managerKey.managerPersonId, other)),
    ).toHaveLength(1);

    expect((await eraseAs('other', other)).status).toBe(204);
    expect(
      await db.select().from(managerKey).where(eq(managerKey.managerPersonId, other)),
    ).toHaveLength(0);
    const [note] = await storedNotes();
    const purpose = bound('example-notes', sam, `note:${note?.id}`);
    expect(await opened(personOf('current'), note?.ciphertext ?? Buffer.alloc(0), purpose)).toBe(
      'note by other',
    );
    // Each field moved once: the retry found nothing left to re-encrypt.
    expect(await db.select().from(auditLog).where(eq(auditLog.action, 'reencrypt'))).toHaveLength(
      3,
    );
  });

  it('answers notes_owner_no_key when the owner key goes during the handover', async () => {
    dropOwnerKeyInCareer = true;
    try {
      const response = await eraseAs('other', personOf('other'));
      expect(response.status).toBe(409);
      expect(response.body).toMatchObject({ code: 'notes_owner_no_key' });
    } finally {
      dropOwnerKeyInCareer = false;
    }
    expect(
      await db
        .select()
        .from(person)
        .where(eq(person.id, personOf('other'))),
    ).toHaveLength(1);
    expect((await storedOneOnOne())?.managerId).toBe(personOf('other'));
  });
});
