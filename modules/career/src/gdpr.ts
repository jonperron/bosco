import type { CoreContract, GdprErase, GdprHooks } from '@bosco/module-sdk';
import { Injectable } from '@nestjs/common';

import { CareerPathsGdpr, eraseCareerTraces } from './career-paths.gdpr.js';
import { eraseObjectivesOf, ObjectivesGdpr } from './objectives.gdpr.js';
import { eraseOneOnOnes, OneOnOnesGdpr } from './one-on-ones.gdpr.js';
import { eraseTrainingPlan, TrainingPlanGdpr } from './training-plan.gdpr.js';

/**
 * One erasure for the module: the person's objectives, 1:1s and growth records go, their name
 * leaves the career paths.
 */
export const eraseCareerPerson: GdprErase = async (personId, db) => {
  await eraseObjectivesOf(personId, db);
  await eraseOneOnOnes(personId, db);
  await eraseTrainingPlan(personId, db);
  await eraseCareerTraces(personId, db);
};

/**
 * One export for the module: career path edit traces, readable 1:1s, objectives and growth
 * records.
 */
@Injectable()
export class CareerGdpr implements GdprHooks {
  constructor(
    private readonly careerPaths: CareerPathsGdpr,
    private readonly oneOnOnes: OneOnOnesGdpr,
    private readonly objectives: ObjectivesGdpr,
    private readonly trainingPlan: TrainingPlanGdpr,
  ) {}

  async export(personId: string, core: CoreContract): Promise<Record<string, unknown>> {
    return {
      ...(await this.careerPaths.export(personId)),
      ...(await this.oneOnOnes.export(personId, core)),
      ...(await this.objectives.export(personId)),
      ...(await this.trainingPlan.export(personId)),
    };
  }
}
