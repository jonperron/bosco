import {
  and,
  asc,
  eq,
  exists,
  getTableColumns,
  inArray,
  isNotNull,
  isNull,
  sql,
} from 'drizzle-orm';
import type { Database } from './client.js';
import { violatedConstraint } from './pg-errors.js';
import { lockPeopleWrites, type Transaction } from './people-lock.js';
import { account, managerAttachment, person, team, teamMembership } from './schema.js';

// The data behind the rights of lot 5. Every id is a core.person id: a manager is the person their
// account is linked to (Account.personId). Callers pass well-formed uuids.

export type Person = typeof person.$inferSelect;

/** The write would close a cycle of current manager attachments (A manages B manages A). */
export class ManagerCycleError extends Error {
  constructor() {
    super('This change would make people manage each other in a cycle.');
    this.name = 'ManagerCycleError';
  }
}

/** Another person already has this email (case-insensitive). */
export class PersonEmailConflictError extends Error {
  constructor() {
    super('This email already belongs to another person.');
    this.name = 'PersonEmailConflictError';
  }
}

/** The ids a committed handover changed. */
export interface PersonHandedOver {
  readonly personId: string;
  readonly previousManagerId: string;
  readonly newManagerId: string;
}

export type HandoverRefusal = 'not_current_manager' | 'new_manager_not_eligible';

export class HandoverRefusedError extends Error {
  constructor(readonly reason: HandoverRefusal) {
    super(`Handover refused: ${reason}.`);
    this.name = 'HandoverRefusedError';
  }
}

/** Rethrows the cycle trigger's error as ManagerCycleError, anything else unchanged. */
export function rethrowManagerCycle(error: unknown): never {
  if (violatedConstraint(error) === 'manager_attachment_no_cycle') throw new ManagerCycleError();
  throw error;
}

const currentlyManagedBy = (managerId: string) =>
  and(eq(managerAttachment.managerId, managerId), isNull(managerAttachment.endedAt));

/** The people the manager currently manages directly, by name. Their own reports are not in it. */
export async function listManagedPersons(db: Database, managerId: string): Promise<Person[]> {
  return db
    .select(getTableColumns(person))
    .from(person)
    .innerJoin(managerAttachment, eq(managerAttachment.personId, person.id))
    .where(currentlyManagedBy(managerId))
    .orderBy(asc(person.displayName), asc(person.id));
}

/** Whether the person's current attachment names this manager. */
export async function isManagedBy(
  db: Database | Transaction,
  personId: string,
  managerId: string,
): Promise<boolean> {
  const rows = await db
    .select({ id: managerAttachment.id })
    .from(managerAttachment)
    .where(and(eq(managerAttachment.personId, personId), currentlyManagedBy(managerId)))
    .limit(1);
  return rows.length > 0;
}

/** The person's current manager, null when they have none. */
export async function currentManagerOf(
  db: Database | Transaction,
  personId: string,
): Promise<string | null> {
  const [row] = await db
    .select({ managerId: managerAttachment.managerId })
    .from(managerAttachment)
    .where(and(eq(managerAttachment.personId, personId), isNull(managerAttachment.endedAt)))
    .limit(1);
  return row?.managerId ?? null;
}

/** Whether this manager managed the person once, in an attachment that has ended. */
export async function wasManagerOf(
  db: Database,
  personId: string,
  managerId: string,
): Promise<boolean> {
  const rows = await db
    .select({ id: managerAttachment.id })
    .from(managerAttachment)
    .where(
      and(
        eq(managerAttachment.personId, personId),
        eq(managerAttachment.managerId, managerId),
        isNotNull(managerAttachment.endedAt),
      ),
    )
    .limit(1);
  return rows.length > 0;
}

const managedBy = (db: Database, managerId: string, personId: string) =>
  and(
    eq(person.id, personId),
    exists(
      db
        .select({ id: managerAttachment.id })
        .from(managerAttachment)
        .where(and(eq(managerAttachment.personId, person.id), currentlyManagedBy(managerId))),
    ),
  );

/** The manager's current attachment to the person: when it started, null if there is none. */
export async function managedSince(
  db: Database,
  managerId: string,
  personId: string,
): Promise<Date | null> {
  const [row] = await db
    .select({ startedAt: managerAttachment.startedAt })
    .from(managerAttachment)
    .where(and(eq(managerAttachment.personId, personId), currentlyManagedBy(managerId)))
    .limit(1);
  return row?.startedAt ?? null;
}

/** The person, if the manager currently manages them; null otherwise, whether or not it exists. */
export async function findManagedPerson(
  db: Database,
  managerId: string,
  personId: string,
): Promise<Person | null> {
  const [row] = await db
    .select()
    .from(person)
    .where(managedBy(db, managerId, personId));
  return row ?? null;
}

/** The person signs in with an account: their email follows the account, not the manager. */
export class LinkedPersonEmailError extends Error {
  constructor() {
    super('This person signs in with an account; their email cannot be changed here.');
    this.name = 'LinkedPersonEmailError';
  }
}

/**
 * Updates the person's name or email if the manager currently manages them; null if not managed.
 * Under the people-writes lock, so no handover, import or sign-in link runs between the check and
 * the write. The email of a person linked to an account is refused (LinkedPersonEmailError): an
 * account links by email at first sign-in, and its person must not drift from it.
 */
export async function updateManagedPerson(
  db: Database,
  managerId: string,
  personId: string,
  changes: { readonly displayName?: string; readonly email?: string },
): Promise<Person | null> {
  const { displayName, email } = changes;
  if (displayName === undefined && email === undefined) {
    return findManagedPerson(db, managerId, personId);
  }
  try {
    return await db.transaction(async (tx) => {
      await lockPeopleWrites(tx);
      const [found] = await tx
        .select({ email: person.email, accountId: account.id })
        .from(person)
        .leftJoin(account, eq(account.personId, person.id))
        // managedBy only builds the subquery: it runs here, in the transaction.
        .where(managedBy(db, managerId, personId));
      if (!found) return null;
      const emailChanges = email !== undefined && email.toLowerCase() !== found.email.toLowerCase();
      if (emailChanges && found.accountId !== null) throw new LinkedPersonEmailError();
      // The lock, which every attachment writer takes, keeps the check above valid here.
      const [row] = await tx
        .update(person)
        .set({ displayName, email })
        .where(eq(person.id, personId))
        .returning();
      return row ?? null;
    });
  } catch (error) {
    // No cause: the driver error's detail quotes the email.
    if (violatedConstraint(error) === 'person_email_lower_unique') {
      throw new PersonEmailConflictError();
    }
    throw error;
  }
}

/** Creates a person attached to the manager, in one transaction. */
export async function createManagedPerson(
  db: Database,
  managerId: string,
  input: { readonly displayName: string; readonly email: string },
): Promise<Person> {
  try {
    return await db.transaction(async (tx) => {
      await lockPeopleWrites(tx);
      const [created] = await tx
        .insert(person)
        .values({ displayName: input.displayName, email: input.email })
        .returning();
      if (!created) throw new Error('The person insert returned no row.');
      await tx.insert(managerAttachment).values({ personId: created.id, managerId });
      return created;
    });
  } catch (error) {
    // No cause: the driver error's detail quotes the email.
    if (violatedConstraint(error) === 'person_email_lower_unique') {
      throw new PersonEmailConflictError();
    }
    throw error;
  }
}

/**
 * The current manager hands the person over to another manager, named by the email of their
 * account (case-insensitive; an account linked to a person): their attachment ends and the new one
 * starts at the same instant, in one transaction. The person's open memberships in teams the
 * previous manager owns end at that instant too; the rows stay, as history. The row lock on the
 * open attachment makes a concurrent handover of the same person find it ended and fail with
 * not_current_manager; the cycle trigger refuses a new manager who reports to the person.
 * `inTransaction` runs last, in the same transaction: what it writes (the core's event jobs)
 * commits or rolls back with the handover.
 */
export async function handOverPerson(
  db: Database,
  handover: {
    readonly personId: string;
    readonly fromManagerId: string;
    readonly toManagerEmail: string;
  },
  inTransaction?: (tx: Transaction, handedOver: PersonHandedOver) => Promise<void>,
): Promise<void> {
  const { personId, fromManagerId, toManagerEmail } = handover;
  await db
    .transaction(async (tx) => {
      await lockPeopleWrites(tx);
      // The clock once the row is locked, so the end is never before a concurrent writer's start.
      // Text keeps the microseconds a JS Date would drop.
      const [ended] = await tx
        .update(managerAttachment)
        .set({ endedAt: sql`clock_timestamp()` })
        .where(and(eq(managerAttachment.personId, personId), currentlyManagedBy(fromManagerId)))
        .returning({ at: sql<string>`${managerAttachment.endedAt}::text` });
      // Checked first, so a caller who is not the manager learns nothing about the new manager.
      if (!ended) throw new HandoverRefusedError('not_current_manager');
      const [target] = await tx
        .select({ personId: account.personId })
        .from(account)
        .where(
          and(sql`lower(${account.email}) = lower(${toManagerEmail})`, isNotNull(account.personId)),
        );
      const toManagerId = target?.personId;
      // Postgres reads a UUID in any letter case as the same value; the database returns lowercase.
      const ineligible = [fromManagerId.toLowerCase(), personId.toLowerCase()];
      if (!toManagerId || ineligible.includes(toManagerId)) {
        throw new HandoverRefusedError('new_manager_not_eligible');
      }
      const at = sql`${ended.at}::timestamptz`;
      await tx
        .insert(managerAttachment)
        .values({ personId, managerId: toManagerId, startedAt: at });
      await tx
        .update(teamMembership)
        .set({ endedAt: at })
        .where(
          and(
            eq(teamMembership.personId, personId),
            isNull(teamMembership.endedAt),
            inArray(
              teamMembership.teamId,
              tx.select({ id: team.id }).from(team).where(eq(team.managerPersonId, fromManagerId)),
            ),
          ),
        );
      await inTransaction?.(tx, {
        personId: personId.toLowerCase(),
        previousManagerId: fromManagerId.toLowerCase(),
        newManagerId: toManagerId,
      });
    })
    .catch(rethrowManagerCycle);
}

/** Whether the team belongs to this manager. A team with no owner belongs to no one. */
export async function isTeamOwner(
  db: Database,
  teamId: string,
  managerId: string,
): Promise<boolean> {
  const rows = await db
    .select({ id: team.id })
    .from(team)
    .where(and(eq(team.id, teamId), eq(team.managerPersonId, managerId)))
    .limit(1);
  return rows.length > 0;
}
