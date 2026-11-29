import { findManagedPerson, listManagedPersons, type Database, type Person } from '@bosco/db';
import type { ContractPerson, CoreContract, ModuleManifest, ModuleRight } from '@bosco/module-sdk';

import type { ManagerKeys } from './manager-keys.js';

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

export interface CoreContractDeps {
  readonly module: Pick<ModuleManifest, 'name' | 'rights'>;
  readonly db: Database;
  readonly keys: ManagerKeys;
  /** The manager of the current request; read on each call, once the guards have run. */
  readonly managerId: () => string;
}

const toContractPerson = ({ id, displayName }: Person): ContractPerson => ({ id, displayName });

/**
 * The core contract one module gets for one request. Rights are the core's: people come from the
 * same access functions as the core's own routes, scoped to the request's manager, and a call the
 * manifest did not declare fails instead of widening the module's reach.
 */
export function buildCoreContract({ module, db, keys, managerId }: CoreContractDeps): CoreContract {
  const needs = (right: ModuleRight): void => {
    if (!module.rights.includes(right)) {
      throw new Error(`Module "${module.name}" did not declare the right "${right}".`);
    }
  };
  // Prefixed by the core: a module cannot pick another module's purpose, so cannot decrypt it.
  const purposeOf = (purpose: string): string => {
    if (purpose.trim() === '') throw new Error('An encryption purpose is required.');
    return `module:${module.name}:${purpose}`;
  };
  return {
    people: {
      list: async () => {
        needs('people:read');
        return (await listManagedPersons(db, managerId())).map(toContractPerson);
      },
      find: async (personId) => {
        needs('people:read');
        if (!UUID.test(personId)) return null;
        const found = await findManagedPerson(db, managerId(), personId);
        return found === null ? null : toContractPerson(found);
      },
    },
    encrypt: async (plaintext, purpose) => {
      needs('crypto');
      return keys.encryptFor(managerId(), plaintext, purposeOf(purpose));
    },
    decrypt: async (ciphertext, purpose) => {
      needs('crypto');
      return keys.decryptFor(managerId(), ciphertext, purposeOf(purpose));
    },
  };
}
