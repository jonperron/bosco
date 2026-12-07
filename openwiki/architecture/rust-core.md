---
type: subsystem
title: "Core-only operations in Rust (bosco-core)"
description: The bosco-core crate - the master key startup check and rotation, local mode's rights, the OIDC sign-in writes, the GDPR erasure and retention purge, the core database calls of bosco-api, and how a crate depending on bosco-contract alone is kept from them (CoreGrant, compile-fail tests, deny.toml).
tags: [rust, crypto, rights, contract, migration]
sources:
  - resource: repo://crates/bosco-core/src/lib.rs
  - resource: repo://crates/bosco-core/src/master_key.rs
  - resource: repo://crates/bosco-core/src/key_rotation.rs
  - resource: repo://crates/bosco-core/src/sign_in.rs
  - resource: repo://crates/bosco-core/src/retention.rs
  - resource: repo://crates/bosco-contract/src/gdpr/mod.rs
  - resource: repo://crates/bosco-core/Cargo.toml
  - resource: repo://crates/bosco-db/src/accounts.rs
  - resource: repo://crates/bosco-contract/src/rights.rs
  - resource: repo://deny.toml
  - id: openwiki-source-acdfc786894e72a49875b454
    resource: repo://modules/career/Cargo.toml
  - id: openwiki-source-6f3e7051c4fa434757578ceb
    resource: repo://modules/example-notes/Cargo.toml
  - id: openwiki-source-3ff4d9efe1ff139ba1154c25
    resource: repo://modules/tasks/Cargo.toml
generated: { by: "claude-code", at: "2026-12-07T19:16:14.203Z" }
verified:
  - by: openwiki/0.4.3
    at: 2026-12-07T19:16:14.203Z
---

# Core-only operations in Rust (bosco-core)

`bosco-core` holds what `bosco-api` needs and the module crates (lot R5) must not reach.
Module crates depend on `bosco-contract` only; `bosco-core` depends on `bosco-contract`,
`bosco-crypto` and `bosco-db`; `bosco-api` depends on `bosco-core` and `bosco-contract`, never
on `bosco-db`.

## What it holds

- The installation master key: `load_master_key` and `MasterKeyStartupError` (startup check),
  `rotate_master_key`, `rotate_master_key_at` and `MasterKeyRotationError` (rotation, and the
  `rotate-master-key` subcommand), `load_master_key_from_file`. Behaviour and errors are in
  [manager keys](rust-contract-keys.md); they moved here unchanged from `bosco-contract`.
- Local mode's rights: `local_rights(pool, sharing)`, the only way to a
  `RightsService::local` and so to `local_manager()`, which signs in without a session.
- The manager keys service: `manager_keys(pool, master_key)`, the only way to a
  `ManagerKeys` (it holds the master key). `MasterKey` is re-exported from here, not from
  `bosco-contract`.
- The sign-in writes: `sign_in(pool, identity, previous_token)` and `SignInError`. From a
  verified OIDC identity it creates or updates the account, ends the browser's previous
  session and opens a new one, so it is a way to a signed-in manager; the Google callback of
  `bosco-api` calls it. It moved here from `bosco-contract` unchanged. `OidcIdentity` stays
  re-exported by `bosco-contract` (the return type of `local_manager_identity`), but nothing
  there turns one into an account or a session outside the granted `local_manager`.
- The GDPR erasure: `erase_person(gdpr, rights, subject, before_core)`, the only way to
  `GdprService::erase` (it takes a `CoreGrant`). Local mode's guard (the local manager is
  never erased) reads the local manager from `rights`, so no caller can skip it by passing
  `None`. The module step (closure) and `MODULE_ERASE_TIMEOUT` (30 s) are unchanged: R5's
  erase route (`DELETE /api/people/:id`) calls `erase_person` with the app's `RightsService`
  and the module handover as the closure. See [GDPR core](rust-contract-gdpr.md).
- The retention purge: `RetentionService`, `RetentionSettings`, `RetentionFailed`, moved here
  from `bosco-contract` unchanged. It erases departed people across every manager with no
  rights proof, through `GdprService::erase_departed` (also granted). R6's job queue calls
  `RetentionService::purge`.
- The module databases: `module_database(app_connection_string, module)`, a lazy pool as the
  module's own Postgres role, and `set_up_modules(pool, app_connection_string, registered,
  enabled)`, which creates or refreshes the role and schema of each enabled module (and of
  each disabled one set up before) and applies their migrations as their roles, never
  dropping anything.
- The core database calls of `bosco-api`, re-exported from `bosco-db`: `connect`, `migrate`,
  `DbError`, `DriverError`, `accounts`, `sessions`, `is_module_name`. `bosco-contract` no
  longer re-exports them, so a crate on `bosco-contract` alone cannot create a session or an
  account and turn it into a `ManagerContext`.

The GDPR export (`GdprService::export`, `GdprSubject`, `PersonExport`) and the module-seam
types (`ErasureStep`, `GdprCall`, `GdprError`, `MODULE_ERASE_TIMEOUT`) stay in
`bosco-contract`. The manager-key operations a module uses (`ManagerKeys`: status, create, `encrypt_for`,
`decrypt_for`) stay in `bosco-contract`; a module is handed a built `ManagerKeys`.

## How the boundary holds

- `RightsService::local(pool, sharing, grant)`, `ManagerKeys::new(pool, key, grant)`,
  `GdprService::erase` and `GdprService::erase_departed` take a
  `bosco_db::accounts::CoreGrant`. It has no `Default` (inference would build it without
  naming `bosco-db`), only `CoreGrant::issue()`, so only crates allowed to depend on `bosco-db`
  can build one, which leaves `bosco-contract` and `bosco-core`.
- `deny.toml` bans `bosco-db` for every crate except `bosco-contract` and `bosco-core`,
  `bosco-core` for every crate except `bosco-api`, and `bosco-crypto` (which would hand out
  `MasterKey`) for every crate except `bosco-contract`, `bosco-core` and the fuzz harness
  (`wrappers`). So the module crates (`bosco-module-career`, `bosco-module-example-notes`,
  `bosco-module-surveys`, `bosco-module-tasks`, `bosco-module-budget`, and the test-only `bosco-module-fixture`) can depend on `bosco-contract` only, and each module crate may be depended on by
  `bosco-api` alone, so no module reaches another module's tables.
- Compile-fail doctests in `crates/bosco-core/src/lib.rs` show that, with `bosco-contract`
  alone, `RightsService::local` and `ManagerKeys::new` (without a grant, or with
  `Default::default()`), `use bosco_contract::MasterKey`, `rotate_master_key`,
  `rotate_master_key_at`, `load_master_key`, `sign_in`, `use bosco_contract::sessions::...`,
  `use bosco_contract::RetentionService` and `GdprService::erase` without a grant do not
  compile; a passing doctest shows the
  same calls through `bosco-core` do.

## Tests

`cargo test -p bosco-core`: the `same_bytes` unit test, the doctests above, and
`tests/manager_keys.rs` and `tests/gdpr_erase.rs` (moved from `bosco-contract`; both reuse
that crate's `tests/common`), which need the compose Postgres (`DATABASE_URL`) and `pnpm install` for the tsx
cross-implementation check.

## Unsafe code is what the grant relies on

`CoreGrant` is a zero-sized type: code allowed to use `unsafe` could forge one with
`std::mem::transmute(())`. The grant guards against misuse by safe code, not against hostile
code. So every crate under `crates/` and `modules/` must forbid `unsafe`, by inheriting the
workspace lints (`[lints] workspace = true`) or by its own `[lints.rust] unsafe_code = "forbid"`
(the fuzz harness, which has its own workspace). `crates/bosco-core/tests/workspace_lints.rs`
fails CI when a crate does neither, and checks that the root `Cargo.toml` keeps
`unsafe_code = "forbid"`. `deny.toml` adds the dependency side: only `bosco-api` may depend on
`bosco-core`, and only `bosco-contract`, `bosco-core` and the fuzz harness on `bosco-crypto`.
