import {
  ConflictException,
  Inject,
  Injectable,
  Logger,
  NotFoundException,
  NotImplementedException,
  ServiceUnavailableException,
} from '@nestjs/common';
import { ConfigService } from '@nestjs/config';

import { CiphertextNotOpenedError, CryptoError } from '@bosco/crypto';
import {
  appendAuditEntry,
  createModuleDatabase,
  currentManagerOf,
  erasePerson,
  ErasureRefusedError,
  isModuleSetUp,
  moduleRole,
  type Database,
} from '@bosco/db';
import type { ModuleDatabase, ModuleManifest, ResealOneOnOne } from '@bosco/module-sdk';

import type { Env } from '../config/env.js';
import { ManagerKeysService, NO_MASTER_KEY } from '../crypto/manager-keys.service.js';
import { DATABASE } from '../database/database.module.js';
import { oneOnOnePurpose } from '../modules/core-contract.js';
import { ALL_MODULES } from '../modules/module-jobs.js';
import { NOT_MANAGED } from '../people/people.service.js';

/** Bound on each statement and lock wait of a module's erase hook. */
const MODULE_ERASE_TIMEOUT_MS = 5_000;

export const STILL_MANAGES = 'This person still manages someone: hand them over first.';
export const ERASURE_INCOMPLETE =
  'A module could not erase its data; nothing of the core was deleted. Retry the erasure.';
export const SUBJECT_UNMANAGED =
  'A person this manager wrote 1:1 notes about has no manager: attach or erase them first.';
export const OWNER_NO_KEY =
  'A manager who would receive these 1:1 notes has no encryption key yet: they create it first.';
export const LOCAL_SELF_ERASURE =
  'Local mode: the implicit manager cannot erase themselves; nothing was deleted.';

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

const conflict = (code: string, message: string): ConflictException =>
  new ConflictException({ statusCode: 409, code, message });

/** Raised by the core's reseal, through the module's hook: the owner's key is gone. */
class OwnerKeyGoneError extends Error {
  override readonly name = 'OwnerKeyGoneError';
}

/**
 * GDPR erasure of one person (lot 8). Every module compiled into the image erases first, enabled
 * or not, each as its own role; then the core rows go in one transaction. All of it runs under
 * the people lock, so no handover or attachment change slips between the check and the deletes.
 * A module failure rolls the core side back and answers 503 (409 if a new owner's key went
 * meanwhile): the modules that already ran stay erased, and a retry runs every module again
 * (each erase is idempotent), then the core.
 * Before any module erases, the 1:1 notes the person wrote as a manager move to each subject's
 * current manager, re-encrypted by the core (plan, "Suppression d'un manager"); the erased key
 * goes with the core rows, so only once every note has moved. A failure after some notes moved
 * leaves them moved (readable by their new owner, archived) and the person not erased, until a
 * retry moves the rest and erases. A field that no longer opens is dropped, with a `discard`
 * audit row that holds no content (plan, 1 Dec 2026); a key failure still fails. Audit rows are
 * written on their own connection: they stay even when the write that follows rolls back (more
 * trace, never less).
 */
@Injectable()
export class PersonEraseService {
  private readonly logger = new Logger(PersonEraseService.name);

  constructor(
    @Inject(DATABASE) private readonly db: Database,
    @Inject(ALL_MODULES) private readonly modules: readonly ModuleManifest[],
    @Inject(ConfigService) private readonly config: ConfigService<Env, true>,
    @Inject(ManagerKeysService) private readonly keys: ManagerKeysService,
  ) {}

  /** For the person's current manager, or the person themselves; 404 for anyone else. */
  async erase(managerId: string, personId: string): Promise<void> {
    // Local mode caches its one manager for the process: erasing it breaks the install. The
    // route accepts an uppercase UUID: compare it lowercased, like the ids Postgres returns.
    if (
      personId.toLowerCase() === managerId &&
      !this.config.get('GOOGLE_AUTH_ENABLED', { infer: true })
    ) {
      throw conflict('local_self_erasure', LOCAL_SELF_ERASURE);
    }
    try {
      await erasePerson(this.db, {
        managerId,
        personId,
        beforeCore: async () => {
          await this.handOverNotes(managerId, personId);
          await this.eraseModules(personId);
        },
      });
    } catch (error) {
      if (error instanceof ErasureRefusedError) {
        if (error.reason === 'not_managed') throw new NotFoundException(NOT_MANAGED);
        throw conflict('still_manages', STILL_MANAGES);
      }
      throw error;
    }
  }

  /**
   * The retention purge's erasure, with no actor: only a person departed before the date, checked
   * again under the people lock. Refusals and module failures propagate unmapped. A departed person
   * has no account, so wrote no 1:1 notes as a manager: there is nothing to hand over.
   */
  async eraseDeparted(personId: string, departedBefore: Date): Promise<void> {
    await erasePerson(this.db, {
      managerId: null,
      departedBefore,
      personId,
      beforeCore: () => this.eraseModules(personId),
    });
  }

  /**
   * Checks that every person the author's 1:1 notes are about has a current manager with a key
   * (409 otherwise, before anything moves), then has each module re-encrypt them for that manager.
   */
  private async handOverNotes(actorId: string, authorId: string): Promise<void> {
    const owners = new Map<string, string>();
    for (const manifest of this.modules) {
      const handover = manifest.gdprNoteHandover;
      if (handover === undefined) continue;
      const subjects = await this.inModule(manifest, async (moduleDb) => {
        const found = await handover.subjects(authorId, moduleDb);
        if (!found.every((id) => UUID.test(id))) throw new Error('A subject is not a person id.');
        return found;
      });
      for (const subject of subjects ?? []) {
        if (owners.has(subject)) continue;
        const owner = await currentManagerOf(this.db, subject);
        if (owner === null) throw conflict('notes_subject_unmanaged', SUBJECT_UNMANAGED);
        owners.set(subject, owner);
      }
    }
    if (owners.size === 0) return;
    for (const owner of new Set(owners.values())) {
      const { hasKey, encryptionAvailable } = await this.keys.status(owner);
      if (!encryptionAvailable) throw new NotImplementedException(NO_MASTER_KEY);
      // Refused rather than creating a key the manager did not ask for: an open point.
      if (!hasKey) throw conflict('notes_owner_no_key', OWNER_NO_KEY);
    }
    for (const manifest of this.modules) {
      const handover = manifest.gdprNoteHandover;
      if (handover === undefined) continue;
      const reseal = this.resealer(manifest.name, actorId, authorId, owners);
      await this.inModule(manifest, (moduleDb) => handover.reencrypt(authorId, moduleDb, reseal));
    }
  }

  /**
   * Opens a field with the author's key and seals it for the subject's manager, under the
   * module's own 1:1 purpose: the module never sees a key or the plaintext. Audited per field.
   */
  private resealer(
    moduleName: string,
    actorId: string,
    authorId: string,
    owners: ReadonlyMap<string, string>,
  ): ResealOneOnOne {
    return async ({ personId, fields }) => {
      const ownerId = owners.get(personId);
      // Written since the check (an accepted limit): this attempt fails, a retry checks it again.
      if (ownerId === undefined) throw new Error('A 1:1 note names a person not checked.');
      const ciphertexts: (Uint8Array | null)[] = [];
      for (const { ciphertext, purpose } of fields) {
        const sealedAs = oneOnOnePurpose(moduleName, personId, purpose);
        const plaintext = await this.keys
          .decryptFor(authorId, ciphertext, sealedAs)
          .catch((error: unknown) => {
            // Only a field that does not open is dropped; a key or setup failure fails the erasure.
            if (error instanceof CiphertextNotOpenedError) return null;
            throw error;
          });
        if (plaintext === null) {
          // Nobody can read it any more: dropped, with a trace that holds no content.
          await appendAuditEntry(this.db, {
            actorPersonId: actorId,
            action: 'discard',
            subjectPersonId: personId,
            module: moduleName,
            purpose: `one-on-one:author:${authorId}:${purpose}`,
          });
          ciphertexts.push(null);
          continue;
        }
        try {
          await appendAuditEntry(this.db, {
            actorPersonId: actorId,
            action: 'reencrypt',
            subjectPersonId: personId,
            module: moduleName,
            purpose: `one-on-one:author:${authorId}:owner:${ownerId}:${purpose}`,
          });
          const sealed = await this.keys
            .encryptFor(ownerId, plaintext, sealedAs)
            .catch((error: unknown) => {
              // The owner's key went since the check: the same answer as the check's.
              throw error instanceof ConflictException ? new OwnerKeyGoneError() : error;
            });
          ciphertexts.push(sealed);
        } finally {
          plaintext.fill(0);
        }
      }
      return { ownerId, ciphertexts };
    };
  }

  private async eraseModules(personId: string): Promise<void> {
    for (const manifest of this.modules) {
      const erase = manifest.gdprErase;
      if (erase === undefined) continue;
      await this.inModule(manifest, (moduleDb) => erase(personId, moduleDb));
    }
  }

  /**
   * Runs `work` as the module's own role; undefined when the module was never set up (never
   * enabled on this install: it holds no rows, and has no role to use). Any failure is a 503,
   * except a new owner's key gone during the handover (409).
   */
  private async inModule<T>(
    manifest: ModuleManifest,
    work: (moduleDb: ModuleDatabase) => Promise<T>,
  ): Promise<T | undefined> {
    const identity = moduleRole(this.config.get('DATABASE_URL', { infer: true }), manifest.name);
    if (!(await isModuleSetUp(this.db, identity))) return undefined;
    // Bounded: the people lock is held meanwhile, so a stuck module must not block every write.
    const moduleDb = createModuleDatabase(identity.connectionString, MODULE_ERASE_TIMEOUT_MS);
    try {
      return await work(moduleDb);
    } catch (error) {
      if (error instanceof OwnerKeyGoneError) throw conflict('notes_owner_no_key', OWNER_NO_KEY);
      // Drizzle wraps the driver error: its Postgres code sits on the cause.
      const source: unknown = error instanceof Error && error.cause ? error.cause : error;
      const code = source instanceof Object && 'code' in source ? String(source.code) : 'none';
      // The module's message may carry personal data: log the module, the driver code and, for a
      // crypto failure, its class (an UnsupportedFormatError points at a rollback), nothing else.
      const kind = error instanceof CryptoError ? `, ${error.name}` : '';
      this.logger.error(`GDPR erasure failed in module ${manifest.name} (code ${code}${kind})`);
      throw new ServiceUnavailableException({
        statusCode: 503,
        code: 'erasure_incomplete',
        message: ERASURE_INCOMPLETE,
      });
    } finally {
      // A failing close must not replace the erasure's own outcome.
      await moduleDb.$client.end().catch(() => {
        this.logger.warn(`Could not close the erasure connection of module ${manifest.name}`);
      });
    }
  }
}
