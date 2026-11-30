import { customType, date, integer, pgTable, text, timestamp, uuid } from 'drizzle-orm/pg-core';

// Unqualified: the module role's search_path resolves every table to module_career.

const bytea = customType<{ data: Uint8Array; driverData: Buffer }>({
  dataType: () => 'bytea',
  toDriver: (value) => Buffer.from(value),
});

const at = (name: string) => timestamp(name, { withTimezone: true });

/** Ids are made by the module before the insert: each field's encryption purpose names its row. */
export const oneOnOne = pgTable('one_on_one', {
  id: uuid('id').primaryKey(),
  personId: uuid('person_id').notNull(),
  /** The author, whose key encrypts every field of the 1:1. */
  managerId: uuid('manager_id').notNull(),
  scheduledAt: at('scheduled_at').notNull(),
  privateNotes: bytea('private_notes'),
  sharedSummary: bytea('shared_summary'),
  archivedAt: at('archived_at'),
  createdAt: at('created_at').notNull().defaultNow(),
  updatedAt: at('updated_at').notNull().defaultNow(),
});

export const agendaItem = pgTable('one_on_one_agenda_item', {
  id: uuid('id').primaryKey(),
  oneOnOneId: uuid('one_on_one_id').notNull(),
  position: integer('position').notNull(),
  text: bytea('text').notNull(),
  source: text('source', { enum: ['manual', 'plan_builder'] })
    .notNull()
    .default('manual'),
  createdAt: at('created_at').notNull().defaultNow(),
  updatedAt: at('updated_at').notNull().defaultNow(),
});

export const actionItem = pgTable('one_on_one_action_item', {
  id: uuid('id').primaryKey(),
  oneOnOneId: uuid('one_on_one_id').notNull(),
  text: bytea('text').notNull(),
  doneAt: at('done_at'),
  createdAt: at('created_at').notNull().defaultNow(),
  updatedAt: at('updated_at').notNull().defaultNow(),
});

export type OneOnOneRow = typeof oneOnOne.$inferSelect;

export const OBJECTIVE_STATUSES = ['on_track', 'at_risk', 'done', 'carried_over'] as const;
export type ObjectiveStatus = (typeof OBJECTIVE_STATUSES)[number];

const day = (name: string) => date(name, { mode: 'string' });

/** Follows the person, whoever manages them: no manager column, nothing encrypted. */
export const objective = pgTable('objective', {
  id: uuid('id').primaryKey(),
  personId: uuid('person_id').notNull(),
  year: integer('year').notNull(),
  title: text('title').notNull(),
  dueOn: day('due_on'),
  status: text('status', { enum: OBJECTIVE_STATUSES }).notNull().default('on_track'),
  progress: integer('progress').notNull().default(0),
  setOn: day('set_on').notNull().defaultNow(),
  closedOn: day('closed_on'),
  createdAt: at('created_at').notNull().defaultNow(),
  updatedAt: at('updated_at').notNull().defaultNow(),
});

export const keyResult = pgTable('objective_key_result', {
  id: uuid('id').primaryKey(),
  objectiveId: uuid('objective_id').notNull(),
  position: integer('position').notNull(),
  text: text('text').notNull(),
  createdAt: at('created_at').notNull().defaultNow(),
  updatedAt: at('updated_at').notNull().defaultNow(),
});

export const objectiveOneOnOne = pgTable('objective_one_on_one', {
  id: uuid('id').primaryKey(),
  objectiveId: uuid('objective_id').notNull(),
  oneOnOneId: uuid('one_on_one_id').notNull(),
  createdAt: at('created_at').notNull().defaultNow(),
  updatedAt: at('updated_at').notNull().defaultNow(),
});

export type ObjectiveRow = typeof objective.$inferSelect;
