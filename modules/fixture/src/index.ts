import { fileURLToPath } from 'node:url';

import type { ModuleManifest } from '@bosco/module-sdk';

import { FixtureController } from './fixture.controller.js';
import { HandedOverHandler, RecordJob } from './fixture.handlers.js';
import { eraseFixturePerson, FixtureGdpr } from './fixture.notes.js';

export { fixtureFailures, fixtureRuns, type FixtureRun } from './fixture.handlers.js';

/**
 * Proves the framework in tests: reads people through the contract and rows of its own table,
 * keeps encrypted notes and exports them through its GDPR hook.
 */
export const fixtureModule: ModuleManifest = {
  name: 'fixture',
  version: '0.0.1',
  rights: ['people:read', 'crypto', 'events:subscribe', 'jobs'],
  events: { 'person.handed-over': HandedOverHandler },
  jobs: { record: RecordJob },
  gdpr: FixtureGdpr,
  gdprErase: eraseFixturePerson,
  controllers: [FixtureController],
  // Same relative path from src/ and dist/.
  migrationsFolder: fileURLToPath(new URL('../migrations', import.meta.url)),
};
