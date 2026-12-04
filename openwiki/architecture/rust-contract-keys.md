---
type: subsystem
title: "Manager keys and master key rotation in Rust (bosco-contract, bosco-core)"
description: Lot R4 step 5 without routes - the ManagerKeys service in bosco-contract (status, create, encrypt/decrypt for a ManagerContext), the core-only master key startup check and rotation in bosco-core, the bosco-api rotate-master-key subcommand, and the error-to-HTTP table the route PR must implement.
tags: [rust, crypto, contract, migration]
sources:
  - resource: repo://crates/bosco-contract/src/keys.rs
  - resource: repo://crates/bosco-core/src/master_key.rs
  - resource: repo://crates/bosco-core/src/key_rotation.rs
  - resource: repo://crates/bosco-core/tests/manager_keys.rs
  - resource: repo://crates/bosco-api/src/rotate_master_key.rs
  - resource: repo://apps/api/src/crypto/manager-keys.service.ts
  - resource: repo://apps/api/src/crypto/master-key-rotation.ts
  - resource: repo://apps/api/src/crypto/master-key-state.filter.ts
  - resource: repo://apps/api/src/crypto/rotate-master-key.command.ts
---

# Manager keys and master key rotation in Rust

Port of `apps/api/src/crypto/` (see [encryption](encryption.md)), on top of `bosco-crypto`
(format v3) and `bosco-db::manager_keys`. What a module uses (a manager's data key, encrypt and
decrypt for a manager) is in `bosco-contract`; the master key operations are core-only, in
[`bosco-core`](rust-core.md), which module crates cannot depend on. No HTTP route yet: `GET` and
`POST /api/manager-key` and the master key state filter come with the route PR, once the
session extractor has landed. The OpenAPI document is unchanged.

## What exists

- `bosco_core::load_master_key(pool, path)`: `None` without `BOSCO_MASTER_KEY_FILE`; a file that is
  unreadable or malformed, or a key whose fingerprint is not the stored one, refuses startup
  (`MasterKeyStartupError`), as Nest's `loadConfiguredMasterKey` plus
  `assertMasterKeyMatchesState`. No stored state yet accepts any key.
- `bosco_contract::ManagerKeys`, built by `bosco_core::manager_keys(pool, Option<MasterKey>)` only (`ManagerKeys::new` takes a core-only grant, see [bosco-core](rust-core.md)): `status`, `create`, `encrypt_for`,
  `decrypt_for`, each taking a `ManagerContext` (so only a signed-in manager, never a request
  id, names the owner). Keys stay in `bosco-crypto`'s `MasterKey` and `Plaintext` holders: no
  `Debug`, `Clone` or `Serialize`, zeroed on drop.
- `bosco_core::rotate_master_key(pool, old, new, batch_size)`: Nest's algorithm, same order (sample check,
  fingerprint switch, batches of `DEFAULT_ROTATION_BATCH_SIZE` = 100 in manager order with a
  compare-and-swap per key, finish). Resumable; returns `{ rewrapped, already_current }`.
- `bosco-api rotate-master-key --old-key-file <path> --new-key-file <path> [--batch-size <n>]`:
  same output lines and exit codes as `pnpm rotate-master-key` (0 done, 1 failed, 2 bad
  usage); reads `DATABASE_URL` from the process, then from `./.env`. It reaches the database
  through `bosco_core::rotate_master_key_at` only.

## Error mapping for the route PR

`KeyError` (from `ManagerKeys`). Bodies are Nest's: its built-in exceptions for 409 and 501,
`MasterKeyStateFilter` for 503. `MASTER_KEY_RETRY_AFTER_SECONDS` = 5.

| Variant | Status | Body | Retry-After |
|---|---|---|---|
| `NoMasterKey` | 501 | `{statusCode: 501, message: NO_MASTER_KEY, error: "Not Implemented"}` | no |
| `KeyExists` | 409 | `{statusCode: 409, message: KEY_EXISTS, error: "Conflict"}` | no |
| `NoManagerKey` | 409 | `{statusCode: 409, message: NO_MANAGER_KEY, error: "Conflict"}` | no |
| `MasterKeyBusy` | 503 | `{statusCode: 503, code: "master_key_busy", message}` | `5` |
| `MasterKeyMismatch` | 503 | `{statusCode: 503, code: "master_key_mismatch", message}` | `5` |
| `Crypto`, `Query` | 500 | `{statusCode: 500, message: "Internal server error"}` | no |

`message` is the variant's `Display`, Nest's text word for word; `KeyError::code()` gives the
503 code. Nest logs the mismatch as an error once per process, then as a warning; busy is a
warning. `NO_MANAGER_KEY` only arises from encrypt/decrypt, which have no route.

## Tests

`crates/bosco-core/tests/manager_keys.rs` (it reuses `bosco-contract`'s `tests/common`), throwaway database on the compose Postgres:
startup refusals, NO_MASTER_KEY / KEY_EXISTS / NO_MANAGER_KEY, concurrent first creations,
busy during an unfinished rotation and mismatch for a rotated-away key, rotation resume and
wrong files. Cross-implementation: the R0 vector `decrypt/opens-utf8-note` (a TS-wrapped key
and TS ciphertext) opens through `ManagerKeys`; a Rust-made key and ciphertext, and the TS key
after a Rust rotation, open in `@bosco/crypto` run from source through tsx (needs
`pnpm install`). The command's exit codes 2 and 1 are unit tests in `rotate_master_key.rs`.
