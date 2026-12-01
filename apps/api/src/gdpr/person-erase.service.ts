import {
  ConflictException,
  Inject,
  Injectable,
  Logger,
  NotFoundException,
  ServiceUnavailableException,
} from '@nestjs/common';
import { ConfigService } from '@nestjs/config';

import {
  createModuleDatabase,
  erasePerson,
  ErasureRefusedError,
  isModuleSetUp,
  moduleRole,
  type Database,
} from '@bosco/db';
import type { ModuleManifest } from '@bosco/module-sdk';

import type { Env } from '../config/env.js';
import { DATABASE } from '../database/database.module.js';
import { ALL_MODULES } from '../modules/module-jobs.js';
import { NOT_MANAGED } from '../people/people.service.js';

/** Bound on each statement and lock wait of a module's erase hook. */
const MODULE_ERASE_TIMEOUT_MS = 5_000;

export const STILL_MANAGES = 'This person still manages someone: hand them over first.';
export const ERASURE_INCOMPLETE =
  'A module could not erase its data; nothing of the core was deleted. Retry the erasure.';

/**
 * GDPR erasure of one person (lot 8). Every module compiled into the image erases first, enabled
 * or not, each as its own role; then the core rows go in one transaction. All of it runs under
 * the people lock, so no handover or attachment change slips between the check and the deletes.
 * A module failure rolls the core side back and answers 503: the modules that already ran stay
 * erased, and a retry runs every module again (each erase is idempotent), then the core.
 */
@Injectable()
export class PersonEraseService {
  private readonly logger = new Logger(PersonEraseService.name);

  constructor(
    @Inject(DATABASE) private readonly db: Database,
    @Inject(ALL_MODULES) private readonly modules: readonly ModuleManifest[],
    @Inject(ConfigService) private readonly config: ConfigService<Env, true>,
  ) {}

  /** For the person's current manager, or the person themselves; 404 for anyone else. */
  async erase(managerId: string, personId: string): Promise<void> {
    try {
      await erasePerson(this.db, {
        managerId,
        personId,
        beforeCore: () => this.eraseModules(personId),
      });
    } catch (error) {
      if (error instanceof ErasureRefusedError) {
        if (error.reason === 'not_managed') throw new NotFoundException(NOT_MANAGED);
        throw new ConflictException({
          statusCode: 409,
          code: 'still_manages',
          message: STILL_MANAGES,
        });
      }
      throw error;
    }
  }

  private async eraseModules(personId: string): Promise<void> {
    const url = this.config.get('DATABASE_URL', { infer: true });
    for (const manifest of this.modules) {
      if (manifest.gdprErase === undefined) continue;
      const identity = moduleRole(url, manifest.name);
      // Never set up (never enabled on this install): it holds no rows, and has no role to use.
      if (!(await isModuleSetUp(this.db, identity))) continue;
      // Bounded: the people lock is held meanwhile, so a stuck module must not block every write.
      const moduleDb = createModuleDatabase(identity.connectionString, MODULE_ERASE_TIMEOUT_MS);
      try {
        await manifest.gdprErase(personId, moduleDb);
      } catch (error) {
        // Drizzle wraps the driver error: its Postgres code sits on the cause.
        const source: unknown = error instanceof Error && error.cause ? error.cause : error;
        const code = source instanceof Object && 'code' in source ? String(source.code) : 'none';
        // The module's message may carry personal data: log the module and the driver code only.
        this.logger.error(`GDPR erasure failed in module ${manifest.name} (code ${code})`);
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
}
