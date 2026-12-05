# Envelope encryption for module authors

> Provisional document — `@bosco/crypto` holds the cryptography only. The
> API stores and uses the manager keys (section "In the API" below); the
> module contract that exposes encrypt/decrypt to modules arrives in lot 7.

bosco is for managers only: collaborators never log in and have no accounts (a module may serve them
a token-scoped public form, see `modules.en.md`). A manager's private
data (one-on-one notes first) is encrypted with a key that belongs to that
manager. This guide explains the scheme and the API a module uses.

## The scheme

- The **installation master key** (KEK, 32 bytes) wraps one **data key per
  manager**. The master key never encrypts data itself.
- Data is sealed with **XChaCha20-Poly1305** under a random 24-byte nonce.
- The associated data binds the **owner id** and the **purpose**. Put the
  record id in the purpose, for example `one-on-one-note:<id>`: a ciphertext
  moved to another row, or to another manager, then fails to decrypt.
- Every stored value starts with a **format version byte** (currently `3`),
  so later format changes stay readable. There is no reader for older
  versions:
  - wrapped key: `version || nonce || XChaCha20-Poly1305(data key)`, with the
    owner id and the version as associated data;
  - ciphertext: `version || nonce || XChaCha20-Poly1305(plaintext)`.

## The API

- `generateMasterKey()` returns a fresh 32-byte master key.
- `generateManagerKey(masterKey, ownerId)` creates the manager's data key and
  returns the `wrappedKey` to store.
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
  key: every given `{ ciphertext, purpose }` is decrypted and encrypted again
  under a fresh data key, all or nothing. Store the new wrapped key and every
  returned ciphertext in **one transaction**.
- `loadMasterKeyFromFile()` reads the master key from the file named by
  `BOSCO_MASTER_KEY_FILE`; a file larger than 256 bytes is refused.
- Every failure throws a `CryptoError`; its message never contains a key.
  `decrypt` throws `CiphertextNotOpenedError` when the ciphertext does not
  open (wrong key or purpose, tampered, truncated), and
  `UnsupportedFormatError` when its leading format byte is missing or names
  a version this release does not read. The data may be intact: never drop
  a field on `UnsupportedFormatError`. After a rollback across a format
  change, erasures and exports that touch newer-format data fail until the
  newer release is deployed again.

## Decisions

- **The master key lives in a file mounted in the container**, named by
  `BOSCO_MASTER_KEY_FILE`. It holds the 32 bytes in standard base64, for
  example the output of `openssl rand -base64 32`.
- **There is no recovery key.** Each manager has one data key, wrapped by the
  master key. Deleting that wrapped key erases the manager's encrypted data
  (GDPR deletion). Before that, the core re-encrypts the 1:1 notes the
  manager wrote for the current manager of the person each is about, so
  they are kept, not lost. The consequence is plain: **whoever holds the master key
  file can read every manager's notes, and losing the file loses every
  note.** The only recovery is a backup of the master key file, kept apart
  from the database backups (see "Backing up the master key").
- **On a change of manager, one-on-one notes are archived, not
  transferred.** No transfer function exists.

## In the API

- **Storage.** `core.manager_key` holds one current row per manager person
  (primary key `manager_person_id`, foreign key to `core.person`, `ON DELETE
RESTRICT`): the `wrappedKey` (format version 3). The
  plain data key is never stored.
- **Master key.** `BOSCO_MASTER_KEY_FILE` is optional. Unset, the API starts
  without encryption: `POST /api/manager-key` answers 501 and in-process
  encrypt/decrypt fail with a clear error. Set to a missing or malformed
  file, the API refuses to start. Local development:
  `openssl rand -base64 32 > ~/.config/bosco/master-key`, outside the repo.
- **Routes.** `GET /api/manager-key` returns `{ hasKey, encryptionAvailable }`
  for the signed-in manager. `POST /api/manager-key` creates their key and
  answers 204 with no body; it answers 409 once a key exists, including for
  the losers of concurrent first requests. A key is created only on the
  manager's explicit request, never at sign-in and never lazily inside
  encrypt. No HTTP route encrypts or decrypts.
- **In process.** `ManagerKeysService` (`apps/api/src/crypto`) offers
  `encryptFor` and `decryptFor(managerPersonId, data, purpose)`: what the
  module contract will expose to modules as encrypt/decrypt for the current
  manager. A manager with no key yet gets a 409 "no encryption key yet".
- **Web.** The Settings page (`#settings`) shows an "Encryption key" panel to signed-in
  managers: create the key.

## Backing up the master key

Copy the file named by `BOSCO_MASTER_KEY_FILE` to a safe place that is not
the database backup: a password manager or a sealed offline copy, readable
by as few people as possible. A database backup alone cannot be read without
it, and the key alone reads nothing without the database; keeping them apart
keeps it so. Back it up again after every master key rotation. If the file
is lost with no backup, every encrypted note is lost for good. For the
database dumps, see the [backup and restore guide](backup.en.md).

## Rotating the master key

Operator procedure, with the API stopped:

1. Generate the new key file: `openssl rand -base64 32 > <new>`.
2. Stop every API instance.
3. Docker install: run the command in the image, with the new key mounted
   next to the old one (`bosco-local` with `--profile local` in local mode):

   ```sh
   docker compose run --rm --no-deps \
     -v /path/to/new-master-key:/run/secrets/bosco-master-key.new:ro \
     bosco rotate-master-key --old-key-file /run/secrets/bosco-master-key \
     --new-key-file /run/secrets/bosco-master-key.new
   ```

   Source checkout: run `pnpm crypto:rotate-master-key --old-key-file <old>
--new-key-file <new> [--batch-size <n>]`. It reads `DATABASE_URL` from the
   root `.env`. Exit codes: 0 done, 1 failed (rerun with the same files to
   resume), 2 bad usage. Both print counts only, never key material.

4. Docker install: point `BOSCO_MASTER_KEY_PATH` (in `.env`) at the new file
   and run `docker compose up -d --wait`. Source checkout: point
   `BOSCO_MASTER_KEY_FILE` at the new file and restart.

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

If a rerun keeps failing on the same row with `cannot rewrap the key of
manager <uuid>: it opens under neither key file`, that one stored key is
damaged or was written under a third key. With every instance still
stopped:

1. The `<uuid>` is the manager's person id
   (`core.manager_key.manager_person_id`).
2. Either restore that row's `wrapped_key` from a database backup taken
   after the manager's key was created and before the damage (an older
   dump may hold another data key, and the rerun fails again on a row
   that opens under neither file), or, if the manager accepts losing the
   private data encrypted for them, delete that one key (`DELETE FROM
core.manager_key WHERE manager_person_id = '<uuid>'`): their existing
   ciphertexts no longer open, and they create a new key on next use.
3. Rerun the command with the same files: it finishes and clears the
   `rotating` flag. Do not clear the flag by hand: a key still under the
   old master key would then fail every encrypt and decrypt.

Manager key rotation (a new data key per manager, `rotateManagerKey`) is
not wired to any command: it needs the modules' ciphertexts, which come
later.

## Limits

- Zeroing is best effort in JavaScript: strings and the copies in the WASM
  heap cannot be wiped. Prefer `Uint8Array` over strings for plaintext.
- A module never reads another module's tables, nor the key tables
  directly: access goes through the core contract API (lot 7).
