import { and, eq } from 'drizzle-orm';
import pg from 'pg';
import { afterAll, beforeAll, beforeEach, describe, expect, it } from 'vitest';
import { createManagedPerson, handOverPerson } from '../src/access.js';
import { upsertAccountFromOidc } from '../src/accounts.js';
import { createDatabase, type Database } from '../src/client.js';
import { runMigrations } from '../src/migrate.js';
import { PeopleWritesBusyError } from '../src/people-lock.js';
import { account, managerAttachment, person, team, teamMembership } from '../src/schema.js';
import {
  addTeamMember,
  createOwnedTeam,
  endTeamMembership,
  findOwnedTeam,
  listOwnedTeams,
  listVisibleMembers,
  renameOwnedTeam,
  TeamMemberRefusedError,
} from '../src/teams.js';
import { closeDatabase, createThrowawayDatabase } from './throwaway-database.js';

let db: Database;
let url: string;
let drop: () => Promise<void>;

beforeAll(async () => {
  const created = await createThrowawayDatabase();
  drop = created.drop;
  url = created.url;
  db = createDatabase(url);
  await runMigrations(db);
});

afterAll(async () => {
  if (db) await closeDatabase(db);
  await drop?.();
});

let owner: string;
let other: string;
let report: string;

// Fictitious records on the reserved example.com domain (RFC 2606).
async function manager(name: string): Promise<string> {
  const signedIn = await upsertAccountFromOidc(db, {
    subject: `sub-${name}`,
    email: `${name}@example.com`,
    displayName: name,
  });
  if (!signedIn.personId) throw new Error('sign-in linked no person');
  return signedIn.personId;
}

beforeEach(async () => {
  await db.delete(teamMembership);
  await db.delete(team);
  await db.delete(managerAttachment);
  await db.delete(account);
  await db.delete(person);
  owner = await manager('owner');
  other = await manager('other');
  report = (
    await createManagedPerson(db, owner, { displayName: 'Report', email: 'report@example.com' })
  ).id;
});

const refusal = (promise: Promise<unknown>) =>
  promise.then(
    () => 'added',
    (error: unknown) => (error instanceof TeamMemberRefusedError ? error.reason : error),
  );

describe('teams', () => {
  it('lists, finds and renames only the teams the manager owns', async () => {
    const beta = await createOwnedTeam(db, owner, 'Beta');
    await createOwnedTeam(db, owner, 'Alpha');
    await createOwnedTeam(db, other, 'Other');

    expect((await listOwnedTeams(db, owner)).map((row) => row.name)).toEqual(['Alpha', 'Beta']);
    expect(await findOwnedTeam(db, other, beta.id)).toBeNull();
    expect(await renameOwnedTeam(db, other, beta.id, 'Stolen')).toBeNull();
    expect(await renameOwnedTeam(db, owner, beta.id, 'Gamma')).toMatchObject({ name: 'Gamma' });
    expect(await findOwnedTeam(db, owner, beta.id)).toMatchObject({ name: 'Gamma' });
  });

  it('adds a person the owner manages now, once, and ends the membership as history', async () => {
    const { id } = await createOwnedTeam(db, owner, 'Team');
    const input = { managerId: owner, teamId: id, personId: report };

    expect(await addTeamMember(db, input)).toMatchObject({
      personId: report,
      displayName: 'Report',
    });
    expect(await refusal(addTeamMember(db, input))).toBe('already_member');
    expect((await listVisibleMembers(db, owner, id)).map((row) => row.personId)).toEqual([report]);

    expect(await endTeamMembership(db, input)).toBe(true);
    expect(await endTeamMembership(db, input)).toBe(false);
    expect(await listVisibleMembers(db, owner, id)).toEqual([]);
    expect(await refusal(addTeamMember(db, input))).toBe('added');
    const rows = await db
      .select()
      .from(teamMembership)
      .where(and(eq(teamMembership.teamId, id), eq(teamMembership.personId, report)));
    expect(rows).toHaveLength(2);
  });

  it('refuses a team the manager does not own and a person they do not manage now', async () => {
    const mine = await createOwnedTeam(db, owner, 'Mine');
    const theirs = await createOwnedTeam(db, other, 'Theirs');

    expect(
      await refusal(addTeamMember(db, { managerId: owner, teamId: theirs.id, personId: report })),
    ).toBe('team_not_owned');
    expect(
      await refusal(addTeamMember(db, { managerId: owner, teamId: mine.id, personId: other })),
    ).toBe('person_not_managed');
    await addTeamMember(db, { managerId: owner, teamId: mine.id, personId: report });
    expect(
      await endTeamMembership(db, { managerId: other, teamId: mine.id, personId: report }),
    ).toBe(false);
  });

  it('hides a handed-over member from the old owner, keeps it, shows it back', async () => {
    const { id } = await createOwnedTeam(db, owner, 'Team');
    const input = { managerId: owner, teamId: id, personId: report };
    await addTeamMember(db, input);

    await handOverPerson(db, { personId: report, fromManagerId: owner, toManagerId: other });
    expect(await listVisibleMembers(db, owner, id)).toEqual([]);
    expect(await endTeamMembership(db, input)).toBe(false);
    expect(await refusal(addTeamMember(db, input))).toBe('person_not_managed');

    await handOverPerson(db, { personId: report, fromManagerId: other, toManagerId: owner });
    expect((await listVisibleMembers(db, owner, id)).map((row) => row.personId)).toEqual([report]);
  });

  it('re-adds a member whose membership ended while the add waited', async () => {
    const { id } = await createOwnedTeam(db, owner, 'Team');
    const input = { managerId: owner, teamId: id, personId: report };
    await addTeamMember(db, input);
    const holder = new pg.Client({ connectionString: url });
    await holder.connect();
    try {
      await holder.query('begin');
      await holder.query(
        'update core.manager_attachment set updated_at = now() where person_id = $1',
        [report],
      );
      const waiting = refusal(addTeamMember(db, input));
      await new Promise((resolve) => setTimeout(resolve, 300));
      expect(await endTeamMembership(db, input)).toBe(true);
      await holder.query('rollback');
      expect(await waiting).toBe('added');
    } finally {
      await holder.end();
    }
  });

  it('answers busy when an attachment writer holds the attachment past the bound', async () => {
    const { id } = await createOwnedTeam(db, owner, 'Team');
    const holder = new pg.Client({ connectionString: url });
    await holder.connect();
    try {
      await holder.query('begin');
      await holder.query(
        'update core.manager_attachment set updated_at = now() where person_id = $1',
        [report],
      );
      await expect(
        addTeamMember(db, { managerId: owner, teamId: id, personId: report }),
      ).rejects.toBeInstanceOf(PeopleWritesBusyError);
    } finally {
      await holder.query('rollback');
      await holder.end();
    }
  });
});
