import {
  addTeamMember,
  appendAuditEntry,
  auditLog,
  createOwnedTeam,
  findManagerKey,
  session,
  type Database,
} from '@bosco/db';
import { eq } from 'drizzle-orm';
import { afterAll, beforeAll, beforeEach, describe, expect, it } from 'vitest';

import { api } from '../api-target.js';

import { createMigratedDatabase } from '../auth/throwaway-database.js';
import { buildRightsFixture, type Actor, type RightsFixture } from '../rights/rights-fixture.js';

// GDPR export of one person (lot 8): only their current manager, or the person themselves, gets
// it; it holds the core rows about them and what each enabled module returns that the exporting
// manager can read in clear; every export leaves an audit entry. The server under test enables
// career and example-notes.

const ORIGIN = 'http://localhost:3000';

const MATRIX: Record<Actor, 200 | 403 | 404> = {
  current: 200,
  previous: 404,
  other: 404,
  nPlus2: 404,
  unlinked: 403,
};

let db: Database;
let drop: () => Promise<void>;
let fixture: RightsFixture;

const personOf = (actor: Actor): string => {
  const id = fixture.personIds[actor];
  if (id === null) throw new Error(`${actor} has no person`);
  return id;
};

const exportAs = (actor: Actor, personId: string) =>
  api().get(`/api/people/${personId}/export`).set('Cookie', fixture.cookies[actor]);

beforeAll(async () => {
  ({ db, drop } = await createMigratedDatabase());
});

afterAll(async () => {
  await drop?.();
});

beforeEach(async () => {
  fixture = await buildRightsFixture(db);
  await db.delete(auditLog);
});

describe('GET /api/people/:id/export', () => {
  it.each(Object.entries(MATRIX) as [Actor, number][])(
    'rights: %s exports the target → %i',
    async (actor, status) => {
      const response = await exportAs(actor, fixture.targetId);
      expect(response.status).toBe(status);
      const exports = await db.select().from(auditLog).where(eq(auditLog.action, 'export'));
      expect(exports).toHaveLength(status === 200 ? 1 : 0);
    },
  );

  it('answers 401 without a session', async () => {
    const response = await api().get(`/api/people/${fixture.targetId}/export`);
    expect(response.status).toBe(401);
  });

  it('answers 400 for an id that is not a uuid', async () => {
    expect((await exportAs('current', 'not-a-uuid')).status).toBe(400);
  });

  it('answers 404 for a person who does not exist', async () => {
    const missing = '00000000-0000-4000-8000-000000000000';
    expect((await exportAs('current', missing)).status).toBe(404);
  });

  it('holds the core rows about the person, as a downloaded file', async () => {
    const current = personOf('current');
    const team = await createOwnedTeam(db, current, 'Platform');
    await addTeamMember(db, { managerId: current, teamId: team.id, personId: fixture.targetId });
    await appendAuditEntry(db, {
      actorPersonId: current,
      action: 'decrypt',
      subjectPersonId: fixture.targetId,
    });
    await appendAuditEntry(db, { actorPersonId: personOf('other'), action: 'decrypt' });
    // The person's own activity as a manager stays theirs: only their own export shows it.
    await appendAuditEntry(db, {
      actorPersonId: fixture.targetId,
      action: 'decrypt',
      module: 'fixture',
      purpose: 'note:about-someone-else',
    });

    const response = await exportAs('current', fixture.targetId);
    expect(response.status).toBe(200);
    expect(response.headers['content-disposition']).toMatch(/^attachment; filename="[^"]+\.json"$/);
    expect(response.headers['cache-control']).toBe('no-store');
    expect(response.body).toEqual({
      exportedAt: expect.any(String),
      person: {
        id: fixture.targetId,
        displayName: 'Target',
        email: 'target@example.test',
        createdAt: expect.any(String),
        updatedAt: expect.any(String),
      },
      account: null,
      managerAttachments: [
        {
          managerId: personOf('previous'),
          startedAt: expect.any(String),
          endedAt: expect.any(String),
        },
        { managerId: current, startedAt: expect.any(String), endedAt: null },
      ],
      teamMemberships: [
        { teamId: team.id, teamName: 'Platform', startedAt: expect.any(String), endedAt: null },
      ],
      ownedTeams: [],
      auditEntries: [
        {
          occurredAt: expect.any(String),
          action: 'decrypt',
          actorPersonId: current,
          subjectPersonId: fixture.targetId,
          module: null,
          purpose: null,
        },
      ],
      modules: {
        career: expect.objectContaining({ oneOnOnes: [] }),
        'example-notes': { notes: [] },
      },
    });
  });

  it('records one export entry: the manager as actor, the person as subject', async () => {
    await exportAs('current', fixture.targetId).expect(200);
    const rows = await db.select().from(auditLog);
    expect(rows).toEqual([
      {
        id: expect.any(String),
        occurredAt: expect.any(Date),
        actorPersonId: personOf('current'),
        action: 'export',
        subjectPersonId: fixture.targetId,
        module: null,
        purpose: null,
      },
    ]);
  });

  it('lets a manager export themselves, with their account and teams, and no secret', async () => {
    const current = personOf('current');
    const team = await createOwnedTeam(db, current, 'Platform');
    await appendAuditEntry(db, { actorPersonId: current, action: 'decrypt', module: 'fixture' });
    await api()
      .post('/api/manager-key')
      .set('Cookie', fixture.cookies.current)
      .set('Origin', ORIGIN)
      .expect(204);

    const response = await exportAs('current', current);
    expect(response.status).toBe(200);
    expect(response.body).toMatchObject({
      person: { id: current, email: 'current@example.test' },
      account: {
        id: expect.any(String),
        email: 'current@example.test',
        displayName: 'current',
        createdAt: expect.any(String),
        updatedAt: expect.any(String),
      },
      managerAttachments: [{ managerId: personOf('nPlus2'), endedAt: null }],
      ownedTeams: [{ id: team.id, name: 'Platform', createdAt: expect.any(String) }],
      auditEntries: [{ action: 'decrypt', actorPersonId: current, module: 'fixture' }],
    });
    const text = JSON.stringify(response.body);
    const [stored] = await db.select({ tokenHash: session.tokenHash }).from(session);
    const key = await findManagerKey(db, current);
    expect(stored).toBeDefined();
    expect(text).not.toContain(stored?.tokenHash ?? '');
    expect(key).not.toBeNull();
    expect(text).not.toContain(Buffer.from(key?.wrappedKey ?? []).toString('base64'));
    expect(text).not.toMatch(/tokenHash|wrappedKey|oidcSubject|sub-current/);
  });
});
