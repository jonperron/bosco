import {
  Inject,
  Injectable,
  Logger,
  type BeforeApplicationShutdown,
  type Type,
} from '@nestjs/common';
import { ConfigService } from '@nestjs/config';
import { ModuleRef } from '@nestjs/core';
import { sql } from 'drizzle-orm';
import { fromDrizzle, PgBoss, type JobWithMetadata } from 'pg-boss';

import { isModuleName, type Database, type Transaction } from '@bosco/db';
import type {
  CoreContract,
  CoreEventName,
  CoreEvents,
  JobData,
  ModuleManifest,
} from '@bosco/module-sdk';

import type { Env } from '../config/env.js';
import { ManagerKeysService } from '../crypto/manager-keys.service.js';
import { DATABASE } from '../database/database.module.js';
import { RightsService } from '../rights/rights.service.js';
import { buildCoreContract } from './core-contract.js';

/** Injection token of the manifests BOSCO_MODULES enabled. */
export const ENABLED_MODULES = Symbol('ENABLED_MODULES');

/** Injection token of every manifest compiled into the image, enabled or not (GDPR erasure). */
export const ALL_MODULES = Symbol('ALL_MODULES');

/** pg-boss's schema: the app user creates it at startup; module roles get no access to it. */
export const JOBS_SCHEMA = 'pgboss';

/** One queue per module, for its events and its jobs. */
export const moduleQueue = (moduleName: string): string => `bosco-module.${moduleName}`;

/**
 * What the core stores with each queued event or job. Only the core writes it (modules hold no
 * pg-boss handle and their role cannot reach its schema), so `managerId` is always the core's:
 * the manager it named for the event, or the one whose contract enqueued the job.
 */
export interface ModuleJob {
  readonly kind: 'event' | 'job';
  readonly name: string;
  readonly managerId: string;
  readonly data: object;
}

/** For each core event, the manager whose contract its handlers get (see CoreEvents). */
const EVENT_MANAGER: { readonly [E in CoreEventName]: (event: CoreEvents[E]) => string } = {
  'person.handed-over': (event) => event.previousManagerId,
};

const START_TIMEOUT_MS = 60_000;
const STOP_TIMEOUT_MS = 10_000;
const MAX_JOB_DATA_BYTES = 64 * 1024;
const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;
const DAY_SECONDS = 24 * 3600;
/** Daily core tasks run at 03:00 UTC. */
const DAILY_CRON = '0 3 * * *';
/** One queue per daily core task. */
export const dailyQueue = (name: string): string => `bosco-core.${name}`;
const QUEUE_OPTIONS = {
  retryLimit: 3,
  retryDelay: 5,
  retryBackoff: true,
  retryDelayMax: 300,
  // A disabled module's queued work waits for it, like its schema: ten years, not pg-boss's
  // default of 14 days.
  retentionSeconds: 10 * 365 * 24 * 3600,
};

interface Handler {
  handle(input: object, core: CoreContract): Promise<void>;
}

/** The record's own entry: an inherited key such as `constructor` is not a declared handler. */
function own<T>(record: Readonly<Record<string, T>> | undefined, key: string): T | undefined {
  return record !== undefined && Object.hasOwn(record, key) ? record[key] : undefined;
}

function isModuleJob(value: unknown): value is ModuleJob {
  if (typeof value !== 'object' || value === null) return false;
  const job = value as Record<string, unknown>;
  return (
    (job['kind'] === 'event' || job['kind'] === 'job') &&
    typeof job['name'] === 'string' &&
    typeof job['managerId'] === 'string' &&
    UUID.test(job['managerId']) &&
    typeof job['data'] === 'object' &&
    job['data'] !== null
  );
}

/** A manifest declaring events or jobs must hold the matching right, and name its jobs well. */
export function assertBackgroundManifest(manifest: ModuleManifest): void {
  const events = Object.keys(manifest.events ?? {});
  const jobs = Object.keys(manifest.jobs ?? {});
  if (events.length > 0 && !manifest.rights.includes('events:subscribe')) {
    throw new Error(
      `Module "${manifest.name}" handles events without the "events:subscribe" right.`,
    );
  }
  if (jobs.length > 0 && !manifest.rights.includes('jobs')) {
    throw new Error(`Module "${manifest.name}" declares jobs without the "jobs" right.`);
  }
  const unknown = events.filter((name) => !Object.hasOwn(EVENT_MANAGER, name));
  if (unknown.length > 0) {
    throw new Error(
      `Module "${manifest.name}" subscribes to unknown events: ${unknown.join(', ')}.`,
    );
  }
  const badNames = jobs.filter((name) => !isModuleName(name));
  if (badNames.length > 0) {
    throw new Error(`Module "${manifest.name}" has invalid job names: ${badNames.join(', ')}.`);
  }
}

/** pg-boss answers null when it declines a job; for the core that is lost work, so it throws. */
function sent(id: string | null): void {
  if (id === null) throw new Error('pg-boss declined the job.');
}

function describeError(error: unknown): string {
  // Name and message only: a stack or a driver error's detail can quote row values.
  return error instanceof Error ? `${error.name}: ${error.message}` : 'non-Error thrown';
}

/**
 * The core's pg-boss: it delivers core events to the enabled modules that subscribe, and runs
 * the jobs modules queue through their contract. A disabled module gets no worker and no new
 * event; its queued work stays in the table and runs once it is enabled again.
 */
@Injectable()
export class ModuleJobs implements BeforeApplicationShutdown {
  private readonly logger = new Logger(ModuleJobs.name);
  private boss: PgBoss | null = null;
  private readonly dailyTasks = new Map<string, () => Promise<void>>();

  constructor(
    @Inject(ENABLED_MODULES) private readonly enabled: readonly ModuleManifest[],
    @Inject(DATABASE) private readonly db: Database,
    private readonly config: ConfigService<Env, true>,
    private readonly keys: ManagerKeysService,
    private readonly rights: RightsService,
    private readonly moduleRef: ModuleRef,
  ) {
    for (const manifest of enabled) assertBackgroundManifest(manifest);
  }

  /** Starts pg-boss (creating or migrating its schema) and the enabled modules' workers. */
  async start(): Promise<void> {
    if (this.boss !== null) return;
    const boss = new PgBoss({
      connectionString: this.config.get('DATABASE_URL', { infer: true }),
      schema: JOBS_SCHEMA,
      max: 4,
      connectionTimeoutMillis: 10_000,
    });
    // Without a listener, an 'error' event would crash the process.
    boss.on('error', (error: unknown) => this.logger.error(`pg-boss: ${describeError(error)}`));
    this.boss = boss;
    let timer: NodeJS.Timeout | undefined;
    const timeout = new Promise<never>((_, reject) => {
      timer = setTimeout(
        () => reject(new Error(`pg-boss did not start within ${START_TIMEOUT_MS / 1000} s.`)),
        START_TIMEOUT_MS,
      );
    });
    try {
      await Promise.race([boss.start(), timeout]);
    } finally {
      clearTimeout(timer);
    }
    // Finished jobs keep their payload (people ids) until then: JOB_RETENTION_DAYS, kept short.
    const deleteAfterSeconds = this.config.get('JOB_RETENTION_DAYS', { infer: true }) * DAY_SECONDS;
    for (const [name, task] of this.dailyTasks) {
      const queue = dailyQueue(name);
      // No retry: a failed run is logged, and the next day's run covers it.
      await boss.createQueue(queue, { deleteAfterSeconds, retryLimit: 0 });
      await boss.updateQueue(queue, { deleteAfterSeconds, retryLimit: 0 });
      // An upsert keyed on the queue: every instance and restart leaves one schedule, and pg-boss
      // sends one job per occurrence, which one worker takes.
      await boss.schedule(queue, DAILY_CRON);
      await boss.work(queue, async () => {
        try {
          await task();
        } catch (error) {
          this.logger.error(`Daily task ${name} failed: ${describeError(error)}`);
          // pg-boss stores what is thrown with the job: name and message only.
          throw new Error(describeError(error));
        }
      });
    }
    const options = { ...QUEUE_OPTIONS, deleteAfterSeconds };
    for (const manifest of this.enabled) {
      if (manifest.events === undefined && manifest.jobs === undefined) continue;
      const queue = moduleQueue(manifest.name);
      await boss.createQueue(queue, options);
      // createQueue leaves an existing queue as it was: carry changed options over to it.
      await boss.updateQueue(queue, options);
      await boss.work(
        queue,
        { includeMetadata: true, batchSize: 1 },
        async (jobs: JobWithMetadata<object>[]) => {
          for (const job of jobs) await this.run(manifest, job);
        },
      );
    }
  }

  /** Registers a core task pg-boss runs once a day on one instance; call it before start(). */
  daily(name: string, task: () => Promise<void>): void {
    this.dailyTasks.set(name, task);
  }

  async beforeApplicationShutdown(): Promise<void> {
    // Before the core pool closes: running handlers finish, or go back to the queue.
    const boss = this.boss;
    this.boss = null;
    // A boss that failed to start may fail to stop too; the shutdown goes on.
    await boss?.stop({ graceful: true, timeout: STOP_TIMEOUT_MS }).catch((error: unknown) => {
      this.logger.error(`pg-boss did not stop cleanly: ${describeError(error)}`);
    });
  }

  /**
   * Queues a core event for each enabled subscriber, in the caller's transaction: a rolled back
   * change queues nothing. The core names the manager whose contract the handlers get.
   */
  async publish<E extends CoreEventName>(
    tx: Transaction,
    event: E,
    payload: CoreEvents[E],
  ): Promise<void> {
    const subscribers = this.enabled.filter((manifest) => manifest.events?.[event] !== undefined);
    if (subscribers.length === 0) return;
    const boss = this.running();
    const job: ModuleJob = {
      kind: 'event',
      name: event,
      managerId: EVENT_MANAGER[event](payload),
      data: payload,
    };
    for (const manifest of subscribers) {
      sent(await boss.send(moduleQueue(manifest.name), job, { db: fromDrizzle(tx, sql) }));
    }
  }

  /** Queues a declared job of an enabled module, for the manager the contract is bound to. */
  async enqueue(moduleName: string, managerId: string, name: string, data: JobData): Promise<void> {
    const manifest = this.enabled.find((module) => module.name === moduleName);
    if (own(manifest?.jobs, name) === undefined) {
      throw new Error(`Module "${moduleName}" declares no job "${name}".`);
    }
    if (typeof data !== 'object' || data === null || Array.isArray(data)) {
      throw new Error('Job data must be a JSON object.');
    }
    if (Buffer.byteLength(JSON.stringify(data)) > MAX_JOB_DATA_BYTES) {
      throw new Error(`Job data is larger than ${MAX_JOB_DATA_BYTES} bytes.`);
    }
    const job: ModuleJob = { kind: 'job', name, managerId, data };
    sent(await this.running().send(moduleQueue(moduleName), job));
  }

  private running(): PgBoss {
    if (this.boss === null) throw new Error('Module jobs are not started.');
    return this.boss;
  }

  private async run(manifest: ModuleManifest, job: JobWithMetadata<object>): Promise<void> {
    const work = isModuleJob(job.data) ? job.data : null;
    const label = `module ${manifest.name} ${work?.kind ?? 'job'} ${work?.name ?? '?'} (${job.id})`;
    try {
      if (work === null) throw new Error('Malformed job data.');
      await this.dispatch(manifest, work);
    } catch (error) {
      const last = job.retryCount >= job.retryLimit;
      const message =
        `${label} failed on attempt ${job.retryCount + 1}: ${describeError(error)}; ` +
        (last ? 'giving up' : 'will retry');
      if (last) this.logger.error(message);
      else this.logger.warn(message);
      // pg-boss stores what is thrown with the job: name and message only, no stack or detail.
      throw new Error(describeError(error));
    }
  }

  private async dispatch(manifest: ModuleManifest, work: ModuleJob): Promise<void> {
    const type: Type<Handler> | undefined =
      work.kind === 'event'
        ? own<Type<Handler>>(manifest.events, work.name)
        : own(manifest.jobs, work.name);
    if (type === undefined) throw new Error('The module has no handler for it.');
    const handler = this.moduleRef.get(type, { strict: false });
    const core = buildCoreContract({
      module: manifest,
      db: this.db,
      keys: this.keys,
      jobs: this,
      rights: this.rights,
      // Recorded by the core when it queued the work; nothing in the module's data counts.
      managerId: () => work.managerId,
      currency: this.config.get('BOSCO_CURRENCY', { infer: true }),
    });
    await handler.handle(work.data, core);
  }
}
