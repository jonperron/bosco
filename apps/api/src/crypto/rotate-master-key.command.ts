import { parseArgs } from 'node:util';

import { CryptoError, loadMasterKeyFromFile, MASTER_KEY_FILE_ENV } from '@bosco/crypto';
import { createDatabase, MasterKeyBusyError, MasterKeyMismatchError } from '@bosco/db';

import {
  DEFAULT_ROTATION_BATCH_SIZE,
  MasterKeyRotationError,
  rotateMasterKey,
} from './master-key-rotation.js';

export interface CommandOutput {
  log(line: string): void;
  error(line: string): void;
}

const USAGE =
  'usage: rotate-master-key --old-key-file <path> --new-key-file <path> [--batch-size <n>]';

const loadKey = (path: string) => loadMasterKeyFromFile({ [MASTER_KEY_FILE_ENV]: path });

/**
 * Our own errors carry fixed text. Any other error may be a driver error, whose message holds the
 * query parameters (wrapped keys, fingerprints): only its Postgres code is shown.
 */
function describeFailure(error: unknown): string {
  if (error instanceof MasterKeyMismatchError) {
    return 'the old key file is not the master key the database is under';
  }
  if (
    error instanceof MasterKeyBusyError ||
    error instanceof MasterKeyRotationError ||
    error instanceof CryptoError
  ) {
    return error.message;
  }
  const codeOf = (value: unknown) =>
    value instanceof Object && 'code' in value && typeof value.code === 'string'
      ? value.code
      : undefined;
  const code = codeOf(error instanceof Error ? error.cause : undefined) ?? codeOf(error);
  return code === undefined ? 'unexpected error' : `database or connection error (code ${code})`;
}

/**
 * Operator command: rewraps every stored manager key from the old master key file to the new
 * one, against the database of DATABASE_URL. Returns the exit code: 0 done, 1 failed (run it
 * again with the same files to resume), 2 bad usage. Never prints key material.
 */
export async function runRotateMasterKey(
  argv: readonly string[],
  env: Readonly<Record<string, string | undefined>>,
  out: CommandOutput = console,
): Promise<number> {
  let options: { oldFile: string; newFile: string; batchSize: number; databaseUrl: string };
  try {
    const { values } = parseArgs({
      args: [...argv],
      options: {
        'old-key-file': { type: 'string' },
        'new-key-file': { type: 'string' },
        'batch-size': { type: 'string', default: String(DEFAULT_ROTATION_BATCH_SIZE) },
      },
    });
    const batchSize = Number(values['batch-size']);
    const oldFile = values['old-key-file'];
    const newFile = values['new-key-file'];
    if (!oldFile || !newFile) throw new Error('both key files are required');
    if (!Number.isInteger(batchSize) || batchSize < 1) {
      throw new Error('--batch-size must be a positive integer');
    }
    if (!env['DATABASE_URL']) throw new Error('DATABASE_URL is not set');
    options = { oldFile, newFile, batchSize, databaseUrl: env['DATABASE_URL'] };
  } catch (error) {
    out.error(`${error instanceof Error ? error.message : String(error)}\n${USAGE}`);
    return 2;
  }

  const db = createDatabase(options.databaseUrl);
  let oldKey: Uint8Array | undefined;
  let newKey: Uint8Array | undefined;
  try {
    oldKey = await loadKey(options.oldFile);
    newKey = await loadKey(options.newFile);
    const result = await rotateMasterKey(db, oldKey, newKey, options.batchSize);
    out.log(
      `Master key rotated: ${result.rewrapped} rewrapped, ${result.alreadyCurrent} already ` +
        'under the new key. Restart the API with the new key file.',
    );
    return 0;
  } catch (error) {
    out.error(
      `Rotation failed: ${describeFailure(error)}. Keep the API stopped and run the command ` +
        'again with the same files to resume.',
    );
    return 1;
  } finally {
    oldKey?.fill(0);
    newKey?.fill(0);
    await db.$client.end();
  }
}
