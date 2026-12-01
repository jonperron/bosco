import { randomUUID } from 'node:crypto';

import {
  CORE_CONTRACT,
  MODULE_DATABASE,
  type CoreContract,
  type ModuleDatabase,
} from '@bosco/module-sdk';
import { Inject, Injectable, type HttpException } from '@nestjs/common';
import { and, asc, count, eq, sql } from 'drizzle-orm';

import {
  COMPETENCIES_MAX,
  LEVELS_MAX,
  PATHS_MAX,
  type CareerCellResponse,
  type CareerCompetencyResponse,
  type CareerLevelResponse,
  type CareerPathResponse,
  type CareerPathSummaryResponse,
  type CellBody,
  type CompetencyBody,
} from './career-paths.dto.js';
import {
  cellNotFound,
  competencyInUse,
  competencyNotFound,
  levelInUse,
  levelNotFound,
  orderChanged,
  PATH_LOCK_SECONDS,
  PathBusyError,
  pathInUse,
  pathNotFound,
  tooManyCompetencies,
  tooManyLevels,
  tooManyPaths,
} from './career-paths.errors.js';
import {
  careerCompetency,
  careerExpectation,
  careerLevel,
  careerPath,
} from './career-paths.schema.js';
import { isForeignKeyViolation } from './training-plan.errors.js';

type Transaction = Parameters<Parameters<ModuleDatabase['transaction']>[0]>[0];

/** Levels and competencies: ordered rows of one path. */
type Ordered = typeof careerLevel | typeof careerCompetency;

interface Kind {
  readonly table: Ordered;
  readonly max: number;
  readonly full: () => HttpException;
  readonly missing: () => HttpException;
  readonly inUse: () => HttpException;
}

const LEVELS = {
  table: careerLevel,
  max: LEVELS_MAX,
  full: tooManyLevels,
  missing: levelNotFound,
  inUse: levelInUse,
} satisfies Kind;
const COMPETENCIES = {
  table: careerCompetency,
  max: COMPETENCIES_MAX,
  full: tooManyCompetencies,
  missing: competencyNotFound,
  inUse: competencyInUse,
} satisfies Kind;

const NOW = sql`now()`;

/** Placements, assessments, skills and training items reference rows without cascade. */
async function refusedInUse(inUse: () => HttpException, run: () => Promise<void>): Promise<void> {
  try {
    await run();
  } catch (error) {
    if (isForeignKeyViolation(error)) throw inUse();
    throw error;
  }
}

const traced = (row: { editedBy: string | null; editedAt: Date }) => ({
  editedBy: row.editedBy,
  editedAt: row.editedAt.toISOString(),
});

const toLevel = (row: typeof careerLevel.$inferSelect): CareerLevelResponse => ({
  id: row.id,
  name: row.name,
  ...traced(row),
});

const toCompetency = (row: typeof careerCompetency.$inferSelect): CareerCompetencyResponse => ({
  id: row.id,
  name: row.name,
  hint: row.hint,
  ...traced(row),
});

const toCell = (row: typeof careerExpectation.$inferSelect): CareerCellResponse => ({
  levelId: row.levelId,
  competencyId: row.competencyId,
  expectedLevel: row.expectedLevel,
  description: row.description,
  ...traced(row),
});

/**
 * Career paths, shared by every manager of the install: any manager reads and edits them. Each
 * write records its author and time on the row it changes and on the path, so the path names the
 * last change anywhere in it. Writes to one path queue on its row lock.
 */
@Injectable()
export class CareerPathsService {
  constructor(
    @Inject(CORE_CONTRACT) private readonly core: CoreContract,
    @Inject(MODULE_DATABASE) private readonly db: ModuleDatabase,
  ) {}

  private edit() {
    return { editedBy: this.core.managerId(), editedAt: NOW, updatedAt: NOW };
  }

  async list(): Promise<CareerPathSummaryResponse[]> {
    const rows = await this.db
      .select({
        id: careerPath.id,
        name: careerPath.name,
        editedBy: careerPath.editedBy,
        editedAt: careerPath.editedAt,
        levelCount: count(careerLevel.id),
      })
      .from(careerPath)
      .leftJoin(careerLevel, eq(careerLevel.pathId, careerPath.id))
      .groupBy(careerPath.id)
      .orderBy(asc(careerPath.name), asc(careerPath.id));
    return rows.map((row) => ({
      id: row.id,
      name: row.name,
      levelCount: row.levelCount,
      ...traced(row),
    }));
  }

  async create(name: string): Promise<CareerPathResponse> {
    // shortcut: concurrent creates can pass the cap by a few rows; lock a counter if it matters.
    const [paths] = await this.db.select({ n: count() }).from(careerPath);
    if ((paths?.n ?? 0) >= PATHS_MAX) throw tooManyPaths();
    const [row] = await this.db
      .insert(careerPath)
      .values({ id: randomUUID(), name, ...this.edit() })
      .returning();
    if (row === undefined) throw new Error('The career path insert returned no row.');
    return { id: row.id, name: row.name, ...traced(row), levels: [], competencies: [], cells: [] };
  }

  async read(pathId: string): Promise<CareerPathResponse> {
    const [path] = await this.db.select().from(careerPath).where(eq(careerPath.id, pathId));
    if (path === undefined) throw pathNotFound();
    const levels = await this.db
      .select()
      .from(careerLevel)
      .where(eq(careerLevel.pathId, pathId))
      .orderBy(asc(careerLevel.position), asc(careerLevel.id));
    const competencies = await this.db
      .select()
      .from(careerCompetency)
      .where(eq(careerCompetency.pathId, pathId))
      .orderBy(asc(careerCompetency.position), asc(careerCompetency.id));
    const cells = await this.db
      .select({ cell: careerExpectation })
      .from(careerExpectation)
      .innerJoin(careerLevel, eq(careerLevel.id, careerExpectation.levelId))
      .where(eq(careerLevel.pathId, pathId));
    return {
      id: path.id,
      name: path.name,
      ...traced(path),
      levels: levels.map(toLevel),
      competencies: competencies.map(toCompetency),
      cells: cells.map(({ cell }) => toCell(cell)),
    };
  }

  async rename(pathId: string, name: string): Promise<void> {
    await this.db.transaction(async (tx) => {
      await this.lockPath(tx, pathId);
      await tx.update(careerPath).set({ name }).where(eq(careerPath.id, pathId));
    });
  }

  /** Removes the path with its levels, competencies and cells; 409 while people use it. */
  async remove(pathId: string): Promise<void> {
    await refusedInUse(pathInUse, () =>
      this.db.transaction(async (tx) => {
        await this.lockPath(tx, pathId);
        await tx.delete(careerPath).where(eq(careerPath.id, pathId));
      }),
    );
  }

  async addLevel(pathId: string, name: string): Promise<CareerLevelResponse> {
    return toLevel(await this.add(LEVELS, pathId, { name }));
  }

  async addCompetency(pathId: string, body: CompetencyBody): Promise<CareerCompetencyResponse> {
    return toCompetency(await this.add(COMPETENCIES, pathId, { name: body.name, hint: body.hint }));
  }

  async renameLevel(pathId: string, levelId: string, name: string): Promise<void> {
    await this.change(LEVELS, pathId, levelId, { name });
  }

  async renameCompetency(pathId: string, id: string, body: CompetencyBody): Promise<void> {
    await this.change(COMPETENCIES, pathId, id, { name: body.name, hint: body.hint });
  }

  reorderLevels(pathId: string, levelIds: readonly string[]): Promise<void> {
    return this.reorder(LEVELS, pathId, levelIds);
  }

  reorderCompetencies(pathId: string, competencyIds: readonly string[]): Promise<void> {
    return this.reorder(COMPETENCIES, pathId, competencyIds);
  }

  /** Removes the level or competency with its cells. */
  removeLevel(pathId: string, levelId: string): Promise<void> {
    return this.removeOrdered(LEVELS, pathId, levelId);
  }

  removeCompetency(pathId: string, competencyId: string): Promise<void> {
    return this.removeOrdered(COMPETENCIES, pathId, competencyId);
  }

  async readCell(
    pathId: string,
    levelId: string,
    competencyId: string,
  ): Promise<CareerCellResponse> {
    await this.inPath(this.db, LEVELS, pathId, levelId);
    await this.inPath(this.db, COMPETENCIES, pathId, competencyId);
    const [cell] = await this.db
      .select()
      .from(careerExpectation)
      .where(
        and(
          eq(careerExpectation.levelId, levelId),
          eq(careerExpectation.competencyId, competencyId),
        ),
      );
    if (cell === undefined) throw cellNotFound();
    return toCell(cell);
  }

  async updateCell(
    pathId: string,
    levelId: string,
    competencyId: string,
    body: CellBody,
  ): Promise<CareerCellResponse> {
    return this.db.transaction(async (tx) => {
      await this.lockPath(tx, pathId);
      await this.inPath(tx, LEVELS, pathId, levelId);
      await this.inPath(tx, COMPETENCIES, pathId, competencyId);
      const values = {
        expectedLevel: body.expectedLevel,
        description: body.description,
        ...this.edit(),
      };
      const [cell] = await tx
        .insert(careerExpectation)
        .values({ id: randomUUID(), levelId, competencyId, ...values })
        .onConflictDoUpdate({
          target: [careerExpectation.levelId, careerExpectation.competencyId],
          set: values,
        })
        .returning();
      if (cell === undefined) throw new Error('The cell upsert returned no row.');
      return toCell(cell);
    });
  }

  /** Locks the path row for the transaction and records the change on it; 404 when missing. */
  private async lockPath(tx: Transaction, pathId: string): Promise<void> {
    // Bounds every lock wait of the transaction: a stuck writer must not hang the others.
    await tx.execute(sql`set local lock_timeout = ${sql.raw(`'${PATH_LOCK_SECONDS}s'`)}`);
    let path: { id: string } | undefined;
    try {
      [path] = await tx
        .select({ id: careerPath.id })
        .from(careerPath)
        .where(eq(careerPath.id, pathId))
        .for('update');
    } catch (error) {
      const cause: unknown = error instanceof Error ? error.cause : error;
      if (cause instanceof Object && 'code' in cause && cause.code === '55P03')
        throw new PathBusyError();
      throw error;
    }
    if (path === undefined) throw pathNotFound();
    await tx.update(careerPath).set(this.edit()).where(eq(careerPath.id, pathId));
  }

  private async inPath(db: ModuleDatabase | Transaction, kind: Kind, pathId: string, id: string) {
    const [found] = await db
      .select({ id: kind.table.id })
      .from(kind.table)
      .where(and(eq(kind.table.id, id), eq(kind.table.pathId, pathId)));
    if (found === undefined) throw kind.missing();
  }

  private add<K extends Kind>(
    kind: K,
    pathId: string,
    fields: { name: string; hint?: string },
  ): Promise<K['table']['$inferSelect']> {
    return this.db.transaction(async (tx) => {
      await this.lockPath(tx, pathId);
      const [stats] = await tx
        .select({ n: count(), last: sql<number | null>`max(${kind.table.position})` })
        .from(kind.table)
        .where(eq(kind.table.pathId, pathId));
      if ((stats?.n ?? 0) >= kind.max) throw kind.full();
      const [row] = await tx
        .insert(kind.table)
        .values({
          id: randomUUID(),
          pathId,
          position: (stats?.last ?? -1) + 1,
          ...fields,
          ...this.edit(),
        })
        .returning();
      if (row === undefined) throw new Error('The insert returned no row.');
      return row;
    });
  }

  private async change(kind: Kind, pathId: string, id: string, fields: object): Promise<void> {
    await this.db.transaction(async (tx) => {
      await this.lockPath(tx, pathId);
      const changed = await tx
        .update(kind.table)
        .set({ ...fields, ...this.edit() })
        .where(and(eq(kind.table.id, id), eq(kind.table.pathId, pathId)))
        .returning({ id: kind.table.id });
      if (changed.length === 0) throw kind.missing();
    });
  }

  private async reorder(kind: Kind, pathId: string, ids: readonly string[]): Promise<void> {
    await this.db.transaction(async (tx) => {
      await this.lockPath(tx, pathId);
      const rows = await tx
        .select({ id: kind.table.id })
        .from(kind.table)
        .where(eq(kind.table.pathId, pathId));
      const current = new Set(rows.map((row) => row.id));
      if (ids.length !== current.size || !ids.every((id) => current.has(id))) {
        throw orderChanged();
      }
      for (const [position, id] of ids.entries()) {
        await tx
          .update(kind.table)
          .set({ position, updatedAt: NOW })
          .where(and(eq(kind.table.id, id), eq(kind.table.pathId, pathId)));
      }
    });
  }

  private async removeOrdered(kind: Kind, pathId: string, id: string): Promise<void> {
    await refusedInUse(kind.inUse, () =>
      this.db.transaction(async (tx) => {
        await this.lockPath(tx, pathId);
        const removed = await tx
          .delete(kind.table)
          .where(and(eq(kind.table.id, id), eq(kind.table.pathId, pathId)))
          .returning({ id: kind.table.id });
        if (removed.length === 0) throw kind.missing();
      }),
    );
  }
}
