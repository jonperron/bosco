//! Port of `packages/crypto/src/envelope.ts`: one data key per manager, wrapped by the master key.

use crate::error::{CryptoError, ErrorKind, Result};
use crate::format::{
    EncryptionContext, content_data, manager_key_data, open_aead, require_text, seal_aead,
    wrap_manager_key,
};
use crate::keys::{ManagerKey, MasterKey, Plaintext};

/// A ciphertext as stored, with the purpose it was encrypted under.
#[derive(Debug, Clone, Copy)]
pub struct StoredCiphertext<'a> {
    pub ciphertext: &'a [u8],
    pub purpose: &'a str,
}

/// The result of a manager key rotation.
#[derive(Debug)]
pub struct RotatedManagerKey {
    /// The new manager data key, wrapped by the master key.
    pub wrapped_key: Vec<u8>,
    /// The re-encrypted ciphertexts, in the order they were given.
    pub ciphertexts: Vec<Vec<u8>>,
}

fn unwrap_manager_key(
    wrapped_key: &[u8],
    owner_id: &str,
    master_key: &MasterKey,
) -> Result<ManagerKey> {
    require_text(owner_id, "ownerId")?;
    let payload = open_aead(
        wrapped_key,
        &manager_key_data(owner_id),
        master_key.expose_secret(),
    )?;
    ManagerKey::from_payload(&payload)
}

/// A new manager's data key, wrapped by the master key: the opaque, versioned bytes to store.
pub fn generate_manager_key(master_key: &MasterKey, owner_id: &str) -> Result<Vec<u8>> {
    require_text(owner_id, "ownerId")?;
    let manager_key = ManagerKey::generate()?;
    wrap_manager_key(manager_key.bytes(), owner_id, master_key.expose_secret())
}

pub fn encrypt(
    plaintext: &[u8],
    wrapped_key: &[u8],
    master_key: &MasterKey,
    context: &EncryptionContext<'_>,
) -> Result<Vec<u8>> {
    require_text(context.purpose, "purpose")?;
    let manager_key = unwrap_manager_key(wrapped_key, context.owner_id, master_key)?;
    seal_aead(plaintext, &content_data(context), manager_key.bytes())
}

pub fn decrypt(
    ciphertext: &[u8],
    wrapped_key: &[u8],
    master_key: &MasterKey,
    context: &EncryptionContext<'_>,
) -> Result<Plaintext> {
    require_text(context.purpose, "purpose")?;
    let manager_key = unwrap_manager_key(wrapped_key, context.owner_id, master_key)?;
    open_aead(ciphertext, &content_data(context), manager_key.bytes())
        .map(Plaintext::new)
        .map_err(|error| match error.kind() {
            // A format this code cannot read is not "does not open": the data may be intact.
            ErrorKind::UnsupportedFormat => error,
            _ => CryptoError::new(ErrorKind::CiphertextNotOpened, error.message().to_owned()),
        })
}

/// Master key rotation: wraps the same manager key under the new master key; data is untouched.
/// A key already wrapped under the new master key is returned as is, so an interrupted rotation
/// is resumed by running it again over every manager. Keep the old key until that run succeeds.
pub fn rewrap_manager_key(
    wrapped_key: &[u8],
    owner_id: &str,
    old_master_key: &MasterKey,
    new_master_key: &MasterKey,
) -> Result<Vec<u8>> {
    if unwrap_manager_key(wrapped_key, owner_id, new_master_key).is_ok() {
        return Ok(wrapped_key.to_vec());
    }
    let manager_key = unwrap_manager_key(wrapped_key, owner_id, old_master_key)?;
    wrap_manager_key(
        manager_key.bytes(),
        owner_id,
        new_master_key.expose_secret(),
    )
}

/// Manager key rotation: decrypts every given ciphertext, then encrypts them under a fresh
/// manager key. All or nothing: one unreadable ciphertext fails the whole call. Store the new
/// wrapped key and every returned ciphertext in one transaction.
pub fn rotate_manager_key(
    wrapped_key: &[u8],
    master_key: &MasterKey,
    owner_id: &str,
    items: &[StoredCiphertext<'_>],
) -> Result<RotatedManagerKey> {
    let old_key = unwrap_manager_key(wrapped_key, owner_id, master_key)?;
    let opened = items
        .iter()
        .map(|item| {
            require_text(item.purpose, "purpose")?;
            let context = EncryptionContext {
                owner_id,
                purpose: item.purpose,
            };
            let plaintext = open_aead(item.ciphertext, &content_data(&context), old_key.bytes())?;
            Ok((plaintext, context))
        })
        .collect::<Result<Vec<_>>>()?;
    drop(old_key);
    let new_key = ManagerKey::generate()?;
    let ciphertexts = opened
        .iter()
        .map(|(plaintext, context)| seal_aead(plaintext, &content_data(context), new_key.bytes()))
        .collect::<Result<Vec<_>>>()?;
    Ok(RotatedManagerKey {
        wrapped_key: wrap_manager_key(new_key.bytes(), owner_id, master_key.expose_secret())?,
        ciphertexts,
    })
}
