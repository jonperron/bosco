import { DynamicModule, Module } from '@nestjs/common';
import { ConfigModule } from '@nestjs/config';

import { AuthModule } from './auth/auth.module.js';
import { GOOGLE_ISSUER } from './auth/auth.service.js';
import { validateEnv } from './config/env.js';
import { CryptoModule } from './crypto/crypto.module.js';
import { DatabaseModule } from './database/database.module.js';
import { GdprModule } from './gdpr/gdpr.module.js';
import type { ModuleManifest } from '@bosco/module-sdk';

import { HealthModule } from './health/health.module.js';
import { ModulesModule } from './modules/modules.module.js';
import { PeopleModule } from './people/people.module.js';
import { RightsModule } from './rights/rights.module.js';
import { TeamsModule } from './teams/teams.module.js';

/** Builds the root module; the built frontend is served by createApp. */
export function registerAppModule(
  version: string,
  oidcIssuer = GOOGLE_ISSUER,
  enabledModules: readonly ModuleManifest[] = [],
  registeredModules: readonly ModuleManifest[] = enabledModules,
): DynamicModule {
  return {
    module: AppModule,
    imports: [
      ConfigModule.forRoot({
        isGlobal: true,
        ignoreEnvFile: true,
        validate: validateEnv,
      }),
      DatabaseModule,
      HealthModule.register(version),
      AuthModule.register(oidcIssuer),
      RightsModule,
      CryptoModule,
      PeopleModule,
      TeamsModule,
      GdprModule,
      ModulesModule.register(enabledModules, registeredModules),
    ],
  };
}

@Module({})
export class AppModule {}
