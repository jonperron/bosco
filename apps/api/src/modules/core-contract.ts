import { CiphertextNotOpenedError } from '@bosco/crypto';
import {
  appendAuditEntry,
  findManagedPerson,
  listManagedPersons,
  listMemberTeams,
  listOwnedTeams,
  managedSince,
  type Database,
  type Person,
} from '@bosco/db';
import {
  EncryptionNotConfiguredError,
  type JobData,
  MAX_PURPOSE_LENGTH,
  NoManagerKeyError,
  NotDecryptableError,
  PurposeTooLongError,
  type ContractPerson,
  type CoreContract,
  type ModuleManifest,
  type ModuleRight,
} from '@bosco/module-sdk';
import {
  ConflictException,
  Logger,
  NotImplementedException,
  ServiceUnavailableException,
} from '@nestjs/common';

import type { ManagerKeysService } from '../crypto/manager-keys.service.js';
import type { RightsService } from '../rights/rights.service.js';

export type ManagerKeys = Pick<ManagerKeysService, 'encryptFor' | 'decryptFor'>;
export type ArchivedNoteRights = Pick<RightsService, 'canReadArchivedOneOnOne'>;

/** Queues a module's job for a manager (ModuleJobs). */
export interface ModuleJobQueue {
  enqueue(moduleName: string, managerId: string, name: string, data: JobData): Promise<void>;
}

/** The key service speaks HTTP (501, 409); a module gets typed errors and picks its answer. */
async function keyCall<T>(call: () => Promise<T>): Promise<T> {
  try {
    return await call();
  } catch (error) {
    if (error instanceof NotImplementedException) throw new EncryptionNotConfiguredError();
    if (error instanceof ConflictException) throw new NoManagerKeyError();
    throw error;
  }
}

const AUDIT_UNAVAILABLE = 'Private data cannot be opened: the audit log is unavailable.';
const AUDIT_LOGGER = new Logger('CoreContract');

/** The purpose prefix of 1:1 notes, which only CoreContract.oneOnOne may use. */
const ONE_ON_ONE = 'one-on-one:';

/** The purpose noteOf seals a module's 1:1 field under, for the erasure's re-encryption. */
export const oneOnOnePurpose = (moduleName: string, personId: string, purpose: string): string =>
  `module:${moduleName}:${ONE_ON_ONE}${personId}:${purpose}`;

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

export interface CoreContractDeps {
  readonly module: Pick<ModuleManifest, 'name' | 'rights'>;
  readonly db: Database;
  readonly keys: ManagerKeys;
  readonly jobs: ModuleJobQueue;
  /** Who may read an archived 1:1 note (ONE_ON_ONE_SHARING applied). */
  readonly rights: ArchivedNoteRights;
  /**
   * The manager the contract answers for, read on each call: the request's, once the guards have
   * run, or the one the core recorded for an event or a job.
   */
  readonly managerId: () => string;
  /** BOSCO_CURRENCY, as the core validated it. */
  readonly currency: string;
}

const toContractPerson = ({ id, displayName }: Person): ContractPerson => ({ id, displayName });

/**
 * The core contract one module gets for one request. Rights are the core's: people come from the
 * same access functions as the core's own routes, scoped to the request's manager, and a call the
 * manifest did not declare fails instead of widening the module's reach.
 */
export function buildCoreContract({
  module,
  db,
  keys,
  jobs,
  rights,
  managerId,
  currency,
}: CoreContractDeps): CoreContract {
  const needs = (right: ModuleRight): void => {
    if (!module.rights.includes(right)) {
      throw new Error(`Module "${module.name}" did not declare the right "${right}".`);
    }
  };
  // Prefixed by the core: a module cannot pick another module's purpose, so cannot decrypt it.
  const bind = (purpose: string): string => {
    if (purpose.trim() === '') throw new Error('An encryption purpose is required.');
    // Checked here, before any key call: the module cannot reach the key service another way.
    if (purpose.length > MAX_PURPOSE_LENGTH) throw new PurposeTooLongError();
    return `module:${module.name}:${purpose}`;
  };
  // Plain encrypt cannot forge a 1:1 note: that prefix is oneOnOne's, behind its rights checks.
  const purposeOf = (purpose: string): string => {
    if (purpose.startsWith(ONE_ON_ONE)) throw new Error(`"${ONE_ON_ONE}" purposes are reserved.`);
    return bind(purpose);
  };
  const noteOf = (personId: string, purpose: string): string => {
    if (purpose.trim() === '') throw new Error('An encryption purpose is required.');
    return bind(`${ONE_ON_ONE}${personId}:${purpose}`);
  };
  // No access without a trace: the plaintext reaches the module only once the entry is stored.
  const audited = async (
    plaintext: Uint8Array,
    entry: { actorPersonId: string; purpose: string; subjectPersonId?: string },
  ): Promise<Uint8Array> => {
    try {
      await appendAuditEntry(db, { ...entry, action: 'decrypt', module: module.name });
    } catch (error) {
      plaintext.fill(0);
      // Name and driver code only: the driver error quotes the row it could not write.
      const cause: unknown = error instanceof Error ? error.cause : undefined;
      const code = cause instanceof Object && 'code' in cause ? String(cause.code) : 'unknown';
      AUDIT_LOGGER.error(`Audit write failed: ${code}`);
      throw new ServiceUnavailableException(AUDIT_UNAVAILABLE);
    }
    return plaintext;
  };
  return {
    managerId,
    currency: () => currency,
    people: {
      list: async () => {
        needs('people:read');
        return (await listManagedPersons(db, managerId())).map(toContractPerson);
      },
      find: async (personId) => {
        needs('people:read');
        if (!UUID.test(personId)) return null;
        const found = await findManagedPerson(db, managerId(), personId);
        if (found === null) return null;
        const since = await managedSince(db, managerId(), personId);
        // Handed over between the two reads: not managed any more.
        return since === null ? null : { ...toContractPerson(found), managedSince: since };
      },
    },
    teams: {
      list: async () => {
        needs('people:read');
        return (await listOwnedTeams(db, managerId())).map(({ id, name }) => ({ id, name }));
      },
      ofPerson: async (personId) => {
        needs('people:read');
        if (!UUID.test(personId)) return [];
        return (await listMemberTeams(db, managerId(), personId)).map(({ id, name }) => ({
          id,
          name,
        }));
      },
    },
    encrypt: async (plaintext, purpose) => {
      needs('crypto');
      // The session's manager, never an id the module passes: a module encrypts for no one else.
      return keyCall(() => keys.encryptFor(managerId(), plaintext, purposeOf(purpose)));
    },
    decrypt: async (ciphertext, purpose) => {
      needs('crypto');
      const actorPersonId = managerId();
      const plaintext = await keyCall(() =>
        keys.decryptFor(actorPersonId, ciphertext, purposeOf(purpose)).catch((error: unknown) => {
          // Wrong key, purpose or tampered data: the module can tell it from an outage and omit.
          if (error instanceof CiphertextNotOpenedError) throw new NotDecryptableError();
          throw error;
        }),
      );
      return audited(plaintext, { actorPersonId, purpose });
    },
    oneOnOne: {
      encrypt: async ({ personId, plaintext, purpose }) => {
        needs('crypto');
        if (!UUID.test(personId)) return null;
        // Only the person's current manager writes a note, encrypted for themselves.
        if ((await findManagedPerson(db, managerId(), personId)) === null) return null;
        const bound = noteOf(personId, purpose);
        return keyCall(() => keys.encryptFor(managerId(), plaintext, bound));
      },
      decrypt: async ({ personId, authorManagerId, ciphertext, purpose }) => {
        needs('crypto');
        if (!UUID.test(personId) || !UUID.test(authorManagerId)) return null;
        // The core, not the module, decides whose key opens the note: the contract's manager
        // reads with the author's key only when the rights allow it. The person id is bound in
        // the ciphertext, so a note on another person does not open.
        const actorPersonId = managerId();
        const note = { readerId: actorPersonId, authorId: authorManagerId, personId };
        if (!(await rights.canReadArchivedOneOnOne(note))) return null;
        const bound = noteOf(personId, purpose);
        const plaintext = await keyCall(() =>
          keys.decryptFor(authorManagerId, ciphertext, bound).catch((error: unknown) => {
            // Moved to another record, field or person, or tampered: typed, as plain decrypt.
            if (error instanceof CiphertextNotOpenedError) throw new NotDecryptableError();
            throw error;
          }),
        );
        // Who read (actor), which person (subject), whose note (the author, in the purpose).
        return audited(plaintext, {
          actorPersonId,
          subjectPersonId: personId,
          purpose: `${ONE_ON_ONE}author:${authorManagerId}:${purpose}`,
        });
      },
      canRead: async ({ personId, authorManagerId }) => {
        needs('crypto');
        if (!UUID.test(personId) || !UUID.test(authorManagerId)) return false;
        // The rule decrypt applies, without opening anything: nothing read, nothing audited.
        const note = { readerId: managerId(), authorId: authorManagerId, personId };
        return rights.canReadArchivedOneOnOne(note);
      },
    },
    jobs: {
      enqueue: async (name, data = {}) => {
        needs('jobs');
        // The contract's manager, never one the module names: its handler gets this contract.
        await jobs.enqueue(module.name, managerId(), name, data);
      },
    },
  };
}
