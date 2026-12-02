import { fileURLToPath } from 'node:url';

import {
  MODULE_DATABASE,
  type CoreEvents,
  type EventHandler,
  type ModuleDatabase,
  type ModuleManifest,
} from '@bosco/module-sdk';
import { Inject, Injectable } from '@nestjs/common';

import { CareerPathsController } from './career-paths.controller.js';
import { CareerPathsGdpr } from './career-paths.gdpr.js';
import { CareerPathsService } from './career-paths.service.js';
import { CareerGdpr, eraseCareerPerson } from './gdpr.js';
import { GrowthController } from './growth.controller.js';
import { GrowthService } from './growth.service.js';
import { ObjectivesController } from './objectives.controller.js';
import { ObjectivesGdpr } from './objectives.gdpr.js';
import { ObjectivesService } from './objectives.service.js';
import { OneOnOnesController } from './one-on-ones.controller.js';
import { handOverOneOnOnes, OneOnOnesGdpr } from './one-on-ones.gdpr.js';
import { archiveHandedOver, OneOnOnesService, PURPOSES } from './one-on-ones.service.js';
import { PlanBuilderController } from './plan-builder.controller.js';
import { PlanBuilderService } from './plan-builder.service.js';
import { ProfileController } from './profile.controller.js';
import { ProfileService } from './profile.service.js';
import { TrainingPlanGdpr } from './training-plan.gdpr.js';
import { TrainingController } from './training.controller.js';
import { TrainingService } from './training.service.js';

export { PURPOSES };

/**
 * A manager change stamps archived_at on the 1:1s the previous manager wrote: they are not
 * transferred. Read-only follows from the core's attachment even before this runs; the stamp
 * dates the archive and makes the row lock refuse any later write.
 */
@Injectable()
export class ArchiveOnHandover implements EventHandler<'person.handed-over'> {
  constructor(@Inject(MODULE_DATABASE) private readonly db: ModuleDatabase) {}

  handle(event: CoreEvents['person.handed-over']): Promise<void> {
    return archiveHandedOver(this.db, event.personId, event.previousManagerId);
  }
}

/**
 * Carrière: 1:1s, shared career paths, objectives, training plans with team budgets, and the
 * plan builder
 * (openwiki/modules/career.md). One GDPR hook exports every slice (CareerGdpr).
 */
export const careerModule: ModuleManifest = {
  name: 'career',
  version: '0.1.0',
  rights: ['people:read', 'crypto', 'events:subscribe'],
  controllers: [
    CareerPathsController,
    OneOnOnesController,
    ObjectivesController,
    GrowthController,
    TrainingController,
    ProfileController,
    PlanBuilderController,
  ],
  providers: [
    CareerPathsService,
    OneOnOnesService,
    ObjectivesService,
    GrowthService,
    TrainingService,
    ProfileService,
    PlanBuilderService,
    CareerPathsGdpr,
    OneOnOnesGdpr,
    ObjectivesGdpr,
    TrainingPlanGdpr,
    CareerGdpr,
  ],
  gdpr: CareerGdpr,
  gdprErase: eraseCareerPerson,
  gdprNoteHandover: handOverOneOnOnes,
  events: { 'person.handed-over': ArchiveOnHandover },
  // Same relative path from src/ and dist/.
  migrationsFolder: fileURLToPath(new URL('../migrations', import.meta.url)),
};
