# Database

English · [Français](database.fr.md)

bosco stores everything in PostgreSQL, its only external dependency. The
`bosco-db` crate (`crates/bosco-db`) owns the replayable SQL migrations
(`crates/bosco-db/migrations`) and the queries; the Rust server applies them
at startup. The `@bosco/db` package (`packages/db`) is a test and development
fixture library only: it seeds demo data with the Drizzle query builder.

## Running Postgres locally

```bash
docker compose up -d postgres   # postgres:19, bound to 127.0.0.1 only
cp .env.example .env            # sets DATABASE_URL
cargo run -p bosco-api          # migrates the database at startup; safe to rerun
pnpm db:seed                    # fictitious demo data (example.com)
```

There is no separate migration command: starting the server migrates the
database, and `pnpm db:seed` needs those tables, so run it after the server
has migrated.

The host port is `${POSTGRES_PORT:-5432}`; if 5432 is taken, change
`POSTGRES_PORT` and `DATABASE_URL` together in `.env`.

The seed is idempotent and refuses to run when the database already holds
an organisation, people or teams that are not demo data (the local
account's own person excepted), or any account other than the local-mode
account (subject `local`).

The demo manager is the local account's person when it is linked: the seed
reads it, so it owns both demo teams and manages the 12 demo people
directly, and the `Local manager` demo person is not inserted. In local
mode, start the server (it migrates and creates that person), then run
`pnpm db:seed`: the local manager sees the demo. Otherwise the seed inserts
a `Local manager` person, email `manager@localhost`, who reports to no one,
with the same role. In Google mode nothing changes: seed before anyone signs
in. Known limit: module rows (tasks, career paths) of a local manager who
used the app without people are not checked. Seed once, before use:
rerunning puts back demo rows deleted since.

## Tests

- `pnpm test` needs no database;
- `cargo test -p bosco-db` runs the migration and schema tests against a real
  Postgres. It needs `DATABASE_URL` and a role allowed to `CREATE DATABASE`:
  it creates a throwaway database and drops it at the end;
- `pnpm test:integration` runs the black-box suite (`apps/api`) against the
  Rust binary on a throwaway database.

## New migrations

Add a hand-written SQL file to `crates/bosco-db/migrations` (next number,
for example `0015_name.sql`), applied in order by sqlx. The constraints that
forbid overlapping periods are `EXCLUDE` constraints, in
`0001_period_overlap.sql`. Update the Drizzle schema in
`packages/db/src/schema.ts` by hand to match, since the seed and the test
fixtures use it.

The API applies pending migrations at startup, before it listens. It takes
a Postgres advisory lock, so several API instances starting at once migrate
safely: they wait their turn. There is no wait limit yet.

## The `core` data model

- `organisation`: exactly one row — one organisation per install;
- `person`: a display name and an email, unique case-insensitively. A person
  is a record; only a manager's own person is linked to a login account
  (`account.person_id`, see below);
- `team`, with an optional owner, `manager_person_id` (the demo seed sets the local manager);
- `team_membership` and `manager_attachment`: history with a start and an
  optional end (`[started_at, ended_at)`, open while the end is empty).
  Periods never overlap: a person is in a given team at most once, and has
  at most one manager, at any instant; nobody is their own manager, and a trigger refuses any manager cycle at any
  depth (A manages B, B manages C, C manages A);
  a handover ends the person's open memberships in the teams the previous
  manager owns, at the instant the attachment changes and in the same
  transaction; memberships in other teams are untouched, and ended rows
  stay as history;
- `account`: a manager's login account (see below);
- `session`: an open session of an account;
- `manager_key`: one current encryption key per manager person
  (`manager_person_id` is the primary key, referencing `person`): the wrapped
  data key, in the `@bosco/crypto` v3 format. The plain
  data key is never stored (see
  `crypto-envelope.en.md`);
- `master_key_state`: a single row (migration `0006`) naming the master key
  the stored manager keys are wrapped under: `fingerprint` (a keyed BLAKE2b
  of a fixed label under the master key, never the key itself) and a
  `rotating` flag, set while a master key rotation runs or was interrupted.
  `POST /api/manager-key` answers 503 `master_key_busy` while the flag is
  set, and 503 `master_key_mismatch` when the API's master key does not
  match the fingerprint (see `crypto-envelope.en.md`);
- `audit_log`: append-only record of access to private data (migration
  `0008`), one row per action: `decrypt` (a module reads private data,
  0008), `export` (a person's export file is returned, 0009), `erase` (a
  person is erased, 0010), `reencrypt` (one field of an erased manager's
  1:1 note is re-sealed for the new owner, 0011) and `discard` (a field
  that no longer opens is dropped during that handover, 0011). Each row
  holds the actor (manager person id;
  null for a system action such as the retention purge), the action, the
  module name, the purpose and the time. It has no foreign key to `person`,
  so rows survive an erasure. `appendAuditEntry` in `@bosco/db` writes it;
  no HTTP route reads it yet;
- foreign keys restrict deletes: a person or team still referenced cannot be
  deleted. Sessions are the exception: they are deleted with their account.

bosco is for managers only, for their own use: a manager creates records for
people who never log in, and no collaborator accounts are planned (a module may serve them a
token-scoped public form, which is not an account). People
are entered by hand or imported from CSV; the screens and routes for both
come in later lots, with authentication.

## Accounts and sessions

In local mode (the default) the API creates one implicit manager account at
startup. In Google mode, any verified Google account of the company domain
signs in as a manager, and its account is created at its first login: no
administrator, no invitation, no role. An account holds the OIDC subject (the stable
identity, unique), an email (unique ignoring case) and a display name. At
sign-in (Google and local mode), the account is linked to the person with
the same email, ignoring case, which is created if missing
(`account.person_id`). A person who already has a current manager (an open
manager attachment) is never claimed by an account: the account then stays
unlinked, with no person and no access, and the link is tried again at the
next sign-in. Upgrade note: a person kept by a manager is never linked
at sign-in, even if their email matches.

Sessions live in the database, so logging out revokes them. A session
stores only the SHA-256 hash of a random 256-bit token; the database
refuses anything that is not a SHA-256 hex digest, so a raw token cannot be
stored by mistake. Its expiry is computed on the database clock.

`@bosco/db` exports the functions; the sign-in routes of the API use them
(see the [authentication guide](authentication.en.md)):

- `upsertAccountFromOidc(db, { subject, email, displayName })`: the caller
  must have verified the ID token. Matches on the subject, follows email and
  name changes. An email held by another subject raises
  `AccountEmailConflictError` (with no cause: the driver error quotes the
  email): accounts are never merged;
- `createSession(db, accountId, lifetimeSeconds)` returns the raw token,
  readable only this once, and its expiry. A lifetime that is not a whole
  number of seconds from 1 to 2^31 - 1 raises a `RangeError`;
- `findSession(db, token)` returns the account and expiry, or `null` if the
  token is unknown or expired;
- `deleteSession(db, token)` logs out, and says whether a session matched;
- `deleteAccountSessions(db, accountId)` signs out everywhere: it deletes
  every session of the account and returns how many;
- `deleteExpiredSessions(db)` deletes expired sessions and returns how many.

## Importing people from CSV

`importPeopleCsv(db, csvText)` in `@bosco/db` imports people from a CSV
file. The HTTP route below uses another, narrower format.

```csv
display_name,email,manager_email
Ada Alpha,ada@example.com,
Bo Beta,bo@example.com,ada@example.com
```

- RFC 4180 CSV: comma-separated, fields optionally in double quotes, a
  doubled quote for a quote, CRLF, LF or CR line ends. Blank lines are skipped.
- The header row is required. `display_name` and `email` are required
  columns, `manager_email` is optional; columns are matched in any order and
  case. Any other column, or a repeated one, rejects the file. Every line has
  as many fields as the header; spaces around a value are ignored.
- Emails are printable ASCII with one `@` and a dot in the domain; nothing
  checks that they are deliverable.
  Display names cannot hold control characters (tabs, NUL...). An email
  repeated in the file, or a person named as their own manager, is an error.
- All or nothing: one invalid line rejects the whole file and nothing is
  written. The error lists each problem by line and column, never a value
  from the file; the message shows the first 20.
- People are matched on email, ignoring case: a known email updates the
  display name, a new one creates a person. The import returns how many
  people it created, renamed, and gave a new manager.
- A non-empty `manager_email` must name someone in the file or already in
  the database. When it names a new manager, the open attachment ends and a
  new one starts at the same instant; the history is kept. An empty
  `manager_email` leaves the current manager as it is.
- A file that closes a manager cycle, alone or with managers already in
  the database, is refused (`ManagerCycleError`); nothing is written.
- Imports run one at a time (a Postgres advisory lock). The other writers
  that create or link a person (adding a managed person, handing a person
  over, linking a person at first sign-in) take the same lock, so they
  queue behind an import. The wait is bounded: after 5 seconds a writer
  gives up with `PeopleWritesBusyError` (the API answers HTTP 503 with
  `Retry-After: 5`) instead of hanging behind a long import.

Not supported yet: teams, `;`-separated files, emails
outside ASCII, a size limit (the library has none; the HTTP route has one),
and removing a manager. A file holds at most about 20,000 rows
(Postgres' limit on query parameters). Email matching assumes a database
locale whose `lower()` maps `I` to `i`: a Turkish locale would not.

## Importing people over HTTP

`POST /api/people/import` imports people for the signed-in manager. The
body is the CSV file, sent as `text/csv` (any other type answers 415
`unsupported_media_type`). It is a different format from the library's:

```csv
display_name,email
Ada Alpha,ada@example.com
Bo Beta,bo@example.com
```

- The header is exactly `display_name` and `email`, in any order. There is
  no manager column: a file never moves anyone to another manager, that
  goes through the handover route.
- Names and emails follow the same rules as the manual people routes.
- The import is scoped to the importer. A new email creates a person the
  importer manages; the email of a person the importer manages renames
  them. Any other existing email refuses the whole file with `not_managed`
  on the first such line, without saying who manages that person. The
  answer is 200 with the number of people `created` and `updated`.
- All or nothing: one invalid line rejects the file and nothing is
  written.
- Limits: 1 MiB (413 `payload_too_large`) and 5,000 rows. After 5 seconds
  waiting for the people lock, or 5 seconds running a statement, the API
  answers 503 with `Retry-After: 5` and the code `people_writes_busy` or
  `people_import_timeout`.
- A refused file answers 422 with `code: "people_csv_invalid"` and
  `problems`, a list of `{ line, code }` (never a value from the file; at
  most 100). The codes are `csv_syntax`, `empty_file`, `invalid_header`,
  `too_many_rows`, `field_count`, `display_name_invalid`, `email_invalid`,
  `email_duplicate` and `not_managed`.
