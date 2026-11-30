import { Inject, Injectable } from '@nestjs/common';
import { asc, eq, or } from 'drizzle-orm';

import {
  EncryptionNotConfiguredError,
  MODULE_DATABASE,
  NoManagerKeyError,
  NotDecryptableError,
  type CoreContract,
  type GdprErase,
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
 * Deletes the notes about the person and the notes they wrote as a manager: once their key is
 * gone, nobody can open the latter.
 */
export const eraseNotesOf: GdprErase = async (personId, db) => {
  await db.delete(note).where(or(eq(note.personId, personId), eq(note.authorManagerId, personId)));
};
