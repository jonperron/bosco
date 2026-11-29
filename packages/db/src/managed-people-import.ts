import { and, eq, inArray, isNull, sql } from 'drizzle-orm';
import type { Database } from './client.js';
import { lockPeopleWrites, PeopleWritesBusyError } from './people-lock.js';
import { managerAttachment, person } from './schema.js';

/** Bound on each statement of an import once the lock is held, so it cannot hold it for long. */
const IMPORT_STATEMENT_TIMEOUT = '5s';

export interface ManagedPersonInput {
  readonly displayName: string;
  readonly email: string;
}

export interface ManagedImportResult {
  readonly created: number;
  readonly updated: number;
}

/**
 * Some rows name a person the manager does not currently manage: someone else's report, someone
 * with no manager, or the manager themselves. Carries the row indexes only, never who manages them.
 */
export class NotManagedPeopleError extends Error {
  constructor(readonly indexes: readonly number[]) {
    super('Some rows name people you do not manage; nothing imported.');
    this.name = 'NotManagedPeopleError';
  }
}

/** A statement of the import ran past its bound: retry later (HTTP 503, as a busy lock). */
export class PeopleImportTimeoutError extends PeopleWritesBusyError {
  override readonly code = 'people_import_timeout';

  constructor() {
    super();
    this.message = 'The people import took too long; try again shortly.';
    this.name = 'PeopleImportTimeoutError';
  }
}

function isStatementTimeout(error: unknown): boolean {
  const cause: unknown = error instanceof Error ? error.cause : error;
  return cause instanceof Object && 'code' in cause && cause.code === '57014';
}

/**
 * The import of one manager, in one transaction: a new email creates a person attached to them,
 * an email of a person they currently manage renames that person, and any other email refuses
 * the whole import (NotManagedPeopleError). No attachment of an existing person changes, so the
 * import can neither move someone else's report nor close a manager cycle. Callers pass rows
 * already validated, with unique emails (case-insensitive).
 */
export async function importManagedPeople(
  db: Database,
  managerId: string,
  rows: readonly ManagedPersonInput[],
): Promise<ManagedImportResult> {
  if (rows.length === 0) return { created: 0, updated: 0 };
  const key = (email: string) => email.toLowerCase();
  const lowerEmail = sql<string>`lower(${person.email})`;
  try {
    return await db.transaction(async (tx) => {
      await lockPeopleWrites(tx);
      await tx.execute(
        sql`set local statement_timeout = ${sql.raw(`'${IMPORT_STATEMENT_TIMEOUT}'`)}`,
      );
      const existing = await tx
        .select({
          id: person.id,
          email: lowerEmail,
          displayName: person.displayName,
          managerId: managerAttachment.managerId,
        })
        .from(person)
        .leftJoin(
          managerAttachment,
          and(eq(managerAttachment.personId, person.id), isNull(managerAttachment.endedAt)),
        )
        .where(
          inArray(
            lowerEmail,
            rows.map((row) => key(row.email)),
          ),
        );
      const byEmail = new Map(existing.map((row) => [row.email, row]));
      const refused = rows.flatMap((row, index) => {
        const found = byEmail.get(key(row.email));
        return found !== undefined && found.managerId !== managerId ? [index] : [];
      });
      if (refused.length > 0) throw new NotManagedPeopleError(refused);

      const newRows = rows.filter((row) => !byEmail.has(key(row.email)));
      if (newRows.length > 0) {
        const inserted = await tx
          .insert(person)
          .values(newRows.map(({ displayName, email }) => ({ displayName, email })))
          .returning({ id: person.id });
        await tx
          .insert(managerAttachment)
          .values(inserted.map(({ id }) => ({ personId: id, managerId })));
      }
      const renamed = rows.flatMap((row) => {
        const found = byEmail.get(key(row.email));
        return found === undefined || found.displayName === row.displayName
          ? []
          : [{ id: found.id, displayName: row.displayName }];
      });
      if (renamed.length > 0) {
        // One statement, so the whole import runs a fixed number of bounded statements.
        const newName = sql.join(
          renamed.map(({ id, displayName }) => sql`when ${id}::uuid then ${displayName}`),
          sql` `,
        );
        await tx
          .update(person)
          .set({ displayName: sql`case ${person.id} ${newName} end` })
          .where(
            inArray(
              person.id,
              renamed.map(({ id }) => id),
            ),
          );
      }
      return { created: newRows.length, updated: renamed.length };
    });
  } catch (error) {
    if (isStatementTimeout(error)) throw new PeopleImportTimeoutError();
    throw error;
  }
}
