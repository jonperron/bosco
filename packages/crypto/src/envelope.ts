import sodium from 'libsodium-wrappers';
import {
  CiphertextNotOpenedError,
  CryptoError,
  KEY_BYTES,
  managerKeyData,
  contentData,
  openAead,
  requireLength,
  requireText,
  sealAead,
  sodiumReady,
  type EncryptionContext,
  type StoredCiphertext,
  UnsupportedFormatError,
  wrapManagerKey,
} from './format.js';

const MASTER_KEY_FINGERPRINT_LABEL = JSON.stringify(['bosco', 'master-key-fingerprint']);

/** What to store for a manager: an opaque, versioned byte string. */
export interface ManagerKey {
  /** The manager data key, wrapped by the installation master key. */
  readonly wrappedKey: Uint8Array;
}

export interface RotatedManagerKey extends ManagerKey {
  /** The re-encrypted ciphertexts, in the order they were given. */
  readonly ciphertexts: readonly Uint8Array[];
}

export async function generateMasterKey(): Promise<Uint8Array> {
  await sodiumReady();
  return sodium.crypto_aead_xchacha20poly1305_ietf_keygen();
}

/**
 * Names a master key without revealing it: a BLAKE2b MAC of a fixed label, keyed by the master
 * key. Stored so key writers can tell which master key the database is under (rotation lock).
 */
export async function masterKeyFingerprint(masterKey: Uint8Array): Promise<Uint8Array> {
  await sodiumReady();
  requireLength(masterKey, KEY_BYTES, 'master key');
  return sodium.crypto_generichash(KEY_BYTES, MASTER_KEY_FINGERPRINT_LABEL, masterKey);
}

function withManagerKey<T>(
  wrappedKey: Uint8Array,
  ownerId: string,
  masterKey: Uint8Array,
  use: (managerKey: Uint8Array) => T,
): T {
  requireText(ownerId, 'ownerId');
  requireLength(masterKey, KEY_BYTES, 'master key');
  const managerKey = openAead(wrappedKey, managerKeyData(ownerId), masterKey);
  try {
    requireLength(managerKey, KEY_BYTES, 'wrapped key payload');
    return use(managerKey);
  } finally {
    sodium.memzero(managerKey);
  }
}

function opensUnder(wrappedKey: Uint8Array, ownerId: string, masterKey: Uint8Array): boolean {
  try {
    withManagerKey(wrappedKey, ownerId, masterKey, () => undefined);
    return true;
  } catch (error) {
    if (error instanceof CryptoError) return false;
    throw error;
  }
}

function withNewManagerKey<T>(use: (managerKey: Uint8Array) => T): T {
  const managerKey = sodium.crypto_aead_xchacha20poly1305_ietf_keygen();
  try {
    return use(managerKey);
  } finally {
    sodium.memzero(managerKey);
  }
}

/** A new manager's data key, wrapped by the master key. */
export async function generateManagerKey(
  masterKey: Uint8Array,
  ownerId: string,
): Promise<ManagerKey> {
  await sodiumReady();
  requireText(ownerId, 'ownerId');
  requireLength(masterKey, KEY_BYTES, 'master key');
  return withNewManagerKey((managerKey) => ({
    wrappedKey: wrapManagerKey(managerKey, ownerId, masterKey),
  }));
}

export async function encrypt(
  plaintext: string | Uint8Array,
  wrappedKey: Uint8Array,
  masterKey: Uint8Array,
  context: EncryptionContext,
): Promise<Uint8Array> {
  await sodiumReady();
  requireText(context.purpose, 'purpose');
  return withManagerKey(wrappedKey, context.ownerId, masterKey, (managerKey) =>
    sealAead(plaintext, contentData(context), managerKey),
  );
}

/** The caller owns the returned plaintext: zero it with `fill(0)` once used. */
export async function decrypt(
  ciphertext: Uint8Array,
  wrappedKey: Uint8Array,
  masterKey: Uint8Array,
  context: EncryptionContext,
): Promise<Uint8Array> {
  await sodiumReady();
  requireText(context.purpose, 'purpose');
  return withManagerKey(wrappedKey, context.ownerId, masterKey, (managerKey) => {
    try {
      return openAead(ciphertext, contentData(context), managerKey);
    } catch (error) {
      // A format this code cannot read is not "does not open": the data may be intact.
      if (error instanceof UnsupportedFormatError) throw error;
      if (error instanceof CryptoError)
        throw new CiphertextNotOpenedError(error.message, { cause: error });
      throw error;
    }
  });
}

/**
 * Master key rotation: wraps the same manager key under the new master key; data is untouched.
 * A key already wrapped under the new master key is returned as is, so an interrupted rotation
 * is resumed by running it again over every manager. Keep the old key until that run succeeds.
 */
export async function rewrapManagerKey(
  wrappedKey: Uint8Array,
  ownerId: string,
  oldMasterKey: Uint8Array,
  newMasterKey: Uint8Array,
): Promise<Uint8Array> {
  await sodiumReady();
  requireLength(newMasterKey, KEY_BYTES, 'master key');
  if (opensUnder(wrappedKey, ownerId, newMasterKey)) return wrappedKey;
  return withManagerKey(wrappedKey, ownerId, oldMasterKey, (managerKey) =>
    wrapManagerKey(managerKey, ownerId, newMasterKey),
  );
}

/**
 * Manager key rotation: decrypts every given ciphertext, then encrypts them under a fresh
 * manager key. All or nothing: one unreadable ciphertext fails the whole call. Store the new
 * wrapped key and every returned ciphertext in one transaction.
 */
export async function rotateManagerKey(
  wrappedKey: Uint8Array,
  masterKey: Uint8Array,
  ownerId: string,
  items: readonly StoredCiphertext[],
): Promise<RotatedManagerKey> {
  await sodiumReady();
  const opened: { plaintext: Uint8Array; context: EncryptionContext }[] = [];
  try {
    withManagerKey(wrappedKey, ownerId, masterKey, (managerKey) => {
      for (const item of items) {
        requireText(item.purpose, 'purpose');
        const context = { ownerId, purpose: item.purpose };
        opened.push({
          plaintext: openAead(item.ciphertext, contentData(context), managerKey),
          context,
        });
      }
    });
    return withNewManagerKey((managerKey) => ({
      wrappedKey: wrapManagerKey(managerKey, ownerId, masterKey),
      ciphertexts: opened.map(({ plaintext, context }) =>
        sealAead(plaintext, contentData(context), managerKey),
      ),
    }));
  } finally {
    for (const { plaintext } of opened) sodium.memzero(plaintext);
  }
}
