import sodium from 'libsodium-wrappers';
import { describe, expect, it } from 'vitest';
import {
  CryptoError,
  FORMAT_VERSION,
  decrypt,
  encrypt,
  generateManagerKey,
  generateMasterKey,
  recoverManagerKey,
  rotateManagerKey,
  type StoredCiphertext,
} from '../src/index.js';

const OWNER = 'manager-a';
const OTHER_OWNER = 'manager-b';
const NOTE = { ownerId: OWNER, purpose: 'one-on-one-note' };
const text = (bytes: Uint8Array) => new TextDecoder().decode(bytes);

async function setup(ownerId = OWNER) {
  const masterKey = await generateMasterKey();
  const managerKey = await generateManagerKey(masterKey, ownerId);
  const note = { ownerId, purpose: NOTE.purpose };
  const ciphertext = await encrypt('private note', managerKey.wrappedKey, masterKey, note);
  const verify = { ciphertext, purpose: NOTE.purpose };
  return { masterKey, ...managerKey, ciphertext, verify };
}

describe('per-manager recovery', () => {
  it('gives each manager their own recovery key pair', async () => {
    const a = await setup();
    const b = await setup(OTHER_OWNER);
    expect(a.recoveryPrivateKey).toHaveLength(32);
    expect(a.recoveryPrivateKey).not.toEqual(b.recoveryPrivateKey);
    expect(a).not.toHaveProperty('recoveryPublicKey');
  });

  it("recovers with the manager's own recovery key, under a new master key", async () => {
    const { recoveryKey, recoveryPrivateKey, ciphertext, verify } = await setup();
    const newMaster = await generateMasterKey();

    const wrappedKey = await recoverManagerKey(
      recoveryKey,
      OWNER,
      recoveryPrivateKey,
      newMaster,
      verify,
    );

    expect(text(await decrypt(ciphertext, wrappedKey, newMaster, NOTE))).toBe('private note');
  });

  it("refuses another manager's recovery key", async () => {
    const a = await setup();
    const b = await setup(OTHER_OWNER);
    await expect(
      recoverManagerKey(b.recoveryKey, OTHER_OWNER, a.recoveryPrivateKey, b.masterKey, b.verify),
    ).rejects.toThrow(/wrong recovery key/);
  });

  it('keeps recovery working with the same recovery key after a rotation', async () => {
    const { masterKey, wrappedKey, recoveryPrivateKey, verify } = await setup();
    const rotated = await rotateManagerKey(wrappedKey, masterKey, OWNER, [verify]);
    const [ciphertext] = rotated.ciphertexts;
    if (!ciphertext) throw new Error('missing rotated ciphertext');

    const recovered = await recoverManagerKey(
      rotated.recoveryKey,
      OWNER,
      recoveryPrivateKey,
      masterKey,
      { ciphertext, purpose: NOTE.purpose },
    );

    expect(text(await decrypt(ciphertext, recovered, masterKey, NOTE))).toBe('private note');
  });

  it('refuses a planted recovery key that does not open existing data', async () => {
    const { masterKey, recoveryPrivateKey, verify } = await setup();
    // The public key is not secret: anyone who learnt it can seal a data key of their own to it.
    const publicKey = sodium.crypto_scalarmult_base(recoveryPrivateKey);
    const forged = new Uint8Array([...sodium.randombytes_buf(32), ...sodium.from_string(OWNER)]);
    const planted = new Uint8Array([FORMAT_VERSION, ...sodium.crypto_box_seal(forged, publicKey)]);
    await expect(
      recoverManagerKey(planted, OWNER, recoveryPrivateKey, masterKey, verify),
    ).rejects.toThrow(/decryption failed/);
  });

  it('keeps sealing rotations to the bound key, not to a key a database writer chose', async () => {
    const { masterKey, wrappedKey, recoveryPrivateKey } = await setup();
    const tampered = Uint8Array.from(wrappedKey);
    const last = tampered.length - 1;
    tampered[last] = (tampered[last] ?? 0) ^ 0x01;
    await expect(rotateManagerKey(tampered, masterKey, OWNER, [])).rejects.toThrow(CryptoError);

    const rotated = await rotateManagerKey(wrappedKey, masterKey, OWNER, []);
    const publicKey = sodium.crypto_scalarmult_base(recoveryPrivateKey);
    const opened = sodium.crypto_box_seal_open(
      rotated.recoveryKey.subarray(1),
      publicKey,
      recoveryPrivateKey,
    );
    expect(opened.subarray(32)).toEqual(sodium.from_string(OWNER));
  });

  it('refuses to recover without an existing ciphertext to verify against', async () => {
    const { masterKey, recoveryKey, recoveryPrivateKey } = await setup();
    const missing = undefined as unknown as StoredCiphertext;
    await expect(
      recoverManagerKey(recoveryKey, OWNER, recoveryPrivateKey, masterKey, missing),
    ).rejects.toThrow(/verify/);
  });

  it('rejects a recovery private key of the wrong length', async () => {
    const { masterKey, recoveryKey, verify } = await setup();
    await expect(
      recoverManagerKey(recoveryKey, OWNER, new Uint8Array(8), masterKey, verify),
    ).rejects.toThrow(/recovery private key/);
  });

  it('fails when the recovery key belongs to another owner', async () => {
    const { masterKey, recoveryKey, recoveryPrivateKey, verify } = await setup();
    await expect(
      recoverManagerKey(recoveryKey, OTHER_OWNER, recoveryPrivateKey, masterKey, verify),
    ).rejects.toThrow(/another owner/);
  });

  it('fails on a tampered or truncated recovery key', async () => {
    const { masterKey, recoveryKey, recoveryPrivateKey, verify } = await setup();
    const tampered = Uint8Array.from(recoveryKey);
    tampered[10] = (tampered[10] ?? 0) ^ 0x01;
    await expect(
      recoverManagerKey(tampered, OWNER, recoveryPrivateKey, masterKey, verify),
    ).rejects.toThrow(CryptoError);
    await expect(
      recoverManagerKey(recoveryKey.subarray(0, 20), OWNER, recoveryPrivateKey, masterKey, verify),
    ).rejects.toThrow(/malformed/);
  });

  it('does not contain the manager key or the private key in clear', async () => {
    const { recoveryKey, wrappedKey, recoveryPrivateKey } = await setup();
    expect(recoveryKey).not.toEqual(wrappedKey);
    expect(recoveryKey[0]).toBe(FORMAT_VERSION);
    expect(Buffer.from(recoveryKey).includes(Buffer.from(recoveryPrivateKey))).toBe(false);
  });
});
