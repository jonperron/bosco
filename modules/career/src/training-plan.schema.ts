import {
  boolean,
  date,
  integer,
  pgTable,
  smallint,
  text,
  timestamp,
  uuid,
} from 'drizzle-orm/pg-core';

// Unqualified: the module role's search_path resolves every table to module_career. Person and
// team ids are core ids with no foreign key; the rows follow the person, not the manager.

const at = (name: string) => timestamp(name, { withTimezone: true });

const stamps = {
  createdAt: at('created_at').notNull().defaultNow(),
  updatedAt: at('updated_at').notNull().defaultNow(),
};

export const TRAINING_TYPES = ['course', 'conference', 'mentoring', 'on_the_job'] as const;
export const TRAINING_STATUSES = ['planned', 'in_progress', 'done'] as const;
export type TrainingType = (typeof TRAINING_TYPES)[number];
export type TrainingStatus = (typeof TRAINING_STATUSES)[number];

export const careerPlacement = pgTable('career_placement', {
  id: uuid('id').primaryKey(),
  personId: uuid('person_id').notNull(),
  pathId: uuid('path_id').notNull(),
  currentLevelId: uuid('current_level_id').notNull(),
  targetLevelId: uuid('target_level_id'),
  targetDate: date('target_date'),
  ...stamps,
});

export const assessment = pgTable('assessment', {
  id: uuid('id').primaryKey(),
  personId: uuid('person_id').notNull(),
  competencyId: uuid('competency_id').notNull(),
  selfLevel: smallint('self_level').notNull(),
  managerLevel: smallint('manager_level').notNull(),
  assessedOn: date('assessed_on').notNull(),
  ...stamps,
});

export const skillToGrow = pgTable('skill_to_grow', {
  id: uuid('id').primaryKey(),
  personId: uuid('person_id').notNull(),
  competencyId: uuid('competency_id').notNull(),
  nowLevel: smallint('now_level').notNull(),
  targetLevel: smallint('target_level').notNull(),
  draft: boolean('draft').notNull().default(false),
  ...stamps,
});

export const trainingItem = pgTable('training_item', {
  id: uuid('id').primaryKey(),
  personId: uuid('person_id').notNull(),
  /** The budget year the cost counts in. */
  year: integer('year').notNull(),
  title: text('title').notNull(),
  type: text('type', { enum: TRAINING_TYPES }).notNull(),
  competencyId: uuid('competency_id'),
  whenText: text('when_text').notNull().default(''),
  costCents: integer('cost_cents'),
  budgetTeamId: uuid('budget_team_id'),
  status: text('status', { enum: TRAINING_STATUSES }).notNull(),
  draft: boolean('draft').notNull().default(false),
  ...stamps,
});

export const teamBudget = pgTable('team_budget', {
  id: uuid('id').primaryKey(),
  teamId: uuid('team_id').notNull(),
  year: integer('year').notNull(),
  allocatedCents: integer('allocated_cents').notNull(),
  ...stamps,
});
