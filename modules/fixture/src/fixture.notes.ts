import { Inject, Injectable } from '@nestjs/common';
import { asc, eq } from 'drizzle-orm';
import { customType, pgTable, serial, text, uuid } from 'drizzle-orm/pg-core';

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

const bytea = customType<{ data: Uint8Array; driverData: Buffer }>({
  dataType: () => 'bytea',
  toDriver: (value) => Buffer.from(value),
});

/** Notes about a person, encrypted with the writing manager's key through the contract. */
export const note = pgTable('note', {
  id: serial('id').primaryKey(),
  personId: uuid('person_id').notNull(),
  purpose: text('purpose').notNull(),
  ciphertext: bytea('ciphertext').notNull(),
});

/** A note the contract's manager cannot open: left out of an export, without a trace. */
const unreadable = (error: unknown): boolean =>
  error instanceof NotDecryptableError ||
  error instanceof NoManagerKeyError ||
  error instanceof EncryptionNotConfiguredError;

@Injectable()
export class FixtureGdpr implements GdprHooks {
  constructor(@Inject(MODULE_DATABASE) private readonly db: ModuleDatabase) {}

  async export(personId: string, core: CoreContract): Promise<{ notes: string[] }> {
    const rows = await this.db
      .select()
      .from(note)
      .where(eq(note.personId, personId))
      .orderBy(asc(note.id));
    const notes: string[] = [];
    for (const row of rows) {
      try {
        const plain = await core.decrypt(row.ciphertext, row.purpose);
        notes.push(Buffer.from(plain).toString('utf8'));
        plain.fill(0);
      } catch (error) {
        if (!unreadable(error)) throw error;
      }
    }
    return { notes };
  }
}

/** Deletes the person's notes; the items table names no one. */
export const eraseFixturePerson: GdprErase = async (personId, db) => {
  await db.delete(note).where(eq(note.personId, personId));
};
