import { timingSafeEqual } from 'node:crypto';

import { loadMasterKeyFromFile, masterKeyFingerprint, MASTER_KEY_FILE_ENV } from '@bosco/crypto';
import { findMasterKeyFingerprint, type Database } from '@bosco/db';

/** Injection token of the installation master key: a Uint8Array, or null when not configured. */
export const MASTER_KEY = Symbol('MASTER_KEY');

/**
 * Null when no file is configured, so installs that need no encryption still start. A file that
 * is configured but unreadable or malformed throws: the API refuses to start on a misconfiguration.
 */
export async function loadConfiguredMasterKey(path: string | null): Promise<Uint8Array | null> {
  if (path === null) return null;
  return loadMasterKeyFromFile({ [MASTER_KEY_FILE_ENV]: path });
}

/**
 * Refuses a master key that is not the one the database is under (a rotation ran, or the file is
 * stale or wrong): serving it would fail every encrypt and decrypt. No stored state yet (no key
 * was ever written) accepts any key; the first key creation records its fingerprint.
 */
export async function assertMasterKeyMatchesState(
  db: Database,
  masterKey: Uint8Array,
): Promise<void> {
  const stored = await findMasterKeyFingerprint(db);
  if (stored === null) return;
  const own = await masterKeyFingerprint(masterKey);
  if (!(stored.length === own.length && timingSafeEqual(stored, own))) {
    throw new Error(
      'The master key file does not match the database: it was rotated, or the file is stale or ' +
        'wrong. Point BOSCO_MASTER_KEY_FILE at the current key file.',
    );
  }
}
