import { HttpException, Inject, Injectable, Logger } from '@nestjs/common';
import { ConfigService } from '@nestjs/config';

import {
  appendAuditEntry,
  createModuleDatabase,
  deleteAuditEntriesBefore,
  ErasureRefusedError,
  findDepartedPeople,
  isModuleSetUp,
  moduleRole,
  type Database,
} from '@bosco/db';
import type { ModuleManifest, ModulePurge } from '@bosco/module-sdk';

import type { Env } from '../config/env.js';
import { DATABASE } from '../database/database.module.js';
import { ALL_MODULES, ModuleJobs } from '../modules/module-jobs.js';
import { PersonEraseService } from './person-erase.service.js';

const DAY_MS = 24 * 3600 * 1000;
/** Bound on each statement of a module's purge hook; no core lock is held meanwhile. */
const MODULE_PURGE_TIMEOUT_MS = 60_000;

/** The stable code of a failure, for the log and the audit entry; never its message. */
function failureCode(error: unknown): string {
  if (error instanceof ErasureRefusedError) return error.reason;
  if (error instanceof HttpException) {
    const body = error.getResponse();
    const code = body instanceof Object && 'code' in body ? body.code : undefined;
    return typeof code === 'string' ? code : String(error.getStatus());
  }
  // Drizzle wraps the driver error: its Postgres code sits on the cause.
  const source: unknown = error instanceof Error && error.cause ? error.cause : error;
  const code = source instanceof Object && 'code' in source ? source.code : undefined;
  return typeof code === 'string' ? code : 'error';
}

const tally = (counts: ReadonlyMap<string, number>): string =>
  [...counts].map(([code, count]) => ` ${code}=${count}`).join('');

/**
 * The daily retention purge (lot 8), set in `.env`: audit entries past AUDIT_LOG_RETENTION_DAYS,
 * people departed for DEPARTED_PEOPLE_RETENTION_DAYS (erased whole through the GDPR erasure), and
 * each module's purge hook per MODULE_RETENTION_DAYS. Each category that is on appends one
 * `purge` audit entry with no actor (system) and counts only, even when it deleted nothing: the
 * trace that the run happened.
 */
@Injectable()
export class RetentionService {
  private readonly logger = new Logger(RetentionService.name);

  constructor(
    @Inject(DATABASE) private readonly db: Database,
    @Inject(ALL_MODULES) private readonly modules: readonly ModuleManifest[],
    @Inject(ConfigService) private readonly config: ConfigService<Env, true>,
    private readonly eraser: PersonEraseService,
    jobs: ModuleJobs,
  ) {
    jobs.daily('retention-purge', () => this.purge());
  }

  /**
   * One run of the purge; idempotent, so a second run deletes nothing more. Each category runs on
   * its own: a failure is recorded and the others go on; the run then throws, so the job shows it.
   */
  async purge(now = new Date()): Promise<void> {
    const before = (days: number) => new Date(now.getTime() - days * DAY_MS);
    let failed = false;
    const category = async (module: string | null, label: string, run: () => Promise<string>) => {
      try {
        await this.record(module, `${label} ${await run()}`);
      } catch (error) {
        failed = true;
        const code = failureCode(error);
        // A module's message may carry personal data: log the category and the code only.
        this.logger.error(`Retention purge of ${module ?? label} failed (code ${code})`);
        // The audit write may fail for the same reason (database down): the others still run.
        await this.record(module, `${label} failed=${code}`).catch((recordError: unknown) => {
          this.logger.error(
            `Could not record the purge failure (code ${failureCode(recordError)})`,
          );
        });
      }
    };
    const auditDays = this.config.get('AUDIT_LOG_RETENTION_DAYS', { infer: true });
    if (auditDays !== null) {
      await category(null, 'audit-log', async () => {
        return `deleted=${await deleteAuditEntriesBefore(this.db, before(auditDays))}`;
      });
    }
    const departedDays = this.config.get('DEPARTED_PEOPLE_RETENTION_DAYS', { infer: true });
    if (departedDays !== null) {
      await category(null, 'departed-people', async () => {
        const { summary, allSkipsExpected } = await this.purgeDeparted(before(departedDays));
        failed ||= !allSkipsExpected;
        return summary;
      });
    }
    const moduleDays = this.config.get('MODULE_RETENTION_DAYS', { infer: true });
    for (const { name, purge } of this.modules) {
      const days = Object.hasOwn(moduleDays, name) ? moduleDays[name] : undefined;
      if (days === undefined || purge === undefined) continue;
      await category(name, 'module', () => this.purgeModule(name, purge, before(days)));
    }
    if (failed) throw new Error('The retention purge failed in at least one category.');
  }

  /**
   * Erases each departed person; a refused or failed one is skipped and counted by its code. Only
   * not_departed (attached again meanwhile) is an expected skip; any other fails the run.
   */
  private async purgeDeparted(
    before: Date,
  ): Promise<{ summary: string; allSkipsExpected: boolean }> {
    let erased = 0;
    const skipped = new Map<string, number>();
    for (const personId of await findDepartedPeople(this.db, before)) {
      try {
        await this.eraser.eraseDeparted(personId, before);
        erased += 1;
      } catch (error) {
        const code = failureCode(error);
        this.logger.warn(`Retention purge: a departed person was not erased (code ${code})`);
        skipped.set(code, (skipped.get(code) ?? 0) + 1);
      }
    }
    const allSkipsExpected = [...skipped.keys()].every((code) => code === 'not_departed');
    return { summary: `erased=${erased}${tally(skipped)}`, allSkipsExpected };
  }

  private async purgeModule(name: string, purge: ModulePurge, before: Date): Promise<string> {
    const identity = moduleRole(this.config.get('DATABASE_URL', { infer: true }), name);
    // Never set up (never enabled on this install): it holds no rows.
    if (!(await isModuleSetUp(this.db, identity))) return 'deleted=0';
    const moduleDb = createModuleDatabase(identity.connectionString, MODULE_PURGE_TIMEOUT_MS);
    try {
      return `deleted=${await purge(before, moduleDb)}`;
    } finally {
      // A failing close must not replace the purge's own outcome.
      await moduleDb.$client.end().catch(() => {
        this.logger.warn(`Could not close the purge connection of module ${name}`);
      });
    }
  }

  /** The run's trace: no actor (system), no subject, counts only. */
  private async record(module: string | null, purpose: string): Promise<void> {
    await appendAuditEntry(this.db, { actorPersonId: null, action: 'purge', module, purpose });
  }
}
