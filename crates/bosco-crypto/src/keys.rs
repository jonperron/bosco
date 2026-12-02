//! Secret holders. None implements `Debug`, `Clone` or `Serialize`: the only way to the bytes is
//! an explicit `expose_secret`, and every buffer is zeroed on drop.

use blake2::Blake2bMac;
use blake2::digest::consts::U32;
use blake2::digest::{KeyInit, Mac};
use zeroize::Zeroizing;

use crate::error::{CryptoError, Result};
use crate::format::{KEY_BYTES, KeyBytes};

const MASTER_KEY_FINGERPRINT_LABEL: &str = r#"["bosco","master-key-fingerprint"]"#;

fn random_key() -> Result<Zeroizing<KeyBytes>> {
    let mut key = Zeroizing::new([0_u8; KEY_BYTES]);
    getrandom::fill(key.as_mut_slice())
        .map_err(|_| CryptoError::crypto("the system random generator failed"))?;
    Ok(key)
}

fn key_from_slice(bytes: &[u8], label: &str) -> Result<Zeroizing<KeyBytes>> {
    if bytes.len() != KEY_BYTES {
        return Err(CryptoError::crypto(format!(
            "{label} must be {KEY_BYTES} bytes"
        )));
    }
    let mut key = Zeroizing::new([0_u8; KEY_BYTES]);
    key.copy_from_slice(bytes);
    Ok(key)
}

/// The installation master key.
pub struct MasterKey(Zeroizing<KeyBytes>);

impl MasterKey {
    /// A fresh random key.
    pub fn generate() -> Result<Self> {
        random_key().map(Self)
    }

    /// Copies the key; the caller still owns (and should zero) `bytes`.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        key_from_slice(bytes, "master key").map(Self)
    }

    pub fn expose_secret(&self) -> &[u8; KEY_BYTES] {
        &self.0
    }

    /// Names the master key without revealing it: keyed BLAKE2b-256 of a fixed label (libsodium
    /// `crypto_generichash(32, label, key)`). Stored so key writers can tell which master key the
    /// database is under (rotation lock).
    pub fn fingerprint(&self) -> Result<[u8; 32]> {
        let mut mac = <Blake2bMac<U32> as KeyInit>::new_from_slice(self.0.as_slice())
            .map_err(|_| CryptoError::crypto("invalid master key length"))?;
        mac.update(MASTER_KEY_FINGERPRINT_LABEL.as_bytes());
        Ok(mac.finalize().into_bytes().into())
    }
}

/// A manager data key, only ever held unwrapped inside this crate.
pub(crate) struct ManagerKey(Zeroizing<KeyBytes>);

impl ManagerKey {
    pub(crate) fn generate() -> Result<Self> {
        random_key().map(Self)
    }

    pub(crate) fn from_payload(payload: &[u8]) -> Result<Self> {
        key_from_slice(payload, "wrapped key payload").map(Self)
    }

    pub(crate) fn bytes(&self) -> &KeyBytes {
        &self.0
    }
}

/// Decrypted data. Zeroed on drop; read it through `expose_secret`.
pub struct Plaintext(Zeroizing<Vec<u8>>);

impl Plaintext {
    pub(crate) fn new(bytes: Zeroizing<Vec<u8>>) -> Self {
        Self(bytes)
    }

    pub fn expose_secret(&self) -> &[u8] {
        &self.0
    }
}
