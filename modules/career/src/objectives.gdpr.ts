import { MODULE_DATABASE, type ModuleDatabase } from '@bosco/module-sdk';
import { Inject, Injectable } from '@nestjs/common';

import type { ObjectiveResponse } from './objectives.dto.js';
import { loadObjectives } from './objectives.service.js';

/** The person's objectives, every year: they follow the person and nothing in them is sealed. */
@Injectable()
export class ObjectivesGdpr {
  constructor(@Inject(MODULE_DATABASE) private readonly db: ModuleDatabase) {}

  async export(personId: string): Promise<{ objectives: ObjectiveResponse[] }> {
    return { objectives: await loadObjectives(this.db, personId) };
  }
}
