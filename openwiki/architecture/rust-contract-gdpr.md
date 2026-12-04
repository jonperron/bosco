---
type: subsystem
title: "GDPR core in Rust (bosco-contract)"
description: The GDPR service layer of the Rust migration (lot R4 step 6) - person export in Nest's exact JSON shape, erasure with its refusals, the retention purge logic, the module seam left for R5, and the error-to-status table the route PR implements.
tags: [rust, gdpr, contract, migration]
sources:
  - resource: repo://crates/bosco-contract/src/gdpr/mod.rs
  - resource: repo://crates/bosco-contract/src/gdpr/export.rs
  - resource: repo://crates/bosco-core/src/retention.rs
  - resource: repo://crates/bosco-core/src/lib.rs
  - resource: repo://crates/bosco-contract/tests/gdpr.rs
  - resource: repo://crates/bosco-core/tests/gdpr_erase.rs
  - resource: repo://crates/bosco-contract/tests/gdpr_baseline.rs
  - resource: repo://apps/api/src/gdpr/person-export.service.ts
  - resource: repo://apps/api/src/gdpr/person-erase.service.ts
  - resource: repo://apps/api/src/gdpr/retention.service.ts
---

# GDPR core in Rust (bosco-contract)

`crates/bosco-contract/src/gdpr/` ports the services of `apps/api/src/gdpr/`
(lot R4 step 6). It is a service layer only; the export route is
`bosco-api`'s `src/gdpr.rs` (see [Rust API crate](rust-api.md), GDPR export).
The queries are `bosco-db`'s (`person_export`, `person_erase`, `audit_log`,
`access::current_manager_of`); no new query. See [GDPR and audit](gdpr.md)
for the behaviour itself.

Export is open to any crate holding a `GdprSubject`. Erasure is core-only:
`GdprService::erase` and `GdprService::erase_departed` take a `bosco-db`
`CoreGrant`, which a module crate cannot build, and the retention purge
(`RetentionService`, which erases across every manager with no rights
proof) lives in `bosco-core` (`crates/bosco-core/src/retention.rs`). The
ways in are `bosco_core::erase_person` and `bosco_core::RetentionService`;
see [core-only operations](rust-core.md).

## Subject and rights

`GdprSubject` is whom an export or erasure is about, with its proof:
`Myself(ManagerContext)` (a manager about themselves) or
`Managed(Managed<PersonId>)` (a person they manage now). Both come only from
`RightsService`, so a service call without a rights check does not compile.
`GdprSubject::resolve(rights, manager, person)` picks one for a path id; its
`RightsError::NotFound` is Nest's 404 `NOT_MANAGED`. The `bosco-db` functions
check again under their snapshot or the people lock, so a handover since the
proof gives `GdprError::NotManaged` (also 404).

## Export

`GdprService::export(&subject, modules)` reads the core rows in one
snapshot, calls the module step, appends the `export` audit entry (actor the
manager, subject the person), and only then answers the `PersonExport`
document. `PersonExport` serialises as Nest's `PersonExportResponse`: the
same camelCase keys in the same order, uuids as lowercase strings, times as
`Date.toISOString()` (UTC, milliseconds, `Z`; Postgres' microseconds are
dropped as Nest's `Date` drops them).

`tests/gdpr_baseline.rs` seeds a throwaway database with the Nest seed,
exports seed person 4 as the seeded manager, passes the baseline's `modules`
through the module seam, and compares the whole document with
`baseline/gdpr-export-demo.json` (run times normalised as in Nest's test):
no difference. The core part is also compared as pretty-printed text, so the
key order inside every section is checked too.

`modules` is a `serde_json::Map`, which sorts its keys (the workspace does
not enable `preserve_order`); Nest writes them in the enabled-modules order.
Both are alphabetical today (`career`, `example-notes`).

## Erasure

`bosco_core::erase_person(gdpr, rights, subject, before_core)`, which calls
`GdprService::erase(subject, rights, before_core, grant)`:

1. In local mode (`rights` built by `bosco_core::local_rights`) the local
   manager is never erased (`LocalSelfErasure`), since the install would lose
   its manager (#100). The erasure reads the local manager from `rights`
   itself, never from the caller; a Google-mode `RightsService` has none. If
   the local account cannot be read (conflict, unlinked) the guard fails
   closed with `LocalSelfErasure`; lock and query failures keep their variants.
   On a cold cache, reading it runs the idempotent local account upsert,
   before the people lock.
2. `bosco-db`'s `begin_person_erasure` takes the people lock and checks:
   `NotManaged`, then `StillManages`.
3. The module step runs under the lock. Its error drops the checked erasure:
   the core rolls back, the people lock goes, the error comes out unchanged.
4. `erase_core` deletes the core rows and appends the `erase` audit entry in
   the same transaction, then commits.

`ErasureStep::note_owners(subjects)` is the core half of the 1:1 note
handover: the current manager of each person the erased manager's notes are
about, or `SubjectUnmanaged` if one has none. The key check
(`notes_owner_no_key`, `NO_MASTER_KEY`) and the re-encryption belong to the
key service and R5. It hangs off the `ErasureStep` the erase closure gets,
which only an erasure past its rights checks builds, so asking who manages
a person needs no other proof.

## Module seam (R5)

The modules' GDPR hooks belong to R5's `Module` trait, not built here. Each
service takes the module step as a closure. Export's gets a `GdprCall {
actor, person }`; erase's gets an `ErasureStep` (its `call()`, and
`note_owners`). `actor` is `None` for the retention purge.

- export: returns the `modules` section, by module name;
- erase: runs Nest's `beforeCore` (note handover, then every compiled-in
  module's erase, enabled or not); R5 maps a module failure to
  `ErasureIncomplete` and `note_owners`' refusal passes through;
- retention: the same erase step for each departed person.

The erasure bounds the whole step with `tokio::time::timeout`
(`MODULE_ERASE_TIMEOUT`, 30 s), since the people lock is held meanwhile: past
it the step is dropped, the erasure answers `ErasureIncomplete`, its
transaction rolls back and the lock goes (Nest bounds each statement instead:
`MODULE_ERASE_TIMEOUT_MS`, 5 s on each module connection). The
`test-support` feature, enabled only by the crate's own dev-dependency, lets
the tests shorten it (`GdprService::with_module_erase_timeout`; `bosco-core`'s
dev-dependency enables it too, for the erase tests).

Until R5, callers pass a no-op. What R5's erase step must keep, as Nest does:

- every module erase idempotent: modules run on their own connections, so a
  core failure after them leaves them erased, and a retry runs them again;
- erasing a manager drops their key, so their 1:1 notes are lost unless the
  handover ran: the erase route must not be wired before the handover is.

## Retention

`bosco_core::RetentionService::purge(now, settings, erase_modules)` ports
`RetentionService.purge`: audit entries older than `audit_log_days`, then
people departed for `departed_people_days` (erased whole through the GDPR
erasure with no actor). Each category that is on appends one `purge` audit
entry with no actor and counts only (`audit-log deleted=N`,
`departed-people erased=N not_departed=M ...`, or `<category> failed=<code>`),
even when nothing was deleted. A category's failure is recorded and the
others still run; the run then answers `RetentionFailed`. Only
`not_departed` is an expected skip. A day count past the calendar's range
falls back to the Unix epoch (Postgres cannot store `time`'s minimum date),
so it deletes nothing.

Scheduling: Nest runs the purge as a pg-boss daily job
(`ModuleJobs.daily('retention-purge')`, cron, `retryLimit: 0`). The Rust
schedule comes with the job queue (lot R6). Not ported yet: the per-module
purge categories (`MODULE_RETENTION_DAYS`), which come with R5's `Module`
trait.

## Error mapping for the routes

R4's GDPR routes port the export only (`GET /api/people/:id/export`, the
subject being the manager or a person they manage). The Rust erase route
(`DELETE /api/people/:id`) is not wired in R4: it moves to R5 with the module
handover (the note handover and the modules' erase), since erasing a manager
without it loses their 1:1 notes.

The export route maps `NotManaged` (and `resolve`'s `RightsError::NotFound`) to the 404
below and every other variant to a logged 500. The R5 erase route
calls `bosco_core::erase_person` with the request's `GdprSubject`, the app's
`RightsService` (`AuthState`'s single service, local or Google as built at
startup; never a fresh `RightsService::new`, which would skip local mode's guard) and the module step
(note handover, then the modules' erase), and maps each `GdprError` variant to Nest's status and body
`{ statusCode, code, message }`, through an exhaustive `match`:

| Variant / source | Status | `code` | `message` (Nest constant) |
| --- | --- | --- | --- |
| `RightsError::NotFound` from `resolve`, `GdprError::NotManaged` | 404 | none (Nest's `NotFoundException` body: `error: "Not Found"`) | `NOT_MANAGED`: "No such person among the people you manage." |
| `StillManages` | 409 | `still_manages` | `STILL_MANAGES` |
| `LocalSelfErasure` | 409 | `local_self_erasure` | `LOCAL_SELF_ERASURE` |
| `SubjectUnmanaged` | 409 | `notes_subject_unmanaged` | `SUBJECT_UNMANAGED` |
| `ErasureIncomplete` | 503 | `erasure_incomplete` | `ERASURE_INCOMPLETE` |
| `PeopleWritesBusy` | 503, `Retry-After: 5` | `people_writes_busy` | "Another people write is in progress; try again shortly." |
| `NotDeparted` | never on a route (retention only) | `not_departed` | - |
| `Access`, `Database` | 500 | none | Nest's generic body; log `code()` only, never the error's `Display` |

Still to add with the key service and R5 (Nest answers them on the erase
route): 409 `notes_owner_no_key` (`OWNER_NO_KEY`) and 501 `NO_MASTER_KEY`.
The 401/403/429 of the session and write limiter come from the extractor.
`GdprError::code()` gives these codes (or the Postgres code, else `error`)
for the logs and the purge's audit entries; never a message, which may quote
personal data.

## Tests

Both run against the compose Postgres (throwaway database, non-forced drop).
`bosco-contract`'s `tests/gdpr.rs`: export by the current manager (module
section, one audit entry, key order), self export, refusal for
previous/other/N+2, a proof gone stale by a handover, a failing module export
writing no audit entry. `bosco-core`'s `tests/gdpr_erase.rs` (it reuses
`bosco-contract`'s `tests/common`): a stale proof erasing nothing, erasure
with its audit entry, and a passing and a failing case for `StillManages`,
`LocalSelfErasure` (local rights refuse the local manager and still erase
their reports; Google rights let a manager erase themselves; an unreadable
local account refuses every erasure),
`ErasureIncomplete` and `SubjectUnmanaged`, a module step past the
(shortened) timeout keeping the core and releasing the lock; retention
erasing the departed with its purge entries and idempotence, a failing
departed erasure failing the run, a `not_departed` skip that does not, and a
day count out of range.

```bash
DATABASE_URL=postgres://bosco:bosco@127.0.0.1:<port>/bosco \
  cargo test -p bosco-contract --test gdpr --test gdpr_baseline
DATABASE_URL=postgres://bosco:bosco@127.0.0.1:<port>/bosco \
  cargo test -p bosco-core --test gdpr_erase
```

`gdpr_baseline` also needs `pnpm install` (it runs the Nest seed).
