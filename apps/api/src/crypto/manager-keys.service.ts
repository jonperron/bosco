import { ConflictException, Inject, Injectable, NotImplementedException } from '@nestjs/common';

import { decrypt, encrypt, generateManagerKey, masterKeyFingerprint } from '@bosco/crypto';
import { findManagerKey, insertManagerKey, type Database } from '@bosco/db';

import { DATABASE } from '../database/database.module.js';
import { MASTER_KEY } from './master-key.js';

export const NO_MASTER_KEY = 'Encryption is not configured: set BOSCO_MASTER_KEY_FILE.';
export const KEY_EXISTS = 'You already have an encryption key.';
export const NO_MANAGER_KEY = 'This manager has no encryption key yet.';

export interface ManagerKeyStatus {
  hasKey: boolean;
  encryptionAvailable: boolean;
}

/**
 * Each manager's data key, wrapped by the installation master key, and the in-process
 * encrypt/decrypt that the module contract exposes for the current manager. There is no HTTP
 * route for encrypt or decrypt.
 */
@Injectable()
export class ManagerKeysService {
  constructor(
    @Inject(DATABASE) private readonly db: Database,
    @Inject(MASTER_KEY) private readonly masterKey: Uint8Array | null,
  ) {}

  async status(managerPersonId: string): Promise<ManagerKeyStatus> {
    const key = await findManagerKey(this.db, managerPersonId);
    return { hasKey: key !== null, encryptionAvailable: this.masterKey !== null };
  }

  /**
   * Creates the manager's key and returns their recovery private key, base64: the only time it
   * exists outside the manager's hands. 409 when they already have a key, also for every loser of
   * concurrent first requests (the primary key keeps one row). Refused (MasterKeyMismatchError)
   * when the database moved to another master key: this process must restart with the new file.
   */
  async create(managerPersonId: string): Promise<string> {
    const masterKey = this.requireMasterKey();
    if ((await findManagerKey(this.db, managerPersonId)) !== null) {
      throw new ConflictException(KEY_EXISTS);
    }
    const { wrappedKey, recoveryKey, recoveryPrivateKey } = await generateManagerKey(
      masterKey,
      managerPersonId,
    );
    try {
      const fingerprint = await masterKeyFingerprint(masterKey);
      const key = { wrappedKey, recoveryKey };
      if (!(await insertManagerKey(this.db, managerPersonId, key, fingerprint))) {
        throw new ConflictException(KEY_EXISTS);
      }
      return Buffer.from(recoveryPrivateKey).toString('base64');
    } finally {
      recoveryPrivateKey.fill(0);
    }
  }

  /** Encrypts for the manager; `purpose` names the data and its record, e.g. `note:<id>`. */
  async encryptFor(
    managerPersonId: string,
    plaintext: string | Uint8Array,
    purpose: string,
  ): Promise<Uint8Array> {
    const wrappedKey = await this.wrappedKeyOf(managerPersonId);
    return encrypt(plaintext, wrappedKey, this.requireMasterKey(), {
      ownerId: managerPersonId,
      purpose,
    });
  }

  /** Only the owner's key opens it, under the same purpose. The caller zeroes the result. */
  async decryptFor(
    managerPersonId: string,
    ciphertext: Uint8Array,
    purpose: string,
  ): Promise<Uint8Array> {
    const wrappedKey = await this.wrappedKeyOf(managerPersonId);
    return decrypt(ciphertext, wrappedKey, this.requireMasterKey(), {
      ownerId: managerPersonId,
      purpose,
    });
  }

  private requireMasterKey(): Uint8Array {
    if (this.masterKey === null) throw new NotImplementedException(NO_MASTER_KEY);
    return this.masterKey;
  }

  private async wrappedKeyOf(managerPersonId: string): Promise<Uint8Array> {
    this.requireMasterKey();
    const key = await findManagerKey(this.db, managerPersonId);
    if (key === null) throw new ConflictException(NO_MANAGER_KEY);
    return key.wrappedKey;
  }
}
