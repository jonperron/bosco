import { randomUUID } from 'node:crypto';

import {
  CORE_CONTRACT,
  MODULE_DATABASE,
  type CoreContract,
  type ModuleDatabase,
} from '@bosco/module-sdk';
import { Inject, Injectable } from '@nestjs/common';
import { and, asc, count, desc, eq, gte, isNull, max, sql } from 'drizzle-orm';

import { ITEMS_MAX } from './one-on-ones.dto.js';
import type {
  ActionItemResponse,
  AgendaItemResponse,
  OneOnOneResponse,
  OneOnOneSummaryResponse,
  UpdateOneOnOneBody,
} from './one-on-ones.dto.js';
import {
  agendaChanged,
  itemNotFound,
  oneOnOneNotFound,
  personNotManaged,
  readOnly,
  tooManyItems,
} from './one-on-ones.errors.js';
import { actionItem, agendaItem, oneOnOne, type OneOnOneRow } from './schema.js';

/**
 * Encryption purposes: the field and its row (and the 1:1 of an item), so a ciphertext copied to
 * another field, row or 1:1 no longer decrypts.
 */
export const PURPOSES = {
  privateNotes: (id: string) => `one_on_one.private_notes:${id}`,
  sharedSummary: (id: string) => `one_on_one.shared_summary:${id}`,
  agendaItem: (id: string, itemId: string) => `one_on_one_agenda_item.text:${id}:${itemId}`,
  actionItem: (id: string, itemId: string) => `one_on_one_action_item.text:${id}:${itemId}`,
};

export type Transaction = Parameters<Parameters<ModuleDatabase['transaction']>[0]>[0];

/** Where the plan builder's agenda item went. */
export interface PlannedAgendaItem {
  readonly oneOnOneId: string;
  readonly agendaItemId: string;
}
type Author = Pick<OneOnOneRow, 'personId' | 'managerId'>;

const SUMMARY_COLUMNS = {
  id: oneOnOne.id,
  personId: oneOnOne.personId,
  managerId: oneOnOne.managerId,
  scheduledAt: oneOnOne.scheduledAt,
  archivedAt: oneOnOne.archivedAt,
  createdAt: oneOnOne.createdAt,
};

/**
 * Active (writable) only while its author manages the person and wrote it during this attachment:
 * derived from the core, not from archived_at alone, since the handover event may not have run
 * yet and a return A to B to A must not revive a first-tenure 1:1.
 */
export function isActive(
  row: Pick<OneOnOneRow, 'managerId' | 'createdAt' | 'archivedAt'>,
  me: string,
  managedSince: Date | null,
): boolean {
  return (
    row.managerId === me &&
    managedSince !== null &&
    row.createdAt >= managedSince &&
    row.archivedAt === null
  );
}

/**
 * One field, opened with its author's key under the core's 1:1 rule; the core binds the person, so
 * a ciphertext moved to another row, field or person rejects (NotDecryptableError).
 */
async function opened(
  core: CoreContract,
  row: Author,
  ciphertext: Uint8Array | null,
  purpose: string,
): Promise<string> {
  if (ciphertext === null) return '';
  const note = { personId: row.personId, authorManagerId: row.managerId, ciphertext, purpose };
  const plaintext = await core.oneOnOne.decrypt(note);
  // Allowed a moment ago (canRead): the rule changed in between, same answer as a refused read.
  if (plaintext === null) throw oneOnOneNotFound();
  try {
    return new TextDecoder().decode(plaintext);
  } finally {
    plaintext.fill(0);
  }
}

/** The 1:1 with every field decrypted; the caller has checked that `core` may read it. */
export async function readOneOnOne(
  db: ModuleDatabase,
  core: CoreContract,
  row: OneOnOneRow,
  writable: boolean,
): Promise<OneOnOneResponse> {
  const id = row.id;
  const agenda = await db
    .select()
    .from(agendaItem)
    .where(eq(agendaItem.oneOnOneId, id))
    .orderBy(asc(agendaItem.position), asc(agendaItem.id));
  const actions = await db
    .select()
    .from(actionItem)
    .where(eq(actionItem.oneOnOneId, id))
    .orderBy(asc(actionItem.createdAt), asc(actionItem.id));
  const agendaItems: AgendaItemResponse[] = [];
  for (const item of agenda) {
    const text = await opened(core, row, item.text, PURPOSES.agendaItem(id, item.id));
    agendaItems.push({ id: item.id, text, source: item.source });
  }
  const actionItems: ActionItemResponse[] = [];
  for (const item of actions) {
    const text = await opened(core, row, item.text, PURPOSES.actionItem(id, item.id));
    actionItems.push({ id: item.id, text, doneAt: item.doneAt?.toISOString() ?? null });
  }
  return {
    ...toSummary(row, writable),
    actionItemCount: actionItems.length,
    privateNotes: await opened(core, row, row.privateNotes, PURPOSES.privateNotes(id)),
    sharedSummary: await opened(core, row, row.sharedSummary, PURPOSES.sharedSummary(id)),
    agenda: agendaItems,
    actionItems,
  };
}

/**
 * 1:1s of the people a manager manages. The author writes them while they manage the person; once
 * archived (manager change) they are read-only, read by their author and, under the core's
 * sharing rule, by the person's current manager.
 */
@Injectable()
export class OneOnOnesService {
  constructor(
    @Inject(CORE_CONTRACT) private readonly core: CoreContract,
    @Inject(MODULE_DATABASE) private readonly db: ModuleDatabase,
  ) {}

  /** The person's 1:1s the caller can read, latest first; 404 when there are none to show. */
  async list(personId: string): Promise<OneOnOneSummaryResponse[]> {
    const me = this.core.managerId();
    const managedSince = (await this.core.people.find(personId))?.managedSince ?? null;
    const rows = await this.db
      .select({ ...SUMMARY_COLUMNS, actionItemCount: count(actionItem.id) })
      .from(oneOnOne)
      .leftJoin(actionItem, eq(actionItem.oneOnOneId, oneOnOne.id))
      .where(eq(oneOnOne.personId, personId))
      .groupBy(oneOnOne.id)
      .orderBy(desc(oneOnOne.scheduledAt), desc(oneOnOne.id));
    // The core's rule, once per author: their 1:1s show only if their fields would open.
    const readable = new Map<string, boolean>();
    const visible = [];
    for (const row of rows) {
      let allowed = readable.get(row.managerId);
      if (allowed === undefined) {
        allowed = await this.core.oneOnOne.canRead({ personId, authorManagerId: row.managerId });
        readable.set(row.managerId, allowed);
      }
      if (allowed) visible.push(row);
    }
    if (managedSince === null && visible.length === 0) throw personNotManaged();
    return visible.map((row) => ({
      ...toSummary(row, isActive(row, me, managedSince)),
      actionItemCount: row.actionItemCount,
    }));
  }

  async create(personId: string, scheduledAt: string): Promise<OneOnOneResponse> {
    if ((await this.core.people.find(personId)) === null) throw personNotManaged();
    const [row] = await this.db
      .insert(oneOnOne)
      .values({
        id: randomUUID(),
        personId,
        managerId: this.core.managerId(),
        scheduledAt: new Date(scheduledAt),
      })
      .returning();
    if (row === undefined) throw new Error('The 1:1 insert returned no row.');
    return {
      ...toSummary(row, true),
      actionItemCount: 0,
      privateNotes: '',
      sharedSummary: '',
      agenda: [],
      actionItems: [],
    };
  }

  async read(id: string): Promise<OneOnOneResponse> {
    const { row, writable } = await this.access(id);
    return readOneOnOne(this.db, this.core, row, writable);
  }

  async update(id: string, body: UpdateOneOnOneBody): Promise<void> {
    const row = await this.writable(id);
    const changes: Partial<typeof oneOnOne.$inferInsert> = { updatedAt: new Date() };
    if (body.scheduledAt !== undefined) changes.scheduledAt = new Date(body.scheduledAt);
    if (body.privateNotes !== undefined) {
      changes.privateNotes = await this.seal(row, body.privateNotes, PURPOSES.privateNotes(id));
    }
    if (body.sharedSummary !== undefined) {
      changes.sharedSummary = await this.seal(row, body.sharedSummary, PURPOSES.sharedSummary(id));
    }
    await this.db.transaction(async (tx) => {
      await this.lockActive(tx, id);
      await tx.update(oneOnOne).set(changes).where(this.activeOwn(id));
    });
  }

  async addAgendaItem(id: string, text: string): Promise<AgendaItemResponse> {
    const row = await this.writable(id);
    const itemId = randomUUID();
    const sealed = await this.seal(row, text, PURPOSES.agendaItem(id, itemId));
    await this.db.transaction(async (tx) => {
      await this.lockActive(tx, id);
      await appendAgendaItem(tx, id, itemId, sealed, 'manual');
    });
    return { id: itemId, text, source: 'manual' };
  }

  /**
   * The plan builder's agenda item, sealed before anything is written, so a caller without a key
   * fails (NoManagerKeyError) with nothing stored. It goes to the caller's current or next 1:1
   * with the person: the earliest active one scheduled from the start of today (database time
   * zone), else a new one scheduled now. The returned writer adds it inside the caller's
   * transaction. shortcut: two saves racing with no such 1:1 each create one.
   */
  async prepareAgendaItem(
    personId: string,
    text: string,
  ): Promise<(tx: Transaction) => Promise<PlannedAgendaItem>> {
    const managedSince = (await this.core.people.find(personId))?.managedSince ?? null;
    if (managedSince === null) throw personNotManaged();
    const managerId = this.core.managerId();
    const [next] = await this.db
      .select({ id: oneOnOne.id })
      .from(oneOnOne)
      .where(
        and(
          eq(oneOnOne.personId, personId),
          eq(oneOnOne.managerId, managerId),
          isNull(oneOnOne.archivedAt),
          gte(oneOnOne.createdAt, managedSince),
          gte(oneOnOne.scheduledAt, sql`date_trunc('day', now())`),
        ),
      )
      .orderBy(asc(oneOnOne.scheduledAt), asc(oneOnOne.id))
      .limit(1);
    const id = next?.id ?? randomUUID();
    const itemId = randomUUID();
    const sealed = await this.seal({ personId, managerId }, text, PURPOSES.agendaItem(id, itemId));
    return async (tx) => {
      if (next === undefined) {
        // A handover may have committed since the check: no new 1:1 for someone handed over.
        if ((await this.core.people.find(personId)) === null) throw personNotManaged();
        await tx.insert(oneOnOne).values({ id, personId, managerId, scheduledAt: new Date() });
      } else {
        await this.lockActive(tx, id);
      }
      await appendAgendaItem(tx, id, itemId, sealed, 'plan_builder');
      return { oneOnOneId: id, agendaItemId: itemId };
    };
  }

  async reorderAgenda(id: string, itemIds: readonly string[]): Promise<void> {
    await this.writable(id);
    await this.db.transaction(async (tx) => {
      await this.lockActive(tx, id);
      const current = await tx
        .select({ id: agendaItem.id })
        .from(agendaItem)
        .where(eq(agendaItem.oneOnOneId, id));
      const known = new Set(current.map((item) => item.id));
      const complete =
        itemIds.length === known.size && itemIds.every((itemId) => known.has(itemId));
      if (!complete) throw agendaChanged();
      const now = new Date();
      for (const [position, itemId] of itemIds.entries()) {
        await tx
          .update(agendaItem)
          .set({ position, updatedAt: now })
          .where(and(eq(agendaItem.id, itemId), eq(agendaItem.oneOnOneId, id)));
      }
    });
  }

  async removeAgendaItem(id: string, itemId: string): Promise<void> {
    await this.writable(id);
    await this.db.transaction(async (tx) => {
      await this.lockActive(tx, id);
      const removed = await tx
        .delete(agendaItem)
        .where(and(eq(agendaItem.id, itemId), eq(agendaItem.oneOnOneId, id)))
        .returning({ id: agendaItem.id });
      if (removed.length === 0) throw itemNotFound();
    });
  }

  async addActionItem(id: string, text: string): Promise<ActionItemResponse> {
    const row = await this.writable(id);
    const itemId = randomUUID();
    const sealed = await this.seal(row, text, PURPOSES.actionItem(id, itemId));
    await this.db.transaction(async (tx) => {
      await this.lockActive(tx, id);
      const [used] = await tx
        .select({ items: count() })
        .from(actionItem)
        .where(eq(actionItem.oneOnOneId, id));
      if ((used?.items ?? 0) >= ITEMS_MAX) throw tooManyItems();
      await tx.insert(actionItem).values({ id: itemId, oneOnOneId: id, text: sealed });
    });
    return { id: itemId, text, doneAt: null };
  }

  async setActionItemDone(id: string, itemId: string, done: boolean): Promise<void> {
    await this.writable(id);
    await this.db.transaction(async (tx) => {
      await this.lockActive(tx, id);
      const now = new Date();
      const changed = await tx
        .update(actionItem)
        .set({ doneAt: done ? now : null, updatedAt: now })
        .where(and(eq(actionItem.id, itemId), eq(actionItem.oneOnOneId, id)))
        .returning({ id: actionItem.id });
      if (changed.length === 0) throw itemNotFound();
    });
  }

  /** The 1:1 if the core lets the caller read its author's notes; 404 otherwise. */
  private async access(id: string): Promise<{ row: OneOnOneRow; writable: boolean }> {
    const [row] = await this.db.select().from(oneOnOne).where(eq(oneOnOne.id, id));
    if (row === undefined) throw oneOnOneNotFound();
    const note = { personId: row.personId, authorManagerId: row.managerId };
    if (!(await this.core.oneOnOne.canRead(note))) throw oneOnOneNotFound();
    const me = this.core.managerId();
    if (row.managerId !== me) return { row, writable: false };
    const managedSince = (await this.core.people.find(row.personId))?.managedSince ?? null;
    return { row, writable: isActive(row, me, managedSince) };
  }

  /** 404 when the caller cannot read the 1:1, 409 when they can but not change it. */
  private async writable(id: string): Promise<OneOnOneRow> {
    const { row, writable } = await this.access(id);
    if (!writable) throw readOnly();
    return row;
  }

  /** Encrypted for the author through the core's 1:1 API, bound to the 1:1's person. */
  private async seal(row: Author, text: string, purpose: string): Promise<Uint8Array> {
    const note = { personId: row.personId, plaintext: text, purpose };
    const sealed = await this.core.oneOnOne.encrypt(note);
    // Handed over since the check: no longer the person's manager.
    if (sealed === null) throw readOnly();
    return sealed;
  }

  private activeOwn(id: string) {
    return and(
      eq(oneOnOne.id, id),
      eq(oneOnOne.managerId, this.core.managerId()),
      isNull(oneOnOne.archivedAt),
    );
  }

  /**
   * Locks the 1:1 row for the transaction, so a handover's archive waits for this write, then
   * checks the core's attachment again: a handover may have committed since the first check.
   * shortcut: a handover committing between this check and the commit still slips through (the
   * core's attachment cannot be locked from a module); the archive stamp then closes the row.
   */
  private async lockActive(tx: Transaction, id: string): Promise<void> {
    const [locked] = await tx.select().from(oneOnOne).where(this.activeOwn(id)).for('update');
    if (locked === undefined) throw readOnly();
    const managedSince = (await this.core.people.find(locked.personId))?.managedSince ?? null;
    if (!isActive(locked, this.core.managerId(), managedSince)) throw readOnly();
  }
}

function toSummary(
  row: Pick<OneOnOneRow, 'id' | 'personId' | 'scheduledAt' | 'archivedAt'>,
  writable: boolean,
): Omit<OneOnOneSummaryResponse, 'actionItemCount'> {
  return {
    id: row.id,
    personId: row.personId,
    scheduledAt: row.scheduledAt.toISOString(),
    archivedAt: row.archivedAt?.toISOString() ?? null,
    readOnly: !writable,
  };
}

/** Appends a sealed item to a locked 1:1's agenda, within the item cap. */
async function appendAgendaItem(
  tx: Transaction,
  id: string,
  itemId: string,
  sealed: Uint8Array,
  source: 'manual' | 'plan_builder',
): Promise<void> {
  const [used] = await tx
    .select({ items: count(), last: max(agendaItem.position) })
    .from(agendaItem)
    .where(eq(agendaItem.oneOnOneId, id));
  if ((used?.items ?? 0) >= ITEMS_MAX) throw tooManyItems();
  const position = (used?.last ?? -1) + 1;
  await tx
    .insert(agendaItem)
    .values({ id: itemId, oneOnOneId: id, position, text: sealed, source });
}

/** Archives the person's active 1:1s written by the manager who handed them over. */
export async function archiveHandedOver(
  db: ModuleDatabase,
  personId: string,
  previousManagerId: string,
): Promise<void> {
  const now = new Date();
  await db
    .update(oneOnOne)
    .set({ archivedAt: now, updatedAt: now })
    .where(
      and(
        eq(oneOnOne.personId, personId),
        eq(oneOnOne.managerId, previousManagerId),
        isNull(oneOnOne.archivedAt),
      ),
    );
}
