import {
  CORE_CONTRACT,
  MODULE_DATABASE,
  type CoreContract,
  type ModuleDatabase,
} from '@bosco/module-sdk';
import { Inject, Injectable } from '@nestjs/common';
import { and, asc, eq } from 'drizzle-orm';

import { careerCompetency, careerExpectation } from './career-paths.schema.js';
import { levelsOnPath, upsertSkill } from './growth.service.js';
import { personNotManaged } from './one-on-ones.errors.js';
import { OneOnOnesService } from './one-on-ones.service.js';
import type {
  GapQuery,
  GapResponse,
  GapRowResponse,
  PlanBody,
  PlanResponse,
} from './plan-builder.dto.js';
import { skillNotPickable } from './training-plan.errors.js';
import { assessment } from './training-plan.schema.js';
import { insertTrainingItems, TrainingService } from './training.service.js';
import type { SkillResponse } from './training-plan.dto.js';

/**
 * The gap of one competency: expected at the target minus the lower of the self and manager
 * levels. Null when a number is missing: a gap is shown only from recorded numbers.
 */
export function gapOf(
  expected: number | null,
  self: number | null,
  manager: number | null,
): number | null {
  if (expected === null || self === null || manager === null) return null;
  return expected - Math.min(self, manager);
}

/**
 * The plan builder (openwiki/modules/career.md, 2.6): the gap analysis of a person the caller
 * manages now, on a path towards a target level, and the save that turns the picks into draft
 * skills, draft training items and one agenda item of the next 1:1, in one transaction. It reuses
 * the growth, training and 1:1 services' checks and writes.
 */
@Injectable()
export class PlanBuilderService {
  constructor(
    @Inject(CORE_CONTRACT) private readonly core: CoreContract,
    @Inject(MODULE_DATABASE) private readonly db: ModuleDatabase,
    @Inject(TrainingService) private readonly training: TrainingService,
    @Inject(OneOnOnesService) private readonly oneOnOnes: OneOnOnesService,
  ) {}

  async gap(personId: string, query: GapQuery): Promise<GapResponse> {
    if ((await this.core.people.find(personId)) === null) throw personNotManaged();
    await levelsOnPath(this.db, query.pathId, [query.currentLevelId, query.targetLevelId]);
    const rows = await this.db
      .select({
        competencyId: careerCompetency.id,
        name: careerCompetency.name,
        selfLevel: assessment.selfLevel,
        managerLevel: assessment.managerLevel,
        assessedOn: assessment.assessedOn,
        expectedLevel: careerExpectation.expectedLevel,
      })
      .from(careerCompetency)
      .leftJoin(
        assessment,
        and(eq(assessment.competencyId, careerCompetency.id), eq(assessment.personId, personId)),
      )
      .leftJoin(
        careerExpectation,
        and(
          eq(careerExpectation.competencyId, careerCompetency.id),
          eq(careerExpectation.levelId, query.targetLevelId),
        ),
      )
      .where(eq(careerCompetency.pathId, query.pathId))
      .orderBy(asc(careerCompetency.position), asc(careerCompetency.id));
    return {
      pathId: query.pathId,
      currentLevelId: query.currentLevelId,
      targetLevelId: query.targetLevelId,
      rows: rows.map((row): GapRowResponse => ({
        ...row,
        gap: gapOf(row.expectedLevel, row.selfLevel, row.managerLevel),
        talkItThrough:
          row.selfLevel !== null &&
          row.managerLevel !== null &&
          Math.abs(row.selfLevel - row.managerLevel) >= 1,
      })),
    };
  }

  /**
   * Every check runs, and the agenda item is sealed, before the transaction: a refused pick, an
   * item charged to a team that is not the caller's or a missing key writes nothing. Not
   * idempotent: a second save upserts the same skills (as drafts again, since their levels come
   * from this plan), adds the training items again and a second agenda item to the same 1:1 when
   * it is the current or next one. shortcut: the gap is read before the transaction, so an
   * assessment changed in between is not seen; the skills are drafts the manager confirms.
   */
  async save(personId: string, body: PlanBody): Promise<PlanResponse> {
    const { rows } = await this.gap(personId, body);
    const picks = body.competencyIds.map((competencyId) => {
      const row = rows.find((candidate) => candidate.competencyId === competencyId);
      const expected = row?.expectedLevel ?? null;
      const gap = row?.gap ?? null;
      if (expected === null || gap === null || gap <= 0) throw skillNotPickable();
      // now -> target: the lower of the two assessed levels, to the level expected at the target.
      return { competencyId, nowLevel: expected - gap, targetLevel: expected };
    });
    const items = await Promise.all(
      body.trainingItems.map((item) =>
        this.training.values(personId, { ...item, draft: true }, null),
      ),
    );
    const writeAgendaItem = await this.oneOnOnes.prepareAgendaItem(personId, body.agendaText);
    return this.db.transaction(async (tx) => {
      const skills: SkillResponse[] = [];
      for (const { competencyId, nowLevel, targetLevel } of picks) {
        skills.push(
          await upsertSkill(tx, personId, competencyId, { nowLevel, targetLevel, draft: true }),
        );
      }
      const trainingItems = await insertTrainingItems(tx, personId, items);
      const placed = await writeAgendaItem(tx);
      return { skills, trainingItems, ...placed };
    });
  }
}
