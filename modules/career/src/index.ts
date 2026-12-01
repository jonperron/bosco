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
import { ObjectivesController } from './objectives.controller.js';
import { ObjectivesGdpr } from './objectives.gdpr.js';
import { ObjectivesService } from './objectives.service.js';
import { OneOnOnesController } from './one-on-ones.controller.js';
import { handOverOneOnOnes, OneOnOnesGdpr } from './one-on-ones.gdpr.js';
import { archiveHandedOver, OneOnOnesService, PURPOSES } from './one-on-ones.service.js';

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
 * Carrière: 1:1s, shared career paths and objectives (openwiki/modules/career.md); training plans
 * come next. One GDPR hook exports every slice (CareerGdpr).
 */
export const careerModule: ModuleManifest = {
  name: 'career',
  version: '0.1.0',
  rights: ['people:read', 'crypto', 'events:subscribe'],
  controllers: [CareerPathsController, OneOnOnesController, ObjectivesController],
  providers: [
    CareerPathsService,
    OneOnOnesService,
    ObjectivesService,
    CareerPathsGdpr,
    OneOnOnesGdpr,
    ObjectivesGdpr,
    CareerGdpr,
  ],
  gdpr: CareerGdpr,
  gdprErase: eraseCareerPerson,
  gdprNoteHandover: handOverOneOnOnes,
  events: { 'person.handed-over': ArchiveOnHandover },
  // Same relative path from src/ and dist/.
  migrationsFolder: fileURLToPath(new URL('../migrations', import.meta.url)),
};
