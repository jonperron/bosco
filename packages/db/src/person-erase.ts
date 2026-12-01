import { and, eq, gte, inArray, isNull, lt, not, exists, or, type SQL } from 'drizzle-orm';

import { isManagedBy } from './access.js';
import { appendAuditEntry } from './audit-log.js';
import type { Database } from './client.js';
import { lockPeopleWrites, type Transaction } from './people-lock.js';
import { account, managerAttachment, managerKey, person, team, teamMembership } from './schema.js';

/**
 * not_managed: the manager neither is the person nor manages them now (or the person does not
 * exist). still_manages: the person manages someone now; they must hand them over first.
 * not_departed: the retention purge found the person attached or signed up again meanwhile.
 */
export type ErasureRefusal = 'not_managed' | 'still_manages' | 'not_departed';

export class ErasureRefusedError extends Error {
  constructor(readonly reason: ErasureRefusal) {
    super(`Erasure refused: ${reason}.`);
    this.name = 'ErasureRefusedError';
  }
}

interface ErasureBase {
  readonly personId: string;
  /**
   * Runs once the checks passed, before any core row is deleted, inside the transaction that
   * holds the people lock (the module erasures). A rejection rolls the core side back.
   */
  readonly beforeCore: () => Promise<void>;
}

/**
 * Either a manager asking (the person's current manager, or the person themselves), or the
 * retention purge (system, no actor), which erases only a person departed before the date.
 */
export type PersonErasure = ErasureBase &
  ({ readonly managerId: string } | { readonly managerId: null; readonly departedBefore: Date });

/**
 * Departed before the date: created before it, no account, no current report, no team, and no
 * manager attachment as the person that is current or ended on or after it.
 */
function departedBefore(db: Database | Transaction, before: Date): SQL | undefined {
  const anAccount = db
    .select({ id: account.id })
    .from(account)
    .where(eq(account.personId, person.id));
  const aRecentManager = db
    .select({ id: managerAttachment.id })
    .from(managerAttachment)
    .where(
      and(
        eq(managerAttachment.personId, person.id),
        or(isNull(managerAttachment.endedAt), gte(managerAttachment.endedAt, before)),
      ),
    );
  // Someone who manages people or owns a team is a manager, not a departed person: never listed.
  const aCurrentReport = db
    .select({ id: managerAttachment.id })
    .from(managerAttachment)
    .where(and(eq(managerAttachment.managerId, person.id), isNull(managerAttachment.endedAt)));
  const aTeam = db.select({ id: team.id }).from(team).where(eq(team.managerPersonId, person.id));
  return and(
    lt(person.createdAt, before),
    not(exists(anAccount)),
    not(exists(aRecentManager)),
    not(exists(aCurrentReport)),
    not(exists(aTeam)),
  );
}

/** The people the retention purge erases: departed before the date (see departedBefore). */
export async function findDepartedPeople(db: Database, before: Date): Promise<string[]> {
  const rows = await db
    .select({ id: person.id })
    .from(person)
    .where(departedBefore(db, before))
    .orderBy(person.id);
  return rows.map((row) => row.id);
}

/**
 * Erases everything the core holds about the person, in one transaction under the people lock:
 * the teams they own (with every membership), their memberships, every manager attachment naming
 * them (as the person or as the manager), their encryption key, their account (sessions
 * cascade) and the person; then appends an `erase` audit entry. Audit rows are kept.
 */
export async function erasePerson(db: Database, erasure: PersonErasure): Promise<void> {
  const { personId, beforeCore } = erasure;
  await db.transaction(async (tx) => {
    await lockPeopleWrites(tx);
    if (erasure.managerId === null) {
      await assertDeparted(tx, personId, erasure.departedBefore);
    } else {
      await assertManagedBy(tx, erasure.managerId, personId);
      await assertManagesNoOne(tx, personId);
    }
    await beforeCore();
    const owned = tx.select({ id: team.id }).from(team).where(eq(team.managerPersonId, personId));
    await tx.delete(teamMembership).where(inArray(teamMembership.teamId, owned));
    await tx.delete(team).where(eq(team.managerPersonId, personId));
    await tx.delete(teamMembership).where(eq(teamMembership.personId, personId));
    await tx
      .delete(managerAttachment)
      .where(
        or(eq(managerAttachment.personId, personId), eq(managerAttachment.managerId, personId)),
      );
    await tx.delete(managerKey).where(eq(managerKey.managerPersonId, personId));
    await tx.delete(account).where(eq(account.personId, personId));
    await tx.delete(person).where(eq(person.id, personId));
    await appendAuditEntry(tx, {
      actorPersonId: erasure.managerId,
      action: 'erase',
      subjectPersonId: personId,
    });
  });
}

async function assertManagedBy(
  tx: Transaction,
  managerId: string,
  personId: string,
): Promise<void> {
  if (managerId !== personId && !(await isManagedBy(tx, personId, managerId))) {
    throw new ErasureRefusedError('not_managed');
  }
}

/** Checked again under the lock: the person may have been attached since the purge listed them. */
async function assertDeparted(tx: Transaction, personId: string, before: Date): Promise<void> {
  const found = await tx
    .select({ id: person.id })
    .from(person)
    .where(and(eq(person.id, personId), departedBefore(tx, before)));
  if (found.length === 0) throw new ErasureRefusedError('not_departed');
}

async function assertManagesNoOne(tx: Transaction, personId: string): Promise<void> {
  const reports = await tx
    .select({ id: managerAttachment.id })
    .from(managerAttachment)
    .where(and(eq(managerAttachment.managerId, personId), isNull(managerAttachment.endedAt)))
    .limit(1);
  if (reports.length > 0) throw new ErasureRefusedError('still_manages');
}
