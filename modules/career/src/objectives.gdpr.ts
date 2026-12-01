import { MODULE_DATABASE, type GdprErase, type ModuleDatabase } from '@bosco/module-sdk';
import { Inject, Injectable } from '@nestjs/common';

import { eq } from 'drizzle-orm';

import type { ObjectiveResponse } from './objectives.dto.js';
import { loadObjectives } from './objectives.service.js';
import { objective } from './schema.js';

/** The person's objectives, every year: they follow the person and nothing in them is sealed. */
@Injectable()
export class ObjectivesGdpr {
  constructor(@Inject(MODULE_DATABASE) private readonly db: ModuleDatabase) {}

  async export(personId: string): Promise<{ objectives: ObjectiveResponse[] }> {
    return { objectives: await loadObjectives(this.db, personId) };
  }
}

/** Deletes the person's objectives; their key results and links cascade. Idempotent. */
export const eraseObjectivesOf: GdprErase = async (personId, db) => {
  await db.delete(objective).where(eq(objective.personId, personId));
};
