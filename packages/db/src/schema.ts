import { sql } from 'drizzle-orm';
import {
  boolean,
  check,
  customType,
  index,
  integer,
  jsonb,
  pgSchema,
  text,
  timestamp,
  uniqueIndex,
  uuid,
} from 'drizzle-orm/pg-core';

export const core = pgSchema('core');

const timestamps = {
  createdAt: timestamp('created_at', { withTimezone: true }).notNull().defaultNow(),
  updatedAt: timestamp('updated_at', { withTimezone: true })
    .notNull()
    .defaultNow()
    .$onUpdate(() => new Date()),
};

// A period [started_at, ended_at); ended_at null means still open.
const period = {
  startedAt: timestamp('started_at', { withTimezone: true }).notNull().defaultNow(),
  endedAt: timestamp('ended_at', { withTimezone: true }),
};

// One organisation per install: the primary key can only ever hold `true`.
export const organisation = core.table(
  'organisation',
  {
    id: boolean('id').primaryKey().default(true),
    name: text('name').notNull(),
    ...timestamps,
  },
  (table) => [check('organisation_single_row', sql`${table.id}`)],
);

// A record a manager keeps, independent of the login account table (core.account).
export const person = core.table(
  'person',
  {
    id: uuid('id').primaryKey().defaultRandom(),
    displayName: text('display_name').notNull(),
    email: text('email').notNull(),
    ...timestamps,
  },
  (table) => [uniqueIndex('person_email_lower_unique').on(sql`lower(${table.email})`)],
);

export const team = core.table('team', {
  id: uuid('id').primaryKey().defaultRandom(),
  name: text('name').notNull(),
  // The manager who owns the team: only they see and edit it. Nullable so that teams created
  // before ownership existed survive the migration.
  managerPersonId: uuid('manager_person_id').references(() => person.id, {
    onDelete: 'restrict',
  }),
  ...timestamps,
});

// Overlap exclusion lives in a hand-written migration: drizzle-kit cannot express EXCLUDE.
export const teamMembership = core.table(
  'team_membership',
  {
    id: uuid('id').primaryKey().defaultRandom(),
    teamId: uuid('team_id')
      .notNull()
      .references(() => team.id, { onDelete: 'restrict' }),
    personId: uuid('person_id')
      .notNull()
      .references(() => person.id, { onDelete: 'restrict' }),
    ...period,
    ...timestamps,
  },
  (table) => [check('team_membership_period_order', sql`${table.endedAt} > ${table.startedAt}`)],
);

// Cycles over current attachments (A manages B manages A, at any depth) are refused by a trigger
// in a hand-written migration.
export const managerAttachment = core.table(
  'manager_attachment',
  {
    id: uuid('id').primaryKey().defaultRandom(),
    personId: uuid('person_id')
      .notNull()
      .references(() => person.id, { onDelete: 'restrict' }),
    managerId: uuid('manager_id')
      .notNull()
      .references(() => person.id, { onDelete: 'restrict' }),
    ...period,
    ...timestamps,
  },
  (table) => [
    check('manager_attachment_not_self', sql`${table.personId} <> ${table.managerId}`),
    check('manager_attachment_period_order', sql`${table.endedAt} > ${table.startedAt}`),
    index('manager_attachment_current_manager_index')
      .on(table.managerId)
      .where(sql`${table.endedAt} is null`),
  ],
);

// A manager's login account, linked at sign-in to the person with the same email (created if
// missing): that person is who the manager is in the attachments.
export const account = core.table(
  'account',
  {
    id: uuid('id').primaryKey().defaultRandom(),
    // The Google OIDC `sub` claim: the stable identity; the email may change. Unique alone
    // because Google is the only issuer; a second one would make the key (issuer, subject).
    oidcSubject: text('oidc_subject').notNull().unique(),
    email: text('email').notNull(),
    displayName: text('display_name').notNull(),
    // Null only for accounts created before the link existed, until their next sign-in.
    personId: uuid('person_id')
      .unique()
      .references(() => person.id, { onDelete: 'restrict' }),
    ...timestamps,
  },
  (table) => [uniqueIndex('account_email_lower_unique').on(sql`lower(${table.email})`)],
);

// Server-side sessions, so a logout revokes. Only a SHA-256 hash of the token is stored.
export const session = core.table(
  'session',
  {
    tokenHash: text('token_hash').primaryKey(),
    accountId: uuid('account_id')
      .notNull()
      .references(() => account.id, { onDelete: 'cascade' }),
    createdAt: timestamp('created_at', { withTimezone: true }).notNull().defaultNow(),
    expiresAt: timestamp('expires_at', { withTimezone: true }).notNull(),
  },
  (table) => [
    check('session_expires_after_created', sql`${table.expiresAt} > ${table.createdAt}`),
    // A raw token written by mistake is refused: only a SHA-256 hex digest fits.
    check('session_token_hash_format', sql`${table.tokenHash} ~ '^[0-9a-f]{64}$'`),
    index('session_account_id_index').on(table.accountId),
    index('session_expires_at_index').on(table.expiresAt),
  ],
);

const bytea = customType<{ data: Uint8Array; driverData: Buffer }>({
  dataType: () => 'bytea',
  toDriver: (value) => Buffer.from(value),
});

// One current encryption key per manager (lot 6 envelope, format v3): the primary key makes a
// second concurrent creation fail at the database. The plain data key is never stored.
export const managerKey = core.table('manager_key', {
  managerPersonId: uuid('manager_person_id')
    .primaryKey()
    .references(() => person.id, { onDelete: 'restrict' }),
  // The data key, wrapped by the installation master key: opaque @bosco/crypto output.
  wrappedKey: bytea('wrapped_key').notNull(),
  ...timestamps,
});

// Which master key wraps every manager key: a keyed fingerprint, never the key (one row). Key
// writers read it FOR SHARE and check it against their own key; a master key rotation switches it
// FOR UPDATE first. That row lock is the rotation write lock: a writer holding a stale master key
// is refused instead of storing a key the new master key cannot open.
export const masterKeyState = core.table(
  'master_key_state',
  {
    id: boolean('id').primaryKey().default(true),
    fingerprint: bytea('fingerprint').notNull(),
    // Set by the switch, cleared once every key is rewrapped: key creation waits for it.
    rotating: boolean('rotating').notNull().default(false),
    ...timestamps,
  },
  (table) => [check('master_key_state_single_row', sql`${table.id}`)],
);

/** Closed set of audited actions: add one here, then `pnpm db:generate` redefines the check. */
export const AUDIT_ACTIONS = [
  'decrypt',
  'export',
  'erase',
  'reencrypt',
  'discard',
  'purge',
  'mail',
] as const;

// Who reached private data, when, and through which module (lot 8). Append-only. The person ids
// carry no foreign key on purpose: a row outlives the erasure of the person it names, and only
// the retention purge, on occurred_at, removes rows.
export const auditLog = core.table(
  'audit_log',
  {
    id: uuid('id').primaryKey().defaultRandom(),
    occurredAt: timestamp('occurred_at', { withTimezone: true }).notNull().defaultNow(),
    // Null for a system action (the daily retention purge); a manager's access always names them.
    actorPersonId: uuid('actor_person_id'),
    action: text('action', { enum: AUDIT_ACTIONS }).notNull(),
    subjectPersonId: uuid('subject_person_id'),
    module: text('module'),
    purpose: text('purpose'),
  },
  (table) => [
    check(
      'audit_log_action_known',
      sql`${table.action} in (${sql.raw(AUDIT_ACTIONS.map((action) => `'${action}'`).join(', '))})`,
    ),
    index('audit_log_occurred_at_index').on(table.occurredAt),
  ],
);

// The Rust job queue (lot R6), which replaces pg-boss: core-owned, and no module role is granted
// any right on it. Nest never reads these tables.
export const boscoJobs = pgSchema('bosco_jobs');

export const JOB_KINDS = ['event', 'job', 'daily'] as const;
export const JOB_STATES = ['pending', 'active', 'done', 'failed'] as const;

const inList = (values: readonly string[]) =>
  sql.raw(values.map((value) => `'${value}'`).join(', '));

export const job = boscoJobs.table(
  'job',
  {
    id: uuid('id').primaryKey().defaultRandom(),
    // 'bosco-module.<name>' or 'bosco-core.<task>'.
    queue: text('queue').notNull(),
    kind: text('kind', { enum: JOB_KINDS }).notNull(),
    name: text('name').notNull(),
    // The core's manager for the job; null for a daily task.
    managerId: uuid('manager_id'),
    data: jsonb('data').notNull().default({}),
    state: text('state', { enum: JOB_STATES }).notNull().default('pending'),
    attempts: integer('attempts').notNull().default(0),
    maxAttempts: integer('max_attempts').notNull(),
    runAfter: timestamp('run_after', { withTimezone: true }).notNull().defaultNow(),
    // Set while active: past it, the job is taken back from a crashed worker.
    lockedUntil: timestamp('locked_until', { withTimezone: true }),
    lastError: text('last_error'),
    createdAt: timestamp('created_at', { withTimezone: true }).notNull().defaultNow(),
    finishedAt: timestamp('finished_at', { withTimezone: true }),
  },
  (table) => [
    check('job_kind_known', sql`${table.kind} in (${inList(JOB_KINDS)})`),
    check('job_state_known', sql`${table.state} in (${inList(JOB_STATES)})`),
    check('job_attempts_in_range', sql`${table.attempts} >= 0 and ${table.maxAttempts} >= 1`),
    index('job_claim')
      .on(table.queue, table.runAfter)
      .where(sql`${table.state} = 'pending'`),
  ],
);

// One row per daily task: whichever instance moves next_run forward queues that day's job.
export const schedule = boscoJobs.table('schedule', {
  name: text('name').primaryKey(),
  nextRun: timestamp('next_run', { withTimezone: true }).notNull(),
});
