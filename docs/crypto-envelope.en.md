# Envelope encryption for module authors

> Provisional document — `@bosco/crypto` holds the cryptography only. The
> API stores and uses the manager keys (section "In the API" below); the
> module contract that exposes encrypt/decrypt to modules arrives in lot 7.

bosco is for managers only: collaborators never log in. A manager's private
data (one-on-one notes first) is encrypted with a key that belongs to that
manager. This guide explains the scheme and the API a module uses.

## The scheme

- The **installation master key** (KEK, 32 bytes) wraps one **data key per
  manager**. The master key never encrypts data itself.
- Data is sealed with **XChaCha20-Poly1305** under a random 24-byte nonce.
- The associated data binds the **owner id** and the **purpose**. Put the
  record id in the purpose, for example `one-on-one-note:<id>`: a ciphertext
  moved to another row, or to another manager, then fails to decrypt.
- Every stored value starts with a **format version byte** (currently `2`),
  so later format changes stay readable:
  - wrapped key: `version || nonce || XChaCha20-Poly1305(data key ||
recovery public key)`, bound to the owner id;
  - recovery key: `version || crypto_box_seal(data key || ownerId)`;
  - ciphertext: `version || nonce || XChaCha20-Poly1305(plaintext)`.

## The API

- `generateMasterKey()` returns a fresh 32-byte master key.
- `generateManagerKey(masterKey, ownerId)` creates a recovery key pair for
  the manager and returns `{ wrappedKey, recoveryKey, recoveryPrivateKey }`.
  Store `wrappedKey` and `recoveryKey`. `recoveryPrivateKey` is handed to the
  manager once, then zeroed: never store or log it.
- `encrypt(plaintext, wrappedKey, masterKey, { ownerId, purpose })` and
  `decrypt(ciphertext, wrappedKey, masterKey, { ownerId, purpose })`. The
  caller owns the plaintext `decrypt` returns: zero it with `fill(0)` once
  used.
- `rewrapManagerKey(wrappedKey, ownerId, oldMasterKey, newMasterKey)` rotates
  the master key: the data key is re-wrapped, data is untouched. A key
  already wrapped under the new master key is returned unchanged, so an
  interrupted rotation is resumed by running it again over every manager.
  Keep the old master key file until that run has succeeded.
- `rotateManagerKey(wrappedKey, masterKey, ownerId, items)` rotates a manager
  key: every given `{ ciphertext, purpose }` is decrypted
  and encrypted again under a fresh data key, all or nothing. The new data key is sealed to
  the recovery public key bound in `wrappedKey`, so the manager's recovery
  key keeps working. Store the new
  wrapped key, recovery key and every returned ciphertext in **one
  transaction**.
- `recoverManagerKey(recoveryKey, ownerId, recoveryPrivateKey, masterKey,
verify)`: see below. The caller zeroes the private key afterwards.
- `loadMasterKeyFromFile()` reads the master key from the file named by
  `BOSCO_MASTER_KEY_FILE`; a file larger than 256 bytes is refused.
- Every failure throws a `CryptoError`; its message never contains a key.

## Decisions

- **The master key lives in a file mounted in the container**, named by
  `BOSCO_MASTER_KEY_FILE`. It holds the 32 bytes in standard base64, for
  example the output of `openssl rand -base64 32`.
- **Each manager has their own recovery key.** `generateManagerKey` creates
  a key pair per manager. The public key is stored inside `wrappedKey`,
  under the master key, so a database writer cannot swap it before a
  rotation. The private key goes to the manager alone, once. Nobody but the
  manager can recover that manager's key, and the recovery key gives no one
  else access to their notes. If the master key file is lost, each manager
  recovers with their own key; a manager who lost theirs loses their notes
  for good. The master key holder can still read everything through
  `wrappedKey`. A sealed box does not prove who sealed it, so
  `recoverManagerKey` requires one of the owner's existing ciphertexts as
  `verify`: a planted recovery key is then refused. Pick one written before
  the suspected tampering (the oldest, say), because a database writer could
  plant a matching ciphertext next to a planted recovery key. An owner with
  no ciphertext has nothing to recover: generate a fresh manager key instead.
  The API and the web app hand the private key to the manager once, as
  base64 (see below).
- **On a change of manager, one-on-one notes are archived, not
  transferred.** No transfer function exists.

## In the API

- **Storage.** `core.manager_key` holds one current row per manager person
  (primary key `manager_person_id`, foreign key to `core.person`, `ON DELETE
RESTRICT`): the `wrappedKey` and the `recoveryKey` (format version 2). The
  plain data key and the recovery private key are never stored.
- **Master key.** `BOSCO_MASTER_KEY_FILE` is optional. Unset, the API starts
  without encryption: `POST /api/manager-key` answers 501 and in-process
  encrypt/decrypt fail with a clear error. Set to a missing or malformed
  file, the API refuses to start. Local development:
  `openssl rand -base64 32 > ~/.config/bosco/master-key`, outside the repo.
- **Routes.** `GET /api/manager-key` returns `{ hasKey, encryptionAvailable }`
  for the signed-in manager. `POST /api/manager-key` creates their key and
  returns the recovery private key (base64) in that response only, with
  `Cache-Control: no-store`; it answers 409 once a key exists, including for
  the losers of concurrent first requests. A key is created only on the
  manager's explicit request, never at sign-in and never lazily inside
  encrypt, because the private key must reach the manager through a response
  they see. No HTTP route encrypts or decrypts.
- **In process.** `ManagerKeysService` (`apps/api/src/crypto`) offers
  `encryptFor` and `decryptFor(managerPersonId, data, purpose)`: what the
  module contract will expose to modules as encrypt/decrypt for the current
  manager. A manager with no key yet gets a 409 "no encryption key yet".
- **Web.** The home page shows an "Encryption key" panel to signed-in
  managers: create the key, then see the recovery key once, with a "save it
  now" message.

## Rotating the master key

Operator procedure, with the API stopped:

1. Generate the new key file: `openssl rand -base64 32 > <new>`.
2. Stop every API instance.
3. Run `pnpm crypto:rotate-master-key --old-key-file <old> --new-key-file
<new> [--batch-size <n>]`. It builds the API, then runs
   `node apps/api/dist/rotate-master-key.js`, and reads `DATABASE_URL` from
   the root `.env`. Exit codes: 0 done, 1 failed (rerun with the same files
   to resume), 2 bad usage. It prints counts only, never key material.
4. Point `BOSCO_MASTER_KEY_FILE` at the new file and restart.

Recommended default: keep the old key file until the run succeeded, and for
as long as you keep database backups taken before the rotation: they only
open with the old key.

What the run does:

- It first checks that one stored key opens under the old key (or the new
  one, when resuming).
- It switches the stored fingerprint (`core.master_key_state`) to the new
  key and sets the `rotating` flag.
- It rewraps the keys in batches, one transaction per batch, with a
  compare-and-swap per row; keys already rewrapped are skipped.
- It clears the flag.

While the flag is set (a run in progress or interrupted), key creation
answers 503 `master_key_busy`. An API still running with the old key
answers 503 `master_key_mismatch` on key creation, and its encrypt and
decrypt fail once keys are rewrapped: hence stop every instance first.
At startup, after migrations, the API compares its key's fingerprint with
`core.master_key_state` and refuses to start on a difference ("The master
key file does not match the database ..."). With no stored state, any key
is accepted. A rotated-key 503 is logged at error level once per process,
then as a warning.
Running the command with the old and new files swapped reverts. Lock waits
are bounded to 5 s and statements to 30 s. There is no new `.env` variable
and no HTTP route (no administrator in v0).

Manager key rotation (a new data key per manager, `rotateManagerKey`) is
not wired to any command: it needs the modules' ciphertexts, which come
later.

## Limits

- Zeroing is best effort in JavaScript: strings and the copies in the WASM
  heap cannot be wiped. Prefer `Uint8Array` over strings for plaintext.
- A module never reads another module's tables, nor the key tables
  directly: access goes through the core contract API (lot 7).
