import { masterKeyFingerprint, rewrapManagerKey } from '@bosco/crypto';
import {
  findManagerKey,
  finishMasterKeyRotation,
  inManagerKeyTransaction,
  listManagerKeysAfter,
  replaceWrappedKey,
  switchMasterKey,
  type Database,
  type Transaction,
  type WrappedManagerKey,
} from '@bosco/db';

export const DEFAULT_ROTATION_BATCH_SIZE = 100;

export interface MasterKeyRotationResult {
  /** Keys moved from the old master key to the new one by this run. */
  readonly rewrapped: number;
  /** Keys already under the new master key (an earlier, interrupted run), or deleted meanwhile. */
  readonly alreadyCurrent: number;
}

/** A rotation stopped on its own check; the message is fixed text plus a manager id. */
export class MasterKeyRotationError extends Error {
  constructor(message: string, options?: ErrorOptions) {
    super(message, options);
    this.name = 'MasterKeyRotationError';
  }
}

async function rewrap(
  wrappedKey: Uint8Array,
  id: string,
  oldMasterKey: Uint8Array,
  newMasterKey: Uint8Array,
): Promise<Uint8Array> {
  try {
    return await rewrapManagerKey(wrappedKey, id, oldMasterKey, newMasterKey);
  } catch (error) {
    throw new MasterKeyRotationError(
      `cannot rewrap the key of manager ${id}: it opens under neither key file`,
      { cause: error },
    );
  }
}

/**
 * Rewraps one key under the new master key with a compare-and-swap. When another writer changed
 * the row since it was read (a concurrent run), re-reads it and decides again.
 */
async function rewrapRow(
  tx: Transaction,
  row: WrappedManagerKey,
  oldMasterKey: Uint8Array,
  newMasterKey: Uint8Array,
): Promise<'rewrapped' | 'current'> {
  const id = row.managerPersonId;
  let current: Uint8Array | undefined = row.wrappedKey;
  while (current !== undefined) {
    const next = await rewrap(current, id, oldMasterKey, newMasterKey);
    if (next === current) return 'current';
    if (await replaceWrappedKey(tx, id, current, next)) return 'rewrapped';
    current = (await findManagerKey(tx, id))?.wrappedKey;
  }
  // The row was deleted meanwhile: nothing left to rewrap.
  return 'current';
}

/**
 * Master key rotation over every stored manager key. First checks the old key against a stored
 * key, then switches the stored fingerprint, so a process still holding the old key can no longer
 * create keys (MasterKeyMismatchError) and creation waits for the end (MasterKeyBusyError). Then
 * rewraps the keys in manager order, one transaction per batch, and reopens creation. Interrupted,
 * it is resumed by running it again with the same files: keys already under the new key are
 * skipped. Data is untouched: the manager keys themselves do not change.
 */
export async function rotateMasterKey(
  db: Database,
  oldMasterKey: Uint8Array,
  newMasterKey: Uint8Array,
  batchSize: number = DEFAULT_ROTATION_BATCH_SIZE,
): Promise<MasterKeyRotationResult> {
  const oldFingerprint = await masterKeyFingerprint(oldMasterKey);
  const newFingerprint = await masterKeyFingerprint(newMasterKey);
  if (Buffer.from(oldFingerprint).equals(Buffer.from(newFingerprint))) {
    throw new MasterKeyRotationError('the old and new master keys are the same key');
  }
  // Fails before any change when a stored key opens under neither file (wrong old key file).
  const [sample] = await inManagerKeyTransaction(db, (tx) => listManagerKeysAfter(tx, null, 1));
  if (sample) await rewrap(sample.wrappedKey, sample.managerPersonId, oldMasterKey, newMasterKey);
  await switchMasterKey(db, oldFingerprint, newFingerprint);
  let rewrapped = 0;
  let alreadyCurrent = 0;
  let after: string | null = null;
  for (;;) {
    const from = after;
    const batch = await inManagerKeyTransaction(db, async (tx) => {
      const rows = await listManagerKeysAfter(tx, from, batchSize);
      const done: ('rewrapped' | 'current')[] = [];
      for (const row of rows) done.push(await rewrapRow(tx, row, oldMasterKey, newMasterKey));
      return { last: rows.at(-1), done };
    });
    if (batch.last === undefined) break;
    const moved = batch.done.filter((outcome) => outcome === 'rewrapped').length;
    rewrapped += moved;
    alreadyCurrent += batch.done.length - moved;
    after = batch.last.managerPersonId;
  }
  await finishMasterKeyRotation(db, newFingerprint);
  return { rewrapped, alreadyCurrent };
}
