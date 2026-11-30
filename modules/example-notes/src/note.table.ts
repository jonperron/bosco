import { customType, index, pgTable, timestamp, uuid } from 'drizzle-orm/pg-core';

const bytea = customType<{ data: Uint8Array; driverData: Buffer }>({
  dataType: () => 'bytea',
  toDriver: (value) => Buffer.from(value),
});

// Unqualified: the module role's search_path resolves it to module_example_notes.note. The ids
// are core ids, without foreign keys: the module cannot see the core schema.
export const note = pgTable(
  'note',
  {
    id: uuid('id').primaryKey(),
    personId: uuid('person_id').notNull(),
    authorManagerId: uuid('author_manager_id').notNull(),
    /** core.encrypt output for the author; the plaintext is never stored. */
    ciphertext: bytea('ciphertext').notNull(),
    createdAt: timestamp('created_at', { withTimezone: true }).notNull().defaultNow(),
    /** Set when the author handed the person over: the note is then read-only. */
    archivedAt: timestamp('archived_at', { withTimezone: true }),
  },
  (table) => [index('note_person_idx').on(table.personId, table.createdAt)],
);

export type NoteRow = typeof note.$inferSelect;

/** The encryption purpose binds the ciphertext to its row; the core adds the person. */
export const purposeOf = (noteId: string): string => `note:${noteId}`;
