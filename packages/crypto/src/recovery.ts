import sodium from 'libsodium-wrappers';
import {
  CryptoError,
  KEY_BYTES,
  contentData,
  openAead,
  readVersioned,
  requireLength,
  requireText,
  sodiumReady,
  withVersion,
  wrapManagerKey,
  type StoredCiphertext,
} from './format.js';

/** version || crypto_box_seal(managerKey || ownerId, recoveryPublicKey) */
export function sealForRecovery(
  managerKey: Uint8Array,
  ownerId: string,
  recoveryPublicKey: Uint8Array,
): Uint8Array {
  requireLength(recoveryPublicKey, sodium.crypto_box_PUBLICKEYBYTES, 'recovery public key');
  const owner = sodium.from_string(ownerId);
  const message = new Uint8Array(KEY_BYTES + owner.length);
  message.set(managerKey);
  message.set(owner, KEY_BYTES);
  try {
    return withVersion(sodium.crypto_box_seal(message, recoveryPublicKey));
  } finally {
    sodium.memzero(message);
  }
}

/**
 * Opens a recovery key with the manager's own recovery private key and wraps the manager key
 * again under `masterKey` (the current or a replacement one). Returns the new wrapped key to
 * store. Only that manager holds the private key, so only they can recover their data key.
 *
 * A sealed box does not prove who sealed it: anyone with the public key and database write
 * access could plant a recovery key holding a data key they know. `verify`, one of the owner's
 * existing ciphertexts, is therefore required: a key that does not open it is refused. Pick one
 * written before the suspected tampering (the oldest, say): a database writer could plant a
 * matching ciphertext next to a planted recovery key. An owner with no ciphertext has nothing
 * to recover: generate a fresh manager key instead. The caller zeroes `recoveryPrivateKey`.
 */
export async function recoverManagerKey(
  recoveryKey: Uint8Array,
  ownerId: string,
  recoveryPrivateKey: Uint8Array,
  masterKey: Uint8Array,
  verify: StoredCiphertext,
): Promise<Uint8Array> {
  await sodiumReady();
  if (!verify) {
    throw new CryptoError("recovery needs one of the owner's existing ciphertexts as verify");
  }
  requireText(ownerId, 'ownerId');
  requireLength(masterKey, KEY_BYTES, 'master key');
  requireLength(recoveryPrivateKey, sodium.crypto_box_SECRETKEYBYTES, 'recovery private key');
  const sealed = readVersioned(recoveryKey, sodium.crypto_box_SEALBYTES + KEY_BYTES);
  const recoveryPublicKey = sodium.crypto_scalarmult_base(recoveryPrivateKey);
  let message: Uint8Array;
  try {
    message = sodium.crypto_box_seal_open(sealed, recoveryPublicKey, recoveryPrivateKey);
  } catch (error) {
    throw new CryptoError('recovery failed: wrong recovery key or tampered recovery key', {
      cause: error,
    });
  }
  try {
    const owner = sodium.from_string(ownerId);
    const sealedOwner = message.subarray(KEY_BYTES);
    if (sealedOwner.length !== owner.length || !sodium.memcmp(sealedOwner, owner)) {
      throw new CryptoError('recovery failed: the recovery key belongs to another owner');
    }
    const managerKey = message.subarray(0, KEY_BYTES);
    const context = { ownerId, purpose: verify.purpose };
    sodium.memzero(openAead(verify.ciphertext, contentData(context), managerKey));
    return wrapManagerKey(managerKey, recoveryPublicKey, ownerId, masterKey);
  } finally {
    sodium.memzero(message);
  }
}
