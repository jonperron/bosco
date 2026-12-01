import {
  MODULE_DATABASE,
  type GdprErase,
  type GdprHooks,
  type ModuleDatabase,
} from '@bosco/module-sdk';
import { Inject, Injectable } from '@nestjs/common';
import { asc, eq } from 'drizzle-orm';

import {
  careerCompetency,
  careerExpectation,
  careerLevel,
  careerPath,
} from './career-paths.schema.js';

/**
 * The person's traces in the shared career paths: the rows they changed last (edited_by), which
 * is what the module holds about a manager. Paths name roles, not people: nothing else is theirs.
 */
@Injectable()
export class CareerPathsGdpr implements GdprHooks {
  constructor(@Inject(MODULE_DATABASE) private readonly db: ModuleDatabase) {}

  async export(personId: string) {
    const paths = await this.db
      .select({ id: careerPath.id, name: careerPath.name, editedAt: careerPath.editedAt })
      .from(careerPath)
      .where(eq(careerPath.editedBy, personId))
      .orderBy(asc(careerPath.id));
    const levels = await this.db
      .select({
        id: careerLevel.id,
        pathId: careerLevel.pathId,
        name: careerLevel.name,
        editedAt: careerLevel.editedAt,
      })
      .from(careerLevel)
      .where(eq(careerLevel.editedBy, personId))
      .orderBy(asc(careerLevel.id));
    const competencies = await this.db
      .select({
        id: careerCompetency.id,
        pathId: careerCompetency.pathId,
        name: careerCompetency.name,
        hint: careerCompetency.hint,
        editedAt: careerCompetency.editedAt,
      })
      .from(careerCompetency)
      .where(eq(careerCompetency.editedBy, personId))
      .orderBy(asc(careerCompetency.id));
    const cells = await this.db
      .select({
        id: careerExpectation.id,
        levelId: careerExpectation.levelId,
        competencyId: careerExpectation.competencyId,
        expectedLevel: careerExpectation.expectedLevel,
        description: careerExpectation.description,
        editedAt: careerExpectation.editedAt,
      })
      .from(careerExpectation)
      .where(eq(careerExpectation.editedBy, personId))
      .orderBy(asc(careerExpectation.id));
    return { paths, levels, competencies, cells };
  }
}

/**
 * Erasure: the shared paths stay for every other manager; only the erased manager's name on the
 * rows they changed last goes. Paths name roles, not people, so nothing here is deleted. Each
 * update is idempotent: a retry after a partial failure finishes the job.
 */
export const eraseCareerTraces: GdprErase = async (personId, db) => {
  for (const table of [careerPath, careerLevel, careerCompetency, careerExpectation]) {
    await db.update(table).set({ editedBy: null }).where(eq(table.editedBy, personId));
  }
};
