import { loadMasterKeyFromFile, MASTER_KEY_FILE_ENV } from '@bosco/crypto';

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
