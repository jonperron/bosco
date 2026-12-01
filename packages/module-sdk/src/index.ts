import type { Provider, Type } from '@nestjs/common';
import type { NodePgDatabase } from 'drizzle-orm/node-postgres';

/** What a module may ask of the core; the core refuses any contract call its manifest omits. */
export type ModuleRight = 'people:read' | 'crypto' | 'events:subscribe' | 'jobs';

/**
 * The domain events the core publishes, once the change they describe has committed (a rolled
 * back change publishes nothing). Payloads carry ids only.
 */
export interface CoreEvents {
  /**
   * A manager handed a person over to another manager. Handlers get the contract of
   * `previousManagerId`, whose records about the person the handover concerns; that contract no
   * longer finds the person (`people.find` answers null).
   */
  readonly 'person.handed-over': {
    readonly personId: string;
    readonly previousManagerId: string;
    readonly newManagerId: string;
  };
}

export type CoreEventName = keyof CoreEvents;

/**
 * A JSON object, stored in plain text with the job: ids or ciphertext only, never private
 * plaintext such as a note.
 */
export type JobData = Readonly<Record<string, unknown>>;

/**
 * Handles one core event, outside any request. `core` is bound to the manager the core names for
 * the event (see CoreEvents). A thrown error retries the delivery, then fails it, both logged with
 * the error's message: keep personal data out of it.
 * Handlers are module providers: inject MODULE_DATABASE, never CORE_CONTRACT (request-scoped).
 */
export interface EventHandler<E extends CoreEventName = CoreEventName> {
  handle(event: CoreEvents[E], core: CoreContract): Promise<void>;
}

/** Runs one of the module's jobs; `core` is bound to the manager who enqueued it. */
export interface JobHandler {
  handle(data: JobData, core: CoreContract): Promise<void>;
}

/**
 * A module's GDPR hooks (lot 8), called by the core outside any request with `core` bound to the
 * manager acting: a module provider, so it may inject MODULE_DATABASE, never CORE_CONTRACT.
 */
export interface GdprHooks {
  /**
   * Everything the module holds about the person that `core`'s manager can read in clear, as
   * JSON. The core has checked that the manager is the person or manages them now. Leave out
   * entirely what `core.decrypt` refuses (NotDecryptableError, NoManagerKeyError,
   * EncryptionNotConfiguredError): no ciphertext, no count, no metadata.
   */
  export(personId: string, core: CoreContract): Promise<unknown>;
}

/**
 * Deletes every row the module holds that names the person (lot 8 erasure), through `db`: a
 * client connected as the module's own role. A plain function, not a provider: the core runs it
 * for every module compiled into the image, enabled or not, and a disabled module has no Nest
 * container. It gets no contract and decrypts nothing. It must be idempotent: the core runs it
 * again when a retry follows a partial failure. A thrown error stops the erasure before the core
 * deletes anything; keep personal data out of its message.
 */
export type GdprErase = (personId: string, db: ModuleDatabase) => Promise<void>;

/** One 1:1 note, as the module stored what CoreContract.oneOnOne.encrypt made for its fields. */
export interface SealedOneOnOne {
  readonly personId: string;
  /** Every sealed field, each with the purpose the module gave oneOnOne.encrypt. May be empty. */
  readonly fields: readonly { readonly ciphertext: Uint8Array; readonly purpose: string }[];
}

/**
 * Opens each field the erased manager wrote and seals it again for the person's current manager,
 * same person and purpose. The module stores `ciphertexts` (in the order of `fields`) with
 * `ownerId` as the note's author. A null entry is a field that no longer opens (tampered, or
 * sealed under another purpose): the core audited it, and the module deletes it, clearing a
 * nullable column or deleting the row that holds it. Any other failure rejects.
 */
export type ResealOneOnOne = (note: SealedOneOnOne) => Promise<{
  readonly ownerId: string;
  readonly ciphertexts: readonly (Uint8Array | null)[];
}>;

/**
 * Hands over the 1:1 notes of an erased manager (lot 8, "Suppression d'un manager"): the core
 * re-encrypts them for each person's current manager instead of deleting them. Plain functions
 * through the module's own role, like GdprErase, run for every module enabled or not, before
 * any erase hook. Keep personal data out of thrown messages.
 */
export interface GdprNoteHandover {
  /** The distinct people the 1:1 notes `authorManagerId` wrote are about. */
  subjects(authorManagerId: string, db: ModuleDatabase): Promise<readonly string[]>;
  /**
   * Re-seals every field of every note `authorManagerId` wrote, through `reseal`, and stores each
   * note at once (one transaction per note): the new ciphertexts, `ownerId` as its author, and
   * still archived (read-only). Idempotent: a moved note no longer names `authorManagerId`, so a
   * retry after a partial failure moves only the rest.
   */
  reencrypt(authorManagerId: string, db: ModuleDatabase, reseal: ResealOneOnOne): Promise<void>;
}

/**
 * Retention (lot 8): deletes the module's rows older than `olderThan` and answers how many went.
 * The daily purge runs it, as the module's role like GdprErase, only when the install sets a
 * retention for the module in MODULE_RETENTION_DAYS. It must be idempotent; keep personal data
 * out of a thrown error's message.
 */
export type ModulePurge = (olderThan: Date, db: ModuleDatabase) => Promise<number>;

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
  /** The core events the module handles. Needs `events:subscribe`. */
  readonly events?: { readonly [E in CoreEventName]?: Type<EventHandler<E>> };
  /** The module's jobs, by name (lowercase words joined by hyphens). Needs `jobs`. */
  readonly jobs?: Readonly<Record<string, Type<JobHandler>>>;
  /** The module's GDPR hooks; a module holding data about people should declare them. */
  readonly gdpr?: Type<GdprHooks>;
  /** Deletes the module's rows about a person; a module holding data about people must declare it. */
  readonly gdprErase?: GdprErase;
  /** Re-encrypts an erased manager's 1:1 notes; a module storing 1:1 notes must declare it. */
  readonly gdprNoteHandover?: GdprNoteHandover;
  /** Deletes the module's time-bounded rows; needed for a retention in MODULE_RETENTION_DAYS. */
  readonly purge?: ModulePurge;
}

/** A person as the core shows them to a module: no email, no attachment history. */
export interface ContractPerson {
  readonly id: string;
  readonly displayName: string;
}

/** A person the manager manages now, with the start of that attachment (the current tenure). */
export interface ManagedContractPerson extends ContractPerson {
  readonly managedSince: Date;
}

/** A team as the core shows it to a module: the manager's own, by name. No members. */
export interface ContractTeam {
  readonly id: string;
  readonly name: string;
}

/** A stored 1:1 note, as CoreContract.oneOnOne.encrypt sealed it, for oneOnOne.decrypt. */
export interface OneOnOneNote {
  readonly personId: string;
  readonly authorManagerId: string;
  readonly ciphertext: Uint8Array;
  readonly purpose: string;
}

/**
 * The only way a module reaches core data, always for one manager: the current request's, or the
 * one the core recorded for an event or a job. The core enforces the rights: a module never sees
 * anything that manager could not.
 */
export interface CoreContract {
  /** The id of the manager this contract answers for, to record who wrote what. No right. */
  managerId(): string;
  /** The install's one currency for amounts, an ISO 4217 code (BOSCO_CURRENCY). No right. */
  currency(): string;
  readonly people: {
    /** The people the manager manages directly, by name. Needs `people:read`. */
    list(): Promise<ContractPerson[]>;
    /**
     * The person if the manager manages them, else null (whether or not they exist), with the
     * start of the current attachment: what the manager wrote before it belongs to an earlier one.
     */
    find(personId: string): Promise<ManagedContractPerson | null>;
  };
  readonly teams: {
    /** The teams the manager owns, by name. Needs `people:read`. */
    list(): Promise<ContractTeam[]>;
    /**
     * The manager's teams the person is an open member of, by name; empty when the manager does
     * not manage the person now (whether or not they exist). Needs `people:read`.
     */
    ofPerson(personId: string): Promise<ContractTeam[]>;
  };
  /**
   * Encrypts with the manager's key. `purpose` names the record, for example `note:<id>`; the
   * core binds it to the module, so another module cannot decrypt it. Needs `crypto`. Rejects
   * with EncryptionNotConfiguredError or NoManagerKeyError when it cannot encrypt, and with
   * PurposeTooLongError past MAX_PURPOSE_LENGTH characters.
   */
  encrypt(plaintext: string | Uint8Array, purpose: string): Promise<Uint8Array>;
  /** The caller owns the returned plaintext: zero it with `fill(0)` once used. Needs `crypto`. */
  decrypt(ciphertext: Uint8Array, purpose: string): Promise<Uint8Array>;
  /**
   * 1:1 notes on a person. The core binds the person id into the ciphertext, so the person it
   * checks the rights on is the note's own. Needs `crypto`; rejects like `encrypt` and `decrypt`.
   * The `one-on-one:<personId>:` prefix counts toward MAX_PURPOSE_LENGTH: 152 characters remain.
   */
  readonly oneOnOne: {
    /**
     * Encrypts a note on a person this manager manages, for this manager; null when they do not
     * manage the person. `purpose` names the record, for example `note:<id>`.
     */
    encrypt(note: {
      readonly personId: string;
      readonly plaintext: string | Uint8Array;
      readonly purpose: string;
    }): Promise<Uint8Array | null>;
    /**
     * Opens a stored note when the core lets this manager read it: its author, always; with
     * ONE_ON_ONE_SHARING on, also the person's current manager, for notes of the person's previous
     * managers. Null when refused. The core picks the key (the author's); the caller zeroes the
     * plaintext. Rejects with NotDecryptableError when the ciphertext does not open (another
     * record's, field's or person's, or tampered).
     */
    decrypt(note: OneOnOneNote): Promise<Uint8Array | null>;
    /**
     * Whether `decrypt` would let this manager read the notes `authorManagerId` wrote on the
     * person, without opening one (for example to list records whose fields stay sealed).
     */
    canRead(note: {
      readonly personId: string;
      readonly authorManagerId: string;
    }): Promise<boolean>;
  };
  readonly jobs: {
    /**
     * Queues one of the module's declared jobs for this manager: its handler gets this manager's
     * contract. `data` is a JSON object of at most 64 KiB. Needs `jobs`.
     */
    enqueue(name: string, data?: JobData): Promise<void>;
  };
}

/**
 * Longest `purpose` encrypt and decrypt accept, in characters (UTF-16 code units). The core keeps
 * the purpose in the audit log, past a person's erasure, so it stays short; `note:<uuid>` fits.
 */
export const MAX_PURPOSE_LENGTH = 200;

/** encrypt/decrypt: the purpose is longer than MAX_PURPOSE_LENGTH; nothing was encrypted. */
export class PurposeTooLongError extends Error {
  constructor() {
    super(`An encryption purpose is at most ${MAX_PURPOSE_LENGTH} characters.`);
    this.name = 'PurposeTooLongError';
  }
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

/**
 * decrypt: the ciphertext does not open with this manager's key (another manager's note, a
 * different purpose, or tampered data). A GDPR export omits such a record.
 */
export class NotDecryptableError extends Error {
  constructor() {
    super("This ciphertext does not open with this manager's key.");
    this.name = 'NotDecryptableError';
  }
}

/** Injection token of the request's CoreContract (request-scoped). */
export const CORE_CONTRACT = Symbol('bosco.core-contract');

/** Injection token of the module's Drizzle client: its own role, its own schema, nothing else. */
export const MODULE_DATABASE = Symbol('bosco.module-database');

export type ModuleDatabase = NodePgDatabase;
