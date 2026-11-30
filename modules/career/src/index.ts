import { fileURLToPath } from 'node:url';

import type { ModuleManifest } from '@bosco/module-sdk';

import { CareerPathsController } from './career-paths.controller.js';
import { CareerGdpr } from './career-paths.gdpr.js';
import { CareerPathsService } from './career-paths.service.js';

/**
 * Carrière: 1:1s, objectives, career paths and training plans (openwiki/modules/career.md).
 * Each delivery slice adds its own tables and routes; this one has the shared career paths.
 */
export const careerModule: ModuleManifest = {
  name: 'career',
  version: '0.0.1',
  rights: [],
  controllers: [CareerPathsController],
  providers: [CareerPathsService],
  gdpr: CareerGdpr,
  // Same relative path from src/ and dist/.
  migrationsFolder: fileURLToPath(new URL('../migrations', import.meta.url)),
};
