import { randomUUID } from 'node:crypto';

import {
  CORE_CONTRACT,
  MODULE_DATABASE,
  type CoreContract,
  type ModuleDatabase,
} from '@bosco/module-sdk';
import { Inject, Injectable } from '@nestjs/common';
import { and, asc, eq, inArray, sql } from 'drizzle-orm';

import { competencyNotFound, levelNotFound, pathNotFound } from './career-paths.errors.js';
import { careerCompetency, careerLevel, careerPath } from './career-paths.schema.js';
import { personNotManaged } from './one-on-ones.errors.js';
import type {
  AssessmentBody,
  AssessmentResponse,
  PlacementBody,
  PlacementResponse,
  SkillBody,
  SkillResponse,
} from './training-plan.dto.js';
import {
  assessmentNotFound,
  isForeignKeyViolation,
  placementNotFound,
  skillNotFound,
} from './training-plan.errors.js';
import { assessment, careerPlacement, skillToGrow } from './training-plan.schema.js';

const NOW = sql`now()`;

const toPlacement = (row: typeof careerPlacement.$inferSelect): PlacementResponse => ({
  pathId: row.pathId,
  currentLevelId: row.currentLevelId,
  targetLevelId: row.targetLevelId,
  targetDate: row.targetDate,
});

const toAssessment = (row: typeof assessment.$inferSelect): AssessmentResponse => ({
  competencyId: row.competencyId,
  selfLevel: row.selfLevel,
  managerLevel: row.managerLevel,
  assessedOn: row.assessedOn,
});

const toSkill = (row: typeof skillToGrow.$inferSelect): SkillResponse => ({
  competencyId: row.competencyId,
  nowLevel: row.nowLevel,
  targetLevel: row.targetLevel,
  draft: row.draft,
});

/** 404 unless the path exists (path_not_found) and holds every level (level_not_found). */
export async function levelsOnPath(
  db: ModuleDatabase,
  pathId: string,
  levelIds: readonly string[],
): Promise<void> {
  const [path] = await db
    .select({ id: careerPath.id })
    .from(careerPath)
    .where(eq(careerPath.id, pathId));
  if (path === undefined) throw pathNotFound();
  const levels = await db
    .select({ id: careerLevel.id })
    .from(careerLevel)
    .where(and(inArray(careerLevel.id, [...levelIds]), eq(careerLevel.pathId, pathId)));
  if (levels.length !== new Set(levelIds).size) throw levelNotFound();
}

/**
 * Writes one skill to grow, replacing the person's row for that competency (the plan builder
 * reuses it inside its transaction). The caller has checked the person and the competency.
 */
export async function upsertSkill(
  db: Pick<ModuleDatabase, 'insert'>,
  personId: string,
  competencyId: string,
  body: SkillBody,
): Promise<SkillResponse> {
  const values = {
    nowLevel: body.nowLevel,
    targetLevel: body.targetLevel,
    draft: body.draft,
    updatedAt: NOW,
  };
  try {
    const [row] = await db
      .insert(skillToGrow)
      .values({ id: randomUUID(), personId, competencyId, ...values })
      .onConflictDoUpdate({ target: [skillToGrow.personId, skillToGrow.competencyId], set: values })
      .returning();
    if (row === undefined) throw new Error('The skill upsert returned no row.');
    return toSkill(row);
  } catch (error) {
    // The competency went between the check and the write.
    if (isForeignKeyViolation(error)) throw competencyNotFound();
    throw error;
  }
}

/**
 * Writes the person's placement, replacing their row (the plan builder reuses it inside its
 * transaction). The caller has checked the person and that the levels are on the path.
 */
export async function upsertPlacement(
  db: Pick<ModuleDatabase, 'insert'>,
  personId: string,
  body: PlacementBody,
): Promise<PlacementResponse> {
  const values = {
    pathId: body.pathId,
    currentLevelId: body.currentLevelId,
    targetLevelId: body.targetLevelId,
    targetDate: body.targetDate,
    updatedAt: NOW,
  };
  try {
    const [row] = await db
      .insert(careerPlacement)
      .values({ id: randomUUID(), personId, ...values })
      .onConflictDoUpdate({ target: careerPlacement.personId, set: values })
      .returning();
    if (row === undefined) throw new Error('The placement upsert returned no row.');
    return toPlacement(row);
  } catch (error) {
    // A level went between the check and the write.
    if (isForeignKeyViolation(error)) throw levelNotFound();
    throw error;
  }
}

/** Assessments and skills to grow: one row per person and competency. */
type PerCompetency = typeof assessment | typeof skillToGrow;

/**
 * A person's place on a career path, assessed levels and skills to grow. Only the person's
 * current manager reads or writes them (404 otherwise); they follow the person through a manager
 * change, since the rows name the person, not the manager.
 */
@Injectable()
export class GrowthService {
  constructor(
    @Inject(CORE_CONTRACT) private readonly core: CoreContract,
    @Inject(MODULE_DATABASE) private readonly db: ModuleDatabase,
  ) {}

  async readPlacement(personId: string): Promise<PlacementResponse> {
    await this.managed(personId);
    const [row] = await this.db
      .select()
      .from(careerPlacement)
      .where(eq(careerPlacement.personId, personId));
    if (row === undefined) throw placementNotFound();
    return toPlacement(row);
  }

  async setPlacement(personId: string, body: PlacementBody): Promise<PlacementResponse> {
    await this.managed(personId);
    const levelIds = [body.currentLevelId, body.targetLevelId].filter((id) => id !== null);
    await levelsOnPath(this.db, body.pathId, levelIds);
    return upsertPlacement(this.db, personId, body);
  }

  async removePlacement(personId: string): Promise<void> {
    await this.managed(personId);
    const removed = await this.db
      .delete(careerPlacement)
      .where(eq(careerPlacement.personId, personId))
      .returning({ id: careerPlacement.id });
    if (removed.length === 0) throw placementNotFound();
  }

  async listAssessments(personId: string): Promise<AssessmentResponse[]> {
    await this.managed(personId);
    const rows = await this.db
      .select()
      .from(assessment)
      .where(eq(assessment.personId, personId))
      .orderBy(asc(assessment.competencyId));
    return rows.map(toAssessment);
  }

  async setAssessment(
    personId: string,
    competencyId: string,
    body: AssessmentBody,
  ): Promise<AssessmentResponse> {
    await this.competencyOf(personId, competencyId);
    const values = {
      selfLevel: body.selfLevel,
      managerLevel: body.managerLevel,
      assessedOn: body.assessedOn,
      updatedAt: NOW,
    };
    const [row] = await this.write(competencyNotFound, () =>
      this.db
        .insert(assessment)
        .values({ id: randomUUID(), personId, competencyId, ...values })
        .onConflictDoUpdate({ target: [assessment.personId, assessment.competencyId], set: values })
        .returning(),
    );
    if (row === undefined) throw new Error('The assessment upsert returned no row.');
    return toAssessment(row);
  }

  removeAssessment(personId: string, competencyId: string): Promise<void> {
    return this.remove(assessment, personId, competencyId, assessmentNotFound);
  }

  async listSkills(personId: string): Promise<SkillResponse[]> {
    await this.managed(personId);
    const rows = await this.db
      .select()
      .from(skillToGrow)
      .where(eq(skillToGrow.personId, personId))
      .orderBy(asc(skillToGrow.competencyId));
    return rows.map(toSkill);
  }

  async setSkill(personId: string, competencyId: string, body: SkillBody): Promise<SkillResponse> {
    await this.competencyOf(personId, competencyId);
    return upsertSkill(this.db, personId, competencyId, body);
  }

  removeSkill(personId: string, competencyId: string): Promise<void> {
    return this.remove(skillToGrow, personId, competencyId, skillNotFound);
  }

  /** 404 unless the manager manages the person now, as the core person routes answer. */
  private async managed(personId: string): Promise<void> {
    if ((await this.core.people.find(personId)) === null) throw personNotManaged();
  }

  /** Runs an insert whose referenced row may go concurrently; its loss answers `missing`. */
  private async write<T>(missing: () => Error, run: () => Promise<T>): Promise<T> {
    try {
      return await run();
    } catch (error) {
      if (isForeignKeyViolation(error)) throw missing();
      throw error;
    }
  }

  /** The person is managed now and the competency exists, or 404. */
  private async competencyOf(personId: string, competencyId: string): Promise<void> {
    await this.managed(personId);
    const [competency] = await this.db
      .select({ id: careerCompetency.id })
      .from(careerCompetency)
      .where(eq(careerCompetency.id, competencyId));
    if (competency === undefined) throw competencyNotFound();
  }

  private async remove(
    table: PerCompetency,
    personId: string,
    competencyId: string,
    missing: () => Error,
  ): Promise<void> {
    await this.managed(personId);
    const removed = await this.db
      .delete(table)
      .where(and(eq(table.personId, personId), eq(table.competencyId, competencyId)))
      .returning({ id: table.id });
    if (removed.length === 0) throw missing();
  }
}
