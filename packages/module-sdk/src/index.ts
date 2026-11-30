import type { Provider, Type } from '@nestjs/common';
import type { NodePgDatabase } from 'drizzle-orm/node-postgres';

/** What a module may ask of the core; the core refuses any contract call its manifest omits. */
export type ModuleRight = 'people:read' | 'crypto';

/**
 * How a module declares itself to the core. The core mounts its controllers under
 * `/api/modules/<name>/`, behind the manager guard, and applies its migrations into its own
 * schema `module_<name>` (hyphens become underscores), as its own Postgres role.
 */
export interface ModuleManifest {
  /** Lowercase words joined by single hyphens, at most 40 characters; the BOSCO_MODULES name. */
  readonly name: string;
  readonly version: string;
  readonly rights: readonly ModuleRight[];
  readonly controllers: readonly Type<unknown>[];
  /** Services of the module; they may inject CORE_CONTRACT and MODULE_DATABASE. */
  readonly providers?: readonly Provider[];
  /** Absolute path of the module's Drizzle migrations folder (with meta/_journal.json). */
  readonly migrationsFolder: string;
}

/** A person as the core shows them to a module: no email, no attachment history. */
export interface ContractPerson {
  readonly id: string;
  readonly displayName: string;
}

/**
 * The only way a module reaches core data, always for the manager of the current request. The
 * core enforces the rights: a module never sees anything that manager could not.
 */
export interface CoreContract {
  readonly people: {
    /** The people the manager manages directly, by name. Needs `people:read`. */
    list(): Promise<ContractPerson[]>;
    /** The person if the manager manages them, else null (whether or not they exist). */
    find(personId: string): Promise<ContractPerson | null>;
  };
  /**
   * Encrypts with the manager's key. `purpose` names the record, for example `note:<id>`; the
   * core binds it to the module, so another module cannot decrypt it. Needs `crypto`. Rejects
   * with EncryptionNotConfiguredError or NoManagerKeyError when it cannot encrypt.
   */
  encrypt(plaintext: string | Uint8Array, purpose: string): Promise<Uint8Array>;
  /** The caller owns the returned plaintext: zero it with `fill(0)` once used. Needs `crypto`. */
  decrypt(ciphertext: Uint8Array, purpose: string): Promise<Uint8Array>;
}

/** encrypt/decrypt: the install has no master key configured (BOSCO_MASTER_KEY_FILE). */
export class EncryptionNotConfiguredError extends Error {
  constructor() {
    super('Encryption is not configured on this install.');
    this.name = 'EncryptionNotConfiguredError';
  }
}

/** encrypt/decrypt: the manager has not created their encryption key yet. */
export class NoManagerKeyError extends Error {
  constructor() {
    super('This manager has no encryption key yet.');
    this.name = 'NoManagerKeyError';
  }
}

/** Injection token of the request's CoreContract (request-scoped). */
export const CORE_CONTRACT = Symbol('bosco.core-contract');

/** Injection token of the module's Drizzle client: its own role, its own schema, nothing else. */
export const MODULE_DATABASE = Symbol('bosco.module-database');

export type ModuleDatabase = NodePgDatabase;
