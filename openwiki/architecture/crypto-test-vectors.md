---
type: subsystem
title: "Crypto test vectors"
description: The committed test vectors of @bosco/crypto (format v3), their JSON layout, the test-only fixed-nonce path that builds them, the drift check, and how to regenerate them. The contract a second implementation (the Rust port) must reproduce byte for byte.
tags: [encryption, crypto, test-vectors, rust]
sources:
  - resource: repo://packages/crypto/vectors/crypto-v3.json
  - resource: repo://packages/crypto/test/vectors/build-vectors.ts
  - resource: repo://packages/crypto/test/vectors.test.ts
  - resource: repo://packages/crypto/src/format.ts
---

# Crypto test vectors

`packages/crypto/vectors/crypto-v3.json` pins the bytes of the `@bosco/crypto`
format v3 (see [Encryption](encryption.md)). Any other implementation, such
as the planned Rust crate, must produce the same bytes from the same inputs
and give the same outcome for every decrypt case: one wrong byte makes notes
unreadable.

All keys and nonces in the file are **test-only public constants** (byte
patterns such as `00 01 .. 1f`). Never use them outside tests.

## Layout

Bytes are lowercase hex; strings (owner ids, purposes, associated data,
key file content) are plain JSON strings. Every case has a `name`.

| Section | Each case holds | Checks |
| --- | --- | --- |
| `masterKeyFingerprints` | `masterKey`, `fingerprint` | BLAKE2b fingerprint of the master key |
| `masterKeyFiles` | `content` (file text), `expect` | `loadMasterKeyFromFile`: `{ok: true, masterKey}` or `{ok: false, error, message}`; `{path}` in a message stands for the file path |
| `wrappedManagerKeys` | `masterKey`, `ownerId`, `managerKey`, `nonce`, `associatedData`, `wrappedKey` | wrapping a manager key with a fixed nonce |
| `ciphertexts` | `managerKey`, `ownerId`, `purpose`, `nonce`, `associatedData`, `plaintext`, `ciphertext` | encrypting with a fixed nonce |
| `decrypt` | `masterKey`, `wrappedKey`, `ownerId`, `purpose`, `ciphertext`, `expect` | public `decrypt`: `{ok: true, plaintext}` or `{ok: false, error, message}` |

`error` is the exact error class name. The distinction matters:
`CiphertextNotOpenedError` (wrong purpose, other owner, tampered or
truncated ciphertext) may be treated as "not readable", while
`UnsupportedFormatError` (missing or unknown version byte) and a plain
`CryptoError` (key failures) must never be silently dropped (issue #99).

The decrypt cases cover: the three ciphertexts and a key rewrapped under
another master key opening; wrong purpose; data moved to another owner;
tampered nonce, body and tag; truncated, empty, version 2 and version 4
ciphertexts; wrapped keys with the wrong owner, wrong master key, tampering,
truncation, version 2 or 4, empty, or a 16-byte payload; a 16-byte master key;
empty owner and purpose.

## How they are built

`test/vectors/build-vectors.ts` builds the whole file. It calls the real
internal `sealAead` and `wrapManagerKey` of `src/format.ts` with a fixed
nonce: their optional `nonce` argument exists for this generator only. The
package entry point does not export them and production callers never pass a
nonce, so production keeps random nonces. Expected outcomes are written by
hand in the generator, not recorded from a run.

`test/vectors.test.ts` checks that the committed file equals what the
generator builds (drift check), then runs every fingerprint, key file and
decrypt case through the public API.

## Regenerate

```bash
pnpm --filter @bosco/crypto vectors:generate
```

It rewrites the JSON and formats it with Prettier. A change to the file is a
format change: every other implementation must follow, and data already
stored may no longer open.
