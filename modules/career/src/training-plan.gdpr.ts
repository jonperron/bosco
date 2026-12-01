import { MODULE_DATABASE, type GdprErase, type ModuleDatabase } from '@bosco/module-sdk';
import { Inject, Injectable } from '@nestjs/common';
import { asc, eq } from 'drizzle-orm';

import { assessment, careerPlacement, skillToGrow, trainingItem } from './training-plan.schema.js';

const PERSONAL = [careerPlacement, assessment, skillToGrow, trainingItem] as const;

/**
 * The person's growth records: placement, assessments, skills to grow and training items. None is
 * encrypted. Team budgets are team data, not the person's: they are neither exported nor erased.
 */
@Injectable()
export class TrainingPlanGdpr {
  constructor(@Inject(MODULE_DATABASE) private readonly db: ModuleDatabase) {}

  async export(personId: string) {
    const [placement] = await this.db
      .select({
        pathId: careerPlacement.pathId,
        currentLevelId: careerPlacement.currentLevelId,
        targetLevelId: careerPlacement.targetLevelId,
        targetDate: careerPlacement.targetDate,
      })
      .from(careerPlacement)
      .where(eq(careerPlacement.personId, personId));
    const assessments = await this.db
      .select({
        competencyId: assessment.competencyId,
        selfLevel: assessment.selfLevel,
        managerLevel: assessment.managerLevel,
        assessedOn: assessment.assessedOn,
      })
      .from(assessment)
      .where(eq(assessment.personId, personId))
      .orderBy(asc(assessment.competencyId));
    const skillsToGrow = await this.db
      .select({
        competencyId: skillToGrow.competencyId,
        nowLevel: skillToGrow.nowLevel,
        targetLevel: skillToGrow.targetLevel,
        draft: skillToGrow.draft,
      })
      .from(skillToGrow)
      .where(eq(skillToGrow.personId, personId))
      .orderBy(asc(skillToGrow.competencyId));
    const trainingItems = await this.db
      .select({
        id: trainingItem.id,
        year: trainingItem.year,
        title: trainingItem.title,
        type: trainingItem.type,
        competencyId: trainingItem.competencyId,
        whenText: trainingItem.whenText,
        costCents: trainingItem.costCents,
        status: trainingItem.status,
        draft: trainingItem.draft,
      })
      .from(trainingItem)
      .where(eq(trainingItem.personId, personId))
      .orderBy(asc(trainingItem.year), asc(trainingItem.id));
    return { placement: placement ?? null, assessments, skillsToGrow, trainingItems };
  }
}

/** Erasure: every growth row about the person goes. Idempotent: a retry finishes the job. */
export const eraseTrainingPlan: GdprErase = async (personId, db) => {
  for (const table of PERSONAL) {
    await db.delete(table).where(eq(table.personId, personId));
  }
};
