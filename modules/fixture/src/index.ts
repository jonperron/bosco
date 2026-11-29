import { fileURLToPath } from 'node:url';

import type { ModuleManifest } from '@bosco/module-sdk';

import { FixtureController } from './fixture.controller.js';

/** Proves the framework in tests: reads people through the contract and rows of its own table. */
export const fixtureModule: ModuleManifest = {
  name: 'fixture',
  version: '0.0.1',
  rights: ['people:read'],
  controllers: [FixtureController],
  // Same relative path from src/ and dist/.
  migrationsFolder: fileURLToPath(new URL('../migrations', import.meta.url)),
};
