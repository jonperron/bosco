import { and, asc, eq, exists, isNull, sql } from 'drizzle-orm';
import type { Database } from './client.js';
import { violatedConstraint } from './pg-errors.js';
import { isLockTimeout, PeopleWritesBusyError } from './people-lock.js';
import { managerAttachment, person, team, teamMembership } from './schema.js';

// The teams of lot 5. A team belongs to the manager named by team.manager_person_id: only they
// see and edit it. Its members are open memberships; the owner sees a member only while they
// manage that person now. A handover ends the person's memberships in the previous manager's
// teams (handOverPerson, in access.ts). Callers pass well-formed uuids.

export type Team = typeof team.$inferSelect;

export interface TeamMember {
  readonly personId: string;
  readonly displayName: string;
  readonly startedAt: Date;
}

/** Why a member could not be added. */
export type TeamMemberRefusal = 'team_not_owned' | 'person_not_managed' | 'already_member';

export class TeamMemberRefusedError extends Error {
  constructor(readonly reason: TeamMemberRefusal) {
    super(`Team member refused: ${reason}.`);
    this.name = 'TeamMemberRefusedError';
  }
}

/** How long adding a member waits for a concurrent attachment writer (handover, import). */
const ATTACHMENT_LOCK_TIMEOUT = '5s';

const ownedBy = (managerId: string, teamId: string) =>
  and(eq(team.id, teamId), eq(team.managerPersonId, managerId));

/** The manager currently manages the person the outer row names. */
const managesNow = (db: Database, managerId: string, personId: typeof teamMembership.personId) =>
  exists(
    db
      .select({ id: managerAttachment.id })
      .from(managerAttachment)
      .where(
        and(
          eq(managerAttachment.personId, personId),
          eq(managerAttachment.managerId, managerId),
          isNull(managerAttachment.endedAt),
        ),
      ),
  );

/** The teams the manager owns, by name. */
export async function listOwnedTeams(db: Database, managerId: string): Promise<Team[]> {
  return db
    .select()
    .from(team)
    .where(eq(team.managerPersonId, managerId))
    .orderBy(asc(team.name), asc(team.id));
}

/** The team, if the manager owns it; null otherwise, whether or not it exists. */
export async function findOwnedTeam(
  db: Database,
  managerId: string,
  teamId: string,
): Promise<Team | null> {
  const [row] = await db.select().from(team).where(ownedBy(managerId, teamId));
  return row ?? null;
}

export async function createOwnedTeam(
  db: Database,
  managerId: string,
  name: string,
): Promise<Team> {
  const [row] = await db.insert(team).values({ name, managerPersonId: managerId }).returning();
  if (!row) throw new Error('The team insert returned no row.');
  return row;
}

/** Renames the team if the manager owns it; null otherwise. */
export async function renameOwnedTeam(
  db: Database,
  managerId: string,
  teamId: string,
  name: string,
): Promise<Team | null> {
  const [row] = await db.update(team).set({ name }).where(ownedBy(managerId, teamId)).returning();
  return row ?? null;
}

/** The manager's teams the person is an open member of, by name, while the manager manages them. */
export async function listMemberTeams(
  db: Database,
  managerId: string,
  personId: string,
): Promise<Pick<Team, 'id' | 'name'>[]> {
  return db
    .select({ id: team.id, name: team.name })
    .from(teamMembership)
    .innerJoin(team, eq(team.id, teamMembership.teamId))
    .where(
      and(
        eq(teamMembership.personId, personId),
        isNull(teamMembership.endedAt),
        eq(team.managerPersonId, managerId),
        managesNow(db, managerId, teamMembership.personId),
      ),
    )
    .orderBy(asc(team.name), asc(team.id));
}

/**
 * The open members of the team whom the manager manages now, by name. The caller checks that
 * the manager owns the team.
 */
export async function listVisibleMembers(
  db: Database,
  managerId: string,
  teamId: string,
): Promise<TeamMember[]> {
  return db
    .select({
      personId: teamMembership.personId,
      displayName: person.displayName,
      startedAt: teamMembership.startedAt,
    })
    .from(teamMembership)
    .innerJoin(person, eq(person.id, teamMembership.personId))
    .where(
      and(
        eq(teamMembership.teamId, teamId),
        isNull(teamMembership.endedAt),
        managesNow(db, managerId, teamMembership.personId),
      ),
    )
    .orderBy(asc(person.displayName), asc(person.id));
}

/**
 * Adds a person the manager manages now to a team they own. No people-writes lock: this writes
 * neither a person nor an attachment. A share lock on the person's open attachment keeps the
 * "manages now" check true until commit instead: a handover or import must update that row to
 * end it, so it waits for this transaction (and this one waits, bounded, for theirs).
 */
export async function addTeamMember(
  db: Database,
  input: { readonly managerId: string; readonly teamId: string; readonly personId: string },
): Promise<TeamMember> {
  const { managerId, teamId, personId } = input;
  try {
    return await db.transaction(async (tx) => {
      const owned = await tx.select({ id: team.id }).from(team).where(ownedBy(managerId, teamId));
      if (owned.length === 0) throw new TeamMemberRefusedError('team_not_owned');
      await tx.execute(sql`set local lock_timeout = ${sql.raw(`'${ATTACHMENT_LOCK_TIMEOUT}'`)}`);
      const attachment = await tx
        .select({ id: managerAttachment.id })
        .from(managerAttachment)
        .where(
          and(
            eq(managerAttachment.personId, personId),
            eq(managerAttachment.managerId, managerId),
            isNull(managerAttachment.endedAt),
          ),
        )
        .for('share');
      if (attachment.length === 0) throw new TeamMemberRefusedError('person_not_managed');
      const [added] = await tx
        .insert(teamMembership)
        // The clock after the wait, not the transaction start: an end committed meanwhile is
        // earlier.
        .values({ teamId, personId, startedAt: sql`clock_timestamp()` })
        .returning({ personId: teamMembership.personId, startedAt: teamMembership.startedAt });
      const [named] = await tx
        .select({ displayName: person.displayName })
        .from(person)
        .where(eq(person.id, personId));
      if (!added || !named) throw new Error('The membership insert returned no row.');
      return { ...added, displayName: named.displayName };
    });
  } catch (error) {
    if (violatedConstraint(error) === 'team_membership_no_overlap') {
      throw new TeamMemberRefusedError('already_member');
    }
    if (isLockTimeout(error)) throw new PeopleWritesBusyError();
    throw error;
  }
}

/**
 * Ends the person's open membership of a team the manager owns, if the manager manages the
 * person now (a hidden member cannot be ended either). The row stays, as history. Returns
 * whether a membership ended.
 */
export async function endTeamMembership(
  db: Database,
  input: { readonly managerId: string; readonly teamId: string; readonly personId: string },
): Promise<boolean> {
  const { managerId, teamId, personId } = input;
  const ended = await db
    .update(teamMembership)
    .set({ endedAt: sql`clock_timestamp()` })
    .where(
      and(
        eq(teamMembership.teamId, teamId),
        eq(teamMembership.personId, personId),
        isNull(teamMembership.endedAt),
        exists(db.select({ id: team.id }).from(team).where(ownedBy(managerId, teamId))),
        managesNow(db, managerId, teamMembership.personId),
      ),
    )
    .returning({ id: teamMembership.id });
  return ended.length > 0;
}
