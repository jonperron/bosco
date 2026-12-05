---
type: subsystem
title: "Rights core in Rust (bosco-contract)"
description: The bosco-contract crate of the Rust migration (lot R4 step 3) - the signed-in ManagerContext, the Managed and ManagerOf proof types only RightsService can build, how RightsService decides on top of bosco-db with Nest's semantics, the compile-fail tests, and how to run the rights matrix.
tags: [rust, rights, contract, migration]
sources:
  - resource: repo://crates/bosco-contract/src/lib.rs
  - resource: repo://crates/bosco-contract/src/proofs.rs
  - resource: repo://crates/bosco-contract/src/rights.rs
  - resource: repo://crates/bosco-contract/tests/rights_matrix.rs
  - resource: repo://apps/api/test/rights/rights-matrix.integration.test.ts
verified:
  - by: openwiki/0.4.3
    at: 2026-12-05T17:14:03.461Z
generated: { by: "claude-code", at: "2026-12-05T17:14:03.461Z" }
---

# Rights core in Rust (bosco-contract)

`crates/bosco-contract` is the Rust port of the removed Nest API's rights
(lot R4 step 3 of the Rust migration). It is a service layer only: no route.
The axum extractor that yields a `ManagerContext` (`Manager`) lives in
`bosco-api` (see [Rust API crate](rust-api.md), Sessions).

## Proof types

Ids a request names are plain values: `PersonId(Uuid)` and `TeamId(Uuid)`.
Naming a person proves nothing. The proofs are different:

| Type | Proves | Nest equivalent |
| --- | --- | --- |
| `ManagerContext` | a valid session whose account is linked to a person (the signed-in manager) | `SessionGuard` + `ManagerGuard`, `@ManagerId()` |
| `Managed<PersonId>` | the manager's open attachment names the person | `isManagedBy` in the services |
| `ManagerOf<TeamId>` | the team's `manager_person_id` is the manager | `isTeamOwner` / `findOwnedTeam` |
| `ArchivedOneOnOneRead` | the manager may read the archived 1:1 notes an author wrote about a person | `canReadArchivedOneOnOne` |

Their fields are private, they have no public constructor, no `Deserialize`
(the crate uses serde only to serialise the GDPR export document; no proof
derives `Serialize` or `Deserialize`) and no `Clone` (except `ManagerContext`):
a proof answers for the check it came from and is not kept for later
requests. Each proof carries the manager it was checked for, so a service
never pairs one manager's proof with another's context.

A proof is a snapshot of one check, not a lock: a handover can land between
the check and a write. Writes keep going through the `bosco-db` functions
that filter on the manager under the people-writes lock (for example
`update_managed_person`), called with the proof's `manager()` and
`subject()`. The crate docs hold
`compile_fail` doctests (struct literals, the `pub(crate)` constructors,
`.clone()` on a proof) next to a passing doctest that uses the same names,
so the forging line is the only error. Stable rustdoc does not check the
error codes written on them.

## How rights are decided

`RightsService::new(pool, one_on_one_sharing)` takes the pool and the
install's `ONE_ON_ONE_SHARING` setting. Every decision reads the attachment
tables through `bosco-db` (`access::is_managed_by`, `access::was_manager_of`,
`access::is_team_owner`); no new query.

- `manager_for_session(token)`: the only way to a `ManagerContext`. It looks
  the session up (`sessions::find_session`, age limit
  `SESSION_LIFETIME_SECONDS` = 1 h, as Nest's `findAccount`), so no caller can
  name the manager. `RightsError::NoSession` (Nest: 401) for an unknown or
  expired token, `RightsError::Unlinked` (403) when the account has no person.
- `local_manager()`: local mode's one manager (`local_manager_identity()`:
  subject `local`, `manager@localhost`), created if missing, then its person
  cached. Only a service built with `RightsService::local(pool, sharing, grant)`
  has one, and the `bosco_db::accounts::CoreGrant` it takes keeps it core-only:
  `bosco-api` calls `bosco_core::local_rights(pool, sharing)` (see
  [bosco-core](rust-core.md)); `RightsService::new` (Google mode) answers `RightsError::NoSession`.
  `bosco-api` calls it only after its own-loopback-origin check; there is no
  public `ManagerContext` constructor. `RightsError::Account` carries an
  upsert failure (a 500 at the edge).
- `managed(&ManagerContext, PersonId)`: only the current manager. A past
  manager, the manager's own manager (N+2) and anyone else get
  `RightsError::NotFound` (Nest: 404, never revealing that the person exists).
- `manager_of(&ManagerContext, TeamId)`: only the owner; a team with no owner
  belongs to no one.
- `archived_one_on_one(&ManagerContext, ArchivedOneOnOne { author, person })`:
  the author always; with sharing on, also the person's current manager when
  the author managed the person in an ended attachment; no one else. Otherwise
  `RightsError::NotFound`, so a probe cannot tell an unreadable note from no
  note. Author and person come from the stored note, never from the request.

## The rights matrix

`crates/bosco-contract/tests/rights_matrix.rs` ports
`apps/api/test/rights/rights-matrix.integration.test.ts` (now part of the
black-box suite) at the service level:
each row asks `RightsService` the decision its Nest route takes and is named
`actor x route -> nest status`; every flipped row is listed in the failure,
not only the first one.

| Table | Nest rows | Rust rows |
| --- | --- | --- |
| person routes (5 actors x 6 routes) | 30 | 30 |
| no session x import -> 401 | 1 | 1 (unknown token -> `NoSession`) |
| expired, aged-out (over 1 h) or ended session -> 401 | 0 | 3 (added; pins the age limit) |
| unknown person, unknown team, own manager -> 404 | 0 | 3 (added) |
| team routes (5 actors x 6 routes) | 30 | 30 |
| team extras (previous's own team, handover ends membership) | 2 | 2 |
| archived 1:1 (4 readers x sharing on/off) | 8 | 8 |
| 1:1 author who never managed the target | 1 | 1 |
| 1:1 previous reads the current manager's note | 0 | 1 (added) |
| 1:1 sharing off by default (config) | 1 | deferred (config parsing, `bosco-api`) |

Run it against the compose Postgres (each test makes a throwaway database,
dropped without FORCE):

```bash
SQLX_OFFLINE=true DATABASE_URL=postgres://bosco:bosco@localhost:5432/bosco \
  cargo test --locked -p bosco-contract
```

`SQLX_OFFLINE=true` keeps `bosco-db`'s `query!` macros on the committed
`.sqlx/` cache when `DATABASE_URL` points at a database that is not migrated.
Turbo's `pnpm test` runs only the unit and doc tests; CI's rust job runs the
matrix through `cargo test --workspace`.

## Dependency on bosco-db (temporary)

What `bosco-api` needs of `bosco-db` (`connect`, `migrate`, `DbError`,
`DriverError`, the `accounts` and `sessions` modules, `is_module_name`) is
re-exported by [`bosco-core`](rust-core.md), not by this crate, so a crate that
depends on `bosco-contract` alone cannot create sessions or accounts. `deny.toml`
lets only `bosco-contract` and `bosco-core` depend on `bosco-db`
(`wrappers = ["bosco-contract", "bosco-core"]`), so `bosco-api` cannot reach it directly.

The crate depends on `bosco-db` for now. Lot R5 splits the module-facing part
(the proofs and the contract modules see) from the part that queries the
database, so module crates never depend on `bosco-db`; the `cargo-deny` ban
above already refuses such a dependency. Until then no module crate depends on `bosco-contract`.
