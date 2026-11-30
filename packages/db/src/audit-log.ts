import type { Database } from './client.js';
import type { Transaction } from './people-lock.js';
import { auditLog, type AUDIT_ACTIONS } from './schema.js';

export type AuditAction = (typeof AUDIT_ACTIONS)[number];

export interface AuditEntry {
  /** The manager who acted; null for a system action, such as the retention purge. */
  readonly actorPersonId: string | null;
  readonly action: AuditAction;
  readonly subjectPersonId?: string | null;
  readonly module?: string | null;
  readonly purpose?: string | null;
}

/** Appends one entry to the audit log; the database stamps the time. Entries are never updated. */
export async function appendAuditEntry(
  db: Database | Transaction,
  { actorPersonId, action, subjectPersonId, module, purpose }: AuditEntry,
): Promise<void> {
  await db.insert(auditLog).values({ actorPersonId, action, subjectPersonId, module, purpose });
}
