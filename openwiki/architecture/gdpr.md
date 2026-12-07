---
type: architecture
title: GDPR and audit (lot 8)
description: The core audit log of access to private data (core.audit_log), how the core contract writes it on every module decryption, and the lot 8 decisions on GDPR export, erasure and retention.
tags: [architecture, gdpr, audit, privacy, postgres, modules]
sources:
  - resource: repo://packages/db/src/schema.ts
  - resource: repo://packages/db/src/audit-log.ts
  - resource: repo://packages/db/src/person-erase.ts
  - resource: repo://crates/bosco-db/migrations/0008_audit_log.sql
  - resource: repo://crates/bosco-contract/src/module/contract.rs
  - resource: repo://crates/bosco-db/src/jobs.rs
  - resource: repo://crates/bosco-db/src/person_erase.rs
  - id: openwiki-source-35d4c06c630a7fdf3ca5b190
    resource: repo://crates/bosco-api/src/config.rs
  - id: openwiki-source-ed79b0eff4a1e65035fa0002
    resource: repo://crates/bosco-contract/src/gdpr/mod.rs
  - id: openwiki-source-d29350fed702c7e19fe63010
    resource: repo://crates/bosco-contract/src/jobs.rs
  - id: openwiki-source-aa2c10f7d5bd32049a60822f
    resource: repo://crates/bosco-core/src/retention_job.rs
  - id: openwiki-source-da6128382be283fcea684133
    resource: repo://crates/bosco-db/src/access.rs
  - id: openwiki-source-57b5978b95b1429726f84aff
    resource: repo://crates/bosco-db/src/people_lock.rs
generated: { by: "claude-code", at: "2026-12-05T14:41:10.814Z" }
verified:
  - by: openwiki/0.4.3
    at: 2026-12-07T19:16:14.203Z
---

# GDPR and audit (lot 8)

The Rust port of the export, erasure and retention services (lot R4 step 6)
is described in [GDPR core in Rust](rust-contract-gdpr.md).

Lot 8 of the socle v0 delivers the GDPR export of one person, cascade
erasure, configurable retention and the audit log of access to private data.
It is built in subtasks; this page records what exists and the decisions the
later subtasks must follow.

## Audit log (`core.audit_log`)

One row per access to private data. Columns:

| Column | Meaning |
| --- | --- |
| `id` | uuid, generated |
| `occurred_at` | timestamp with time zone, stamped by the database (`now()`) |
| `actor_person_id` | the manager who acted; null for a system action (the daily retention purge). A decrypt entry always names the session manager |
| `action` | closed set held by the CHECK `audit_log_action_known` |
| `subject_person_id` | the person the data is about, when known (nullable) |
| `module` | the module that asked, when the access went through a module (nullable) |
| `purpose` | the purpose the module gave, without the core's `module:<name>:` prefix (nullable) |

- Closed set of actions: `AUDIT_ACTIONS` in `packages/db/src/schema.ts`
  builds the CHECK. Today it holds `decrypt` (0008), `export` (0009: a person's export is returned), `erase` (0010: a person is erased), `reencrypt` and `discard` (0011: a handed-over note field is re-sealed, or dropped)
  and `purge` (0012: the retention purge), and `mail` (0015: a module mailed a managed
  person through the Rust contract; manager, person and module, no body, no address). A new action is a value added to the
  array plus a hand-written migration in `crates/bosco-db/migrations` redefining the CHECK.
- No foreign key on either person id, on purpose: an audit row outlives the
  erasure of the person it names. Only the retention purge removes rows.
- Index `audit_log_occurred_at_index` on `occurred_at` serves that purge.
- Append-only: `appendAuditEntry(db, entry)` in `@bosco/db` is the only
  writer. The only delete is the retention purge, which removes rows older
  than `AUDIT_LOG_RETENTION_DAYS`; there is no update function, and no HTTP route reads the
  log (audit dashboards are out of scope in v0).

## Decrypt audit in the core contract

`CoreContract` (`crates/bosco-contract/src/module/contract.rs`) is the only
way a module decrypts. Its `decrypt`:

1. decrypts for the session manager under the module-bound purpose;
2. appends `{ actor: session manager, action: 'decrypt', module: <name>,
   purpose: <module's purpose> }`;
3. only then returns the plaintext.

In an event or job handler, the contract's manager is the one the core
recorded when it queued the work, so that manager is the actor.

The core writes the row, so a module cannot skip it. If the write fails, the
plaintext is zeroed, only the driver error code is logged, and the module gets
a 503 with a fixed message: no access without
a trace. A decryption that fails writes nothing. `subject_person_id` stays
null for decrypt rows: the contract does not know whom a ciphertext is about.

Tests: `crates/bosco-db/tests/audit_log.rs` (append, closed set, rows kept
after the person is deleted) and `crates/bosco-api/tests/module_contract/`
(row on decrypt, none on a failed decrypt, decrypt refused when the insert
fails).

## Export of one person

`GET /api/people/:id/export`: allowed for the person's current manager, or a
manager exporting themselves; anyone else gets 404 (as the people routes), an
unlinked account 403. The answer is a JSON file (`Content-Disposition:
attachment`, `Cache-Control: no-store`). Content:

- `exportedAt`, `person`, `account` (no OIDC subject, sessions or keys),
  `managerAttachments`;
- `teamMemberships` (`teamName` null unless the exporter owns the team);
- `ownedTeams` (self export only);
- `auditEntries`: entries with the person as subject; as actor too only on a
  self export, because the N+2 has no access to those;
- `modules`: `{ <name>: what its hook returned }` for every enabled module
  with a `gdpr` hook (see [Module framework](modules.md)).

The web people screen offers it as an "Export data" button on each person
row, and the account area as "Export my data" when `GET /api/auth/me`
returns a `personId` (see [Web application](web.md)).

Each export appends an audit row `export` (actor the manager, subject the
person) before the file is sent. Not done yet: job rows in the
export.

The export holds shared per-person erasure locks (advisory,
transaction-scoped, own key space) for its whole run (core snapshot, module
hooks, audit row) on the exported person, the exporting manager and every
manager in the person's attachment history (past and present), taken in id
order. Previous managers are included because their erasure removes or
moves rows the export shows (1:1s and notes of previous managers, surveys
they sent). An erasure (manager, self, retention purge: all through
`begin_person_erasure`) takes the erased person's lock exclusive first,
then the install-wide people-writes lock (fixed order), each waiting 5 s at
most: 503 `people_writes_busy` with `Retry-After`. Effect: exports never
block other people writes (CSV import, handover, first sign-in, erasure of
anyone the export does not show); only an erasure of a person the export
shows waits for it, and an export waits for such an erasure; a waiting
erasure does not hold off other people writes. Known limit: a manager
attached to the person after the export reads the history is not locked
(needs handover to them, their rows, handover away and erasure during the
export): the export then shows their attachment without their rows.
Exports run side by side, at most two at once per API process (each
instance runs two); no slot within 5 s: 503 `exports_busy` with `Retry-After: 5`. The module step
is bounded to 30 s (`MODULE_ERASE_TIMEOUT`): past it, a plain 500 (generic
body; `module_export_timeout` is only logged), no audit row. Export hooks are read only (no `hold_manager`, no `enqueue`).

## Erasure of one person

`DELETE /api/people/:id` (204): allowed for the person's current manager, or
the person themselves ("delete my account and data"). Answers:

- 404 for anyone else (as the people routes); 403 without the app's Origin;
- 409 `local_self_erasure` in local mode when the target is the implicit
  manager's own person (id compared case-insensitively): refused before any
  module hook, deletion or audit row; erasing managed people works as usual;
- 409 `still_manages` while the erased person currently manages anyone (on
  self-erasure, and when their own manager erases them: hand over first);
- 503 `erasure_incomplete` when a module fails or exceeds its 5 s bound (the
  core is untouched; a retry completes); 503 `people_writes_busy`; 429 write
  limit.

Order and atomicity:

1. One core transaction takes the people lock and checks rights.
2. Note handover (only when the erased person is a manager who wrote 1:1
   notes): see below. It runs before any module erase hook.
3. Every module compiled into the image, enabled or disabled (skipped when
   its role or schema was never set up), runs its `gdprErase` hook as its
   own Postgres role on its own connection, statements and lock waits
   bounded at 5 s (see [Module framework](modules.md)).
4. The core deletes: teams the person owns with all their memberships, the
   person's memberships, every manager attachment naming them (as person or
   as manager; history rows of other people naming them as manager are
   deleted, no tombstone), their `core.manager_key` row (the RESTRICT key is
   kept on purpose and deleted explicitly), their account (sessions
   cascade), then the person.
5. An `erase` audit row (actor the manager, subject the person; on
   self-erasure the actor is the subject; null actor when the retention
   purge erased the person).

Note handover: erasing a manager does not delete the 1:1 notes they wrote
about other people. Before any module erase hook runs, the core re-encrypts
each such note (example-notes notes; career 1:1s with every field, agenda and
action item) for the current manager of the person it is about, under the
same module-bound purpose. The note's author becomes that manager and it
stays archived (read-only). The new owner reads it as their own note,
whatever `ONE_ON_ONE_SHARING` says (accepted, 1 Dec 2026). Notes ABOUT the erased
person are still deleted. Every field re-encrypted writes a `core.audit_log`
row with action `reencrypt` (actor the erasing manager, subject the note's
person, module, purpose naming author and new owner). Refusals, before
anything is deleted: 409 `notes_subject_unmanaged` (a person those notes are
about has no current manager), 409 `notes_owner_no_key` (that manager has no
encryption key yet; the core creates none: they create it, then the erasure is retried), 501 (encryption not
configured). The erased manager's key is deleted only once every note has
moved. A failure after some notes moved leaves them moved and the person not
erased; a retry completes (idempotent). A field that no longer opens
(`CiphertextNotOpenedError`: tampered, or sealed under another purpose) is
dropped, not retried forever: the core writes a content-free `discard` audit
row (purpose `one-on-one:author:<authorId>:<field purpose>`) and the module
clears or deletes it. Any other crypto failure (a broken master or manager key, or a field in a format version this
release does not read: `UnsupportedFormatError`) still fails the erasure with 503 and drops nothing. Modules declare the optional SDK hook
`gdprNoteHandover` (see [Module framework](modules.md)).

Accepted limits (user decision, 1 Dec 2026): a write by the erasing manager
during an erasure can survive it; free text naming a person (in another
person's notes, for example) is not erased.

A module failure rolls the core back; modules that already ran stay erased.
Each erase is idempotent, so a retry completes. Audit rows are not deleted
(no foreign key): the ids stay in the log until the retention purge deletes them.
Self-erasure ends every session and clears the session cookie. The web app
offers erasure as an "Erase" button per person (behind a confirm step) and,
in Google mode only, "Delete my account and data" in the account area;
local mode does not offer self-deletion.

In the Rust core, `erase_core` deletes
`bosco_jobs.job` rows whose `manager_id` is the erased person, whose `data` holds the id as a JSON
string value, or whose `last_error` contains it; the Rust job runner serves that queue.
`CoreContract::enqueue` accepts only numbers, booleans, null and UUID strings in job data
(`JobDataNotIds` otherwise), so the id match covers every string a job holds; numbers are not checked. A concurrent note write racing an erasure can leave an orphan
note, because module writes do not take the people lock.

## Retention (daily purge)

The shipped Rust server runs the purge once a day at 03:00 UTC from a
`bosco_jobs` schedule row (one run whatever the instance count; a run missed
while every instance was down runs at the next start; see [Rust API
crate](rust-api.md)). The same daily task then prunes finished job rows.
Settings in `.env`, days from 1 to 9999:

- `AUDIT_LOG_RETENTION_DAYS` (365, or `off`): deletes older audit entries.
- `DEPARTED_PEOPLE_RETENTION_DAYS` (off): erases whole, through the GDPR
  erasure (core and every module, enabled or not), people created before the
  cutoff with no account, no current report, no owned team and no manager
  attachment current or ended since the cutoff. Skipped people are counted
  by code.
- `MODULE_RETENTION_DAYS=<module>:<days>,...` (none): runs the module's
  optional `purge` hook as the module's role (see [Module
  framework](modules.md)); startup refuses a module without a hook.
- `JOB_RETENTION_DAYS` (7, never off): the daily job deletes finished
  `bosco_jobs` rows (state `done` or `failed`, by `finished_at`) older than
  it, whatever their payload (payloads name person ids); pending and active
  rows are kept, so a disabled module's work waits for it.

Each enabled category appends one audit row `purge` (actor null, subject
null, `module` set for a module), with purpose `audit-log deleted=N`,
`departed-people erased=N <code>=M`, `module deleted=N` or `<label>
failed=<code>`. A failed category does not stop the others. Upgrade: an
existing install deletes audit entries older than 365 days unless
`AUDIT_LOG_RETENTION_DAYS=off`.

## Lot 8 decisions (settled 30 Nov 2026)

- Export: started by the person's current manager. It contains what that
  manager can read in clear, core and modules. Encrypted notes the manager
  cannot decrypt are left out.
- Erasure: a manager erases the people they manage, and themselves ("delete
  my account and my data"), refused while they still manage someone (hand
  over first). Attachment history rows naming them as manager are deleted.
  Erasure also reaches disabled modules. The `core.manager_key` row
  (foreign key in RESTRICT, kept on purpose) is deleted explicitly.
- Erasing a manager does not delete their 1:1s: they are re-encrypted for the
  person's current manager and stay archived (done: see "Note handover").
- Retention, in `.env`, applied by a daily purge: audit log (365 days by
  default); people with neither manager nor account, erased whole after N
  days (off by default); a `purge` hook per module with one setting per
  module (off by default); finished jobs 7 days, never off. Delivered, see
  above.
- Disabling a module keeps its schema and data; deleting that data belongs to
  lot 8 erasure.
