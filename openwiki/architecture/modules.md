---
type: architecture
title: Module framework
description: How a module declares itself (manifest), gets its own Postgres role and schema, is enabled by BOSCO_MODULES, mounts its routes under /api/modules/<name>, and reaches core data only through the core contract API.
tags: [architecture, modules, postgres, rights, rust]
sources:
  - resource: repo://crates/bosco-api/src/modules.rs
  - resource: repo://crates/bosco-contract/src/jobs.rs
  - resource: repo://crates/bosco-contract/src/module/contract.rs
  - resource: repo://crates/bosco-contract/src/module/mod.rs
  - resource: repo://crates/bosco-db/src/jobs.rs
  - resource: repo://crates/bosco-db/src/modules.rs
  - resource: repo://crates/bosco-db/src/person_erase.rs
  - resource: repo://crates/bosco-db/tests/modules.rs
  - resource: repo://modules/fixture/src/lib.rs
  - resource: repo://docs/modules.en.md
  - resource: repo://docs/install.en.md
  - id: openwiki-source-05f7d82bfd93bf38e9a13c4c
    resource: repo://crates/bosco-api/Cargo.toml
  - id: openwiki-source-3c5f11abbee68857d5238a6d
    resource: repo://crates/bosco-api/src/public_modules.rs
generated: { by: "claude-code", at: "2026-12-07T19:16:14.203Z" }
verified:
  - by: openwiki/0.4.3
    at: 2026-12-07T19:16:14.203Z
---

# Module framework

Lot 7 of the socle v0. A module is a Rust crate under `modules/<name>/`
(`bosco-module-<name>`) that the server compiles in and mounts when
`BOSCO_MODULES` names it. The principle: a module never reads another
module's tables, nor the core's; it reaches core data only through the core
contract API. The TypeScript module SDK and the Nest module runtime are gone;
the sections from "Rust module contract" on give the crate-level detail.

## Manifest and contract (`bosco-contract`)

A module implements the `Module` trait (`crates/bosco-contract/src/module/`):
a `ModuleManifest` (name: lowercase words joined by single hyphens, at most
40 characters; version; rights `people:read`, `people:email`, `crypto`,
`events:subscribe`, `jobs`, `mail`, `public`, `ingest`, `fetch`; migrations embedded at build time; declared events and
jobs; `purge` flag), its routes, optional GDPR hooks and the event and job
handlers. Its routes get two things from the core:

- `CoreContract`, bound to the signed-in manager: people and teams
  (`people:read`), `encrypt` and `decrypt` (`crypto`, always for the
  session's manager, purpose prefixed `module:<name>:` by the core; see
  [Encryption](encryption.md)), the 1:1 API (`encrypt` is refused unless the
  manager manages the person, the person id is bound into the ciphertext;
  `decrypt` follows the archived 1:1 sharing rule, picks the author's key and
  audits it), and `enqueue`. A call whose right the manifest omits fails.
- `ModuleDatabase`: a pool connected as the module's own role.

## Events and jobs (`bosco_jobs`)

- `events` maps a core event name to a handler (right `events:subscribe`);
  `jobs` maps a job name (lowercase words joined by hyphens) to a handler
  (right `jobs`). Both are checked at startup. Handlers (`handle_event`,
  `run_job` on the `Module` trait) get the module's database and a
  `CoreContract` bound to one manager, never a queue handle.
- Core event v0: `person.handed-over` `{personId, previousManagerId,
  newManagerId}`, ids only, queued inside the handover transaction, so a
  rolled back handover queues nothing (`bosco-contract` `module_jobs`, see
  [people in Rust](rust-contract-people.md)). Handlers get the previous
  manager's contract, which no longer finds the person.
- `CoreContract::enqueue(name, data)`: checks the `jobs` right and that the
  manifest declares `name`, then stores `data` (a JSON object, a
  `Map<String, Value>`, up to 64 KiB) unchanged in plain text in `bosco_jobs.job`, but only if it holds
  numbers, booleans, null and hyphenated UUID strings (any case) under ASCII
  identifier keys (letter first, letters/digits/`_`, at most 64 bytes), at any
  depth; otherwise `ContractError::JobDataNotIds` (a plain 500 over HTTP,
  nothing echoed); a job whose handler returns it fails for good, with no retry. Numbers are not checked: modules must not store personal
  values as numbers. Ciphertext strings are refused. The handler gets the contract
  of the manager who queued it; module-written data never chooses the
  manager. A job whose manager is no longer a manager fails at once.
  `enqueue` refuses with `ManagerGone` (401 `manager_gone` by default) if the
  manager was erased, `PersonErased` (404) if `data` names, as any string
  value, a person whose erasure committed (recognised by their `erase` audit
  entry, so only while audit retention keeps it), and `PeopleWritesBusy`
  (503 `people_writes_busy`, `Retry-After: 5`). The runner fails a handler's
  `ManagerGone` or `PersonErased` for good. It cannot run in the module's own
  transaction: the queue is a core table its role cannot write.
- The queue is a core migration (schema `bosco_jobs`, tables `job` and
  `schedule`); module roles cannot read it. One runner per instance
  (`bosco_contract::jobs`, started by `serve`) polls every 2 s, runs one job
  at a time, takes it with `FOR UPDATE SKIP LOCKED` under a 15 minute lease
  (delivery at least once), and on shutdown waits up to 10 s for the running
  job before the core pool closes.
- Retries: a `MailRateLimited` job is deferred, not retried (no attempt used); other errors: 3 (4 attempts), exponential backoff (5 s base, 300 s cap). A
  handler's own error text is not stored or logged, only a generic message
  (a database error keeps its SQLSTATE); the final failure is logged as an
  error.
- A disabled module has no worker and no new events; its queued jobs stay
  (pending jobs are never pruned) and run when it is enabled again.
- GDPR: `bosco_jobs.job` rows carry the manager id and module data; the
  erasure of a person or a manager deletes the rows queued for them or whose
  data holds their id as a string value (or whose `last_error` names it);
  `enqueue` accepts only id strings, so that match covers every string in a
  job (a personal value stored as a number is not caught); the
  export does not include job rows. `enqueue` runs in its own core
  transaction holding the people-writes lock shared (bounded 5 s), so a job
  enqueued during an erasure either commits first (the erasure deletes it) or
  is refused after the erasure commits. A module holding the lock in its own
  transaction (after `hold_manager`) queues with `enqueue_in(&mut tx, name,
  data)` (or `enqueue_in_after(&mut tx, name, data, delay)`, due after a delay by
  the database clock; `enqueue_in` is the zero-delay case): `enqueue` would retake the lock on a second connection and could
  wait behind a queued people write.
- A module note write racing an erasure can leave an orphan note: module
  writes do not take the people lock. A write by the erasing manager during
  an erasure can survive it, and free text naming a person is not erased
  (accepted limits, 1 Dec 2026; career's creates take the people lock, see
  step 4b part 2 below).

## Isolation in Postgres (`bosco_db::modules`)

At startup, after the core migrations, `bosco_core::set_up_modules` sets up
each enabled module, and each registered module that is disabled but was set
up once (so its erase hook never meets an old schema), under the advisory
lock `bosco.modules`. For each it creates the role `bosco_m_<db tag>_<name>`
if missing (`LOGIN NOINHERIT`, no superuser, createdb, createrole,
replication or bypassrls; the tag is a hash of the database name, as roles
are cluster-wide), sets its password to an HMAC of the app user's password,
sets its `search_path` to `module_<name>`, creates that schema and grants the
role `USAGE` and `CREATE` on it only, then applies the module's pending
migrations as the role, journaled in `module_<name>.__bosco_migrations`. It
never drops anything.

The module role holds no grant on `core` or `bosco_jobs`: Postgres answers
`42501` (tested in `crates/bosco-db/tests/modules.rs`). The app user needs
`CREATEROLE` and `CREATE` on the database; the compose Postgres user is a
superuser.

## Activation and routes

`REGISTERED_MODULES` (`crates/bosco-api/src/modules.rs`) is static, so no
module code is loaded from outside the build; it holds `budget`, `career`, `dora`,
`example-notes`, `feeds`, `surveys` and `tasks`. `BOSCO_MODULES` is a comma list resolved against it, in its
order; an unknown name stops startup. Each enabled module's router is nested
under `/api/modules/<name>` behind the session and manager checks. A module
with the `public` right also exposes `public_routes`, a separate router
mounted at `/api/public/modules/<name>` (see below), never on this one. A disabled
module is not mounted: its routes answer 404 and its schema and rows stay.
`GET /api/modules` (manager session) answers `{enabled: string[]}`, so the
web app shows a module's UI only when it runs. The OpenAPI contract is
generated with every registered module enabled, so it does not depend on the
env.

## GDPR hooks

A module may export what it holds about a person, erase it, hand over notes
a departing manager wrote, and purge on a retention schedule
(`MODULE_RETENTION_DAYS`; `tasks` purges done tasks, `surveys` closed surveys, `feeds` read items; `budget` and `dora` declare none). The erasure runs every registered module's hook,
enabled or not. Details in [GDPR core in Rust](rust-contract-gdpr.md) and
[GDPR and audit](gdpr.md).

## Threat model (user decision, 2026-11-30)

Modules are trusted, reviewed first-party code compiled into the image, in
the server's process. The per-module role guards against a module's
mistakes, not against a hostile module; crate dependency bans (`deny.toml`)
keep a module crate off the database crate and other modules. On a shared
Postgres cluster, run `REVOKE CONNECT ON DATABASE <db> FROM PUBLIC`.
`DATABASE_URL` must carry the app user's password when modules are enabled.
Writing a module: see `docs/modules.en.md`.

## Test fixture module

`modules/fixture` (`bosco-module-fixture`) is not a product module: it proves
the framework in the tests. Its manifest asks `people:read`,
`events:subscribe`, `jobs` and `crypto`; it reads people through the
contract and rows of its own table, handles the `person.handed-over` event,
runs a `record` job, keeps an encrypted note table and has export and erase
hooks. `bosco-api` takes it as a dev-dependency only, so it is never in
`REGISTERED_MODULES`. `crates/bosco-api/tests/module_contract/` runs the
framework scenarios with it: the contract rights matrix, an unknown
`BOSCO_MODULES` name refused, the OpenAPI nesting, a job queued for the
queuing manager whatever its data claims, `bosco_jobs` out of the module
role's reach, the export and the retention purge hook.

## Example module `example-notes`

`modules/example-notes`, enabled with `BOSCO_MODULES=example-notes`, is the
worked example of `docs/modules.en.md`: encrypted 1:1 notes through
the contract's 1:1 API, a table of ciphertext with `archivedAt`, routes `GET` and
`POST /api/modules/example-notes/people/{personId}/notes`, and a
`person.handed-over` handler that archives the previous manager's notes.
Archived notes are read-only. The author always lists their own notes, even
after the handover (shown archived); a previous author whose key is gone is
skipped for the reader. While the module is disabled its routes answer 404,
its data stays, and a handover queues no event for it. A note is active only
if its author is the person's current manager and `created_at >= managedSince`
(from `people.find`); otherwise it reads as archived, whether or not the
handler ran (disabled module, handover window, A to B to A return). The web app shows a
fr/en 1:1 notes panel on each person's page when the module runs.
It has an export hook (notes about the person that the exporting
manager can open through the contract's 1:1 decrypt; undecryptable ones
omitted), an erase hook (notes about the person) and a note handover hook (notes the person wrote as a manager move to the
current manager of whoever they are about, still archived).

## Rust module contract (lot R5, step 1)

The Rust side of this framework lives in `bosco-contract` (`crates/bosco-contract/src/module/`) and replaces `@bosco/module-sdk` as modules are ported. `example-notes` is ported (step 2), and so is career (step 4, flipped in step 4c).

- `Module` trait: `manifest()` (`ModuleManifest`: name, version, rights, migrations (`ModuleMigrations`: the migration journal and SQL files embedded at build time with `include_str!`), declared events and jobs, `purge` flag; `schema()` gives `module_<name>`, `check()` runs Nest's manifest checks), `routes(db)` (an axum `Router` mounted under `/api/modules/<name>`), `export`, `erase` (on a transaction as the module role, which the core opens), `note_handover_subjects` and `note_handover_reencrypt` (Nest's `gdprNoteHandover`: the module lists and stores, the core's `ResealOneOnOne` opens and seals, see [GDPR core in Rust](rust-contract-gdpr.md)) and `purge` hooks. Every hook defaults to "none declared". Event and job handlers (`handle_event`, `run_job`) run on the core's `bosco_jobs` runner since R6.
- `CoreContract`: what a module handler gets, as an axum extractor the core inserts after its session and manager checks. Mirrors Nest's `CoreContract`: people and teams (`people:read`), `encrypt`/`decrypt` bound to `module:<name>:<purpose>`, the 1:1 calls under `one_on_one_purpose` (built from the stored row through `OneOnOneNote`, which is also how `ArchivedOneOnOne` is now built), audit entries before any plaintext, and `enqueue` of a declared job (a `bosco_jobs.job` row, on the core pool). The raw `ManagerKeys::encrypt_for`/`decrypt_for` now take a `CoreGrant`, so a module crate cannot call them. `crates/bosco-core/tests/module_contract_keys.rs` opens ciphertexts made by Nest's `buildCoreContract` and the other way round.
- Public URL (Rust only): `CoreContract::public_url()`, no right needed, is the install's address for links in mail, no trailing slash: `PUBLIC_URL` in Google mode, `http://<loopback HOST>:<PORT>` in local mode (`Env::app_url`, handed over with `ModuleServices::with_public_url`); never a request header.
- Feed fetch (Rust only): the right `fetch` gives `CoreContract::fetch_feed(url, &FeedValidators)`, one guarded GET (SSRF guard, pinned addresses, 3 redirects, 10 s, 2 MiB), see [Feed fetch in Rust](rust-contract-fetch.md); it needs no configuration.
- Person email and outbound mail (Rust only, spec C1/C2): the right `people:email` gives `CoreContract::find_person_email(person)`, the email of a person the manager manages now (`None` otherwise; `people:read` alone never shows an email). The right `mail` gives `CoreContract::send_mail(person, subject, text_body)`: plain text, only to a person the manager manages now, at the address core holds (a module never passes one); `Ok(false)` sends nothing for anyone else. Each attempt appends one `mail` audit entry (manager, person, module; no body) before the send. A manager may make 100 attempts per hour (`MAIL_LIMIT_PER_HOUR` in `crates/bosco-db/src/audit_log.rs`, sliding window over the `mail` audit entries, all modules and API instances together, not configurable): beyond it `ContractError::MailRateLimited { retry_after_seconds }`, with no audit entry and no send (HTTP 429, code `mail_rate_limited`, `Retry-After`); a job whose handler returns it is deferred, not failed: back to pending until the window frees a slot (`retry_after_seconds`, clamped 1..=3600 s), its attempt given back (`bosco_db::jobs::defer`), logged at INFO, the mail never dropped for that reason. The count and the audit insert run under a per-manager lock. The subject is one non-blank line of at most 200 characters, the body at most 64 KiB (`ContractError::MailInvalid`); a permanent server refusal (5xx) is `MailRejected` (do not retry), any other failure `MailFailed`, both logged with the SMTP code only. The transport is `bosco_contract::Mailer` (lettre, rustls) built from `SMTP_URL` and `SMTP_FROM` (`smtps://`, or `smtp://...?tls=required`; plain `smtp://` only to a loopback host) and handed over with `ModuleServices::with_mailer`; `bosco-api` refuses to start when an enabled module declares `mail` without them (`assert_module_mail`). Queue one job per recipient (a deferred job reruns from the start) and mark the mail sent in the job's success transaction. Proved by `crates/bosco-core/tests/module_contract_mail.rs` (rights rows right present/absent x current/previous/other manager, an in-process SMTP sink).
- `ModuleDatabase`: a lazy pool connected as the module's own role (`bosco_core::module_database`); `crates/bosco-api/tests/module_contract/contract.rs` proves that role gets 42501 on reading or writing a core table, also after `reset role`. `connect_lazy_bounded` (core-only) adds a per-statement `statement_timeout` on every connection, for the retention purge.
- `bosco-api` (`src/modules.rs`): `REGISTERED_MODULES`, `resolve_enabled_modules` and `assert_module_retention` with Nest's semantics and messages, `bosco_core::set_up_modules` at startup, `GET /api/modules`. `REGISTERED_MODULES` is the only registry.
- `deny.toml`: each module crate `bosco-module-<name>` joins the bans with `wrappers = ["bosco-api"]`, so no module crate depends on another.
- HTTP edge (`bosco_contract::http`): the body parser (`JsonFields`, Express and `forbidNonWhitelisted` semantics), `path_uuid` (`ParseUUIDPipe`) and `HttpError` (Nest's error bodies), shared by the core routes and the module routes. `ContractError` and `ModuleError` implement `IntoResponse`: a plain 500 that names nothing, except Nest's fixed 503s (audit log unavailable, master key busy or mismatched), so a handler can return them with `?` without leaking their text.

## `example-notes` in Rust (lot R5, step 2)

The crate `bosco-module-example-notes` lives in `modules/example-notes/Cargo.toml` and `src/*.rs`, and depends on `bosco-contract` only among the bosco crates.

- Routes: `GET` and `POST /api/modules/example-notes/people/{personId}/notes`, same statuses, bodies, messages and OpenAPI as Nest (`NotesApi`, nested by `bosco-api`'s document; the diff is the version line only). Archived is derived from the core's attachment, as in Nest.
- Storage: its own `note` table through the module role (unqualified, the role's search path); its SQL migrations (first written for Drizzle) are applied by `bosco_core::set_up_modules`.
- Encryption: `one_on_one_encrypt`/`one_on_one_decrypt` with the purpose `note:<id>` (Nest's `purposeOf`). `crates/bosco-api/tests/example_notes/notes.rs` opens in TypeScript a note Rust sealed, and lists in Rust a note sealed as the TypeScript module does.
- GDPR: the export hook (the notes the exporting manager can open; the Rust export route now adds each enabled Rust module's section) and the erase hook (notes about the person or written by them). No purge hook, as in Nest.
- `person.handed-over`: declared in the manifest; the handover route writes it into `bosco_jobs` and the Rust `JobRunner` runs `handle_event` (`ArchiveOnHandover`) once `serve` starts the runner (R6 step 3).
- Note handover (step 3): an erased manager's notes move to each person's current manager, sealed again by the core, archived; a note that no longer opens goes with its row.

## Career in Rust, first part (lot R5, step 4a)

The crate `bosco-module-career` lives in `modules/career/Cargo.toml` and `src/*.rs`, and depends on `bosco-contract` only among the bosco crates. It ports the 1:1s, the career profile and the objectives; career paths, training plan, plan builder and growth follow in step 4b. It was not registered in step 4a: Nest served it until step 4c.

- Routes: the 13 career paths of the 1:1s, `people/{personId}/profile` and the objectives, same statuses, coded bodies, class-validator messages and OpenAPI as Nest (`CareerApi`; the contract test diffs them against `apps/api/openapi.json`, the version line only). Two Nest quirks are kept on purpose and listed in the PR.
- Encryption: every 1:1 field and item goes through the contract's 1:1 API under Nest's `PURPOSES` (`one_on_one.private_notes:<id>`, `one_on_one.shared_summary:<id>`, `one_on_one_agenda_item.text:<id>:<item>`, `one_on_one_action_item.text:<id>:<item>`), opened from the stored row (`ArchivedOneOnOne` is never built from public fields). A ciphertext moved to another field, row or person does not open (409 `one_on_one_unreadable`).
- Archived and read-only: derived from the core's attachment (a first-tenure 1:1 stays read-only after the person comes back, even if the archive event never ran); `ONE_ON_ONE_SHARING` decides whether the next manager reads it.
- GDPR: export (the 1:1s the exporting manager can open, objectives of every year), erase (objectives, then 1:1s about or by the person, items by cascade; idempotent), note handover (an erased manager's 1:1s sealed again by the core for each person's current manager, one transaction per 1:1, still archived).
- Known wire differences with Nest: an ISO date Node's `new Date` cannot parse answers 400 where Nest answers 500; a date-time without offset is read as UTC (Node reads local time; the image runs in UTC, so the result is the same there).
- Tests: `crates/bosco-api/tests/career/` mounts career in the test app on a throwaway database: the rights matrices (current, previous, other, nPlus2, unlinked, anonymous; active and archived with sharing on and off; objectives; profile), the write limit, one decrypt audit entry per field, the GDPR hooks through the export and erase routes (the test app's erasure runs career's hooks, which production refuses while Nest serves career), and the Nest/Rust ciphertext cross-check both ways.

## Career in Rust, second part (lot R5, step 4b)

Step 4b adds the career paths and every GDPR slice of the module to the same crate; Nest still served career until step 4c.

- Career paths (`career_paths.rs`, `career_paths_dto.rs`, `career_paths_routes.rs`): the 9 paths under `career-paths`, shared by the install (every manager reads and edits them), same statuses, codes, bodies and OpenAPI as Nest (22 career paths in the contract test, the version line the only difference). Each write records its author on the row and on the path; writes to one path queue on the path's row lock with `SET LOCAL lock_timeout = '5s'`, and a held lock answers 503 `path_busy` with `Retry-After: 5`. A foreign key violation on remove (placements, assessments, skills, training items) answers 409 `path_in_use`, `level_in_use` or `competency_in_use`.
- GDPR (`growth_gdpr.rs`, `gdpr.rs`): the export now has every Nest section key (`paths`, `levels`, `competencies`, `cells` for the rows a manager changed last; `oneOnOnes`; `objectives`; `placement`, `assessments`, `skillsToGrow`, `trainingItems` for the person's growth records). Erase runs in Nest's order: objectives, 1:1s, the growth records (`training_item` included), then the manager's name leaves the paths (`edited_by` set to null; the paths stay). Budget rows are exported (`modules.budget`) only in a manager's own export, and erased with that manager.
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

## Ingest module routes (DORA subtask A)

A Rust module whose manifest has `ModuleRight::Ingest` (`ingest`) serves `Module::ingest_routes(db)` under `/api/ingest/modules/<name>/` to machine clients (CI pipelines), with no session (`crates/bosco-api/src/public_modules.rs`, `ingest_router`, sharing the public routes' mount and guard); modules without the right get nothing mounted. Same as public routes: a write limit per client IP (60 POSTs per minute, IPv6 by /64, `TRUSTED_PROXIES` rule) with its own limiter (a CI flood does not block public answers, nor the reverse), a 100 KiB body cap, `Cache-Control: no-store`, `Cookie` stripped from requests and `Set-Cookie` from responses, no `CoreContract`, and only the prefix up to the module name ignores case. Unlike them: no origin check (local mode keeps the loopback rule), and deny by default: the core reads the bearer token with `PublicTokenHash::of_bearer(&HeaderMap) -> Option<PublicTokenHash>` (`Authorization: Bearer <43-char PublicToken>`, scheme case-insensitive, exactly one header and one space; anything else is `None`), answers `None` with `HttpError::Unauthorized` (401, Nest's bare body, `WWW-Authenticate: Bearer`) before any module code, strips the raw header and inserts the hash as an `Extension<IngestBearer>` (a newtype over `PublicTokenHash`, so a link token's hash is not taken for a CI credential by accident). The module looks the hash up among the tokens it issued (kept apart from link tokens) and answers an unknown or revoked one the same 401. The 401 check runs before the write limit, so requests without a token do not use up a client's window. A module lists its ingest OpenAPI part in `openapi::document` under `/api/ingest/modules/<name>`. Tests: `crates/bosco-api/tests/ingest_routes/`.

## Tasks

`modules/tasks` (`bosco-module-tasks`) is in the Rust `REGISTERED_MODULES` and its document is mounted in `openapi::document`. The `deny.toml` bans guard its dependencies. Spec: [Tasks](../modules/tasks.md).

## Surveys

`modules/surveys` (`bosco-module-surveys`) is in the Rust `REGISTERED_MODULES`; its manager document is mounted at `/api/modules/surveys` and its public one at `/api/public/modules/surveys` in `openapi::document`. It is the first product module with the `public`, `jobs` and `mail` rights. The `deny.toml` bans guard its dependencies. Spec: [Surveys](../modules/surveys.md).

## Budget

`modules/budget` (`bosco-module-budget`) is in the Rust `REGISTERED_MODULES` and its document is mounted in `openapi::document`. The `deny.toml` bans guard its dependencies. It uses `CoreContract::team_headcount(team)` (right `people:read`): the open members of an owned team the manager manages now, `None` for a team they do not own. Spec: [Budget](../modules/budget.md).

## DORA

`modules/dora` (`bosco-module-dora`) is in the Rust `REGISTERED_MODULES` and its document is mounted in `openapi::document`. It is the first module with the `ingest` right: CI pushes with a per-team bearer token under `/api/ingest/modules/dora`. Spec: [DORA](../modules/dora.md).

## Feeds

`modules/feeds` (`bosco-module-feeds`) is in the Rust `REGISTERED_MODULES` and its document is mounted in `openapi::document`. Rights `jobs` and `fetch`; its hourly refresh chain uses `CoreContract::enqueue_in_after`. Tests inject the loopback fetcher with `ModuleServices::with_fetcher` and `bosco_api::app::build_app_with_fetcher` (test-only). Dependency `feed-rs` (MIT); the `deny.toml` bans guard it. Spec: [Feeds](../modules/feeds.md).
