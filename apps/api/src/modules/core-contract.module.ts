import { Module, Scope, type DynamicModule } from '@nestjs/common';
import { ConfigService } from '@nestjs/config';
import { REQUEST } from '@nestjs/core';

import type { Database } from '@bosco/db';
import { CORE_CONTRACT, type ModuleManifest } from '@bosco/module-sdk';

import type { Env } from '../config/env.js';
import { CryptoModule } from '../crypto/crypto.module.js';
import { ManagerKeysService } from '../crypto/manager-keys.service.js';
import { DATABASE } from '../database/database.module.js';
import type { ManagerRequest } from '../rights/manager.guard.js';
import { RightsModule } from '../rights/rights.module.js';
import { RightsService } from '../rights/rights.service.js';
import { buildCoreContract } from './core-contract.js';
import { ModuleJobs } from './module-jobs.js';

/**
 * A module's request-scoped core contract. CryptoModule is imported here, not by the module host,
 * and only CORE_CONTRACT is exported: a module provider cannot inject ManagerKeysService and skip
 * the purpose rules, the manager binding or the decrypt audit.
 */
export function coreContractModule(manifest: ModuleManifest): DynamicModule {
  @Module({})
  class CoreContractModule {}
  Object.defineProperty(CoreContractModule, 'name', {
    value: `CoreContract(${manifest.name})`,
  });
  return {
    module: CoreContractModule,
    imports: [CryptoModule, RightsModule],
    providers: [
      {
        provide: CORE_CONTRACT,
        scope: Scope.REQUEST,
        inject: [REQUEST, DATABASE, ManagerKeysService, ModuleJobs, RightsService, ConfigService],
        useFactory: (
          request: ManagerRequest,
          db: Database,
          keys: ManagerKeysService,
          jobs: ModuleJobs,
          rights: RightsService,
          config: ConfigService<Env, true>,
        ) =>
          buildCoreContract({
            module: manifest,
            db,
            keys,
            jobs,
            rights,
            // Request-scoped providers are built before the guards run: read the id on each call.
            managerId: () => {
              if (typeof request.managerId !== 'string') {
                throw new Error('The core contract is only available behind the manager guard.');
              }
              return request.managerId;
            },
            currency: config.get('BOSCO_CURRENCY', { infer: true }),
          }),
      },
    ],
    exports: [CORE_CONTRACT],
  };
}
