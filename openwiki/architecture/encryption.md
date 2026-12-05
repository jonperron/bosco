---
type: subsystem
title: "Encryption: manager keys and the master key"
description: How @bosco/crypto encrypts a manager's private data with one data key per manager wrapped by the installation master key, how the API stores and uses those keys, how modules encrypt through the core contract, and how the master key is checked, rotated and backed up.
tags: [encryption, crypto, libsodium, master-key, gdpr, modules]
sources:
  - id: openwiki-source-ff5b821706f9de5b84c600da
    resource: repo://apps/api/src/crypto/master-key-rotation.ts
  - id: openwiki-source-bb5977ed53126f2ce7bb6085
    resource: repo://apps/api/src/crypto/master-key.ts
  - id: openwiki-source-ac07cae48b06bdae0960d54e
    resource: repo://apps/api/src/main.ts
  - id: openwiki-source-992145e3e362862d45cb120b
    resource: repo://apps/api/src/modules/core-contract.ts
  - id: openwiki-source-4c2e959c970043487f2eb5e9
    resource: repo://apps/api/test/crypto/no-master-key.integration.test.ts
  - id: openwiki-source-1c675bc2a8f05d76fc61914f
    resource: repo://apps/api/test/modules/core-contract.test.ts
  - id: openwiki-source-3556dc9b9e16b8402f84e516
    resource: repo://docs/crypto-envelope.en.md
  - id: openwiki-source-d7616c767a5f46d71760689e
    resource: repo://packages/crypto/src/envelope.ts
  - id: openwiki-source-825ead3eec6076442151ec66
    resource: repo://packages/crypto/src/format.ts
  - id: openwiki-source-37dc8f8b3ad07ae2323eab15
    resource: repo://packages/crypto/src/master-key-file.ts
  - id: openwiki-source-e1aaed0063fb5076745272db
    resource: repo://packages/db/migrations/0007_drop_recovery_key.sql
  - id: openwiki-source-6e03f424aa3845ba0a8da3c9
    resource: repo://packages/db/src/manager-keys.ts
generated: { by: "claude-code", at: "2026-11-30T19:39:39.673Z" }
verified:
  - by: openwiki/0.4.3
    at: 2026-12-05T12:51:12.137Z
---

# Encryption: manager keys and the master key

Private data a manager keeps (one-on-one notes first) is encrypted with a
key that belongs to that manager. Three layers share the work:

| Layer | Owns |
| --- | --- |
| `packages/crypto` (`@bosco/crypto`) | the cryptography only: key generation, wrapping, encrypt/decrypt, rotation, the master key file and its fingerprint |
| `packages/db` (`src/manager-keys.ts`, tables `core.manager_key`, `core.master_key_state`) | storage of the wrapped keys and the master key state, under locks |
| `apps/api` (`src/crypto/`, `src/modules/core-contract.ts`) | loading the master key, the key routes, in-process `encryptFor`/`decryptFor`, the rotation command, and the encrypt/decrypt exposed to modules |

The user guide is `docs/crypto-envelope.en.md` (French:
`crypto-envelope.fr.md`).

## The scheme

- The **installation master key** (32 bytes) wraps one **data key per
  manager**. It never encrypts data itself.
- Data and wrapped keys are sealed with libsodium's XChaCha20-Poly1305 (IETF)
  under a random 24-byte nonce. Every stored value is
  `version || nonce || ciphertext`, with format version **3**.
- The associated data binds the owner id (and, for data, the purpose), so a
  ciphertext moved to another manager or another row fails to decrypt.
- There is **no recovery key** (removed on 2026-11-30, migration
  `0007_drop_recovery_key.sql`). The holder of the master key file can read
  every manager's data, and losing the file without a backup loses it all.
  Backing up the master key file, apart from the database backups, is the
  only recovery path.
- Deleting a manager's wrapped key makes their encrypted data unreadable,
  backups included: the intended mechanism for GDPR deletion (lot 8).

There is no reader for older format versions: no install had shipped when
the format moved to v3, and migration 0007 deletes v2 rows.

## The master key

`loadMasterKeyFromFile` reads the base64 key from the file named by
`BOSCO_MASTER_KEY_FILE` (a file mounted in the container). Unset, the API
runs without encryption: key creation answers 501 and in-process
encrypt/decrypt fail with a clear error. Set to a missing or malformed file,
startup fails.

The database stores a **fingerprint** of the master key in
`core.master_key_state`: a BLAKE2b MAC of a fixed label keyed by the master
key, never the key itself. After migrations, `main.ts` calls
`assertMasterKeyMatchesState`, which refuses to start when the configured
key's fingerprint differs from the stored one (no stored state accepts any
key). Key writes check it too: `insertManagerKey` answers
`MasterKeyMismatchError` (503 `master_key_mismatch`) for another key and
`MasterKeyBusyError` (503 `master_key_busy`) while a rotation is flagged.

## Manager keys in the API

- `GET /api/manager-key` returns `{ hasKey, encryptionAvailable }` for the
  signed-in manager; `POST /api/manager-key` creates their key and answers
  204 with no body, 409 once a key exists (also the losers of concurrent
  first requests). A key is created only on this explicit request.
- `ManagerKeysService.encryptFor` / `decryptFor(managerPersonId, data,
  purpose)` look up the wrapped key and call `@bosco/crypto`; a manager with
  no key gets 409 "no encryption key yet". No HTTP route encrypts or
  decrypts.
- The web Settings page (`#settings`) shows an "Encryption key" panel (status and create).

## Modules encrypt through the core contract

A module never touches keys or key tables. With the `crypto` right in its
manifest, it calls `contract.encrypt(plaintext, purpose)` and
`contract.decrypt(ciphertext, purpose)` (`@bosco/module-sdk`). The core
(`buildCoreContract`) always encrypts for the session's manager, never an id
the module passes, and prefixes the purpose with `module:<name>:`, so one
module cannot decrypt another's data. Errors surface as
`EncryptionNotConfiguredError` or `NoManagerKeyError`; `decrypt` also throws
`NotDecryptableError` when the ciphertext does not open with the manager's
key (key failures still propagate). See
[Module framework](modules.md).

## Master key rotation

A command, not a route: `pnpm crypto:rotate-master-key --old-key-file <old>
--new-key-file <new> [--batch-size <n>]`, run with every API instance
stopped (exit 0 done, 1 failed and resumable, 2 bad usage; it prints counts,
never key material). `rotateMasterKey` checks that a stored key opens under
the old key (or the new one when resuming), switches the stored fingerprint
and sets the `rotating` flag, rewraps the keys in batches of 100 by default
(one transaction per batch, compare-and-swap per row, already-rewrapped keys
skipped), then clears the flag. Swapping the files reverts. Keep the old
key file for as long as database backups taken before the rotation exist,
and back up the new one.

`rotateManagerKey` (a fresh data key per manager, re-encrypting its
ciphertexts) exists in `@bosco/crypto` but is not wired to any command yet.

## Limits

- Zeroing is best effort in JavaScript: strings and copies in the WASM heap
  cannot be wiped.
- Every failure is a `CryptoError` whose message never contains key
  material. `CiphertextNotOpenedError` (a subclass) is raised only by the
  content step of `decrypt`, which tells a ciphertext that does not open
  from a key failure. `UnsupportedFormatError` (also a `CryptoError`, not a
  `CiphertextNotOpenedError`) is raised when the leading format byte is
  missing or names a version this release does not read; the data may be
  intact, so callers must never drop it.

## Tests

- `packages/crypto/test/envelope.test.ts`, `master-key-file.test.ts`: the
  format, tampering, wrong owner or purpose, rotation, file loading.
- `packages/crypto/test/vectors.test.ts`: the committed format v3 test
  vectors; see [Crypto test vectors](crypto-test-vectors.md).
- `apps/api/test/crypto/`: key creation and its answers, startup under a
  mismatched key, running without a master key, rotation and resume.
- `apps/api/test/modules/core-contract.test.ts`: the contract's rights and
  purpose prefixing.
