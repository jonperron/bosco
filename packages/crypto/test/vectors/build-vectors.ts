// Builds the crypto test vectors (vectors/crypto-v3.json). TEST-ONLY: every key and nonce below
// is a public constant, never use them outside tests. Regenerate with
// `pnpm --filter @bosco/crypto vectors:generate`; test/vectors.test.ts fails on drift.
import sodium from 'libsodium-wrappers';
import { masterKeyFingerprint } from '../../src/envelope.js';
import {
  FORMAT_VERSION,
  contentData,
  managerKeyData,
  sealAead,
  sodiumReady,
  wrapManagerKey,
} from '../../src/format.js';

export type Expectation =
  | { readonly ok: true; readonly plaintext: string }
  | { readonly ok: false; readonly error: string; readonly message: string };

export interface CryptoVectors {
  readonly description: string;
  readonly formatVersion: number;
  readonly masterKeyFingerprints: readonly {
    readonly name: string;
    readonly masterKey: string;
    readonly fingerprint: string;
  }[];
  readonly masterKeyFiles: readonly {
    readonly name: string;
    readonly content: string;
    readonly expect:
      | { readonly ok: true; readonly masterKey: string }
      | { readonly ok: false; readonly error: string; readonly message: string };
  }[];
  readonly wrappedManagerKeys: readonly {
    readonly name: string;
    readonly masterKey: string;
    readonly ownerId: string;
    readonly managerKey: string;
    readonly nonce: string;
    readonly associatedData: string;
    readonly wrappedKey: string;
  }[];
  readonly ciphertexts: readonly {
    readonly name: string;
    readonly managerKey: string;
    readonly ownerId: string;
    readonly purpose: string;
    readonly nonce: string;
    readonly associatedData: string;
    readonly plaintext: string;
    readonly ciphertext: string;
  }[];
  readonly decrypt: readonly {
    readonly name: string;
    readonly masterKey: string;
    readonly wrappedKey: string;
    readonly ownerId: string;
    readonly purpose: string;
    readonly ciphertext: string;
    readonly expect: Expectation;
  }[];
}

const hex = (bytes: Uint8Array) => Buffer.from(bytes).toString('hex');
const utf8 = (text: string) => new TextEncoder().encode(text);
const pattern = (first: number, length: number) =>
  Uint8Array.from({ length }, (_, index) => (first + index) & 0xff);
const withByte = (bytes: Uint8Array, index: number, value: number) => {
  const copy = Uint8Array.from(bytes);
  copy[index] = value;
  return copy;
};
const flipped = (bytes: Uint8Array, index: number) =>
  withByte(bytes, index, (bytes.at(index) ?? 0) ^ 0x01);

// TEST-ONLY constants.
const MASTER_KEY_A = pattern(0x00, 32);
const MASTER_KEY_B = pattern(0x20, 32);
const MANAGER_KEY_A = pattern(0x40, 32);
const MANAGER_KEY_B = pattern(0x60, 32);
const nonce = (seed: number) => new Uint8Array(24).fill(seed);
const OWNER_A = '00000000-0000-4000-8000-00000000000a';
const OWNER_B = '00000000-0000-4000-8000-00000000000b';
const PURPOSE = 'one-on-one-note:00000000-0000-4000-8000-000000000101';
const OTHER_PURPOSE = 'one-on-one-note:00000000-0000-4000-8000-000000000102';

const NOT_OPENED = 'decryption failed: wrong key, context or tampered data';
const fail = (error: string, message: string): Expectation => ({ ok: false, error, message });

export async function buildVectors(): Promise<CryptoVectors> {
  await sodiumReady();
  const base64 = (bytes: Uint8Array) => sodium.to_base64(bytes, sodium.base64_variants.ORIGINAL);
  const keyA = base64(MASTER_KEY_A);

  const wrap = (managerKey: Uint8Array, ownerId: string, masterKey: Uint8Array, seed: number) => ({
    masterKey: hex(masterKey),
    ownerId,
    managerKey: hex(managerKey),
    nonce: hex(nonce(seed)),
    associatedData: managerKeyData(ownerId),
    wrappedKey: hex(wrapManagerKey(managerKey, ownerId, masterKey, nonce(seed))),
  });
  const wrappedA = wrap(MANAGER_KEY_A, OWNER_A, MASTER_KEY_A, 0xa1);
  const wrappedB = wrap(MANAGER_KEY_B, OWNER_B, MASTER_KEY_A, 0xa2);
  const rewrappedA = wrap(MANAGER_KEY_A, OWNER_A, MASTER_KEY_B, 0xa3);

  const seal = (plaintext: Uint8Array, seed: number) => {
    const context = { ownerId: OWNER_A, purpose: PURPOSE };
    return {
      managerKey: hex(MANAGER_KEY_A),
      ownerId: OWNER_A,
      purpose: PURPOSE,
      nonce: hex(nonce(seed)),
      associatedData: contentData(context),
      plaintext: hex(plaintext),
      ciphertext: hex(sealAead(plaintext, contentData(context), MANAGER_KEY_A, nonce(seed))),
    };
  };
  const note = utf8('Note privée : point sur le passage en équipe plateforme.');
  const ciphertexts = [
    { name: 'utf8-note', ...seal(note, 0xc1) },
    { name: 'empty-plaintext', ...seal(new Uint8Array(0), 0xc2) },
    { name: 'binary-bytes', ...seal(Uint8Array.of(0x00, 0x01, 0x02, 0xff), 0xc3) },
  ];
  const noteBytes = Buffer.from(ciphertexts[0]?.ciphertext ?? '', 'hex');
  const wrappedBytes = Buffer.from(wrappedA.wrappedKey, 'hex');
  // A 16-byte payload sealed exactly like a wrapped key: it opens, then fails the length check.
  const shortPayload = sealAead(
    pattern(0x80, 16),
    managerKeyData(OWNER_A),
    MASTER_KEY_A,
    nonce(0xa4),
  );

  const caseA = (
    name: string,
    expect: Expectation,
    overrides: Partial<{
      masterKey: string;
      wrappedKey: string;
      ownerId: string;
      purpose: string;
      ciphertext: string;
    }> = {},
  ) => ({
    name,
    masterKey: hex(MASTER_KEY_A),
    wrappedKey: wrappedA.wrappedKey,
    ownerId: OWNER_A,
    purpose: PURPOSE,
    ciphertext: hex(noteBytes),
    ...overrides,
    expect,
  });

  return {
    description:
      'Crypto test vectors for @bosco/crypto format v3. TEST-ONLY keys and nonces: public ' +
      'constants, never use them outside tests. Bytes are lowercase hex. Generated by ' +
      'packages/crypto/test/vectors/build-vectors.ts; see ' +
      'openwiki/architecture/crypto-test-vectors.md.',
    formatVersion: FORMAT_VERSION,
    masterKeyFingerprints: [
      {
        name: 'master-key-a',
        masterKey: hex(MASTER_KEY_A),
        fingerprint: hex(await masterKeyFingerprint(MASTER_KEY_A)),
      },
      {
        name: 'master-key-b',
        masterKey: hex(MASTER_KEY_B),
        fingerprint: hex(await masterKeyFingerprint(MASTER_KEY_B)),
      },
    ],
    masterKeyFiles: [
      {
        name: 'trailing-newline',
        content: `${keyA}\n`,
        expect: { ok: true, masterKey: hex(MASTER_KEY_A) },
      },
      {
        name: 'surrounding-whitespace',
        content: ` \t${keyA}\r\n\n`,
        expect: { ok: true, masterKey: hex(MASTER_KEY_A) },
      },
      {
        name: 'exactly-256-bytes',
        content: keyA.padEnd(256, ' '),
        expect: { ok: true, masterKey: hex(MASTER_KEY_A) },
      },
      {
        name: 'over-256-bytes',
        content: keyA.padEnd(257, ' '),
        expect: {
          ok: false,
          error: 'CryptoError',
          message: 'the master key file at {path} is larger than 256 bytes',
        },
      },
      {
        name: 'not-base64',
        content: 'not a base64 key!\n',
        expect: {
          ok: false,
          error: 'CryptoError',
          message: 'the master key file at {path} is not valid base64',
        },
      },
      {
        name: 'url-safe-alphabet',
        content: sodium.to_base64(new Uint8Array(32).fill(0xfb), sodium.base64_variants.URLSAFE),
        expect: {
          ok: false,
          error: 'CryptoError',
          message: 'the master key file at {path} is not valid base64',
        },
      },
      {
        name: '16-byte-key',
        content: `${base64(pattern(0x00, 16))}\n`,
        expect: { ok: false, error: 'CryptoError', message: 'master key must be 32 bytes' },
      },
      {
        name: 'empty-file',
        content: '',
        expect: { ok: false, error: 'CryptoError', message: 'master key must be 32 bytes' },
      },
    ],
    wrappedManagerKeys: [
      { name: 'owner-a-under-master-a', ...wrappedA },
      { name: 'owner-b-under-master-a', ...wrappedB },
      { name: 'owner-a-under-master-b', ...rewrappedA },
    ],
    ciphertexts,
    decrypt: [
      ...ciphertexts.map(({ name, ciphertext, plaintext }) =>
        caseA(`opens-${name}`, { ok: true, plaintext }, { ciphertext }),
      ),
      caseA(
        'opens-with-rewrapped-key',
        { ok: true, plaintext: hex(note) },
        { masterKey: hex(MASTER_KEY_B), wrappedKey: rewrappedA.wrappedKey },
      ),
      caseA('wrong-purpose', fail('CiphertextNotOpenedError', NOT_OPENED), {
        purpose: OTHER_PURPOSE,
      }),
      caseA('moved-to-other-owner', fail('CiphertextNotOpenedError', NOT_OPENED), {
        ownerId: OWNER_B,
        wrappedKey: wrappedB.wrappedKey,
      }),
      caseA('tampered-ciphertext-nonce', fail('CiphertextNotOpenedError', NOT_OPENED), {
        ciphertext: hex(flipped(noteBytes, 1)),
      }),
      caseA('tampered-ciphertext-body', fail('CiphertextNotOpenedError', NOT_OPENED), {
        ciphertext: hex(flipped(noteBytes, 25)),
      }),
      caseA('tampered-ciphertext-tag', fail('CiphertextNotOpenedError', NOT_OPENED), {
        ciphertext: hex(flipped(noteBytes, noteBytes.length - 1)),
      }),
      caseA(
        'truncated-ciphertext',
        fail('CiphertextNotOpenedError', 'malformed input: too short'),
        { ciphertext: hex(noteBytes.subarray(0, 40)) },
      ),
      caseA(
        'ciphertext-version-2',
        fail('UnsupportedFormatError', 'unsupported format version 2'),
        { ciphertext: hex(withByte(noteBytes, 0, 2)) },
      ),
      caseA(
        'ciphertext-version-4',
        fail('UnsupportedFormatError', 'unsupported format version 4'),
        { ciphertext: hex(withByte(noteBytes, 0, 4)) },
      ),
      caseA(
        'ciphertext-version-2-truncated',
        fail('UnsupportedFormatError', 'unsupported format version 2'),
        { ciphertext: '0200' },
      ),
      caseA(
        'empty-ciphertext',
        fail('UnsupportedFormatError', 'malformed input: no format version'),
        { ciphertext: '' },
      ),
      caseA('wrapped-key-wrong-owner', fail('CryptoError', NOT_OPENED), { ownerId: OWNER_B }),
      caseA('wrapped-key-wrong-master-key', fail('CryptoError', NOT_OPENED), {
        masterKey: hex(MASTER_KEY_B),
      }),
      caseA('tampered-wrapped-key', fail('CryptoError', NOT_OPENED), {
        wrappedKey: hex(flipped(wrappedBytes, wrappedBytes.length - 1)),
      }),
      caseA('truncated-wrapped-key', fail('CryptoError', 'malformed input: too short'), {
        wrappedKey: hex(wrappedBytes.subarray(0, 40)),
      }),
      caseA(
        'wrapped-key-version-2',
        fail('UnsupportedFormatError', 'unsupported format version 2'),
        { wrappedKey: hex(withByte(wrappedBytes, 0, 2)) },
      ),
      caseA(
        'wrapped-key-version-4',
        fail('UnsupportedFormatError', 'unsupported format version 4'),
        { wrappedKey: hex(withByte(wrappedBytes, 0, 4)) },
      ),
      caseA(
        'empty-wrapped-key',
        fail('UnsupportedFormatError', 'malformed input: no format version'),
        { wrappedKey: '' },
      ),
      caseA(
        'wrapped-key-16-byte-payload',
        fail('CryptoError', 'wrapped key payload must be 32 bytes'),
        { wrappedKey: hex(shortPayload) },
      ),
      caseA('master-key-16-bytes', fail('CryptoError', 'master key must be 32 bytes'), {
        masterKey: hex(pattern(0x00, 16)),
      }),
      caseA('empty-owner', fail('CryptoError', 'ownerId must not be empty'), { ownerId: '' }),
      caseA('empty-purpose', fail('CryptoError', 'purpose must not be empty'), { purpose: '' }),
    ],
  };
}
