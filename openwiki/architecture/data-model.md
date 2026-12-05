---
type: architecture
title: Core data model (@bosco/db)
description: The core Postgres schema (migrations in crates/bosco-db, TypeScript mirror in packages/db) (organisation, person, team, team membership and manager attachment history), the account to person link, the access-rights queries of lot 5, the rules the database enforces, migrations, the demo seed, the people CSV import and the integration tests.
tags: [architecture, database, postgres, migrations]
sources:
  - resource: repo://crates/bosco-db/migrations/0001_period_overlap.sql
  - resource: repo://crates/bosco-db/migrations/0007_drop_recovery_key.sql
  - resource: repo://crates/bosco-db/migrations/0014_drop_nest_leftovers.sql
  - resource: repo://crates/bosco-db/src/migrate.rs
  - resource: repo://crates/bosco-db/src/modules.rs
  - id: openwiki-source-733b601dbaeaa0b853fa677d
    resource: repo://crates/bosco-db/tests/demo_seed.rs
  - id: openwiki-source-b79fbbd921df689b4bbdc82f
    resource: repo://docker-compose.yml
  - id: openwiki-source-5dfb476f661ea873868a4a09
    resource: repo://packages/db/package.json
  - id: openwiki-source-ba23fd50b8a497b4182ed920
    resource: repo://packages/db/src/csv.ts
  - id: openwiki-source-2128483cb1e4a4d4a8a5a87f
    resource: repo://packages/db/src/people-import.ts
  - id: openwiki-source-396d2077390eee0cd36d5c25
    resource: repo://packages/db/src/people-lock.ts
  - id: openwiki-source-22f6a46d0cbec478f7e449e3
    resource: repo://packages/db/src/schema.ts
  - id: openwiki-source-851a24a3325287ce3fe44e86
    resource: repo://packages/db/src/seed.ts
generated: { by: "claude-code", at: "2026-12-05T21:04:20.557Z" }
verified:
  - by: openwiki/0.4.3
    at: 2026-12-05T21:19:11.784Z
---

# Core data model (@bosco/db)

The `core` Postgres schema is defined by the SQL migrations of
`crates/bosco-db/migrations`, which the Rust server applies at startup (see
[Rust API crate](rust-api.md)). `packages/db` (`@bosco/db`) is no longer a
runtime package: it keeps a Drizzle mirror of the schema, the query helpers
the black-box tests use to set up and inspect rows, and the demo seed. The
user-facing guide is `docs/database.en.md` / `docs/database.fr.md`.

## Tables

| Table | Holds | Rules enforced by the database |
| --- | --- | --- |
| `organisation` | the single organisation of the install | boolean primary key that can only be `true` (`organisation_single_row`), so at most one row |
| `person` | display name, email | email unique ignoring case (`person_email_lower_unique` on `lower(email)`) |
| `team` | name, owner `manager_person_id` | owner references `person`; nullable, so teams created before lot 5 survive the migration (they belong to no one) |
| `team_membership` | person in team, `[started_at, ended_at)` | end after start; no two overlapping periods for the same person in the same team |
| `manager_attachment` | person → manager, `[started_at, ended_at)` | nobody is their own manager; end after start; no two overlapping periods for the same person; no cycle over current attachments (trigger `manager_attachment_no_cycle`); partial index on `manager_id` where `ended_at` is null |
| `account` | a manager's login: `oidc_subject`, email, display name, `person_id` | subject unique (`account_oidc_subject_unique`); email unique ignoring case (`account_email_lower_unique`); `person_id` unique (`account_person_id_unique`), nullable only until the next sign-in of an account created before lot 5 |
| `session` | `token_hash` (SHA-256 of the token), account, `expires_at` | `expires_at > created_at`; `token_hash` is 64 lowercase hex chars (`session_token_hash_format`), so a raw token cannot be stored; indexes on `account_id` and `expires_at` |
| `manager_key` | the manager's current encryption key: `manager_person_id` (primary key, references `person`), `wrapped_key` (`@bosco/crypto` format v3; migration `0007` dropped `recovery_key`) | one row per manager person; the plain data key is never stored; helpers in `packages/db/src/manager-keys.ts` |
| `master_key_state` | single row naming the master key the manager keys are wrapped under: `fingerprint` (keyed BLAKE2b of a fixed label under the master key, never the key), `rotating` flag | single-row check (`master_key_state_single_row`); the flag is set while a master key rotation runs or was interrupted |

An open period has `ended_at` null. Every foreign key is `ON DELETE
RESTRICT`: a person or team still referenced cannot be deleted. The one
exception is `session.account_id`, `ON DELETE CASCADE`: sessions die with
their account.

## Accounts and sessions

The server's sign-in writes them (see [Rust API crate](rust-api.md));
`packages/db/src/accounts.ts` and `sessions.ts` are the TypeScript mirror the
tests use. Any verified
Google account of the company domain becomes a manager account at first
login: no admin, no invitation, no role column.

- `upsertAccountFromOidc(db, {subject, email, displayName})` trusts a
  caller-verified ID token, upserts on `oidc_subject`, follows email and
  name changes and moves `updated_at` at each login. In the same
  transaction, an account with no `person_id` is linked to the person
  whose email matches ignoring case, created from the account's name and
  email if missing, unless that person has a current manager (an open
  `manager_attachment`): the account then stays unlinked (`person_id`
  null, no person, no access, since the email is taken) and the link is
  retried at the next sign-in. A person kept by a manager is never
  claimed by an account, which matters when upgrading an install that
  already holds such people. The link stays when the email later changes. Both auth
  modes go through it (the local-mode implicit manager too). An email held
  by another subject raises `AccountEmailConflictError` (from
  `account_email_lower_unique`); a person already linked to another
  account (whose email has since changed) raises its subclass
  `AccountPersonLinkedError` (from `account_person_id_unique`). Neither
  carries a cause, since the driver error quotes the email; the API logs
  the error message, which names the case. Accounts are never merged.
- `createSession(db, accountId, lifetimeSeconds)` draws 32 random bytes,
  stores only their SHA-256 hash, computes `expires_at` with the database
  `now()`, and returns the raw token once; a lifetime that is not a whole
  number of seconds in 1..2^31 - 1 throws `RangeError`.
- `findSession` returns `{account, expiresAt}` or `null` (unknown or
  expired); `deleteSession` (logout) returns whether a row went;
  `deleteExpiredSessions` returns the count.

## Access rights (lot 5, data layer)

`packages/db/src/access.ts`, exported by `@bosco/db` and called by the
person and team routes. A manager is the person their account
links to; every id below is a `core.person` id, and callers pass valid
uuids.

- `listManagedPersons(db, managerId)` and `isManagedBy(db, personId,
  managerId)`: visibility is the current attachment only (`ended_at`
  null). Not transitive: an N+2 sees nothing of the N's reports.
- `createManagedPerson(db, managerId, {displayName, email})`: person and
  attachment in one transaction; a taken email raises
  `PersonEmailConflictError`.
- `findManagedPerson(db, managerId, personId)` and
  `updateManagedPerson(db, managerId, personId, {displayName?, email?})`:
  null when the person is not currently managed by the caller (or does not
  exist); the update checks the attachment in the same statement, so a
  concurrent handover cannot slip in (it runs under the people-writes lock). Changing the
  email of a person linked to an account raises `LinkedPersonEmailError`. A taken email raises
  `PersonEmailConflictError`.
- `handOverPerson(db, {personId, fromManagerId, toManagerId})` (the API
  resolves `toManagerEmail` to that id first): only the
  current manager hands over, to another person with an account
  (`HandoverRefusedError`, reason `not_current_manager` or
  `new_manager_not_eligible`, checked in that order so a caller who is
  not the manager learns nothing about the target). The old attachment ends and the new one
  starts at the same `clock_timestamp()`, read once the open row is
  locked; history is kept. In the same transaction, at that same instant, the
  person's open `team_membership` rows in teams the old manager owns are
  ended; other teams' rows are untouched. Two handovers of one person race on that row
  lock: the second finds it ended and is refused.
- `isTeamOwner(db, teamId, managerId)`: a team with no owner belongs to no
  one. Adding a member is meant to check `isManagedBy` as well.
- Cycles: the trigger `manager_attachment_no_cycle`
  (`0004_manager_cycle.sql`, hand-written) walks the new manager's chain of
  current attachments on every insert or update that leaves a row open,
  and raises `check_violation` with that constraint name; handover and the
  CSV import rethrow it as `ManagerCycleError`. It first takes the
  transaction advisory lock `bosco.manager_attachment_cycle`, so two
  writes that together close a cycle queue and the second sees the first
  (read committed: each trigger query takes a fresh snapshot).
- 1:1 sharing: "current manager" is `isManagedBy`; `wasManagerOf(db,
  personId, managerId)` tells whether a note's author managed the person in
  an attachment that has ended. The note's author will sit on the note (no
  notes table yet); the rule itself lives in the rights layer (see [rights in
  Rust](rust-contract-rights.md)).

The overlap rules are `EXCLUDE USING gist` constraints on
`tstzrange(started_at, ended_at)` with the trusted `btree_gist` extension.
They live in the hand-written migration `0001_period_overlap.sql` (drizzle-kit
could not express them when the migrations were still generated).

## Migrations and seed

- The server runs `bosco_db::migrate` at startup over the files of
  `crates/bosco-db/migrations`, embedded at build time with sqlx
  (`NNNN_name.sql` is version NNNN); applied migrations are skipped, so it
  is safe to rerun. It holds the session advisory lock
  `hashtext('bosco.migrations')` on one dedicated connection, so concurrent
  instances queue, and gives up after 5 minutes on the lock. The older files
  keep Drizzle's `--> statement-breakpoint` markers as plain SQL comments.
  `0002_accounts_sessions.sql` only adds tables;
  `0003_access_rights.sql` only adds nullable columns, their
  foreign keys, a unique constraint and an index; `0004_manager_cycle.sql`
  adds the trigger; `0005_manager_keys.sql` adds the `manager_key` table; `0006_master_key_state.sql` adds the `master_key_state` table.
Existing rows are untouched, except by `0007_drop_recovery_key.sql`: it
deletes the manager keys still in wrapped-key
format v2 (they bound the removed recovery key and v3 code cannot open them;
no table held ciphertexts yet) and drops `manager_key.recovery_key`.
`0014_drop_nest_leftovers.sql` drops what the removed Nest backend left
behind: the `pgboss` schema of its job queue and Drizzle's migration journal
(`drizzle.__drizzle_migrations`, then the `drizzle` schema, without
`CASCADE`, so anything else in it fails the migration).
- `pnpm db:seed` inserts fictitious demo data (names on `example.com`) with
  fixed ids, so a rerun inserts nothing. The demo manager is the local
  account's person when linked (the seed reads it): it owns both demo teams
  and manages all 12 demo people, and the `Local manager` demo person is not
  inserted. Otherwise a `Local manager` person (`manager@localhost`,
  reporting to no one) plays that role. The seed does not migrate: in local
  mode start the server first (it creates the local account and its person),
  then seed; in Google mode seed before any sign-in. It refuses an
  organisation not named `Demo organisation` (it checks the name only, so a
  real organisation with that exact name passes), a person (other than the
  local account's own) or team outside the demo ids, any account other than
  `local`, and, conservatively, a `local` account linked to no person.
  Before any check it locks the core tables (`organisation`, `person`,
  `team`, `team_membership`, `manager_attachment`, `account`, in that order)
  in `SHARE ROW EXCLUSIVE` mode with a 5 s `lock_timeout`, inside a
  serializable transaction, so a running local-mode server's writes cannot
  slip past the guard: writes to those tables wait for the seed, reads go
  on. A server transaction that already holds a write lock on one of them
  and then needs another the seed holds can deadlock with it; Postgres then
  aborts one side, so the seed or that request fails and can be retried.
  Known limit: module rows (tasks, career paths)
  of a local manager who used the app without people are not checked.
  Rerunning it after use puts back demo rows deleted since; seed once,
  before use.
- New migrations: add the next numbered `.sql` file to
  `crates/bosco-db/migrations` (hand-written; drizzle-kit is gone), and keep
  `packages/db/src/schema.ts` in step for the tests.
- Module roles and schemas: `bosco_db::modules::set_up_modules` creates or
  refreshes them under the `bosco.modules` advisory lock and applies each
  module's migrations as its role; it never drops anything (see [Module
  framework](modules.md)).
- Local database: root `docker-compose.yml`, service `postgres`
  (`postgres:19`, bound to `127.0.0.1`).

## Module roles and schemas

`bosco_db::modules::set_up_modules` (`crates/bosco-db/src/modules.rs`), called
by the server at startup for the enabled modules, creates or refreshes one
Postgres role and one schema per module, then applies the module's own
migrations as that role. It needs an app user with `CREATEROLE` and `CREATE`
on the database, queues concurrent instances on the advisory lock
`bosco.modules` (bounded by a lock timeout), and never drops anything, so a
disabled module keeps its data. `packages/db/src/modules.ts` only keeps the
role-name derivation, so test fixtures can connect as a module's role. See
[Module framework](modules.md).

## CSV import

`importPeopleCsv(db, csvText)` (`packages/db/src/people-import.ts`, a
TypeScript helper for tests and the seed side, not a server route) reads a
header `display_name,email[,manager_email]` with the in-house RFC 4180
parser `packages/db/src/csv.ts`. It validates every line first
(`parsePeopleCsv`) and rejects the whole file with a `PeopleCsvError` that
names lines and columns, never values; a repeated email or a person named
as their own manager is a line error. It then upserts on lowercased email
in one transaction under the advisory lock `bosco.people_import`, and on a
manager change ends the open attachment and opens the next one at the
`clock_timestamp()` read once the lock is held. The same lock
(`lockPeopleWrites`, `people-lock.ts`) is taken by `createManagedPerson`,
`handOverPerson` and the first-sign-in person link, so they queue behind an
import. Emails are ASCII-only, so
JS and Postgres lowercasing agree, unless the database uses a Turkish
locale. One statement per step caps a file at about 20,000 rows (Postgres'
parameter limit). Left out: teams, removing a manager, `;` files, size limits. The people lock wait is bounded (5 s, then `PeopleWritesBusyError`, HTTP 503 later). A file that closes a manager cycle raises
`ManagerCycleError`. The
user-facing format is in `docs/database.en.md`.

## Tests

`packages/db/test` holds unit tests only (CSV parser, people import parsing,
seed); `pnpm test` needs no database. The migrations are tested in Rust
(`crates/bosco-db/tests/migrate.rs`, against the compose Postgres, in the CI
rust job).

## Product decisions and deferred work

bosco is for managers only: a manager keeps records for people who never log
in. A manager's account links to their own `person` (decision of
2026-11-29), so they can be attached and handed over like anyone else.
Entering people by hand arrives with the lot 5 routes. The HTTP import
(`POST /api/people/import`) does not use `importPeopleCsv`: the Rust server
only creates people under the importing manager and renames the people they
manage, never changing an attachment; see [people in
Rust](rust-contract-people.md). The GDPR deletion cascade is
decided with the GDPR lot.
