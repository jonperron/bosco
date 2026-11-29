import { eq } from 'drizzle-orm';
import type { Database } from './client.js';
import { managerKey } from './schema.js';

/** A manager's key as stored: opaque, versioned @bosco/crypto byte strings. */
export interface StoredManagerKey {
  readonly wrappedKey: Uint8Array;
  readonly recoveryKey: Uint8Array;
}

/**
 * Stores the manager's first key. Returns false, writing nothing, when they already have one:
 * of concurrent first creations exactly one wins, decided by the primary key.
 */
export async function insertManagerKey(
  db: Database,
  managerPersonId: string,
  key: StoredManagerKey,
): Promise<boolean> {
  const rows = await db
    .insert(managerKey)
    .values({ managerPersonId, wrappedKey: key.wrappedKey, recoveryKey: key.recoveryKey })
    .onConflictDoNothing({ target: managerKey.managerPersonId })
    .returning({ managerPersonId: managerKey.managerPersonId });
  return rows.length === 1;
}

export async function findManagerKey(
  db: Database,
  managerPersonId: string,
): Promise<StoredManagerKey | null> {
  const [row] = await db
    .select({ wrappedKey: managerKey.wrappedKey, recoveryKey: managerKey.recoveryKey })
    .from(managerKey)
    .where(eq(managerKey.managerPersonId, managerPersonId));
  return row ?? null;
}
