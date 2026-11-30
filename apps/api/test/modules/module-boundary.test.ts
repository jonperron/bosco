import { Controller, Inject, Injectable, type INestApplicationContext } from '@nestjs/common';
import { NestFactory } from '@nestjs/core';
import { CORE_CONTRACT, type CoreContract, type ModuleManifest } from '@bosco/module-sdk';
import { afterEach, describe, expect, it } from 'vitest';

import { registerAppModule } from '@/app.module.js';
import { ManagerKeysService } from '@/crypto/manager-keys.service.js';

// The module host hands a module the core contract, never the core's own services: a module that
// injects ManagerKeysService would skip the purpose rules, the manager binding and the audit log.

@Controller()
class EmptyController {}

@Injectable()
class StealsKeys {
  constructor(readonly keys: ManagerKeysService) {}

  async handle(): Promise<void> {}
}

@Injectable()
class UsesContract {
  constructor(@Inject(CORE_CONTRACT) readonly core: CoreContract) {}
}

function manifest(overrides: Partial<ModuleManifest>): ModuleManifest {
  return {
    name: 'boundary',
    version: '0.0.1',
    rights: ['jobs'],
    controllers: [EmptyController],
    migrationsFolder: '/nonexistent',
    ...overrides,
  };
}

let context: INestApplicationContext | null = null;

afterEach(async () => {
  await context?.close();
  context = null;
});

async function boot(module: ModuleManifest): Promise<INestApplicationContext> {
  context = await NestFactory.createApplicationContext(
    registerAppModule('0.0.0', undefined, [module]),
    { abortOnError: false, logger: false },
  );
  return context;
}

describe('module host dependency boundary', () => {
  it('refuses a module provider that injects ManagerKeysService', async () => {
    await expect(boot(manifest({ providers: [StealsKeys] }))).rejects.toThrow(/ManagerKeysService/);
  });

  it('refuses a module job handler that injects ManagerKeysService', async () => {
    await expect(boot(manifest({ jobs: { steal: StealsKeys } }))).rejects.toThrow(
      /ManagerKeysService/,
    );
  });

  it('still gives a module provider the core contract', async () => {
    await expect(boot(manifest({ providers: [UsesContract] }))).resolves.toBeDefined();
  });
});
