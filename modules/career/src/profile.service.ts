import {
  CORE_CONTRACT,
  MODULE_DATABASE,
  type CoreContract,
  type ModuleDatabase,
} from '@bosco/module-sdk';
import { Inject, Injectable } from '@nestjs/common';
import { and, asc, count, desc, eq, isNotNull } from 'drizzle-orm';

import { personNotManaged } from './one-on-ones.errors.js';
import { OneOnOnesService } from './one-on-ones.service.js';
import type { CareerProfileResponse } from './profile.dto.js';
import { objective } from './schema.js';
import { trainingItem } from './training-plan.schema.js';

/** The newest history lines served; the objectives route lists every one by year. */
export const HISTORY_MAX = 50;

/**
 * The career section of a person's profile. It stores nothing: it counts what the other routes
 * list, so every number traces back to a list the manager can open.
 */
@Injectable()
export class ProfileService {
  constructor(
    @Inject(CORE_CONTRACT) private readonly core: CoreContract,
    @Inject(MODULE_DATABASE) private readonly db: ModuleDatabase,
    @Inject(OneOnOnesService) private readonly oneOnOnes: OneOnOnesService,
  ) {}

  async read(personId: string): Promise<CareerProfileResponse> {
    if ((await this.core.people.find(personId)) === null) throw personNotManaged();
    // One query at a time, as the other services of the module run theirs.
    const oneOnOnes = await this.oneOnOnes.list(personId);
    const [objectives] = await this.db
      .select({ total: count() })
      .from(objective)
      .where(eq(objective.personId, personId));
    const [trainingItems] = await this.db
      .select({ total: count() })
      .from(trainingItem)
      .where(eq(trainingItem.personId, personId));
    const done = await this.db
      .select({ on: objective.closedOn, title: objective.title, year: objective.year })
      .from(objective)
      .where(
        and(
          eq(objective.personId, personId),
          eq(objective.status, 'done'),
          isNotNull(objective.closedOn),
        ),
      )
      .orderBy(desc(objective.closedOn), asc(objective.title))
      .limit(HISTORY_MAX);
    return {
      counts: {
        oneOnOnes: oneOnOnes.length,
        objectives: objectives?.total ?? 0,
        trainingItems: trainingItems?.total ?? 0,
      },
      history: done.flatMap(({ on, title, year }) =>
        on === null ? [] : [{ kind: 'objective_done' as const, on, title, year }],
      ),
    };
  }
}
