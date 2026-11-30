import { and, asc, eq, gt, sql } from 'drizzle-orm';
import type { Database } from './client.js';
import { isLockTimeout, type Transaction } from './people-lock.js';
import { managerKey, masterKeyState } from './schema.js';

/** A manager's key as stored: opaque, versioned @bosco/crypto byte strings. */
export interface StoredManagerKey {
  readonly wrappedKey: Uint8Array;
  readonly recoveryKey: Uint8Array;
}

export interface WrappedManagerKey {
  readonly managerPersonId: string;
  readonly wrappedKey: Uint8Array;
}

/** How long a key writer or a rotation waits for the master key state row. */
const MASTER_KEY_LOCK_TIMEOUT = '5s';
/** How long one statement may run: a stalled database fails the request or batch. */
const MASTER_KEY_STATEMENT_TIMEOUT = '30s';

/** The stored master key fingerprint is not the caller's: the master key was rotated. */
export class MasterKeyMismatchError extends Error {
  /** Stable code for HTTP error bodies. */
  readonly code: string = 'master_key_mismatch';

  constructor() {
    super('The database is under another master key: restart with the current master key file.');
    this.name = 'MasterKeyMismatchError';
  }
}

/** A rotation runs or was interrupted, or the state row stayed locked past the bound. */
export class MasterKeyBusyError extends Error {
  /** Stable code for HTTP error bodies. */
  readonly code: string = 'master_key_busy';

  constructor() {
    super('A master key rotation or a key write is in progress; try again shortly.');
    this.name = 'MasterKeyBusyError';
  }
}

/** The Postgres statement_timeout error (57014), raw or wrapped by Drizzle. */
function isStatementTimeout(error: unknown): boolean {
  const cause: unknown = error instanceof Error ? error.cause : error;
  return cause instanceof Object && 'code' in cause && cause.code === '57014';
}

const sameBytes = (left: Uint8Array, right: Uint8Array) =>
  Buffer.from(left).equals(Buffer.from(right));

/**
 * A transaction on the manager keys whose lock waits are bounded (5 s): a timeout throws
 * MasterKeyBusyError. Rotation batches run in one, so a busy row fails the batch, not the wait.
 */
export async function inManagerKeyTransaction<T>(
  db: Database,
  use: (tx: Transaction) => Promise<T>,
): Promise<T> {
  try {
    return await db.transaction(async (tx) => {
      await tx.execute(sql`set local lock_timeout = ${sql.raw(`'${MASTER_KEY_LOCK_TIMEOUT}'`)}`);
      await tx.execute(
        sql`set local statement_timeout = ${sql.raw(`'${MASTER_KEY_STATEMENT_TIMEOUT}'`)}`,
      );
      return use(tx);
    });
  } catch (error) {
    if (isLockTimeout(error) || isStatementTimeout(error)) throw new MasterKeyBusyError();
    throw error;
  }
}

/** Locks the state row (recording `fingerprint` when there is none yet) and returns it. */
async function lockedState(
  tx: Transaction,
  fingerprint: Uint8Array,
  strength: 'share' | 'update',
): Promise<{ fingerprint: Uint8Array; rotating: boolean }> {
  await tx.insert(masterKeyState).values({ fingerprint }).onConflictDoNothing();
  const query = tx
    .select({ fingerprint: masterKeyState.fingerprint, rotating: masterKeyState.rotating })
    .from(masterKeyState);
  const [row] = await (strength === 'share' ? query.for('share') : query.for('update'));
  if (!row) throw new Error('the master key state row is missing');
  return row;
}

/**
 * Stores the manager's first key. Returns false, writing nothing, when they already have one:
 * of concurrent first creations exactly one wins, decided by the primary key. Throws
 * MasterKeyMismatchError when the database is under another master key than the one whose
 * fingerprint is given (a rotation ran): the key would be unreadable after the switch, and
 * MasterKeyBusyError while a rotation has not finished.
 */
export async function insertManagerKey(
  db: Database,
  managerPersonId: string,
  key: StoredManagerKey,
  masterKeyFingerprint: Uint8Array,
): Promise<boolean> {
  return inManagerKeyTransaction(db, async (tx) => {
    const state = await lockedState(tx, masterKeyFingerprint, 'share');
    if (!sameBytes(state.fingerprint, masterKeyFingerprint)) throw new MasterKeyMismatchError();
    if (state.rotating) throw new MasterKeyBusyError();
    const rows = await tx
      .insert(managerKey)
      .values({ managerPersonId, wrappedKey: key.wrappedKey, recoveryKey: key.recoveryKey })
      .onConflictDoNothing({ target: managerKey.managerPersonId })
      .returning({ managerPersonId: managerKey.managerPersonId });
    return rows.length === 1;
  });
}

export async function findManagerKey(
  db: Database | Transaction,
  managerPersonId: string,
): Promise<StoredManagerKey | null> {
  const [row] = await db
    .select({ wrappedKey: managerKey.wrappedKey, recoveryKey: managerKey.recoveryKey })
    .from(managerKey)
    .where(eq(managerKey.managerPersonId, managerPersonId));
  return row ?? null;
}

/** The fingerprint of the master key the database is under, or null before any key was written. */
export async function findMasterKeyFingerprint(db: Database): Promise<Uint8Array | null> {
  const [row] = await db.select({ fingerprint: masterKeyState.fingerprint }).from(masterKeyState);
  return row?.fingerprint ?? null;
}

/**
 * First step of a master key rotation: the state moves from the old fingerprint to the new one,
 * after every key write in flight under the old key has committed. A state already on the new
 * fingerprint is a resumed rotation. Any other fingerprint means the old key file is wrong.
 * Key creation stays refused until finishMasterKeyRotation.
 */
export async function switchMasterKey(
  db: Database,
  oldFingerprint: Uint8Array,
  newFingerprint: Uint8Array,
): Promise<void> {
  await inManagerKeyTransaction(db, async (tx) => {
    const state = await lockedState(tx, newFingerprint, 'update');
    const known = [oldFingerprint, newFingerprint].some((key) => sameBytes(state.fingerprint, key));
    if (!known) throw new MasterKeyMismatchError();
    await tx.update(masterKeyState).set({ fingerprint: newFingerprint, rotating: true });
  });
}

/** Last step of a master key rotation, once every key is rewrapped: key creation reopens. */
export async function finishMasterKeyRotation(
  db: Database,
  newFingerprint: Uint8Array,
): Promise<void> {
  await inManagerKeyTransaction(db, async (tx) => {
    await tx
      .update(masterKeyState)
      .set({ rotating: false })
      .where(eq(masterKeyState.fingerprint, newFingerprint));
  });
}

/** One page of wrapped keys in manager order, after `afterManagerId` (null: from the start). */
export async function listManagerKeysAfter(
  db: Database | Transaction,
  afterManagerId: string | null,
  limit: number,
): Promise<WrappedManagerKey[]> {
  return db
    .select({ managerPersonId: managerKey.managerPersonId, wrappedKey: managerKey.wrappedKey })
    .from(managerKey)
    .where(afterManagerId === null ? undefined : gt(managerKey.managerPersonId, afterManagerId))
    .orderBy(asc(managerKey.managerPersonId))
    .limit(limit);
}

/**
 * Compare-and-swap: replaces the wrapped key only while the row still holds `expected`, the bytes
 * the caller read. False means another writer changed it first; re-read and decide again.
 */
export async function replaceWrappedKey(
  db: Database | Transaction,
  managerPersonId: string,
  expected: Uint8Array,
  wrappedKey: Uint8Array,
): Promise<boolean> {
  const rows = await db
    .update(managerKey)
    .set({ wrappedKey })
    .where(
      and(eq(managerKey.managerPersonId, managerPersonId), eq(managerKey.wrappedKey, expected)),
    )
    .returning({ managerPersonId: managerKey.managerPersonId });
  return rows.length === 1;
}
