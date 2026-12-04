---
type: subsystem
title: "Manager keys and master key rotation in Rust (bosco-contract, bosco-core)"
description: Lot R4 step 5 - the ManagerKeys service in bosco-contract (status, create, encrypt/decrypt for a ManagerContext), the core-only master key startup check and rotation in bosco-core, the bosco-api rotate-master-key subcommand, the error-to-HTTP table bosco-api implements, and the runbook for a rotation stuck on an unopenable key.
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
  - id: openwiki-source-04a6f178e08f3579f3e63a00
    resource: repo://crates/bosco-api/src/error.rs
  - id: openwiki-source-488b30e48657e3b8a29f5ac5
    resource: repo://crates/bosco-core/src/lib.rs
verified:
  - by: openwiki/0.4.3
    at: 2026-12-04T20:09:48.950Z
---

# Manager keys and master key rotation in Rust

Port of `apps/api/src/crypto/` (see [encryption](encryption.md)), on top of `bosco-crypto`
(format v3) and `bosco-db::manager_keys`. What a module uses (a manager's data key, encrypt and
decrypt for a manager) is in `bosco-contract`; the master key operations are core-only, in
[`bosco-core`](rust-core.md), which module crates cannot depend on. `GET` and
`POST /api/manager-key` and the master key state filter are served by `bosco-api` (see
[Rust API](rust-api.md), Manager key routes), with the mapping below.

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

## Error mapping (bosco-api `error.rs`)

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

## Runbook: rotation stuck on a key that opens under neither file

Symptom: a rerun of `rotate-master-key` (Rust or `pnpm crypto:rotate-master-key`, same files)
exits 1 on the same row every time, with
`cannot rewrap the key of manager <uuid>: it opens under neither key file`. The fingerprint
switch already happened (`core.master_key_state.rotating` is true), so key creation answers
503 `master_key_busy` until the run finishes. When it fails on the very first run, before the
switch, the old key file is simply wrong: use the right one.

1. Find the row: the `<uuid>` in the message is the manager's person id,
   `core.manager_key.manager_person_id`. Keep every API instance stopped.
2. Fix that one key, either way:
   - restore it from a database backup: copy that manager's `wrapped_key` from a dump taken
     after their key was created and before the damage, under the old or the new key file
     (an older dump may hold another data key, or a key under an earlier master key: then
     the rerun fails on the row again, or their newer ciphertexts no longer open), and
     `UPDATE core.manager_key SET wrapped_key = ... WHERE manager_person_id = '<uuid>'`;
   - or, if the manager accepts losing every private data encrypted for them, delete that one
     key: `DELETE FROM core.manager_key WHERE manager_person_id = '<uuid>'`. Their existing
     ciphertexts no longer open; they create a new key on next use.
3. Clear `rotating` by rerunning the command with the same old and new files: it resumes,
   rewraps the rest and clears the flag itself. Do not reset the flag by hand: a key still
   under the old master key would then fail every encrypt and decrypt.
4. Point `BOSCO_MASTER_KEY_FILE` at the new file and restart.

The operator docs (`docs/crypto-envelope.en.md` and `.fr.md`, Rotating the master key) carry
the same procedure.

## Tests

`crates/bosco-core/tests/manager_keys.rs` (it reuses `bosco-contract`'s `tests/common`), throwaway database on the compose Postgres:
startup refusals, NO_MASTER_KEY / KEY_EXISTS / NO_MANAGER_KEY, concurrent first creations,
busy during an unfinished rotation and mismatch for a rotated-away key, rotation resume and
wrong files. Cross-implementation: the R0 vector `decrypt/opens-utf8-note` (a TS-wrapped key
and TS ciphertext) opens through `ManagerKeys`; a Rust-made key and ciphertext, and the TS key
after a Rust rotation, open in `@bosco/crypto` run from source through tsx (needs
`pnpm install`). The command's exit codes 2 and 1 are unit tests in `rotate_master_key.rs`.
