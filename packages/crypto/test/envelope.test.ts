import sodium from 'libsodium-wrappers';
import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  CiphertextNotOpenedError,
  CryptoError,
  FORMAT_VERSION,
  decrypt,
  encrypt,
  generateManagerKey,
  generateMasterKey,
  masterKeyFingerprint,
  rewrapManagerKey,
  rotateManagerKey,
  UnsupportedFormatError,
} from '../src/index.js';

const OWNER = 'manager-a';
const OTHER_OWNER = 'manager-b';
const NOTE = { ownerId: OWNER, purpose: 'one-on-one-note' };
const text = (bytes: Uint8Array) => new TextDecoder().decode(bytes);
const flipByte = (bytes: Uint8Array, index: number) => {
  const copy = Uint8Array.from(bytes);
  copy[index] = (copy[index] ?? 0) ^ 0x01;
  return copy;
};

async function setup() {
  const masterKey = await generateMasterKey();
  const managerKey = await generateManagerKey(masterKey, OWNER);
  return { masterKey, ...managerKey };
}

afterEach(() => {
  vi.restoreAllMocks();
});

describe('encrypt / decrypt', () => {
  it('round-trips a string and bytes', async () => {
    const { masterKey, wrappedKey } = await setup();
    const fromString = await encrypt('private note', wrappedKey, masterKey, NOTE);
    expect(text(await decrypt(fromString, wrappedKey, masterKey, NOTE))).toBe('private note');

    const bytes = Uint8Array.of(0, 1, 2, 255);
    const fromBytes = await encrypt(bytes, wrappedKey, masterKey, NOTE);
    expect(await decrypt(fromBytes, wrappedKey, masterKey, NOTE)).toEqual(bytes);
  });

  it('does not contain the plaintext', async () => {
    const { masterKey, wrappedKey } = await setup();
    const ciphertext = await encrypt('private note', wrappedKey, masterKey, NOTE);
    expect(Buffer.from(ciphertext).includes('private note')).toBe(false);
    expect(ciphertext[0]).toBe(FORMAT_VERSION);
  });

  it('fails with the wrong master key', async () => {
    const { masterKey, wrappedKey } = await setup();
    const ciphertext = await encrypt('x', wrappedKey, masterKey, NOTE);
    const otherMaster = await generateMasterKey();
    await expect(decrypt(ciphertext, wrappedKey, otherMaster, NOTE)).rejects.toThrow(CryptoError);
  });

  it("fails with another manager's key", async () => {
    const { masterKey, wrappedKey } = await setup();
    const ciphertext = await encrypt('x', wrappedKey, masterKey, NOTE);
    const other = await generateManagerKey(masterKey, OWNER);
    await expect(decrypt(ciphertext, other.wrappedKey, masterKey, NOTE)).rejects.toThrow(
      CryptoError,
    );
  });

  it('tells a ciphertext the manager key cannot open from a key that does not unwrap', async () => {
    const { masterKey, wrappedKey } = await setup();
    const ciphertext = await encrypt('x', wrappedKey, masterKey, NOTE);
    const other = await generateManagerKey(masterKey, OWNER);
    await expect(decrypt(ciphertext, other.wrappedKey, masterKey, NOTE)).rejects.toThrow(
      CiphertextNotOpenedError,
    );
    const failure = await decrypt(ciphertext, wrappedKey, await generateMasterKey(), NOTE).catch(
      (error: unknown) => error,
    );
    expect(failure).toBeInstanceOf(CryptoError);
    expect(failure).not.toBeInstanceOf(CiphertextNotOpenedError);
  });

  it.each([
    ['a format version this code does not read', (sealed: Uint8Array) => flipByte(sealed, 0)],
    ['a future format version', () => Uint8Array.of(FORMAT_VERSION + 1)],
    ['no format version at all (empty)', () => new Uint8Array(0)],
  ])('does not call %s "does not open"', async (_label, damage) => {
    const { masterKey, wrappedKey } = await setup();
    const sealed = damage(await encrypt('private note', wrappedKey, masterKey, NOTE));
    const failure = await decrypt(sealed, wrappedKey, masterKey, NOTE).catch(
      (error: unknown) => error,
    );
    expect(failure).toBeInstanceOf(UnsupportedFormatError);
    expect(failure).toBeInstanceOf(CryptoError);
    expect(failure).not.toBeInstanceOf(CiphertextNotOpenedError);
  });

  it('calls a truncated ciphertext of the current version "does not open"', async () => {
    const { masterKey, wrappedKey } = await setup();
    const sealed = await encrypt('private note', wrappedKey, masterKey, NOTE);
    await expect(decrypt(sealed.subarray(0, 10), wrappedKey, masterKey, NOTE)).rejects.toThrow(
      CiphertextNotOpenedError,
    );
  });

  it('fails a wrapped key in an unknown format version, not as "does not open"', async () => {
    const { masterKey, wrappedKey } = await setup();
    const sealed = await encrypt('x', wrappedKey, masterKey, NOTE);
    const failure = await decrypt(sealed, flipByte(wrappedKey, 0), masterKey, NOTE).catch(
      (error: unknown) => error,
    );
    expect(failure).toBeInstanceOf(UnsupportedFormatError);
    expect(failure).not.toBeInstanceOf(CiphertextNotOpenedError);
  });

  it.each([
    ['version byte', 0],
    ['nonce', 5],
    ['body', 30],
    ['last byte (tag)', -1],
  ])('fails when the %s is tampered with', async (_label, position) => {
    const { masterKey, wrappedKey } = await setup();
    const ciphertext = await encrypt('private note', wrappedKey, masterKey, NOTE);
    const index = position < 0 ? ciphertext.length + position : position;
    const tampered = flipByte(ciphertext, index);
    await expect(decrypt(tampered, wrappedKey, masterKey, NOTE)).rejects.toThrow(CryptoError);
  });

  it('fails when the purpose does not match (associated data)', async () => {
    const { masterKey, wrappedKey } = await setup();
    const ciphertext = await encrypt('x', wrappedKey, masterKey, NOTE);
    await expect(
      decrypt(ciphertext, wrappedKey, masterKey, { ...NOTE, purpose: 'other' }),
    ).rejects.toThrow(CryptoError);
  });

  it('fails when a ciphertext and its key are moved to another owner', async () => {
    const { masterKey, wrappedKey } = await setup();
    const ciphertext = await encrypt('x', wrappedKey, masterKey, NOTE);
    await expect(
      decrypt(ciphertext, wrappedKey, masterKey, { ...NOTE, ownerId: OTHER_OWNER }),
    ).rejects.toThrow(CryptoError);
  });

  it('keeps ownerId and purpose apart in the associated data', async () => {
    const { masterKey } = await setup();
    const { wrappedKey } = await generateManagerKey(masterKey, 'a');
    const ciphertext = await encrypt('x', wrappedKey, masterKey, { ownerId: 'a', purpose: 'b,c' });
    await expect(
      decrypt(ciphertext, wrappedKey, masterKey, { ownerId: 'a', purpose: 'b' }),
    ).rejects.toThrow(CryptoError);
  });

  it('uses a fresh random nonce for every encryption', async () => {
    const { masterKey, wrappedKey } = await setup();
    const nonces = new Set<string>();
    for (let index = 0; index < 500; index += 1) {
      const ciphertext = await encrypt('same', wrappedKey, masterKey, NOTE);
      nonces.add(Buffer.from(ciphertext.subarray(1, 25)).toString('hex'));
    }
    expect(nonces.size).toBe(500);
  });

  it('rejects an unknown format version', async () => {
    const { masterKey, wrappedKey } = await setup();
    const ciphertext = Uint8Array.from(await encrypt('x', wrappedKey, masterKey, NOTE));
    ciphertext[0] = FORMAT_VERSION + 1;
    await expect(decrypt(ciphertext, wrappedKey, masterKey, NOTE)).rejects.toThrow(
      /unsupported format version/,
    );
    const wrapped = Uint8Array.from(wrappedKey);
    wrapped[0] = 0;
    await expect(encrypt('x', wrapped, masterKey, NOTE)).rejects.toThrow(
      /unsupported format version/,
    );
  });

  it('rejects truncated input', async () => {
    const { masterKey, wrappedKey } = await setup();
    await expect(
      decrypt(Uint8Array.of(FORMAT_VERSION, 2), wrappedKey, masterKey, NOTE),
    ).rejects.toThrow(/malformed/);
    await expect(encrypt('x', wrappedKey.subarray(0, 10), masterKey, NOTE)).rejects.toThrow(
      /malformed/,
    );
  });

  it('does not accept a wrapped key as a ciphertext', async () => {
    const { masterKey, wrappedKey } = await setup();
    await expect(decrypt(wrappedKey, wrappedKey, masterKey, NOTE)).rejects.toThrow(CryptoError);
  });

  it('zeroes the unwrapped manager key after use', async () => {
    const { masterKey, wrappedKey } = await setup();
    const ciphertext = await encrypt('x', wrappedKey, masterKey, NOTE);
    const memzero = vi.spyOn(sodium, 'memzero');
    await decrypt(ciphertext, wrappedKey, masterKey, NOTE);
    expect(memzero).toHaveBeenCalledTimes(1);
    expect(memzero.mock.calls[0]?.[0]).toEqual(new Uint8Array(32));
  });
});

describe('key validation', () => {
  it('stores only the data key wrapped by the master key, in format v3', async () => {
    const key = await generateManagerKey(await generateMasterKey(), OWNER);
    expect(FORMAT_VERSION).toBe(3);
    expect(Object.keys(key)).toEqual(['wrappedKey']);
    // version || nonce || data key || tag: no recovery public key bound in.
    expect(key.wrappedKey).toHaveLength(1 + 24 + 32 + 16);
    expect(key.wrappedKey[0]).toBe(3);
  });

  it('rejects a master key of the wrong length', async () => {
    await expect(generateManagerKey(new Uint8Array(16), OWNER)).rejects.toThrow(/master key/);
  });

  it('rejects an empty owner id or purpose', async () => {
    const { masterKey, wrappedKey } = await setup();
    await expect(generateManagerKey(masterKey, '')).rejects.toThrow(/ownerId/);
    await expect(encrypt('x', wrappedKey, masterKey, { ...NOTE, purpose: '' })).rejects.toThrow(
      /purpose/,
    );
  });
});

describe('master key rotation', () => {
  it('re-wraps the manager key and keeps existing data readable', async () => {
    const { masterKey, wrappedKey } = await setup();
    const ciphertext = await encrypt('private note', wrappedKey, masterKey, NOTE);
    const newMaster = await generateMasterKey();

    const rewrapped = await rewrapManagerKey(wrappedKey, OWNER, masterKey, newMaster);

    expect(text(await decrypt(ciphertext, rewrapped, newMaster, NOTE))).toBe('private note');
    await expect(decrypt(ciphertext, rewrapped, masterKey, NOTE)).rejects.toThrow(CryptoError);
  });

  it('is idempotent, so an interrupted rotation can be run again over every manager', async () => {
    const { masterKey, wrappedKey } = await setup();
    const ciphertext = await encrypt('private note', wrappedKey, masterKey, NOTE);
    const newMaster = await generateMasterKey();
    const rewrapped = await rewrapManagerKey(wrappedKey, OWNER, masterKey, newMaster);

    const again = await rewrapManagerKey(rewrapped, OWNER, masterKey, newMaster);

    expect(again).toBe(rewrapped);
    expect(text(await decrypt(ciphertext, again, newMaster, NOTE))).toBe('private note');
  });

  it('refuses to re-wrap with the wrong old master key', async () => {
    const { wrappedKey } = await setup();
    const wrongOld = await generateMasterKey();
    const newMaster = await generateMasterKey();
    await expect(rewrapManagerKey(wrappedKey, OWNER, wrongOld, newMaster)).rejects.toThrow(
      CryptoError,
    );
  });
});

describe('master key fingerprint', () => {
  it('is stable for one key, differs between keys and never contains the key', async () => {
    const masterKey = await generateMasterKey();
    const fingerprint = await masterKeyFingerprint(masterKey);

    expect(fingerprint).toHaveLength(32);
    expect(await masterKeyFingerprint(Uint8Array.from(masterKey))).toEqual(fingerprint);
    expect(await masterKeyFingerprint(await generateMasterKey())).not.toEqual(fingerprint);
    expect(Buffer.from(fingerprint).equals(Buffer.from(masterKey))).toBe(false);
  });

  it('refuses a key of the wrong length', async () => {
    await expect(masterKeyFingerprint(new Uint8Array(16))).rejects.toThrow(CryptoError);
  });
});

describe('manager key rotation', () => {
  it('re-encrypts the given ciphertexts under a new manager key', async () => {
    const { masterKey, wrappedKey } = await setup();
    const goal = { ...NOTE, purpose: 'goal' };
    const first = await encrypt('first', wrappedKey, masterKey, NOTE);
    const second = await encrypt('second', wrappedKey, masterKey, goal);

    const rotated = await rotateManagerKey(wrappedKey, masterKey, OWNER, [
      { ciphertext: first, purpose: NOTE.purpose },
      { ciphertext: second, purpose: goal.purpose },
    ]);

    expect(rotated.wrappedKey).not.toEqual(wrappedKey);
    expect(Object.keys(rotated).sort()).toEqual(['ciphertexts', 'wrappedKey']);
    const [newFirst, newSecond] = rotated.ciphertexts;
    if (!newFirst || !newSecond) throw new Error('missing rotated ciphertexts');
    expect(text(await decrypt(newFirst, rotated.wrappedKey, masterKey, NOTE))).toBe('first');
    expect(text(await decrypt(newSecond, rotated.wrappedKey, masterKey, goal))).toBe('second');
    await expect(decrypt(newFirst, wrappedKey, masterKey, NOTE)).rejects.toThrow(CryptoError);
    await expect(decrypt(first, rotated.wrappedKey, masterKey, NOTE)).rejects.toThrow(CryptoError);
  });

  it('fails as a whole when one ciphertext cannot be read', async () => {
    const { masterKey, wrappedKey } = await setup();
    const good = await encrypt('good', wrappedKey, masterKey, NOTE);
    await expect(
      rotateManagerKey(wrappedKey, masterKey, OWNER, [
        { ciphertext: good, purpose: NOTE.purpose },
        { ciphertext: flipByte(good, 30), purpose: NOTE.purpose },
      ]),
    ).rejects.toThrow(CryptoError);
  });
});
