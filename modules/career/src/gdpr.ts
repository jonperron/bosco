import type { CoreContract, GdprErase, GdprHooks } from '@bosco/module-sdk';
import { Injectable } from '@nestjs/common';

import { CareerPathsGdpr, eraseCareerTraces } from './career-paths.gdpr.js';
import { eraseOneOnOnes, OneOnOnesGdpr } from './one-on-ones.gdpr.js';

/** One erasure for the module: the person's 1:1s go, their name leaves the career paths. */
export const eraseCareerPerson: GdprErase = async (personId, db) => {
  await eraseOneOnOnes(personId, db);
  await eraseCareerTraces(personId, db);
};

/** One export for the module: the person's career path edit traces and the 1:1s the manager reads. */
@Injectable()
export class CareerGdpr implements GdprHooks {
  constructor(
    private readonly careerPaths: CareerPathsGdpr,
    private readonly oneOnOnes: OneOnOnesGdpr,
  ) {}

  async export(personId: string, core: CoreContract): Promise<Record<string, unknown>> {
    return {
      ...(await this.careerPaths.export(personId)),
      ...(await this.oneOnOnes.export(personId, core)),
    };
  }
}
