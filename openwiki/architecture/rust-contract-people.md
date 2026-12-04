---
type: subsystem
title: "People, teams and CSV import in Rust (bosco-contract)"
description: The people and teams services of the Rust migration (lot R4 step 4, service layer) - which proof each operation takes, the Name and Email field rules ported from class-validator, the people CSV reader and its problem codes, and the table from each error variant to the HTTP status, code and Retry-After the route PR must implement.
tags: [rust, people, teams, csv, contract, migration]
sources:
  - resource: repo://crates/bosco-contract/src/people.rs
  - resource: repo://crates/bosco-contract/src/teams.rs
  - resource: repo://crates/bosco-contract/src/people_csv.rs
  - resource: repo://crates/bosco-contract/src/validation.rs
  - resource: repo://crates/bosco-contract/src/module_jobs.rs
  - resource: repo://crates/bosco-contract/tests/module_jobs.rs
  - resource: repo://crates/bosco-contract/tests/people.rs
  - resource: repo://crates/bosco-contract/tests/teams.rs
  - resource: repo://apps/api/src/people/people.service.ts
  - resource: repo://apps/api/src/people/people-csv.ts
  - resource: repo://apps/api/src/teams/teams.service.ts
---

# People, teams and CSV import in Rust (bosco-contract)

Lot R4 step 4 of the Rust migration, service layer only: `PeopleService` and
`TeamsService` in `crates/bosco-contract` port `apps/api/src/people/` and
`apps/api/src/teams/`. `bosco-api` reaches people and teams only through
these services; their routes (people CRUD, teams, import, handover) are in
[the Rust API](rust-api.md).

## Proofs per operation

The proofs are the ones of [the rights core](rust-contract-rights.md).

| Operation | Takes |
| --- | --- |
| `PeopleService::list`, `create`, `import_csv` | `&ManagerContext` |
| `PeopleService::read`, `update` | `&Managed<PersonId>` |
| `PeopleService::hand_over` (inside the caller's transaction) | `&Managed<PersonId>` |
| `TeamsService::list`, `create` | `&ManagerContext` |
| `TeamsService::read`, `rename` | `&ManagerOf<TeamId>` |
| `TeamsService::add_member`, `end_membership` | `&ManagerOf<TeamId>` and `&Managed<PersonId>` |

A proof is a snapshot: every write still goes through the `bosco-db`
function that filters on the proof's manager, so a proof made before a
handover reaches nothing after it (`NotManaged` / `NotMember`; tested).
Two proofs of different managers are refused.

`hand_over` runs in a transaction the caller opens: the caller publishes
the `person.handed-over` module event in it, then commits, as Nest does with
pg-boss. The route does so with `module_jobs::publish_person_handed_over`.

## Module events in pg-boss (until lot R6)

`module_jobs` writes the pg-boss job row itself (user decision, 2026-12-04),
inside the handover's transaction, so the Nest pg-boss workers run it: one
row per enabled module that handles `person.handed-over` (career,
example-notes, in `BOSCO_MODULES` order) on queue `bosco-module.<name>`,
data Nest's `ModuleJob` `{ kind: "event", name, managerId: previous manager,
data: { personId, previousManagerId, newManagerId } }`. The statement is
pg-boss 12.40's own `send` insert (`insertJobs`, notify off), on the parent
`pgboss.job` table, so the queue's options (retry limit 3, delay 5 s with
backoff, retention ten years, deletion) apply as for Nest. No pg-boss schema
or queue (pg-boss never started on the database) fails the publication and
rolls the handover back: with modules enabled, Nest must have started once.
`tests/module_jobs.rs` runs pg-boss's `send` through Node on the same
database and compares every column but the id and the insert times. A
pg-boss upgrade that changes its insert must update this statement. Lot R6
replaces it with the Rust job queue.

## Field rules

`validation::Name` (person display name and team name) and
`validation::Email` exist only once Nest's rules held, so a service cannot
get an unchecked value. `parse` trims as JavaScript's `trim` does (U+FEFF
trimmed, U+0085 kept) and lists every broken rule, as class-validator does:

- `NameRule`: `Empty`, `TooLong` (over 200 UTF-16 code units, as JavaScript
  counts), `ControlCharacter` (`\p{Cc}\p{Cf}\p{Zl}\p{Zp}`, ZWNJ and ZWJ
  allowed), `NoLetterOrNumber`.
- `EmailRule`: `NotEmail` (validator.js `isEmail`, default options),
  `NotAscii` (printable ASCII only), `TooLong` (over 320).

The `isEmail` port covers ASCII only: a non-ASCII email is refused by the
ASCII rule anyway, but it also lists `NotEmail`, which Nest does not. Only
the 400 message list differs, never the decision. The Unicode classes come
from the `regex` crate's tables, Nest's from Node's ICU: a code point
assigned in a newer Unicode version than one of them knows can be judged
differently.

## People CSV

`people_csv` ports `people-csv.ts`: a header naming exactly `display_name`
and `email` (trimmed, any case, any order), at most `MAX_IMPORT_ROWS` (5000)
rows, at most 10000 line breaks (checked before parsing), at most
`PEOPLE_CSV_MAX_BYTES` (1 MiB; also checked by the service), at most 100
problems listed. Codes (`PeopleCsvProblemCode::as_str`): `csv_syntax`,
`empty_file`, `invalid_header`, `too_many_rows`, `field_count`,
`display_name_invalid`, `email_invalid`, `email_duplicate`, `not_managed`
(first foreign row only).

## Error mapping for the routes

Each variant is one Nest answer. `bosco-api`'s `From<PeopleError>` and
`From<TeamsError>` for `ApiError` (`src/error.rs`) are exhaustive matches on
them, shared by every people and teams route, import and handover included. Bodies are Nest's: `{ statusCode, message, error }` for a plain
exception (message = the variant's `Display`), or the body given.

| Variant | Status | Body / code | Retry-After |
| --- | --- | --- | --- |
| `PeopleError::NotManaged` | 404 | message "No such person among the people you manage." | - |
| `PeopleError::EmailTaken` | 409 | message "This email already belongs to another person." | - |
| `PeopleError::LinkedPersonEmail` | 409 | message "This person signs in with an account; their email cannot be changed here." | - |
| `PeopleError::NewManagerNotEligible` | 422 | `{ statusCode, code: "new_manager_not_eligible", message: "No manager who can take over has this email." }` | - |
| `PeopleError::ManagerCycle` | 409 | message "The new manager reports to this person, directly or not." | - |
| `PeopleError::CsvTooLarge` | 413 | `{ statusCode, code: "payload_too_large" }` | - |
| `PeopleError::CsvInvalid { problems }` | 422 | `{ statusCode, code: "people_csv_invalid", problems: [{ line, code }] }` | - |
| `PeopleError::Busy` | 503 | `{ statusCode, code: "people_writes_busy", message }` | `5` |
| `PeopleError::ImportTimeout` | 503 | `{ statusCode, code: "people_import_timeout", message }` | `5` |
| `PeopleError::Database` | 500 | Nest's internal error body | - |
| `TeamsError::NoTeam` | 404 | message "No such team among your teams." | - |
| `TeamsError::NotManaged` | 404 | message "No such person among the people you manage." | - |
| `TeamsError::NotMember` | 404 | message "No such current member in this team among the people you manage." | - |
| `TeamsError::AlreadyMember` | 409 | message "This person is already a member of this team." | - |
| `TeamsError::Busy` | 503 | `{ statusCode, code: "people_writes_busy", message }` | `5` |
| `TeamsError::Database` | 500 | Nest's internal error body | - |

`Retry-After` is `people::PEOPLE_WRITES_RETRY_AFTER_SECONDS`. Left to the
routes: 400 for a body breaking a `NameRule` / `EmailRule` or a malformed
id, 415 `unsupported_media_type` for a non-`text/csv` import, 401, the
Origin check and the write limiter. `RightsError::NotFound` from the proof
step maps per route, to keep Nest's messages: `NO_TEAM` from `manager_of`;
from `managed`, `NOT_MANAGED` on the people routes and on add member, but
`NOT_MEMBER` on end membership. Ask for the team proof before the person
proof, as Nest checks the team first.

## Tests

`cargo test -p bosco-contract` (needs `DATABASE_URL` on the compose
Postgres). Unit tests hold the field rules and the CSV reader, case by case
from the Nest suites; `tests/people.rs` and `tests/teams.rs` run the services
on a throwaway database with the rights fixture, including the busy cases
(an advisory lock or a locked attachment row held by another transaction).
