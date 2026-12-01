import { integer, pgTable, smallint, text, timestamp, uuid } from 'drizzle-orm/pg-core';

// Unqualified: the module role's search_path resolves every table to module_career.

const at = (name: string) => timestamp(name, { withTimezone: true });

/** Who last changed the row (a core manager id, no foreign key; null once erased) and when. */
const traced = {
  editedBy: uuid('edited_by'),
  editedAt: at('edited_at').notNull(),
  createdAt: at('created_at').notNull().defaultNow(),
  updatedAt: at('updated_at').notNull().defaultNow(),
};

export const careerPath = pgTable('career_path', {
  id: uuid('id').primaryKey(),
  name: text('name').notNull(),
  ...traced,
});

export const careerLevel = pgTable('career_level', {
  id: uuid('id').primaryKey(),
  pathId: uuid('path_id').notNull(),
  position: integer('position').notNull(),
  name: text('name').notNull(),
  ...traced,
});

export const careerCompetency = pgTable('career_competency', {
  id: uuid('id').primaryKey(),
  pathId: uuid('path_id').notNull(),
  position: integer('position').notNull(),
  name: text('name').notNull(),
  hint: text('hint').notNull().default(''),
  ...traced,
});

export const careerExpectation = pgTable('career_expectation', {
  id: uuid('id').primaryKey(),
  levelId: uuid('level_id').notNull(),
  competencyId: uuid('competency_id').notNull(),
  expectedLevel: smallint('expected_level').notNull(),
  description: text('description').notNull(),
  ...traced,
});
