import {
  CORE_CONTRACT,
  MODULE_DATABASE,
  type CoreContract,
  type ModuleDatabase,
} from '@bosco/module-sdk';
import { Inject, Injectable } from '@nestjs/common';
import { and, asc, eq } from 'drizzle-orm';

import { careerCompetency, careerExpectation } from './career-paths.schema.js';
import { levelsOnPath, upsertPlacement, upsertSkill } from './growth.service.js';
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

/** One row per competency of the path: the person's assessment and the expectation at the target. */
function gapRows(db: Pick<ModuleDatabase, 'select'>, personId: string, query: GapQuery) {
  return db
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
}

function gapResponse(query: GapQuery, rows: Awaited<ReturnType<typeof gapRows>>): GapResponse {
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

/** The skills to write: each picked competency needs a positive gap. Sorted by competency, since
 * two saves upserting the same skills in another order would deadlock. */
function pickedSkills(rows: readonly GapRowResponse[], competencyIds: readonly string[]) {
  return [...competencyIds].sort().map((competencyId) => {
    const row = rows.find((candidate) => candidate.competencyId === competencyId);
    const expected = row?.expectedLevel ?? null;
    const gap = row?.gap ?? null;
    if (expected === null || gap === null || gap <= 0) throw skillNotPickable();
    // now -> target: the lower of the two assessed levels, to the level expected at the target.
    return { competencyId, nowLevel: expected - gap, targetLevel: expected };
  });
}

/**
 * The plan builder (openwiki/modules/career.md, 2.6): the gap analysis of a person the caller
 * manages now, on a path towards a target level, and the save that writes the placement and turns
 * the picks into draft skills, draft training items and one agenda item of the next 1:1, in one
 * transaction. It reuses the growth, training and 1:1 services' checks and writes.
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
    await this.check(personId, query);
    return gapResponse(query, await gapRows(this.db, personId, query));
  }

  private async check(personId: string, query: GapQuery): Promise<void> {
    if ((await this.core.people.find(personId)) === null) throw personNotManaged();
    await levelsOnPath(this.db, query.pathId, [query.currentLevelId, query.targetLevelId]);
  }

  /**
   * Every check runs, and the agenda item is sealed, before the transaction: a missing key, an
   * item charged to a team that is not the caller's or a refused pick writes nothing. The gap is
   * read again inside the transaction, so the picks follow the assessments as they are at its
   * start. The person's placement (path, levels, target date) is written by the same transaction,
   * not before: step 1 of the builder only chooses it. Not idempotent: a second save upserts the
   * same skills (as drafts again, since their levels come from this plan), adds the training items
   * again and a second agenda item to the same 1:1 when it is the current or next one.
   */
  async save(personId: string, body: PlanBody): Promise<PlanResponse> {
    await this.check(personId, body);
    const items = await Promise.all(
      body.trainingItems.map((item) =>
        this.training.values(personId, { ...item, draft: true }, null),
      ),
    );
    // Refused before the agenda item is sealed, so a bad pick is not hidden by a missing key.
    pickedSkills(
      gapResponse(body, await gapRows(this.db, personId, body)).rows,
      body.competencyIds,
    );
    const writeAgendaItem = await this.oneOnOnes.prepareAgendaItem(personId, body.agendaText);
    return this.db.transaction(async (tx) => {
      const { rows } = gapResponse(body, await gapRows(tx, personId, body));
      const picks = pickedSkills(rows, body.competencyIds);
      const written = new Map<string, SkillResponse>();
      for (const { competencyId, nowLevel, targetLevel } of picks) {
        written.set(
          competencyId,
          await upsertSkill(tx, personId, competencyId, { nowLevel, targetLevel, draft: true }),
        );
      }
      // Answered in the order picked, not in the order written.
      const skills = [...new Set(body.competencyIds)].flatMap((id) => written.get(id) ?? []);
      await upsertPlacement(tx, personId, body);
      const trainingItems = await insertTrainingItems(tx, personId, items);
      const placed = await writeAgendaItem(tx);
      return { skills, trainingItems, ...placed };
    });
  }
}
