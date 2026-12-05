---
type: architecture
title: Module framework
description: How a module declares itself (manifest), gets its own Postgres role and schema, is enabled by BOSCO_MODULES, mounts its routes under /api/modules/<name>, and reaches core data only through the core contract API.
tags: [architecture, modules, postgres, rights, nestjs]
sources:
  - resource: repo://packages/module-sdk/src/index.ts
  - resource: repo://apps/api/src/gdpr/person-erase.service.ts
  - resource: repo://packages/db/src/modules.ts
  - resource: repo://apps/api/src/modules/modules.module.ts
  - resource: repo://apps/api/src/modules/core-contract.ts
  - resource: repo://apps/api/src/modules/registry.ts
  - resource: repo://apps/api/src/modules/module-jobs.ts
  - resource: repo://apps/api/src/people/people.service.ts
  - resource: repo://apps/api/src/crypto/manager-keys.service.ts
  - resource: repo://modules/fixture/src/index.ts
  - resource: repo://docs/modules.en.md
  - resource: repo://packages/module-sdk/test/module-boundaries.test.ts
  - id: openwiki-source-3a661c1b416d46c7fba40545
    resource: repo://apps/api/test/modules/modules.integration.test.ts
  - id: openwiki-source-5cae2828e1450cea4316aeb1
    resource: repo://crates/bosco-api/src/modules.rs
  - id: openwiki-source-d29350fed702c7e19fe63010
    resource: repo://crates/bosco-contract/src/jobs.rs
  - id: openwiki-source-fc25ff3832f916fdb1fd8e6e
    resource: repo://crates/bosco-contract/src/module/contract.rs
  - id: openwiki-source-397d02c4d5d9766626c0898a
    resource: repo://crates/bosco-contract/src/module/mod.rs
  - id: openwiki-source-0b2fbb001bfce963be344f52
    resource: repo://docs/install.en.md
  - id: openwiki-source-14582e74b0accd3b7ff1070c
    resource: repo://packages/db/test/modules.integration.test.ts
generated: { by: "claude-code", at: "2026-12-05T12:51:12.137Z" }
verified:
  - by: openwiki/0.4.3
    at: 2026-12-05T12:51:12.137Z
---

# Module framework

Lot 7 of the socle v0. A module is a workspace under `modules/<name>/` that
the API compiles in and mounts when `BOSCO_MODULES` names it. The principle:
a module never reads another module's tables, nor the core's; it reaches core
data only through the core contract API.

## Manifest (`@bosco/module-sdk`)

A module exports a `ModuleManifest`: `name` (lowercase words joined by
single hyphens, at most 40 characters), `version`, `rights` (`people:read`,
`crypto`), `controllers`, optional `providers`, optional `events` and `jobs`
(below), optional `gdpr` (a `Type<GdprHooks>`, below), and the absolute path of its Drizzle `migrationsFolder`. Its services inject two tokens of the SDK:

- `CORE_CONTRACT`: request-scoped `CoreContract` for the signed-in manager:
  `people.list()`, `managerId()`, `people.find(id)` (id and display name plus `managedSince`, the start of the
  calling manager's current attachment, through the same `@bosco/db` access
  functions as the core's routes), `encrypt` and
  `decrypt` (through `ManagerKeysService`, always for the session's manager,
  purpose prefixed `module:<name>:` by the core; the service's 501 and 409
  reach the module as `EncryptionNotConfiguredError` and
  `NoManagerKeyError`; see [Encryption](encryption.md)). A call whose right
  the manifest omits throws.
- `MODULE_DATABASE`: a Drizzle client connected as the module's own role.

- `oneOnOne` (right `crypto`): `encrypt({personId, plaintext, purpose})` is
  null unless the manager manages the person, and the core binds the person
  id into the ciphertext; `decrypt({personId, authorManagerId, ciphertext,
  purpose})` is null unless `canReadArchivedOneOnOne` allows (author always;
  with `ONE_ON_ONE_SHARING` on, also the current manager for previous
  managers' notes), the core picks the author's key and audits it (actor,
  person, purpose `one-on-one:author:<authorId>:<purpose>`). Plain
  `encrypt`/`decrypt` refuse purposes starting with `one-on-one:`. The
  200-character purpose cap counts the `one-on-one:<personId>:` prefix, so
  a 1:1 purpose is at most 152 characters.

## Events and jobs (`bosco_jobs`)

- `events` maps a core event name to a handler (right `events:subscribe`);
  `jobs` maps a job name (lowercase words joined by hyphens) to a handler
  (right `jobs`). Both are checked at startup. Handlers get the module's
  database and a `CoreContract` bound to one manager, never a queue handle.
- Core event v0: `person.handed-over` `{personId, previousManagerId,
  newManagerId}`, ids only, queued inside the handover transaction, so a
  rolled back handover queues nothing (`bosco-contract` `module_jobs`, see
  [people in Rust](rust-contract-people.md)). Handlers get the previous
  manager's contract, which no longer finds the person.
- `enqueue(name, data?)`: JSON object up to 64 KiB (`data` is optional in the
  Nest API; the Rust `CoreContract::enqueue` requires it, a `Map<String,
  Value>`), stored unchanged in plain text in `bosco_jobs.job`. Modules must
  pass ids or ciphertext only: the core does not check it. The handler gets the contract
  of the manager who queued it; module-written data never chooses the
  manager. A job whose manager is no longer a manager fails at once.
- The queue is a core migration (schema `bosco_jobs`, tables `job` and
  `schedule`); module roles cannot read it. One runner per instance
  (`bosco_contract::jobs`, started by `serve`) polls every 2 s, runs one job
  at a time, takes it with `FOR UPDATE SKIP LOCKED` under a 15 minute lease
  (delivery at least once), and on shutdown waits up to 10 s for the running
  job before the core pool closes.
- Retries: 3 (4 attempts), exponential backoff (5 s base, 300 s cap). A
  handler's own error text is not stored or logged, only a generic message
  (a database error keeps its SQLSTATE); the final failure is logged as an
  error.
- Legacy Nest stack (kept for rollback, not the runtime since R7): it ran
  the same contract on pg-boss (schema `pgboss`, created at startup; Nest's
  `NOTIFY` carried the queue name). An install upgraded to the Rust image
  keeps that schema, unused, and pg-boss jobs still pending at the switch
  are not copied to `bosco_jobs` (`docs/install.en.md`).
- A disabled module has no worker and no new events; its queued jobs stay
  (pending jobs are never pruned) and run when it is enabled again.
- GDPR: `bosco_jobs.job` rows carry the manager id and module data; the
  erasure of a person or a manager deletes the rows queued for them or whose
  data holds their id as a string value (or whose `last_error` names it), so
  personal fields a module wrongly put in plain text are not erased; the
  export does not include job rows. `enqueue` takes no erasure lock: a job
  enqueued concurrently and committed after the erasure's delete can survive
  it.
- A module note write racing an erasure can leave an orphan note: module
  writes do not take the people lock. A write by the erasing manager during
  an erasure can survive it, and free text naming a person is not erased
  (accepted limits for Nest, 1 Dec 2026; the Rust module creates take the
  people lock, see step 4b part 2 below).

## GDPR hook

Optional manifest field `gdpr: Type<GdprHooks>`. `GdprHooks.export(personId,
core)` is a module provider (injects `MODULE_DATABASE`, never
`CORE_CONTRACT`), runs outside a request, and gets a `CoreContract` bound to
the exporting manager. The person export calls it for every enabled module
with a hook and puts the result under `modules.<name>`; see
[GDPR](gdpr.md). The hook must leave out entirely (no ciphertext, count or
metadata) what `core.decrypt` refuses with `NotDecryptableError`,
`NoManagerKeyError` or `EncryptionNotConfiguredError`; other errors fail the
export. No export timeout yet.

Optional manifest field `gdprErase?: GdprErase`, with `type GdprErase =
(personId: string, db: ModuleDatabase) => Promise<void>`. A plain function,
not a provider, because a disabled module has no Nest container. It gets a
client connected as the module's own role, no contract, and decrypts
nothing. A module holding data about people must declare it. It must be
idempotent, and a thrown error stops the erasure before the core deletes
anything (keep personal data out of its message). The core runs it for
every module compiled into the image, enabled or not, with statements and
lock waits bounded at 5 s; see [GDPR](gdpr.md#erasure-of-one-person).

Optional manifest field `gdprNoteHandover?: GdprNoteHandover`, with
`subjects(authorManagerId, db)` and `reencrypt(authorManagerId, db, reseal)`:
plain functions run as the module's own role, for enabled and disabled
modules, before any erase hook. A module storing 1:1 notes must declare it.
`reencrypt` re-seals every field of each note the manager wrote and stores it
at once (new ciphertexts, new owner as author, still archived), idempotently.
`reseal` returns null for a dropped field (it no longer opens): the module clears
it or deletes its record. The core drives it and refuses the erasure when a subject has no current
manager or the new owner no key (409 `notes_owner_no_key`: they create it, then retry); see [GDPR](gdpr.md#erasure-of-one-person).

Optional manifest field `purge?: ModulePurge`, with `type ModulePurge =
(olderThan: Date, db: ModuleDatabase) => Promise<number>`: deletes the
module's rows older than `olderThan` and answers the count. Like `gdprErase`
it is a plain function run as the module's own role. The daily purge runs it
only for a module named in `MODULE_RETENTION_DAYS`; the API refuses to start
if a named module has no hook. `example-notes` and `career` declare none (1:1
notes and career paths are not time-bounded). See
[GDPR](gdpr.md#retention-daily-purge).

## Isolation in Postgres (`@bosco/db`, `setUpModules`)

At startup, after the core migrations, `startEnabledModules` (API, formerly `migrateEnabledModules`) calls
`setUpModules` under the advisory lock `bosco.modules`. A registered module
that is disabled but was set up once (role and schema exist) also gets its
role refreshed and its pending migrations applied, with no routes and no
workers, so its `gdprErase` hook never meets an old schema; a failing
migration of such a module stops startup. For each enabled module it:

1. creates the role `bosco_m_<db tag>_<name>` if missing: `LOGIN NOINHERIT`,
   no superuser, createdb, createrole, replication or bypassrls. The tag is
   a hash of the database name, as roles are cluster-wide;
2. sets its password to an HMAC of the app user's password, sent as a SCRAM
   verifier so the plain password never appears in a server log;
3. sets its `search_path` to `module_<name>` (hyphens become underscores),
   creates that schema (owned by the app user) and grants the role `USAGE`
   and `CREATE` on it, nothing else;
4. applies the module's pending migrations as the module role, journaled in
   `module_<name>.__bosco_migrations` (Drizzle's own migrator needs `CREATE`
   on the database, which the role does not have).

The module role holds no grant on `core` or `drizzle`: Postgres answers
`42501` to any read of them (tested in
`packages/db/test/modules.integration.test.ts` and
`apps/api/test/modules/modules.integration.test.ts`). The app user needs
`CREATEROLE` and `CREATE` on the database; the compose Postgres user is a
superuser.

## Activation and routes (API)

`BOSCO_MODULES` is a comma list parsed by `validateEnv`; `createApp`
resolves it against `REGISTERED_MODULES` (`src/modules/registry.ts`, static
so no module code is loaded from outside the build; holds `career` and
`example-notes`). The source registry is the Rust one
(`crates/bosco-api/src/modules.rs`); Nest's must be a subset of it
(Rust-only modules allowed), and a new Rust module also mounts its document
in `openapi::document`. It refuses
to start on an unknown name. Each enabled module
becomes its own Nest module, mounted by `RouterModule` under
`/api/modules/<name>/`, with `ManagerRoute()` (session + manager guards)
applied to every controller. A disabled module is not mounted: its routes
answer 404 and its schema and rows stay. `GET /api/modules` (manager
session) answers `{enabled: string[]}`, so the web app shows a module's UI
only when it runs. The OpenAPI contract is generated by Rust
with every registered module enabled, so it does not depend on the env.

## Threat model (user decision, 2026-11-30)

Modules are trusted, reviewed first-party code compiled into the image, and
run in the same Node process as the API. The per-module role guards against
a module's mistakes, not against a hostile module. Inside the process a
module can still reach the core `DATABASE`, `ModuleJobs` and any provider
through `ModuleRef`: only the static import test stops it, and this is
accepted. On a shared Postgres
cluster, run `REVOKE CONNECT ON DATABASE <db> FROM PUBLIC`. `DATABASE_URL`
must carry the app user's password when modules are enabled (`moduleRole`
throws otherwise). Writing a module: see `docs/modules.en.md` (tables are
plain `pgTable`, never `pgSchema`; catch `EncryptionNotConfiguredError` and
`NoManagerKeyError`).

## Boundaries in code

`packages/module-sdk/test/module-boundaries.test.ts` scans every
`modules/*` workspace and fails on a dependency or import of any `@bosco/*`
package other than `@bosco/module-sdk`, or a relative import leaving the
module's folder.

## Test fixture module

`modules/fixture` (`@bosco/module-fixture`, private) is not a product module:
it proves the framework in the API tests. Its manifest asks `people:read`,
`events:subscribe` and `jobs`: its controller reads people through the
contract and rows of its own table, created by its own migration, it
handles the `person.handed-over` event and runs a `record` job. It also
asks the `crypto` right, keeps an encrypted note table and has a GDPR hook. It is a dev dependency of
`apps/api` and is never registered in `REGISTERED_MODULES`; the tests pass it
in through `createApp`'s `registeredModules` option.

Rust (lot R5, step 5): the crate `bosco-module-fixture` (`modules/fixture/Cargo.toml`,
`src/*.rs`) ports it: same manifest, routes (`people`, `people/{id}`, `jobs/{personId}`,
`notes/{personId}`, `items`, plus a fallback that proves a module's own fallback sits behind the
core's checks), export and erase hooks; its event and job handlers (`handle_event`, `run_job`) are ported too. `bosco-api` takes it as a dev-dependency only, so it is not in
`REGISTERED_MODULES`; deny.toml lets only `bosco-api` depend on it. Its `MIGRATIONS` constant also
serves the erase-probe module of `crates/bosco-api/tests/person_erase/`. The test binary
`crates/bosco-api/tests/module_contract/` ports the framework scenarios of Nest's `modules`,
`module-jobs`, `person-export` and `retention` integration tests: the contract rights matrix
(actor x route, rows named), 401 without a session, a non-uuid id as no one, its own table kept
across a disable, an unknown `BOSCO_MODULES` name refused, the OpenAPI nesting, a job queued for
the queuing manager whatever its data claims, `bosco_jobs` tables out of the module role's reach, the
export omitting what the manager cannot open and failing on an unknown format, and the retention
purge running a module's purge hook (see [GDPR core in Rust](rust-contract-gdpr.md)).

## Example module `example-notes`

`modules/example-notes`, enabled with `BOSCO_MODULES=example-notes`, is the
worked example of `docs/modules.en.md`: encrypted 1:1 notes through
`core.oneOnOne`, a table of ciphertext with `archivedAt`, routes `GET` and
`POST /api/modules/example-notes/people/{personId}/notes`, and a
`person.handed-over` handler that archives the previous manager's notes.
Archived notes are read-only. The author always lists their own notes, even
after the handover (shown archived); a previous author whose key is gone is
skipped for the reader. While the module is disabled its routes answer 404,
its data stays, and a handover queues no event for it. A note is active only
if its author is the person's current manager and `created_at >= managedSince`
(from `people.find`); otherwise it reads as archived, whether or not the
handler ran (disabled module, handover window, A to B to A return). The web app shows a
fr/en 1:1 notes panel on each managed person when the module runs.
It has a `gdpr` export hook (notes about the person that the exporting
manager can open through `core.oneOnOne.decrypt`; undecryptable ones
omitted) and a `gdprErase` hook (notes about the person) and a
`gdprNoteHandover` hook (notes the person wrote as a manager move to the
current manager of whoever they are about, still archived).

## Rust module contract (lot R5, step 1)

The Rust side of this framework lives in `bosco-contract` (`crates/bosco-contract/src/module/`) and replaces `@bosco/module-sdk` as modules are ported. `example-notes` is ported (step 2), and so is career (step 4, flipped in step 4c).

- `Module` trait: `manifest()` (`ModuleManifest`: name, version, rights, migrations (`ModuleMigrations`: the Drizzle journal and SQL files embedded at build time with `include_str!`), declared events and jobs, `purge` flag; `schema()` gives `module_<name>`, `check()` runs Nest's manifest checks), `routes(db)` (an axum `Router` mounted under `/api/modules/<name>`), `export`, `erase` (on a transaction as the module role, which the core opens), `note_handover_subjects` and `note_handover_reencrypt` (Nest's `gdprNoteHandover`: the module lists and stores, the core's `ResealOneOnOne` opens and seals, see [GDPR core in Rust](rust-contract-gdpr.md)) and `purge` hooks. Every hook defaults to "none declared". Event and job handlers (`handle_event`, `run_job`) run on the core's `bosco_jobs` runner since R6.
- `CoreContract`: what a module handler gets, as an axum extractor the core inserts after its session and manager checks. Mirrors Nest's `CoreContract`: people and teams (`people:read`), `encrypt`/`decrypt` bound to `module:<name>:<purpose>`, the 1:1 calls under `one_on_one_purpose` (built from the stored row through `OneOnOneNote`, which is also how `ArchivedOneOnOne` is now built), audit entries before any plaintext, and `enqueue` of a declared job (a `bosco_jobs.job` row, on the core pool). The raw `ManagerKeys::encrypt_for`/`decrypt_for` now take a `CoreGrant`, so a module crate cannot call them. `crates/bosco-core/tests/module_contract_keys.rs` opens ciphertexts made by Nest's `buildCoreContract` and the other way round.
- Person email and outbound mail (Rust only, spec C1/C2): the right `people:email` gives `CoreContract::find_person_email(person)`, the email of a person the manager manages now (`None` otherwise; `people:read` alone never shows an email). The right `mail` gives `CoreContract::send_mail(person, subject, text_body)`: plain text, only to a person the manager manages now, at the address core holds (a module never passes one); `Ok(false)` sends nothing for anyone else. Each attempt appends one `mail` audit entry (manager, person, module; no body) before the send. A manager may make 100 attempts per hour (`MAIL_LIMIT_PER_HOUR` in `crates/bosco-db/src/audit_log.rs`, sliding window over the `mail` audit entries, all modules and API instances together, not configurable): beyond it `ContractError::MailRateLimited { retry_after_seconds }`, with no audit entry and no send (HTTP 429, code `mail_rate_limited`, `Retry-After`); a job whose handler returns it fails for good, the mail is dropped. The count and the audit insert run under a per-manager lock. The subject is one non-blank line of at most 200 characters, the body at most 64 KiB (`ContractError::MailInvalid`); a permanent server refusal (5xx) is `MailRejected` (do not retry), any other failure `MailFailed`, both logged with the SMTP code only. The transport is `bosco_contract::Mailer` (lettre, rustls) built from `SMTP_URL` and `SMTP_FROM` (`smtps://`, or `smtp://...?tls=required`; plain `smtp://` only to a loopback host) and handed over with `ModuleServices::with_mailer`; `bosco-api` refuses to start when an enabled module declares `mail` without them (`assert_module_mail`). Call it from a module job and mark the mail sent in the job's transaction. Proved by `crates/bosco-core/tests/module_contract_mail.rs` (rights rows right present/absent x current/previous/other manager, an in-process SMTP sink).
- `ModuleDatabase`: a lazy pool connected as the module's own role (`bosco_core::module_database`); `crates/bosco-api/tests/module_contract/contract.rs` proves that role gets 42501 on reading or writing a core table, also after `reset role`. `connect_lazy_bounded` (core-only) adds a per-statement `statement_timeout` on every connection, for the retention purge.
- `bosco-api` (`src/modules.rs`): `REGISTERED_MODULES`, `resolve_enabled_modules` and `assert_module_retention` with Nest's semantics and messages, `bosco_core::set_up_modules` at startup, `GET /api/modules`. `REGISTERED_MODULES` is the source registry; a unit test checks that `apps/api/src/modules/registry.ts` is a subset of it (Rust-only modules allowed).
- `deny.toml`: each module crate `bosco-module-<name>` joins the bans with `wrappers = ["bosco-api"]`, so no module crate depends on another.
- HTTP edge (`bosco_contract::http`): the body parser (`JsonFields`, Express and `forbidNonWhitelisted` semantics), `path_uuid` (`ParseUUIDPipe`) and `HttpError` (Nest's error bodies), shared by the core routes and the module routes. `ContractError` and `ModuleError` implement `IntoResponse`: a plain 500 that names nothing, except Nest's fixed 503s (audit log unavailable, master key busy or mismatched), so a handler can return them with `?` without leaking their text.

## `example-notes` in Rust (lot R5, step 2)

The crate `bosco-module-example-notes` sits next to the TypeScript, in `modules/example-notes/Cargo.toml` and `src/*.rs`, and depends on `bosco-contract` only among the bosco crates.

- Routes: `GET` and `POST /api/modules/example-notes/people/{personId}/notes`, same statuses, bodies, messages and OpenAPI as Nest (`NotesApi`, nested by `bosco-api`'s document; the diff is the version line only). Archived is derived from the core's attachment, as in Nest.
- Storage: its own `note` table through the module role (unqualified, the role's search path); the migrations stay the Drizzle ones, applied by Nest or by `bosco_core::set_up_modules`.
- Encryption: `one_on_one_encrypt`/`one_on_one_decrypt` with the purpose `note:<id>` (Nest's `purposeOf`). `crates/bosco-api/tests/example_notes/notes.rs` opens in TypeScript a note Rust sealed, and lists in Rust a note sealed as the TypeScript module does.
- GDPR: the export hook (the notes the exporting manager can open; the Rust export route now adds each enabled Rust module's section, and in mixed running none for the modules Nest still serves, career until its port) and the erase hook (notes about the person or written by them). No purge hook, as in Nest.
- `person.handed-over`: declared in the manifest; the handover route writes it into `bosco_jobs` and the Rust `JobRunner` runs `handle_event` (`ArchiveOnHandover`) once `serve` starts the runner (R6 step 3).
- Note handover (step 3): an erased manager's notes move to each person's current manager, sealed again by the core, archived; a note that no longer opens goes with its row.

## Career in Rust, first part (lot R5, step 4a)

The crate `bosco-module-career` sits next to the TypeScript, in `modules/career/Cargo.toml` and `src/*.rs`, and depends on `bosco-contract` only among the bosco crates. It ports the 1:1s, the career profile and the objectives; career paths, training plan, plan builder and growth follow in step 4b. It was not registered in step 4a: Nest served it until step 4c.

- Routes: the 13 career paths of the 1:1s, `people/{personId}/profile` and the objectives, same statuses, coded bodies, class-validator messages and OpenAPI as Nest (`CareerApi`; the contract test diffs them against `apps/api/openapi.json`, the version line only). Two Nest quirks are kept on purpose and listed in the PR.
- Encryption: every 1:1 field and item goes through the contract's 1:1 API under Nest's `PURPOSES` (`one_on_one.private_notes:<id>`, `one_on_one.shared_summary:<id>`, `one_on_one_agenda_item.text:<id>:<item>`, `one_on_one_action_item.text:<id>:<item>`), opened from the stored row (`ArchivedOneOnOne` is never built from public fields). A ciphertext moved to another field, row or person does not open (409 `one_on_one_unreadable`).
- Archived and read-only: derived from the core's attachment (a first-tenure 1:1 stays read-only after the person comes back, even if the archive event never ran); `ONE_ON_ONE_SHARING` decides whether the next manager reads it.
- GDPR: export (the 1:1s the exporting manager can open, objectives of every year), erase (objectives, then 1:1s about or by the person, items by cascade; idempotent), note handover (an erased manager's 1:1s sealed again by the core for each person's current manager, one transaction per 1:1, still archived).
- Known wire differences with Nest: an ISO date Node's `new Date` cannot parse answers 400 where Nest answers 500; a date-time without offset is read as UTC (Node reads local time; the image runs in UTC, so the result is the same there).
- Tests: `crates/bosco-api/tests/career/` mounts career in the test app on a throwaway database: the rights matrices (current, previous, other, nPlus2, unlinked, anonymous; active and archived with sharing on and off; objectives; profile), the write limit, one decrypt audit entry per field, the GDPR hooks through the export and erase routes (the test app's erasure runs career's hooks, which production refuses while Nest serves career), and the Nest/Rust ciphertext cross-check both ways.

## Career in Rust, second part (lot R5, step 4b)

Step 4b adds the career paths and every GDPR slice of the module to the same crate; Nest still served career until step 4c.

- Career paths (`career_paths.rs`, `career_paths_dto.rs`, `career_paths_routes.rs`): the 9 paths under `career-paths`, shared by the install (every manager reads and edits them), same statuses, codes, bodies and OpenAPI as Nest (22 career paths in the contract test, the version line the only difference). Each write records its author on the row and on the path; writes to one path queue on the path's row lock with `SET LOCAL lock_timeout = '5s'`, and a held lock answers 503 `path_busy` with `Retry-After: 5`. A foreign key violation on remove (placements, assessments, skills, training items) answers 409 `path_in_use`, `level_in_use` or `competency_in_use`.
- GDPR (`growth_gdpr.rs`, `gdpr.rs`): the export now has every Nest section key (`paths`, `levels`, `competencies`, `cells` for the rows a manager changed last; `oneOnOnes`; `objectives`; `placement`, `assessments`, `skillsToGrow`, `trainingItems` for the person's growth records). Erase runs in Nest's order: objectives, 1:1s, the growth records (`training_item` included), then the manager's name leaves the paths (`edited_by` set to null; the paths stay). Team budgets are team data: neither exported nor erased.
- Erase race (Sourcery on #143): every path write opens its transaction with `CoreContract::hold_manager` (`bosco-contract`), which takes the core people-writes lock (`bosco.people_import`) shared, before the path row lock, then checks the manager still exists (`bosco_db::access::hold_person`). The erasure holds that lock exclusively from before its module step to the core commit, so a write either commits first (and the erasure clears its `edited_by`) or sees the manager gone and answers 401 `manager_gone`; a people write holding the lock past 5 s answers 503 `path_busy`. Nest's path writes still have the window (no lock). 1:1 and objective creates now close the same window (step 4b part 2, below).
- Tests: `paths.rs` (one scenario each: build, trace, remove cascade, in use, stable codes, invalid cells, cap, busy lock, write limit, module disabled), `paths_rights.rs` (6 actors x 15 routes, each row named), `paths_gdpr.rs` (export of traces and growth records, erase of a person and of a manager through the real routes, each with a second person or manager whose rows must stay), `paths_erase_race.rs` (a write racing its manager's erasure, both orders, held open by a test-owned lock; the busy answer).

## Career in Rust, third part (lot R5, step 4b part 2)

Every career route is now in the crate (32 career paths in the OpenAPI contract test, the version line the only difference from `apps/api/openapi.json`); Nest still served career until step 4c.

- Growth (`growth.rs`, `growth_dto.rs`, `growth_routes.rs`): placement, assessments and skills to grow of a managed person (9 routes under `people/{personId}`).
- Training plan (`training.rs`, `training_dto.rs`, `training_routes.rs`): training items (500 per person, team-pool defaulting, charge only to a team of yours; a planned item of the previous team can be deleted by the new manager) and team budgets per year in `BOSCO_CURRENCY` (6 routes).
- Plan builder (`plan_builder.rs`, `plan_builder_dto.rs`, `plan_builder_routes.rs`): the gap read and the save, which writes the placement, draft skills, draft training items and one agenda item (sealed with the 1:1 purpose `one_on_one_agenda_item.text`) on the next scheduled 1:1 or a new one, all in one transaction: a refusal writes nothing. Malformed `trainingItems` answer Nest's `ValidationPipe` messages, flattening included.
- Erase race on creates (`hold.rs`, user decision 2026-12-04): every write that creates or changes a row about a person (1:1, objective, placement, assessment, skill, training item, plan builder save, and example-notes' note create) opens its transaction with `begin_for_person`: `hold_manager` (people lock shared), then the person checked again under the lock. A create racing the person's erasure either commits first (the erasure then removes it) or waits and answers 404 `person_not_managed` (example-notes: 404); a people write holding the lock past 5 s answers 503 `people_writes_busy` with `Retry-After: 5`. Deletes and writes to child rows need no hold: child tables cascade from their parent. Each held transaction also sets `statement_timeout = '10s'`, above the 5 s lock wait so a lock wait still answers busy. The OpenAPI does not list these 503 and 401 answers (Nest has no such lock).
- Tests (`crates/bosco-api/tests/career/`): `growth.rs`, `training.rs`, `training_charge.rs`, `plan_builder.rs`, `plan_builder_races.rs`, rights matrices with named rows (`growth_rights.rs`, `training_rights.rs`, plan builder), `create_erase_race.rs` (each create held in the window between the module erase step and the core commit); `crates/bosco-api/tests/person_erase/notes_race.rs` for example-notes.

## Career flip (lot R5 step 4c)

Career is in `REGISTERED_MODULES` and `bosco-module-career` is a normal dependency of `bosco-api`. `NEST_MODULES` and the erase route's 503 `erasure_incomplete` refusal for Nest-served modules are gone, and `ErasureModules::new` no longer takes `nest_served`. The Rust GDPR export carries career's section (proof: `apps/api/test/gdpr/career-export.integration.test.ts`, against a snapshot the Nest run wrote). The ported setup tests are in `crates/bosco-api/tests/career/module_setup.rs`. Since R6 the Rust job runner serves career's events and jobs, so no Nest worker is needed.

## Public module routes (C3)

A Rust module whose manifest has `ModuleRight::Public` (`public`) serves `Module::public_routes(db)` under `/api/public/modules/<name>/` with no session (`crates/bosco-api/src/public_modules.rs`); modules without the right get nothing mounted. The core adds the app's own origin check (Google mode: writes need `Origin` equal to `PUBLIC_URL`; local mode: loopback rule), a limit of 60 POSTs per minute per client IP (IPv6 by /64): the TCP peer, or the right-most `X-Forwarded-For` hop when the peer is inside the `TRUSTED_PROXIES` ranges (IPs/CIDRs, IPv4 and IPv6; unset trusts no peer, loopback included; an invalid entry stops startup; a malformed hop falls back to the peer; one proxy layer only), a 100 KiB body cap, `Cache-Control: no-store`, `Cookie`/`Authorization` stripped from requests and `Set-Cookie` from responses, and no `CoreContract` (own module tables only). `bosco_contract` has `PublicToken::generate()` (32 bytes of OS randomness, base64url, 43 chars) and `PublicTokenHash::of_link` (SHA-256, store and look up by hash); the token never appears in a URL the server or a proxy sees: the link is `PUBLIC_URL/s#<token>` (fragment) and the page posts the token in the request body, to read the form and to answer it; unknown, malformed, expired and used tokens answer the same 404, a single-use token is spent in one conditional `UPDATE` in the answer's transaction, and an anonymous form keeps no link from answer to token row. The web serves `/s` outside the app shell (`PublicShell`, `publicTokenFromHash` reads `location.hash`). Tests: `crates/bosco-api/tests/public_routes/`.
