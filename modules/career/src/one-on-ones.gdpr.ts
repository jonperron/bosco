import {
  EncryptionNotConfiguredError,
  MODULE_DATABASE,
  NoManagerKeyError,
  NotDecryptableError,
  type CoreContract,
  type GdprErase,
  type GdprHooks,
  type GdprNoteHandover,
  type ModuleDatabase,
  type ResealOneOnOne,
} from '@bosco/module-sdk';
import { Inject, Injectable, NotFoundException } from '@nestjs/common';
import { and, asc, eq, or } from 'drizzle-orm';

import type { OneOnOneResponse } from './one-on-ones.dto.js';
import { PURPOSES, readOneOnOne } from './one-on-ones.service.js';
import { actionItem, agendaItem, oneOnOne } from './schema.js';

/** Left out of an export, without a trace: what the exporting manager cannot open. */
const unreadable = (error: unknown): boolean =>
  error instanceof NotDecryptableError ||
  error instanceof NoManagerKeyError ||
  error instanceof EncryptionNotConfiguredError ||
  // The core refused a field (readOneOnOne's answer when decrypt returns null).
  error instanceof NotFoundException;

/** The person's 1:1s the exporting manager can read, decrypted, oldest first. */
@Injectable()
export class OneOnOnesGdpr implements GdprHooks {
  constructor(@Inject(MODULE_DATABASE) private readonly db: ModuleDatabase) {}

  async export(personId: string, core: CoreContract): Promise<{ oneOnOnes: OneOnOneResponse[] }> {
    const rows = await this.db
      .select()
      .from(oneOnOne)
      .where(eq(oneOnOne.personId, personId))
      .orderBy(asc(oneOnOne.scheduledAt), asc(oneOnOne.id));
    const oneOnOnes: OneOnOneResponse[] = [];
    for (const row of rows) {
      const note = { personId, authorManagerId: row.managerId };
      if (!(await core.oneOnOne.canRead(note))) continue;
      try {
        // readOnly carries no meaning in an export: every 1:1 is shown as read-only.
        oneOnOnes.push(await readOneOnOne(this.db, core, row, false));
      } catch (error) {
        if (!unreadable(error)) throw error;
      }
    }
    return { oneOnOnes };
  }
}

/**
 * An erased manager's 1:1s move to each person's current manager: every field and item
 * re-encrypted by the core, under the same purpose, in one transaction per 1:1, still archived.
 */
export const handOverOneOnOnes: GdprNoteHandover = {
  subjects: async (authorManagerId, db) =>
    (
      await db
        .selectDistinct({ personId: oneOnOne.personId })
        .from(oneOnOne)
        .where(eq(oneOnOne.managerId, authorManagerId))
    ).map((row) => row.personId),
  reencrypt: async (authorManagerId, db, reseal) => {
    const rows = await db
      .select({ id: oneOnOne.id })
      .from(oneOnOne)
      .where(eq(oneOnOne.managerId, authorManagerId));
    for (const { id } of rows) {
      await db.transaction((tx) => handOverOneOnOne(tx, id, authorManagerId, reseal));
    }
  },
};

type Transaction = Parameters<Parameters<ModuleDatabase['transaction']>[0]>[0];

async function handOverOneOnOne(
  tx: Transaction,
  id: string,
  authorManagerId: string,
  reseal: ResealOneOnOne,
): Promise<void> {
  // Locked, and still the erased manager's: a retry or a concurrent run moves it only once.
  const [row] = await tx
    .select()
    .from(oneOnOne)
    .where(and(eq(oneOnOne.id, id), eq(oneOnOne.managerId, authorManagerId)))
    .for('update');
  if (row === undefined) return;
  const agenda = await tx.select().from(agendaItem).where(eq(agendaItem.oneOnOneId, id));
  const actions = await tx.select().from(actionItem).where(eq(actionItem.oneOnOneId, id));
  // One field list, one write per field: each new ciphertext goes back where it came from.
  const fields: { ciphertext: Uint8Array; purpose: string; store: Store }[] = [
    ...agenda.map((item) => ({
      ciphertext: item.text,
      purpose: PURPOSES.agendaItem(id, item.id),
      store: (text: Uint8Array | null) =>
        text === null
          ? tx.delete(agendaItem).where(eq(agendaItem.id, item.id))
          : tx.update(agendaItem).set({ text }).where(eq(agendaItem.id, item.id)),
    })),
    ...actions.map((item) => ({
      ciphertext: item.text,
      purpose: PURPOSES.actionItem(id, item.id),
      store: (text: Uint8Array | null) =>
        text === null
          ? tx.delete(actionItem).where(eq(actionItem.id, item.id))
          : tx.update(actionItem).set({ text }).where(eq(actionItem.id, item.id)),
    })),
  ];
  if (row.privateNotes !== null) {
    fields.push({
      ciphertext: row.privateNotes,
      purpose: PURPOSES.privateNotes(id),
      store: (privateNotes) => tx.update(oneOnOne).set({ privateNotes }).where(eq(oneOnOne.id, id)),
    });
  }
  if (row.sharedSummary !== null) {
    fields.push({
      ciphertext: row.sharedSummary,
      purpose: PURPOSES.sharedSummary(id),
      store: (sharedSummary) =>
        tx.update(oneOnOne).set({ sharedSummary }).where(eq(oneOnOne.id, id)),
    });
  }
  const { ownerId, ciphertexts } = await reseal({ personId: row.personId, fields });
  for (const [index, field] of fields.entries()) {
    const ciphertext = ciphertexts[index];
    if (ciphertext === undefined) throw new Error('The core returned too few ciphertexts.');
    await field.store(ciphertext);
  }
  await tx
    .update(oneOnOne)
    .set({ managerId: ownerId, archivedAt: row.archivedAt ?? new Date() })
    .where(eq(oneOnOne.id, id));
}

/** Writes a field's new ciphertext; null (a field that no longer opens) deletes it. */
type Store = (ciphertext: Uint8Array | null) => PromiseLike<unknown>;

/**
 * Erasure: the 1:1s about the person, and any 1:1 they wrote as a manager still left (one written
 * during the erasure; their key goes with them); agenda and action items follow by cascade.
 */
export const eraseOneOnOnes: GdprErase = async (personId, db) => {
  await db
    .delete(oneOnOne)
    .where(or(eq(oneOnOne.personId, personId), eq(oneOnOne.managerId, personId)));
};
