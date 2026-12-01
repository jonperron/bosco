import { randomUUID } from 'node:crypto';

import {
  CORE_CONTRACT,
  MODULE_DATABASE,
  type CoreContract,
  type ModuleDatabase,
} from '@bosco/module-sdk';
import { Inject, Injectable } from '@nestjs/common';
import { and, asc, count, eq, inArray, max, sql } from 'drizzle-orm';
import type { PgUpdateSetSource } from 'drizzle-orm/pg-core';

import {
  KEY_RESULTS_MAX,
  type CreateObjectiveBody,
  type KeyResultResponse,
  type ObjectiveResponse,
  type UpdateObjectiveBody,
} from './objectives.dto.js';
import { objectiveNotFound, oneOnOneNotLinkable, tooManyKeyResults } from './objectives.errors.js';
import { itemNotFound, oneOnOneNotFound, personNotManaged } from './one-on-ones.errors.js';
import { isActive } from './one-on-ones.service.js';
import {
  keyResult,
  objective,
  objectiveOneOnOne,
  oneOnOne,
  type ObjectiveRow,
  type ObjectiveStatus,
} from './schema.js';

const CLOSED: ReadonlySet<ObjectiveStatus> = new Set(['done', 'carried_over']);

// The database's day, as set_on's default.
const today = () => sql`current_date`;

/**
 * Objectives of the people a manager manages. They follow the person: whoever manages them now
 * reads and changes them, and nobody else. Progress stays on the objective; nothing sums it.
 */
@Injectable()
export class ObjectivesService {
  constructor(
    @Inject(CORE_CONTRACT) private readonly core: CoreContract,
    @Inject(MODULE_DATABASE) private readonly db: ModuleDatabase,
  ) {}

  /** The person's objectives for the year, oldest first. */
  async list(personId: string, year: number): Promise<ObjectiveResponse[]> {
    if ((await this.core.people.find(personId)) === null) throw personNotManaged();
    return loadObjectives(this.db, personId, year);
  }

  async create(personId: string, body: CreateObjectiveBody): Promise<ObjectiveResponse> {
    if ((await this.core.people.find(personId)) === null) throw personNotManaged();
    const status = body.status ?? 'on_track';
    const [row] = await this.db
      .insert(objective)
      .values({
        id: randomUUID(),
        personId,
        year: body.year,
        title: body.title,
        dueOn: body.dueOn ?? null,
        status,
        progress: body.progress ?? 0,
        closedOn: CLOSED.has(status) ? today() : null,
      })
      .returning();
    if (row === undefined) throw new Error('The objective insert returned no row.');
    return toResponse(row, [], []);
  }

  async update(id: string, body: UpdateObjectiveBody): Promise<void> {
    await this.access(id);
    const changes: PgUpdateSetSource<typeof objective> = { updatedAt: new Date() };
    if (body.year !== undefined) changes.year = body.year;
    if (body.title !== undefined) changes.title = body.title;
    if (body.dueOn !== undefined) changes.dueOn = body.dueOn;
    if (body.progress !== undefined) changes.progress = body.progress;
    if (body.status !== undefined) {
      changes.status = body.status;
      // Done to carried over (or back) keeps the day it first closed.
      changes.closedOn = CLOSED.has(body.status)
        ? sql`coalesce(${objective.closedOn}, current_date)`
        : null;
    }
    await this.db.update(objective).set(changes).where(eq(objective.id, id));
  }

  async addKeyResult(id: string, text: string): Promise<KeyResultResponse> {
    await this.access(id);
    const resultId = randomUUID();
    await this.db.transaction(async (tx) => {
      // Serialises concurrent adds on the objective, so the cap and positions hold.
      await tx
        .select({ id: objective.id })
        .from(objective)
        .where(eq(objective.id, id))
        .for('update');
      const [used] = await tx
        .select({ items: count(), last: max(keyResult.position) })
        .from(keyResult)
        .where(eq(keyResult.objectiveId, id));
      if ((used?.items ?? 0) >= KEY_RESULTS_MAX) throw tooManyKeyResults();
      const position = (used?.last ?? -1) + 1;
      await tx.insert(keyResult).values({ id: resultId, objectiveId: id, position, text });
    });
    return { id: resultId, text };
  }

  async updateKeyResult(id: string, resultId: string, text: string): Promise<void> {
    await this.access(id);
    const changed = await this.db
      .update(keyResult)
      .set({ text, updatedAt: new Date() })
      .where(and(eq(keyResult.id, resultId), eq(keyResult.objectiveId, id)))
      .returning({ id: keyResult.id });
    if (changed.length === 0) throw itemNotFound();
  }

  async removeKeyResult(id: string, resultId: string): Promise<void> {
    await this.access(id);
    const removed = await this.db
      .delete(keyResult)
      .where(and(eq(keyResult.id, resultId), eq(keyResult.objectiveId, id)))
      .returning({ id: keyResult.id });
    if (removed.length === 0) throw itemNotFound();
  }

  /** Links an active 1:1 of the caller with the same person; linking twice changes nothing. */
  async link(id: string, oneOnOneId: string): Promise<void> {
    const row = await this.access(id);
    await this.db.transaction(async (tx) => {
      // Shared lock: a handover's archive waits until the link is in.
      const [meeting] = await tx
        .select()
        .from(oneOnOne)
        .where(eq(oneOnOne.id, oneOnOneId))
        .for('share');
      if (meeting === undefined || meeting.managerId !== this.core.managerId()) {
        throw oneOnOneNotFound();
      }
      // Same rule as a 1:1 write: written during the current attachment and not archived.
      const managedSince = (await this.core.people.find(meeting.personId))?.managedSince ?? null;
      if (
        meeting.personId !== row.personId ||
        !isActive(meeting, this.core.managerId(), managedSince)
      ) {
        throw oneOnOneNotLinkable();
      }
      await tx
        .insert(objectiveOneOnOne)
        .values({ id: randomUUID(), objectiveId: id, oneOnOneId })
        .onConflictDoNothing();
    });
  }

  async unlink(id: string, oneOnOneId: string): Promise<void> {
    await this.access(id);
    const removed = await this.db
      .delete(objectiveOneOnOne)
      .where(
        and(eq(objectiveOneOnOne.objectiveId, id), eq(objectiveOneOnOne.oneOnOneId, oneOnOneId)),
      )
      .returning({ id: objectiveOneOnOne.id });
    if (removed.length === 0) throw itemNotFound();
  }

  /** The objective if the caller manages its person now; 404 otherwise. */
  private async access(id: string): Promise<ObjectiveRow> {
    const [row] = await this.db.select().from(objective).where(eq(objective.id, id));
    if (row === undefined || (await this.core.people.find(row.personId)) === null) {
      throw objectiveNotFound();
    }
    return row;
  }
}

/** The person's objectives, oldest first: one year, or every year when none is given. */
export async function loadObjectives(
  db: ModuleDatabase,
  personId: string,
  year?: number,
): Promise<ObjectiveResponse[]> {
  const rows = await db
    .select()
    .from(objective)
    .where(
      year === undefined
        ? eq(objective.personId, personId)
        : and(eq(objective.personId, personId), eq(objective.year, year)),
    )
    .orderBy(asc(objective.createdAt), asc(objective.id));
  if (rows.length === 0) return [];
  const ids = rows.map((row) => row.id);
  const results = await db
    .select()
    .from(keyResult)
    .where(inArray(keyResult.objectiveId, ids))
    .orderBy(asc(keyResult.position), asc(keyResult.id));
  const links = await db
    .select()
    .from(objectiveOneOnOne)
    .where(inArray(objectiveOneOnOne.objectiveId, ids))
    .orderBy(asc(objectiveOneOnOne.createdAt), asc(objectiveOneOnOne.id));
  return rows.map((row) =>
    toResponse(
      row,
      results
        .filter((result) => result.objectiveId === row.id)
        .map((result) => ({ id: result.id, text: result.text })),
      links.filter((link) => link.objectiveId === row.id).map((link) => link.oneOnOneId),
    ),
  );
}

function toResponse(
  row: ObjectiveRow,
  keyResults: KeyResultResponse[],
  oneOnOneIds: string[],
): ObjectiveResponse {
  return {
    id: row.id,
    personId: row.personId,
    year: row.year,
    title: row.title,
    dueOn: row.dueOn,
    setOn: row.setOn,
    closedOn: row.closedOn,
    status: row.status,
    progress: row.progress,
    keyResults,
    oneOnOneIds,
    updatedAt: row.updatedAt.toISOString(),
  };
}
