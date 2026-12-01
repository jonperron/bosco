---
type: architecture
title: GDPR and audit (lot 8)
description: The core audit log of access to private data (core.audit_log), how the core contract writes it on every module decryption, and the lot 8 decisions on GDPR export, erasure and retention that later subtasks implement.
tags: [architecture, gdpr, audit, privacy, postgres, modules]
sources:
  - resource: repo://packages/db/src/schema.ts
  - resource: repo://packages/db/src/audit-log.ts
  - resource: repo://packages/db/src/person-erase.ts
  - resource: repo://apps/api/src/gdpr/person-erase.service.ts
  - resource: repo://packages/db/migrations/0008_audit_log.sql
  - resource: repo://apps/api/src/modules/core-contract.ts
  - resource: repo://packages/db/test/audit-log.integration.test.ts
  - resource: repo://apps/api/test/modules/core-contract-audit.integration.test.ts
---

# GDPR and audit (lot 8)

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
  builds the CHECK. Today it holds `decrypt`, `export` and `erase` (migrations 0009, 0010);
  the retention subtask adds `purge` by adding the value to the array and running
  `pnpm db:generate`, which writes a plain migration redefining the CHECK.
- No foreign key on either person id, on purpose: an audit row outlives the
  erasure of the person it names. Only the retention purge removes rows.
- Index `audit_log_occurred_at_index` on `occurred_at` serves that purge.
- Append-only: `appendAuditEntry(db, entry)` in `@bosco/db` is the only
  writer. There is no update or delete function, and no HTTP route reads the
  log (audit dashboards are out of scope in v0).

## Decrypt audit in the core contract

`buildCoreContract` (`apps/api/src/modules/core-contract.ts`) is the only way
a module decrypts. Its `decrypt`:

1. decrypts for the session manager under the module-bound purpose;
2. appends `{ actor: session manager, action: 'decrypt', module: <name>,
   purpose: <module's purpose> }`;
3. only then returns the plaintext.

In an event or job handler, the contract's manager is the one the core
recorded when it queued the work, so that manager is the actor.

The core writes the row, so a module cannot skip it. If the write fails, the
plaintext is zeroed, only the driver error code is logged, and the module gets
a `ServiceUnavailableException` (503) with a fixed message: no access without
a trace. A decryption that fails writes nothing. `subject_person_id` stays
null for decrypt rows: the contract does not know whom a ciphertext is about.

Tests: `packages/db/test/audit-log.integration.test.ts` (append, closed set,
rows kept after the person is deleted) and
`apps/api/test/modules/core-contract-audit.integration.test.ts` (row on
decrypt, none on a failed decrypt, decrypt refused when the insert fails).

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
person) before the file is sent. Not done yet: `pgboss.job` rows in the
export, retention, export hook timeouts.

## Erasure of one person

`DELETE /api/people/:id` (204): allowed for the person's current manager, or
the person themselves ("delete my account and data"). Answers:

- 404 for anyone else (as the people routes); 403 without the app's Origin;
- 409 `still_manages` while the erased person currently manages anyone (on
  self-erasure, and when their own manager erases them: hand over first);
- 503 `erasure_incomplete` when a module fails or exceeds its 5 s bound (the
  core is untouched; a retry completes); 503 `people_writes_busy`; 429 write
  limit.

Order and atomicity:

1. One core transaction takes the people lock and checks rights.
2. Every module compiled into the image, enabled or disabled (skipped when
   its role or schema was never set up), runs its `gdprErase` hook as its
   own Postgres role on its own connection, statements and lock waits
   bounded at 5 s (see [Module framework](modules.md)).
3. The core deletes: teams the person owns with all their memberships, the
   person's memberships, every manager attachment naming them (as person or
   as manager; history rows of other people naming them as manager are
   deleted, no tombstone), their `core.manager_key` row (the RESTRICT key is
   kept on purpose and deleted explicitly), their account (sessions
   cascade), then the person.
4. An `erase` audit row (actor the manager, subject the person; on
   self-erasure the actor is the subject).

Current limit: erasing a manager deletes their 1:1s (example-notes and
career); a follow-up will re-encrypt them for the person's current manager
and keep them archived, and will then refuse erasure (409) while a person
those notes are about has no current manager. Planned, not done.

A module failure rolls the core back; modules that already ran stay erased.
Each erase is idempotent, so a retry completes. Audit rows are not deleted
(no foreign key): the ids stay in the log until the retention purge.
Self-erasure ends every session and clears the session cookie. The web app
offers erasure as an "Erase" button per person (behind a confirm step) and,
in Google mode only, "Delete my account and data" in the account area;
local mode does not offer self-deletion.

Not done yet: `pgboss.job` rows naming the manager are not erased, and
retention. A concurrent note write racing an erasure can leave an orphan
note, because module writes do not take the people lock.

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
  person's current manager and stay archived (planned: today they are
  deleted).
- Retention, in `.env`, applied by a daily purge: audit log (365 days by
  default); people with neither manager nor account, erased whole after N
  days (off by default); a `purge` hook per module with one setting per
  module (off by default).
- Disabling a module keeps its schema and data; deleting that data belongs to
  lot 8 erasure.
