import { Inject, Injectable } from '@nestjs/common';
import { and, asc, eq, or } from 'drizzle-orm';

import {
  EncryptionNotConfiguredError,
  MODULE_DATABASE,
  NoManagerKeyError,
  NotDecryptableError,
  type CoreContract,
  type GdprErase,
  type GdprNoteHandover,
  type GdprHooks,
  type ModuleDatabase,
} from '@bosco/module-sdk';

import { note, purposeOf } from './note.table.js';

/** A note in a GDPR export: only the ones the exporting manager may read in clear. */
export interface ExportedNote {
  readonly id: string;
  readonly createdAt: string;
  readonly text: string;
}

const unreadable = (error: unknown): boolean =>
  error instanceof NotDecryptableError ||
  error instanceof NoManagerKeyError ||
  error instanceof EncryptionNotConfiguredError;

@Injectable()
export class NotesGdpr implements GdprHooks {
  constructor(@Inject(MODULE_DATABASE) private readonly db: ModuleDatabase) {}

  /**
   * The notes about the person the exporting manager can open: their own, and with
   * ONE_ON_ONE_SHARING on, the archived notes of the person's previous managers. The core decides.
   */
  async export(personId: string, core: CoreContract): Promise<{ notes: ExportedNote[] }> {
    const rows = await this.db
      .select()
      .from(note)
      .where(eq(note.personId, personId))
      .orderBy(asc(note.createdAt), asc(note.id));
    const notes: ExportedNote[] = [];
    for (const row of rows) {
      let plaintext: Uint8Array | null;
      try {
        plaintext = await core.oneOnOne.decrypt({
          personId: row.personId,
          authorManagerId: row.authorManagerId,
          ciphertext: row.ciphertext,
          purpose: purposeOf(row.id),
        });
      } catch (error) {
        if (!unreadable(error)) throw error;
        continue;
      }
      if (plaintext === null) continue;
      try {
        const text = new TextDecoder().decode(plaintext);
        notes.push({ id: row.id, createdAt: row.createdAt.toISOString(), text });
      } finally {
        plaintext.fill(0);
      }
    }
    return { notes };
  }
}

/**
 * An erased manager's notes move to each person's current manager, re-encrypted by the core,
 * still archived; each note is one row, so each update stands alone.
 */
export const handOverNotes: GdprNoteHandover = {
  subjects: async (authorManagerId, db) =>
    (
      await db
        .selectDistinct({ personId: note.personId })
        .from(note)
        .where(eq(note.authorManagerId, authorManagerId))
    ).map((row) => row.personId),
  reencrypt: async (authorManagerId, db, reseal) => {
    const rows = await db.select().from(note).where(eq(note.authorManagerId, authorManagerId));
    for (const row of rows) {
      const fields = [{ ciphertext: row.ciphertext, purpose: purposeOf(row.id) }];
      const { ownerId, ciphertexts } = await reseal({ personId: row.personId, fields });
      const [ciphertext] = ciphertexts;
      if (ciphertext === undefined) throw new Error('The core returned no ciphertext.');
      const stillTheErased = and(eq(note.id, row.id), eq(note.authorManagerId, authorManagerId));
      // The note is its one field: one that no longer opens goes with its row.
      if (ciphertext === null) {
        await db.delete(note).where(stillTheErased);
        continue;
      }
      await db
        .update(note)
        .set({ authorManagerId: ownerId, ciphertext, archivedAt: row.archivedAt ?? new Date() })
        .where(stillTheErased);
    }
  },
};

/**
 * Deletes the notes about the person, and any note they wrote as a manager still left (one
 * written during the erasure): once their key is gone, nobody can open it.
 */
export const eraseNotesOf: GdprErase = async (personId, db) => {
  await db.delete(note).where(or(eq(note.personId, personId), eq(note.authorManagerId, personId)));
};
