import {
  Inject,
  Module,
  RequestMethod,
  type DynamicModule,
  type INestApplication,
  type OnApplicationShutdown,
  type Type,
} from '@nestjs/common';
import { GUARDS_METADATA, METHOD_METADATA } from '@nestjs/common/constants.js';
import { ConfigService } from '@nestjs/config';
import { RouterModule } from '@nestjs/core';
import { ApiTags, ApiTooManyRequestsResponse } from '@nestjs/swagger';

import {
  createModuleDatabase,
  isModuleSetUp,
  moduleRole,
  setUpModules,
  type Database,
  type ModuleDatabase,
} from '@bosco/db';
import { MODULE_DATABASE, type ModuleManifest } from '@bosco/module-sdk';

import type { Env } from '../config/env.js';
import { DATABASE } from '../database/database.module.js';
import { SessionGuard, TOO_MANY_WRITES } from '../auth/session.guard.js';
import { ManagerGuard, ManagerRoute } from '../rights/manager.guard.js';
import { CryptoModule } from '../crypto/crypto.module.js';
import { RightsModule } from '../rights/rights.module.js';
import { coreContractModule } from './core-contract.module.js';
import { ALL_MODULES, ENABLED_MODULES, ModuleJobs } from './module-jobs.js';
import { ModulesController } from './modules.controller.js';
import { assertModuleRetention } from './registry.js';

export { ALL_MODULES, ENABLED_MODULES } from './module-jobs.js';

/** The core's jobs service, global so the core's own services can publish events. */
@Module({})
class ModuleJobsModule {}

// Decorators append: applying them again (a second app in one process) would run each guard twice.
const guarded = new WeakSet<Type<unknown>>();

function guardControllers(manifest: ModuleManifest): void {
  for (const controller of manifest.controllers) {
    if (guarded.has(controller)) continue;
    // Every module route: a signed-in manager linked to a person, checked by the core first, so
    // a module's own guards never see a request before the session and Origin checks.
    ManagerRoute()(controller);
    const guards: unknown[] = Reflect.getMetadata(GUARDS_METADATA, controller) ?? [];
    const core: unknown[] = [SessionGuard, ManagerGuard];
    const own = guards.filter((guard) => !core.includes(guard));
    Reflect.defineMetadata(GUARDS_METADATA, [...core, ...own], controller);
    ApiTags(`module: ${manifest.name}`)(controller);
    documentWriteLimit(controller);
    guarded.add(controller);
  }
}

/** SessionGuard limits every write: document its 429 on the module's write handlers. */
function documentWriteLimit(controller: Type<unknown>): void {
  const prototype = controller.prototype as Record<string, unknown>;
  for (const key of Object.getOwnPropertyNames(prototype)) {
    const handler = prototype[key];
    if (key === 'constructor' || typeof handler !== 'function') continue;
    const method: unknown = Reflect.getMetadata(METHOD_METADATA, handler);
    if (method === undefined || method === RequestMethod.GET) continue;
    const descriptor = Object.getOwnPropertyDescriptor(prototype, key);
    if (descriptor !== undefined) {
      ApiTooManyRequestsResponse(TOO_MANY_WRITES)(prototype, key, descriptor);
    }
  }
}

/** One Nest module per Bosco module: its controllers, its providers, its database, its contract. */
function hostModule(manifest: ModuleManifest): DynamicModule {
  @Module({})
  class ModuleHost implements OnApplicationShutdown {
    constructor(@Inject(MODULE_DATABASE) private readonly db: ModuleDatabase) {}

    async onApplicationShutdown(): Promise<void> {
      await this.db.$client.end();
    }
  }
  Object.defineProperty(ModuleHost, 'name', { value: `BoscoModule(${manifest.name})` });
  guardControllers(manifest);
  // Event and job handlers and GDPR hooks are module providers too, so they can inject
  // MODULE_DATABASE.
  const declared: (Type<unknown> | undefined)[] = [
    ...Object.values(manifest.events ?? {}),
    ...Object.values(manifest.jobs ?? {}),
    manifest.gdpr,
  ];
  const handlers = declared.filter(
    (handler): handler is Type<unknown> =>
      handler !== undefined && !(manifest.providers ?? []).includes(handler),
  );
  return {
    module: ModuleHost,
    imports: [coreContractModule(manifest)],
    controllers: [...manifest.controllers],
    providers: [
      ...(manifest.providers ?? []),
      ...new Set(handlers),
      {
        provide: MODULE_DATABASE,
        inject: [ConfigService],
        // Lazy pool, connected as the module's own role: Postgres refuses it the core schema.
        useFactory: (config: ConfigService<Env, true>) =>
          createModuleDatabase(
            moduleRole(config.get('DATABASE_URL', { infer: true }), manifest.name).connectionString,
          ),
      },
    ],
  };
}

/**
 * Mounts the enabled modules under /api/modules/<name>/. A disabled module is not mounted at
 * all: its routes answer 404 like any unknown path, and its schema and rows stay untouched.
 */
@Module({})
export class ModulesModule {
  static register(
    enabled: readonly ModuleManifest[],
    registered: readonly ModuleManifest[] = enabled,
  ): DynamicModule {
    const hosts = enabled.map((manifest) => ({ name: manifest.name, host: hostModule(manifest) }));
    return {
      module: ModulesModule,
      controllers: [ModulesController],
      imports: [
        {
          module: ModuleJobsModule,
          global: true,
          imports: [CryptoModule, RightsModule],
          providers: [
            { provide: ENABLED_MODULES, useValue: enabled },
            { provide: ALL_MODULES, useValue: registered },
            ModuleJobs,
          ],
          exports: [ENABLED_MODULES, ALL_MODULES, ModuleJobs],
        },
        ...hosts.map(({ host }) => host),
        RouterModule.register(
          hosts.map(({ name, host }) => ({ path: `modules/${name}`, module: host.module })),
        ),
      ],
    };
  }
}

/**
 * Creates each enabled module's role and schema, applies its migrations, then starts pg-boss and
 * the enabled modules' workers; main.ts runs it after the core migrations, before listening.
 * A disabled module set up once gets its role and migrations refreshed too, since erasure runs
 * its hook against the current schema; it gets no routes or workers, its queued work stays.
 */
export async function startEnabledModules(app: INestApplication): Promise<void> {
  const enabled = app.get<readonly ModuleManifest[]>(ENABLED_MODULES);
  const db = app.get<Database>(DATABASE);
  const config = app.get<ConfigService<Env, true>>(ConfigService);
  const url = config.get('DATABASE_URL', { infer: true });
  const all = app.get<readonly ModuleManifest[]>(ALL_MODULES);
  assertModuleRetention(all, config.get('MODULE_RETENTION_DAYS', { infer: true }));
  const disabled = all.filter((manifest) => !enabled.some((on) => on.name === manifest.name));
  const setUpBefore: ModuleManifest[] = [];
  for (const manifest of disabled) {
    if (await isModuleSetUp(db, moduleRole(url, manifest.name))) setUpBefore.push(manifest);
  }
  await setUpModules(db, url, [...enabled, ...setUpBefore]);
  await app.get(ModuleJobs).start();
}
