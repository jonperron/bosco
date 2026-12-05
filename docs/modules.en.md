# Modules

A module adds a management feature to bosco without touching the core. It is
first-party code, reviewed, and compiled into the Docker image.

## Threat model (decided 2026-11-30)

Modules are trusted. A module runs in the same Node process as the API, so it
can do anything the API can. The per-module Postgres role (own schema, no
grant on `core`) guards against a module's mistakes, such as a query on the
wrong table. It does not guard against a hostile module. Only enable modules
you have reviewed. Inside the API process a module can still reach the core
database, `ModuleJobs` and any provider through `ModuleRef`: only the static
import test stops it, and this is accepted.

On a Postgres cluster shared with other applications, also run
`REVOKE CONNECT ON DATABASE <bosco database> FROM PUBLIC;`, so that roles
outside bosco cannot connect to its database.

## Enabling modules

Set `BOSCO_MODULES` to a comma-separated list of module names (for example
`BOSCO_MODULES=career`). Empty or unset means no module. An unknown
name stops the API at startup. The image ships two modules: `example-notes`
(the worked example below) and `career`, whose features arrive slice by slice (spec:
`openwiki/modules/career.md`; shared career paths: `docs/career-paths.en.md`; training plan: `docs/training-plan.en.md`; plan builder: `docs/plan-builder.en.md`). Enabling `career` gives it the schema
`module_career` and its role. A disabled module is not mounted: its routes
answer 404, and its schema and rows stay in place. If it was set up once
(its role and schema exist), the API still refreshes its role and applies its
pending migrations at startup, with no routes and no workers, so its erase
hook never meets an old schema. A failing migration of such a module stops
startup.

## Deploy privileges

At startup the API creates, for each enabled module, a Postgres role and a
schema `module_<name>`. So:

- the database user of `DATABASE_URL` needs `CREATEROLE` and `CREATE` on the
  database (the compose Postgres user already has both);
- `DATABASE_URL` must carry that user's password when modules are enabled:
  the module roles' passwords are derived from it, and the API refuses to
  start without one.

The core also runs its own job queue, in the schema `bosco_jobs` (tables
`job` and `schedule`). It is a core migration, applied with the others at
startup. Modules get no queue handle, and module roles cannot read the schema
`bosco_jobs`.

## Writing a module

1. Manifest. Export a `ModuleManifest` from `@bosco/module-sdk`: `name`
   (lowercase words joined by hyphens, 40 characters at most), `version`,
   `rights` (`people:read`, `crypto`), `controllers`, optional `providers`,
   and the absolute path of the Drizzle `migrationsFolder`. Routes are
   mounted under `/api/modules/<name>/`, for signed-in managers only. A
   module depends on no `@bosco/*` package other than `@bosco/module-sdk`;
   a test enforces it.
2. Contract. Services inject `CORE_CONTRACT` (people of the current manager,
   id and display name only, plus, from `people.find`, `managedSince`, the
   start of the manager's current attachment; `managerId()`; `encrypt` and `decrypt` with the
   manager's key; `teams.list()`, the manager's own teams, id and name, right `people:read`; `teams.ofPerson(personId)`, the manager's teams the person is an open member of, empty when the person is not managed now, `people:read`; `currency()`, the install's `BOSCO_CURRENCY`, no right; `oneOnOne`, below) and `MODULE_DATABASE` (a Drizzle client as the module's own role). A call
   whose right the manifest omits throws. A module never reads core tables.
3. Tables. Declare them with a plain `pgTable('item', ...)`, and never with
   `pgSchema`: the framework creates the schema `module_<name>` and sets the
   role's `search_path` to it, so the same table and migration land in the
   right schema.
4. Encryption errors. `encrypt` and `decrypt` can reject with
   `EncryptionNotConfiguredError` (the install has no master key) or
   `NoManagerKeyError` (the manager has not created their key yet), `decrypt`
   also with `NotDecryptableError` (the ciphertext does not open with this
   manager's key, for example a note written by a previous manager), or with
   `PurposeTooLongError` when your `purpose` is longer than
   `MAX_PURPOSE_LENGTH` (200 characters, both exported by
   `@bosco/module-sdk`). The purpose names a record and is meant to be kept
   in the audit log, so it stays short: `note:<uuid>` is fine. Catch the
   first three and answer the manager with a clear message; the last is a
   bug in the module.
5. Events. The manifest `events` maps a core event name to a handler class,
   and needs the right `events:subscribe`. v0 has one event,
   `person.handed-over` (`personId`, `previousManagerId`, `newManagerId`, ids
   only). It is queued inside the handover transaction, so a handover that
   rolls back queues nothing. The handler gets the previous manager's
   contract, which no longer finds the person.
6. Jobs. The manifest `jobs` maps a job name (lowercase words joined by
   hyphens) to a handler class, and needs the right `jobs`. A module queues
   one with `core.jobs.enqueue(name, data?)`: `data` is a JSON object of at
   most 64 KiB. It is stored in plain text in `bosco_jobs.job`, so put ids or
   ciphertext in it, never private plaintext. The handler runs with the
   contract of the manager who queued the job; data the module writes never
   chooses the manager.
7. Handlers. Event and job handler classes become providers of the module:
   they inject `MODULE_DATABASE`, never `CORE_CONTRACT`. They are called with
   `(input, core)`, where `core` is a `CoreContract` bound to one manager.
   The manifest is checked at startup: an unknown event, a bad job name or a
   missing right stops the API.
8. Audit. Every `decrypt` writes one row to the core audit log (manager,
   module name, purpose) before it returns the plaintext. The purpose is
   stored as given and kept after the person is erased, so it must never
   carry personal data: name the record by its id, such as `note:<id>`,
   never by a name or content. If the write fails, `decrypt` throws a
   503 `ServiceUnavailableException` and returns nothing; let it
   propagate or tell the manager to retry. No route reads the log yet.
9. GDPR export. The optional manifest field `gdpr` names a class
   implementing `GdprHooks`, with `export(personId, core)`. It is a provider
   of the module (inject `MODULE_DATABASE`, never `CORE_CONTRACT`) and runs
   outside a request, when the person's manager exports them
   (`GET /api/people/:id/export`); `core` is a `CoreContract` bound to that
   manager. What it returns goes under `modules.<name>` in the file; only
   enabled modules are asked. Decrypt through `core.decrypt`, and leave out
   entirely, with no ciphertext, count or metadata, what it refuses with
   `NotDecryptableError` (the ciphertext does not open with this manager's
   key), `NoManagerKeyError` or `EncryptionNotConfiguredError`. Other
   errors, key failures included, propagate and fail the export.
10. GDPR erase. A module that holds data about people must declare the
    optional manifest field `gdprErase`, of type `GdprErase = (personId:
   string, db: ModuleDatabase) => Promise<void>`. It is a plain function,
    not a provider, because a disabled module has no Nest container. It runs
    when `DELETE /api/people/:id` erases a person, for every module compiled
    into the image, enabled or not (skipped if the module's role or schema
    was never set up). It gets a client connected as the module's own role,
    no contract, and decrypts nothing. Delete what concerns the person and
    what they wrote as a manager. It must be idempotent: a retry runs it
    again. It runs before the core deletes anything, with statements and lock
    waits bounded at 5 s; a thrown error or a timeout stops the erasure (503
    `erasure_incomplete`), the core stays untouched and modules that already
    ran stay erased. Keep personal data out of the error message. Anyone who
    still manages someone cannot be erased (409 `still_manages`). Do not
    delete the 1:1 notes an erased manager wrote about other people: see the
    next point.
11. GDPR note handover. A module that stores 1:1 notes must declare the
    optional manifest field `gdprNoteHandover: GdprNoteHandover`, with
    `subjects(authorManagerId, db)` (the distinct people the manager's notes
    are about) and `reencrypt(authorManagerId, db, reseal)` (re-seal every
    field of every such note through `reseal`, and store each note at once:
    new ciphertexts, the new owner as author, still archived; idempotent).
    `reseal` returns null for a field that no longer opens (tampered, or
    sealed under another purpose): the core has dropped it, so the module
    must clear that field, or delete the record that holds it.
    Both are plain functions run as the module's own role, for enabled and
    disabled modules, before any erase hook. When a manager is erased, the
    core re-encrypts their notes for the current manager of each person
    they are about, under the same module-bound purpose, and writes a
    `reencrypt` audit row per field, or a content-free `discard` row for a
    dropped one. Any other crypto failure (a broken master or manager key, or a field in a format version this
    release does not read) fails the erasure with 503 and drops nothing. The new owner becomes the
    author and reads the notes whatever `ONE_ON_ONE_SHARING` says. It refuses with 409
    `notes_subject_unmanaged` (a person has no current manager), 409
    `notes_owner_no_key` (that manager has no key yet: they create it, then the erasure is
    retried) or 501 (encryption
    not configured), before anything is deleted. A failure after some notes
    moved leaves them moved; a retry completes. See `GdprNoteHandover` in
    `packages/module-sdk/src/index.ts`.
12. Retention (optional). A module with time-bounded data can declare the
    manifest field `purge`, of type `ModulePurge = (olderThan: Date, db:
ModuleDatabase) => Promise<number>`: delete the module's rows older than
    `olderThan` and answer how many went. The daily purge runs it as the
    module's own role, only for a module the install names in
    `MODULE_RETENTION_DAYS=<module>:<days>`; naming a module without a hook
    stops the API at startup. It must be idempotent, and keep personal data
    out of the error message (a failure is recorded as `failed=<code>` in the
    audit log). `example-notes` and `career` declare none.

## Package, registration and tests

- Package: a workspace package under `modules/<name>`, named
  `@bosco/module-<name>` (copy `modules/example-notes/package.json`: ESM,
  `exports` pointing to `dist`, `files: ["dist/", "migrations/"]`, built
  with `tsc`). It depends on `@bosco/module-sdk` and the libraries it uses
  (`@nestjs/common`, `drizzle-orm`, ...), no other `@bosco/*`
  (`apps/api/test/modules/module-boundary.test.ts` checks it).
- Registration: add the package to the dependencies of
  `apps/api/package.json` and its manifest to `REGISTERED_MODULES` in
  `apps/api/src/modules/registry.ts`. The registry is static: no module
  code is loaded from outside the build, so a new module ships in a new
  image, and `BOSCO_MODULES` then enables it.
- Migrations: SQL files in `migrations/` with a Drizzle journal
  `migrations/meta/_journal.json`, one entry per file (`idx`, `version`
  `"7"`, `when`, `tag` = the file name without `.sql`, `breakpoints`
  `true`); see `modules/career/migrations`. Write plain SQL without a schema
  prefix: the `search_path` is the module schema. They run at startup as the
  module role.
- Web screens and i18n: screens live in the web app (example:
  `apps/web/src/notes/`). They call the module routes through the generated
  typed client (the routes are in the OpenAPI contract, so
  `pnpm openapi:check` covers them), show the screen only when
  `GET /api/modules` lists the module, and take every string from
  `apps/web/src/i18n/locales/fr.json` and `en.json` (`pnpm i18n:check`).
- Tests: integration tests in `apps/api/test/modules/` against the compose
  Postgres (examples: `example-notes.integration.test.ts`,
  `career-module.integration.test.ts`), run with `pnpm test:integration`. A
  mocked database does not count.
- GDPR hooks: `modules/example-notes/src/notes.gdpr.ts` implements both
  `gdpr` (export) and `gdprErase` (erasure), wired in
  `modules/example-notes/src/index.ts`.

## 1:1 notes: `oneOnOne`

Mail (Rust contract). Right `people:email`: `find_person_email(person)`
returns the email of a person the manager manages now, `None` otherwise.
Right `mail`: `send_mail(person, subject, text_body)` returns `Ok(true)`
when sent, `Ok(false)` when the person is not currently managed (nothing
sent). Plain text; the address comes from the core, never from the module;
the subject is one non-blank line of at most 200 characters, the body at
most 64 KiB. Each attempt writes one `mail` audit entry (manager, person,
module; no body) before the send, and nothing is sent if that write fails.
A manager is limited to 100 attempts per hour (sliding window, all modules
together, attempts the SMTP server refused included; not configurable):
beyond it the call returns `MailRateLimited` (HTTP 429, code
`mail_rate_limited`, `Retry-After` in seconds), writes no audit entry and
sends nothing. A job whose handler returns it fails for good and the mail
is dropped: re-queue it later if you still want it.
Call it from a module job and mark the mail sent in the job's transaction,
since jobs retry. It needs `SMTP_URL` and `SMTP_FROM`
(see [the install guide](install.en.md)).

For a note about a person, use `core.oneOnOne` instead of plain `encrypt` and
`decrypt`; plain calls refuse a purpose starting with `one-on-one:`.

- `oneOnOne.encrypt({personId, plaintext, purpose})` returns `null` unless
  the manager manages the person. The core binds the person id into the
  ciphertext.
- `oneOnOne.decrypt({personId, authorManagerId, ciphertext, purpose})`
  returns `null` unless the core allows the read: the author always; with
  `ONE_ON_ONE_SHARING` on, also the person's current manager, for previous
  managers' notes. The core picks the author's key. It is audited like
  `decrypt`: actor, person, and purpose `one-on-one:author:<authorId>:<purpose>`.
  It rejects with `NotDecryptableError` when the note does not open (moved
  to another record, field or person, or tampered).
- `oneOnOne.canRead({personId, authorManagerId})` returns whether `decrypt`
  would be allowed, the same rule, without reading or auditing anything.
  Use it to filter a list before decrypting.
- The 200-character purpose cap counts the `one-on-one:<personId>:` prefix,
  so a 1:1 purpose is at most 152 characters.

## Worked example: `example-notes`

`modules/example-notes` is a small module to copy. Enable it with
`BOSCO_MODULES=example-notes`.

- Manifest (`src/index.ts`): rights `people:read`, `crypto`,
  `events:subscribe`; one controller, one service, one event handler.
- GDPR hooks: `gdpr.export` returns the notes about the person that the
  exporting manager can open through `core.oneOnOne.decrypt` (their own and,
  with `ONE_ON_ONE_SHARING` on, previous managers' archived notes;
  undecryptable ones are omitted). `gdprErase` deletes the notes about the
  person. `gdprNoteHandover` moves the notes the person wrote as a manager
  to the current manager of whoever they are about, re-encrypted and still
  archived, instead of deleting them.
- Table (`src/note.table.ts`): a plain `pgTable` holding the person id, the
  author manager id, the ciphertext and an `archivedAt`.
- Service (`src/notes.service.ts`): encrypts and decrypts through
  `core.oneOnOne`, and maps `NoManagerKeyError` to 409 and
  `EncryptionNotConfiguredError` to 501.
- Event handler (`src/handed-over.handler.ts`): on `person.handed-over`, it
  archives the previous manager's notes on that person. It is a
  convenience: the archived state does not depend on it (see below).
- Routes: `GET` and `POST /api/modules/example-notes/people/{personId}/notes`.
  An archived note is read-only: there is no edit route.

Behaviour:

- The author always lists their own notes on a person, even after the
  handover (shown archived). The person's current manager also gets
  previous managers' notes the core lets them read; a previous author whose
  key is gone is skipped.
- A note is active only if its author is the person's current manager and
  it was created at or after `managedSince`; otherwise it is archived and
  read-only. The service derives this on each read from the manager's
  current attachment, whether or not `person.handed-over` ran.
- While the module is disabled its routes answer 404 and its data stays. A
  handover then queues no event for it, a handover window may pass before
  the event runs, and A to B to A returns the person to A: in all three
  cases the older notes still read as archived.
- The web app calls `GET /api/modules` (manager session), which answers
  `{enabled: string[]}`, and shows the 1:1 notes panel (French and English)
  on each managed person only when `example-notes` runs.

## Public routes (Rust modules)

People have no accounts, but a module may serve them a token-scoped public
form (a survey link, for example). The manifest declares the `public` right
(`ModuleRight::Public`); `Module::public_routes(db)` then returns a router
mounted under `/api/public/modules/<name>/`, with no session. A module
without the right gets nothing mounted there. The core adds:

- the app's own origin check: in Google mode a write needs `Origin` equal to
  `PUBLIC_URL`; in local mode the loopback rule applies;
- a limit of 60 POSTs per minute per client IP (IPv6 by /64). The key is the
  TCP peer or, when the peer is inside `TRUSTED_PROXIES` (comma-separated
  IPs or CIDRs, see [Install](install.en.md#google-sign-in-google-mode)), the
  right-most `X-Forwarded-For` hop (a malformed hop falls back to the peer;
  from any other peer the header is ignored). Unset trusts no peer, loopback
  included, so all clients behind a proxy share one window; an invalid value
  stops startup;
- a 100 KiB body cap and `Cache-Control: no-store`;
- `Cookie` and `Authorization` stripped from requests, `Set-Cookie` from
  responses;
- no `CoreContract`: a public handler reaches its own module tables only;
- below `/api/public/modules/<name>/` the path is the module's own, kept as
  sent (the prefix ignores case).

Token helper in `bosco-contract`: `PublicToken::generate()` (32 bytes from the
OS RNG, base64url, 43 characters) and `PublicTokenHash::of_link` (SHA-256).
Store the hash and look the token up by hash. A token never appears in a
path or query string (proxy logs): the form POSTs it in the JSON request
body, both to read the form and to answer. An unknown, malformed, expired or
used token, and a body with no token, answer the same 404
(`HttpError::NotFound`). Reads being POSTs, they need the app origin (Google
mode) and count against the per-IP limit. Spend a
single-use token with one conditional `UPDATE` in the same transaction as the
answer; an anonymous form keeps no link from the answer to the token row.

A public link is `PUBLIC_URL/s#<token>`: the token sits in the fragment,
which is never sent to a server. On the web, `/s` renders a public page outside the app shell (no
session call, French and English). A module's form plugs into `PublicShell`,
reading its token with `publicTokenFromHash(location.hash)`.

## Retries and shutdown

A failed handler is retried 3 times (4 attempts in all), with exponential
backoff (5 s base, doubling, 300 s cap). Each failure is stored and logged
as an error name and message: your handler's own error text is not kept,
only the generic "The module's handler failed." (a database error keeps its
SQLSTATE code only), so diagnose through your module's own logs, if any; the
final failure is logged as an error. A job whose manager is no longer a
manager (erased) fails at once, with no retry.

One runner per instance polls the queue every 2 s and runs one job at a
time; several instances share the queue without running a job twice at the
same moment (`FOR UPDATE SKIP LOCKED`). A job is held under a 15 minute
lease: if the instance crashes or the handler overruns, the lease expires and
the job goes back to the queue. Delivery is therefore at least once, so a
handler must tolerate a second run. An event is queued in the transaction
that caused it, so it exists only if that transaction commits.

On shutdown the runner claims nothing more and waits up to 10 s for the
running job, before the core database pool closes.

The core's own daily task, the retention purge, runs at 03:00 UTC. One
schedule row drives it, whatever the number of instances; a run missed while
every instance was down runs at the next start. Finished and failed jobs are
pruned after `JOB_RETENTION_DAYS`.

A disabled module has no worker and gets no new event. Its queued jobs stay
(pending jobs are never pruned) and run when the module is enabled again.

## Known limits

- Rows of `bosco_jobs.job` carry the manager id and module data. The GDPR
  erasure of a person or a manager deletes the job rows queued for them or
  whose data names their id. The export does not include job rows: it covers
  only what `gdpr.export` returns.
- A `gdpr.export` hook has no timeout yet.
- A note write that races an erasure can leave an orphan note: module writes
  do not take the people lock. More generally, a write by the erasing manager
  during an erasure can survive it (accepted limit).
- Free text that names a person (in another person's notes, for example) is
  not erased (accepted limit).
