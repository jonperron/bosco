import { and, eq, inArray, isNull, or } from 'drizzle-orm';

import { isManagedBy } from './access.js';
import { appendAuditEntry } from './audit-log.js';
import type { Database } from './client.js';
import { lockPeopleWrites, type Transaction } from './people-lock.js';
import { account, managerAttachment, managerKey, person, team, teamMembership } from './schema.js';

/**
 * not_managed: the manager neither is the person nor manages them now (or the person does not
 * exist). still_manages: the person manages someone now; they must hand them over first.
 */
export type ErasureRefusal = 'not_managed' | 'still_manages';

export class ErasureRefusedError extends Error {
  constructor(readonly reason: ErasureRefusal) {
    super(`Erasure refused: ${reason}.`);
    this.name = 'ErasureRefusedError';
  }
}

export interface PersonErasure {
  /** The manager asking: the person's current manager, or the person themselves. */
  readonly managerId: string;
  readonly personId: string;
  /**
   * Runs once the checks passed, before any core row is deleted, inside the transaction that
   * holds the people lock (the module erasures). A rejection rolls the core side back.
   */
  readonly beforeCore: () => Promise<void>;
}

/**
 * Erases everything the core holds about the person, in one transaction under the people lock:
 * the teams they own (with every membership), their memberships, every manager attachment naming
 * them (as the person or as the manager), their encryption key, their account (sessions
 * cascade) and the person; then appends an `erase` audit entry. Audit rows are kept.
 */
export async function erasePerson(
  db: Database,
  { managerId, personId, beforeCore }: PersonErasure,
): Promise<void> {
  await db.transaction(async (tx) => {
    await lockPeopleWrites(tx);
    await assertErasable(tx, managerId, personId);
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
      actorPersonId: managerId,
      action: 'erase',
      subjectPersonId: personId,
    });
  });
}

async function assertErasable(tx: Transaction, managerId: string, personId: string): Promise<void> {
  if (managerId !== personId && !(await isManagedBy(tx, personId, managerId))) {
    throw new ErasureRefusedError('not_managed');
  }
  const reports = await tx
    .select({ id: managerAttachment.id })
    .from(managerAttachment)
    .where(and(eq(managerAttachment.managerId, personId), isNull(managerAttachment.endedAt)))
    .limit(1);
  if (reports.length > 0) throw new ErasureRefusedError('still_manages');
}
