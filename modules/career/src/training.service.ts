import { randomUUID } from 'node:crypto';

import {
  CORE_CONTRACT,
  MODULE_DATABASE,
  type CoreContract,
  type ModuleDatabase,
} from '@bosco/module-sdk';
import { Inject, Injectable } from '@nestjs/common';
import { and, asc, count, desc, eq, sql, sum } from 'drizzle-orm';

import { competencyNotFound } from './career-paths.errors.js';
import { careerCompetency } from './career-paths.schema.js';
import { personNotManaged } from './one-on-ones.errors.js';
import {
  TRAINING_ITEMS_MAX,
  type TeamBudgetResponse,
  type TrainingItemBody,
  type TrainingItemResponse,
} from './training-plan.dto.js';
import {
  budgetTeamRequired,
  isForeignKeyViolation,
  teamNotFound,
  tooManyTrainingItems,
  trainingChargeLocked,
  trainingItemNotFound,
} from './training-plan.errors.js';
import { teamBudget, trainingItem } from './training-plan.schema.js';

const NOW = sql`now()`;

type StoredItem = typeof trainingItem.$inferSelect;

/** Money spent stays on the team that spent it: a confirmed item past `planned`. */
const isSpent = (stored: StoredItem) => !stored.draft && stored.status !== 'planned';

/** Whether a write names a team other than the stored one (omitted keeps the stored team). */
const isMoved = (stored: StoredItem, budgetTeamId: string | null | undefined) =>
  budgetTeamId !== undefined && budgetTeamId !== stored.budgetTeamId;

const toItem = (row: StoredItem): TrainingItemResponse => ({
  id: row.id,
  year: row.year,
  title: row.title,
  type: row.type,
  competencyId: row.competencyId,
  whenText: row.whenText,
  costCents: row.costCents,
  budgetTeamId: row.budgetTeamId,
  status: row.status,
  draft: row.draft,
});

export type TrainingItemValues = Awaited<ReturnType<TrainingService['values']>>;

/**
 * Inserts checked items for a person under the per-person cap (the plan builder reuses it inside
 * its transaction). shortcut: concurrent creates can pass the cap by a few rows; lock a counter
 * if it matters.
 */
export async function insertTrainingItems(
  db: Pick<ModuleDatabase, 'insert' | 'select'>,
  personId: string,
  values: readonly TrainingItemValues[],
): Promise<TrainingItemResponse[]> {
  const [items] = await db
    .select({ n: count() })
    .from(trainingItem)
    .where(eq(trainingItem.personId, personId));
  if ((items?.n ?? 0) + values.length > TRAINING_ITEMS_MAX) throw tooManyTrainingItems();
  if (values.length === 0) return [];
  try {
    const rows = await db
      .insert(trainingItem)
      .values(values.map((value) => ({ id: randomUUID(), personId, ...value })))
      .returning();
    return rows.map(toItem);
  } catch (error) {
    // A skill removed between the check and the write answers as missing.
    if (isForeignKeyViolation(error)) throw competencyNotFound();
    throw error;
  }
}

/**
 * Training items, which follow the person (their current manager only, 404 otherwise), and the
 * team pools they are charged to, which only the team's manager reads or sets. Spent and planned
 * are computed from the confirmed items on each read, never stored, and only as team totals.
 * After a handover, an item charged to a team the new manager does not manage keeps what counts
 * in that team's totals (409 `training_charge_locked`): a planned item may move to one of the
 * manager's own teams or go; a spent one stays.
 */
@Injectable()
export class TrainingService {
  constructor(
    @Inject(CORE_CONTRACT) private readonly core: CoreContract,
    @Inject(MODULE_DATABASE) private readonly db: ModuleDatabase,
  ) {}

  async listItems(personId: string): Promise<TrainingItemResponse[]> {
    await this.managed(personId);
    const rows = await this.db
      .select()
      .from(trainingItem)
      .where(eq(trainingItem.personId, personId))
      .orderBy(desc(trainingItem.year), asc(trainingItem.createdAt), asc(trainingItem.id));
    return rows.map(toItem);
  }

  async createItem(personId: string, body: TrainingItemBody): Promise<TrainingItemResponse> {
    await this.managed(personId);
    const values = await this.values(personId, body, null);
    const [row] = await insertTrainingItems(this.db, personId, [values]);
    if (row === undefined) throw new Error('The training item insert returned no row.');
    return row;
  }

  async updateItem(
    personId: string,
    id: string,
    body: TrainingItemBody,
  ): Promise<TrainingItemResponse> {
    const stored = await this.stored(personId, id);
    if (await this.foreignCharge(stored)) {
      const recharge = body.costCents !== null && isMoved(stored, body.budgetTeamId);
      const changesTotals =
        body.costCents !== stored.costCents ||
        body.status !== stored.status ||
        body.year !== stored.year ||
        body.draft !== stored.draft;
      if (recharge ? isSpent(stored) : changesTotals) throw trainingChargeLocked();
    }
    const values = await this.values(personId, body, stored.budgetTeamId);
    const [row] = await this.write(() =>
      this.db
        .update(trainingItem)
        .set({ ...values, updatedAt: NOW })
        .where(and(eq(trainingItem.id, id), eq(trainingItem.personId, personId)))
        .returning(),
    );
    if (row === undefined) throw trainingItemNotFound();
    return toItem(row);
  }

  async removeItem(personId: string, id: string): Promise<void> {
    const stored = await this.stored(personId, id);
    if (isSpent(stored) && (await this.foreignCharge(stored))) throw trainingChargeLocked();
    const removed = await this.db
      .delete(trainingItem)
      .where(and(eq(trainingItem.id, id), eq(trainingItem.personId, personId)))
      .returning({ id: trainingItem.id });
    if (removed.length === 0) throw trainingItemNotFound();
  }

  async readBudget(teamId: string, year: number): Promise<TeamBudgetResponse> {
    await this.owned(teamId);
    const [budget] = await this.db
      .select({ allocatedCents: teamBudget.allocatedCents })
      .from(teamBudget)
      .where(and(eq(teamBudget.teamId, teamId), eq(teamBudget.year, year)));
    return this.withTotals(teamId, year, budget?.allocatedCents ?? null);
  }

  async setBudget(
    teamId: string,
    year: number,
    allocatedCents: number,
  ): Promise<TeamBudgetResponse> {
    await this.owned(teamId);
    await this.db
      .insert(teamBudget)
      .values({ id: randomUUID(), teamId, year, allocatedCents })
      .onConflictDoUpdate({
        target: [teamBudget.teamId, teamBudget.year],
        set: { allocatedCents, updatedAt: NOW },
      });
    return this.withTotals(teamId, year, allocatedCents);
  }

  private async withTotals(
    teamId: string,
    year: number,
    allocatedCents: number | null,
  ): Promise<TeamBudgetResponse> {
    const rows = await this.db
      .select({ status: trainingItem.status, total: sum(trainingItem.costCents) })
      .from(trainingItem)
      .where(
        and(
          eq(trainingItem.budgetTeamId, teamId),
          eq(trainingItem.year, year),
          eq(trainingItem.draft, false),
        ),
      )
      .groupBy(trainingItem.status);
    const total = (status: string) => Number(rows.find((row) => row.status === status)?.total ?? 0);
    return {
      teamId,
      year,
      currency: this.core.currency(),
      allocatedCents,
      spentCents: total('done') + total('in_progress'),
      plannedCents: total('planned'),
    };
  }

  /**
   * The row values of a write, checked: the skill exists, and a cost is charged to a team pool
   * of this manager (the stored one may stay, so a new manager can edit an item charged before).
   * The plan builder checks its items with it before its transaction.
   */
  async values(personId: string, body: TrainingItemBody, storedTeamId: string | null) {
    if (body.competencyId !== null) {
      const [competency] = await this.db
        .select({ id: careerCompetency.id })
        .from(careerCompetency)
        .where(eq(careerCompetency.id, body.competencyId));
      if (competency === undefined) throw competencyNotFound();
    }
    // No cost, no charge: an item without a cost counts in no team pool.
    let budgetTeamId: string | null = null;
    if (body.costCents !== null) {
      budgetTeamId = body.budgetTeamId === undefined ? storedTeamId : body.budgetTeamId;
      if (body.budgetTeamId === undefined && storedTeamId === null) {
        const teams = await this.core.teams.ofPerson(personId);
        budgetTeamId = teams.length === 1 ? (teams[0]?.id ?? null) : null;
      } else if (budgetTeamId !== null && budgetTeamId !== storedTeamId) {
        await this.owned(budgetTeamId);
      }
      if (budgetTeamId === null) throw budgetTeamRequired();
    }
    return {
      year: body.year,
      title: body.title,
      type: body.type,
      competencyId: body.competencyId,
      whenText: body.whenText,
      costCents: body.costCents,
      budgetTeamId,
      status: body.status,
      draft: body.draft,
    };
  }

  /** The stored item, 404 unless the manager manages the person now and the item is theirs. */
  private async stored(personId: string, id: string): Promise<StoredItem> {
    await this.managed(personId);
    const [stored] = await this.db
      .select()
      .from(trainingItem)
      .where(and(eq(trainingItem.id, id), eq(trainingItem.personId, personId)));
    if (stored === undefined) throw trainingItemNotFound();
    return stored;
  }

  /** Whether the item is charged to a team pool this manager does not manage (after a handover). */
  private async foreignCharge(stored: StoredItem): Promise<boolean> {
    if (stored.budgetTeamId === null) return false;
    const teams = await this.core.teams.list();
    return !teams.some((team) => team.id === stored.budgetTeamId);
  }

  /** 404 unless the manager manages the person now, as the core person routes answer. */
  private async managed(personId: string): Promise<void> {
    if ((await this.core.people.find(personId)) === null) throw personNotManaged();
  }

  /** 404 unless the team is the manager's own. */
  private async owned(teamId: string): Promise<void> {
    const teams = await this.core.teams.list();
    if (!teams.some((team) => team.id === teamId)) throw teamNotFound();
  }

  /** A skill removed between the check and the write answers as missing. */
  private async write<T>(run: () => Promise<T>): Promise<T> {
    try {
      return await run();
    } catch (error) {
      if (isForeignKeyViolation(error)) throw competencyNotFound();
      throw error;
    }
  }
}
