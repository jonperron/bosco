import { fileURLToPath } from 'node:url';

import type { ModuleManifest } from '@bosco/module-sdk';

/**
 * Carrière: 1:1s, objectives, career paths and training plans (openwiki/modules/career.md).
 * Skeleton: no table and no route yet; each delivery slice adds its own.
 */
export const careerModule: ModuleManifest = {
  name: 'career',
  version: '0.0.1',
  rights: [],
  controllers: [],
  // Same relative path from src/ and dist/.
  migrationsFolder: fileURLToPath(new URL('../migrations', import.meta.url)),
};
