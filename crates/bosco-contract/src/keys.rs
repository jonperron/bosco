//! The installation master key and each manager's data key (lot R4 step 5; port of
//! `apps/api/src/crypto/master-key.ts` and `manager-keys.service.ts`). Keys stay in
//! `bosco-crypto`'s secret holders (no `Debug`, `Clone` or `Serialize`, zeroed on drop);
//! decrypted data comes back as a [`Plaintext`].

use std::ffi::OsStr;

use bosco_crypto::{
    CryptoError, EncryptionContext, MasterKey, Plaintext, decrypt, encrypt, generate_manager_key,
    load_master_key_from_file,
};
use bosco_db::DriverError;
use bosco_db::manager_keys::{self, ManagerKeyError, StoredManagerKey};
use sqlx::PgPool;

use crate::ManagerContext;

/// Message of [`KeyError::NoMasterKey`] (Nest `NO_MASTER_KEY`).
pub const NO_MASTER_KEY: &str = "Encryption is not configured: set BOSCO_MASTER_KEY_FILE.";
/// Message of [`KeyError::KeyExists`] (Nest `KEY_EXISTS`).
pub const KEY_EXISTS: &str = "You already have an encryption key.";
/// Message of [`KeyError::NoManagerKey`] (Nest `NO_MANAGER_KEY`).
pub const NO_MANAGER_KEY: &str = "This manager has no encryption key yet.";
/// Seconds a client waits before retrying a [`KeyError::MasterKeyBusy`] or
/// [`KeyError::MasterKeyMismatch`]: the master key lock bound of `bosco-db`.
pub const MASTER_KEY_RETRY_AFTER_SECONDS: u64 = 5;

/// What a manager key operation can refuse. The HTTP mapping (status, body code, Retry-After)
/// is in `openwiki/architecture/rust-contract-keys.md`; messages are Nest's, word for word.
#[derive(Debug, thiserror::Error)]
pub enum KeyError {
    #[error("{NO_MASTER_KEY}")]
    NoMasterKey,
    #[error("{KEY_EXISTS}")]
    KeyExists,
    #[error("{NO_MANAGER_KEY}")]
    NoManagerKey,
    /// A rotation holds the master key state, or a lock or statement went past its bound.
    #[error("A master key rotation or a key write is in progress; try again shortly.")]
    MasterKeyBusy,
    /// The database moved to another master key: this process must restart with the new file.
    #[error("The database is under another master key: restart with the current master key file.")]
    MasterKeyMismatch,
    /// Encrypt or decrypt failed (another purpose, tampered data, unsupported format).
    #[error(transparent)]
    Crypto(#[from] CryptoError),
    #[error(transparent)]
    Query(DriverError),
}

impl KeyError {
    /// Stable code of the 503 body, as in Nest; `None` for the other variants.
    pub fn code(&self) -> Option<&'static str> {
        match self {
            Self::MasterKeyBusy => Some("master_key_busy"),
            Self::MasterKeyMismatch => Some("master_key_mismatch"),
            _ => None,
        }
    }
}

impl From<ManagerKeyError> for KeyError {
    fn from(error: ManagerKeyError) -> Self {
        match error {
            ManagerKeyError::MasterKeyBusy => Self::MasterKeyBusy,
            ManagerKeyError::MasterKeyMismatch => Self::MasterKeyMismatch,
            ManagerKeyError::Query(driver) => Self::Query(driver),
        }
    }
}

/// Why the API refuses to start on its master key configuration.
#[derive(Debug, thiserror::Error)]
pub enum MasterKeyStartupError {
    /// The file is configured but unreadable or malformed; the message never holds the key.
    #[error(transparent)]
    File(#[from] CryptoError),
    #[error(
        "The master key file does not match the database: it was rotated, or the file is stale \
         or wrong. Point BOSCO_MASTER_KEY_FILE at the current key file."
    )]
    Mismatch,
    #[error(transparent)]
    Database(#[from] ManagerKeyError),
}

/// Loads the master key of `BOSCO_MASTER_KEY_FILE` (`path`) and checks it against the stored
/// state. `None` when no file is configured, so installs that need no encryption still start.
/// Refuses a file that is unreadable or malformed, and a key that is not the one the database
/// is under (a rotation ran, or the file is stale or wrong). No stored state yet accepts any
/// key: the first key creation records its fingerprint.
pub async fn load_master_key(
    pool: &PgPool,
    path: Option<&OsStr>,
) -> Result<Option<MasterKey>, MasterKeyStartupError> {
    let Some(path) = path else { return Ok(None) };
    let master_key = load_master_key_from_file(Some(path))?;
    let stored = manager_keys::find_master_key_fingerprint(pool).await?;
    match stored {
        Some(stored) if !same_bytes(&stored, &master_key.fingerprint()?) => {
            Err(MasterKeyStartupError::Mismatch)
        }
        _ => Ok(Some(master_key)),
    }
}

/// Byte equality whose time depends on the length only, as Node's `timingSafeEqual`.
pub(crate) fn same_bytes(left: &[u8], right: &[u8]) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .fold(0, |diff, (a, b)| diff | (a ^ b))
            == 0
}

/// Whether the manager has a key, and whether the install can encrypt at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ManagerKeyStatus {
    pub has_key: bool,
    pub encryption_available: bool,
}

/// Each manager's data key, wrapped by the installation master key, and the encrypt/decrypt
/// the module contract exposes for the current manager.
pub struct ManagerKeys {
    pool: PgPool,
    master_key: Option<MasterKey>,
}

impl ManagerKeys {
    /// `master_key` is what [`load_master_key`] returned at startup.
    pub fn new(pool: PgPool, master_key: Option<MasterKey>) -> Self {
        Self { pool, master_key }
    }

    pub async fn status(&self, manager: &ManagerContext) -> Result<ManagerKeyStatus, KeyError> {
        let key = manager_keys::find_manager_key(&self.pool, manager.person_id().0).await?;
        Ok(ManagerKeyStatus {
            has_key: key.is_some(),
            encryption_available: self.master_key.is_some(),
        })
    }

    /// Creates the manager's key. [`KeyError::KeyExists`] when they already have one, also for
    /// every loser of concurrent first requests (the primary key keeps one row).
    pub async fn create(&self, manager: &ManagerContext) -> Result<(), KeyError> {
        let master_key = self.require_master_key()?;
        let id = manager.person_id().0;
        if manager_keys::find_manager_key(&self.pool, id)
            .await?
            .is_some()
        {
            return Err(KeyError::KeyExists);
        }
        let key = StoredManagerKey {
            wrapped_key: generate_manager_key(master_key, &id.to_string())?,
        };
        let fingerprint = master_key.fingerprint()?;
        if manager_keys::insert_manager_key(&self.pool, id, &key, &fingerprint).await? {
            Ok(())
        } else {
            Err(KeyError::KeyExists)
        }
    }

    /// Encrypts for the manager; `purpose` names the data and its record, e.g. `note:<id>`.
    pub async fn encrypt_for(
        &self,
        manager: &ManagerContext,
        plaintext: &[u8],
        purpose: &str,
    ) -> Result<Vec<u8>, KeyError> {
        let (master_key, wrapped_key) = self.wrapped_key_of(manager).await?;
        let owner_id = manager.person_id().0.to_string();
        let context = EncryptionContext {
            owner_id: &owner_id,
            purpose,
        };
        Ok(encrypt(plaintext, &wrapped_key, master_key, &context)?)
    }

    /// Only the owner's key opens it, under the same purpose.
    pub async fn decrypt_for(
        &self,
        manager: &ManagerContext,
        ciphertext: &[u8],
        purpose: &str,
    ) -> Result<Plaintext, KeyError> {
        let (master_key, wrapped_key) = self.wrapped_key_of(manager).await?;
        let owner_id = manager.person_id().0.to_string();
        let context = EncryptionContext {
            owner_id: &owner_id,
            purpose,
        };
        Ok(decrypt(ciphertext, &wrapped_key, master_key, &context)?)
    }

    fn require_master_key(&self) -> Result<&MasterKey, KeyError> {
        self.master_key.as_ref().ok_or(KeyError::NoMasterKey)
    }

    async fn wrapped_key_of(
        &self,
        manager: &ManagerContext,
    ) -> Result<(&MasterKey, Vec<u8>), KeyError> {
        let master_key = self.require_master_key()?;
        let key = manager_keys::find_manager_key(&self.pool, manager.person_id().0)
            .await?
            .ok_or(KeyError::NoManagerKey)?;
        Ok((master_key, key.wrapped_key))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_bytes_compares_length_and_content() {
        assert!(same_bytes(b"abc", b"abc"), "equal");
        assert!(!same_bytes(b"abc", b"abd"), "one byte differs");
        assert!(!same_bytes(b"abc", b"ab"), "lengths differ");
    }

    #[test]
    fn only_the_master_key_state_errors_carry_a_code() {
        assert_eq!(KeyError::MasterKeyBusy.code(), Some("master_key_busy"));
        assert_eq!(
            KeyError::MasterKeyMismatch.code(),
            Some("master_key_mismatch")
        );
        assert_eq!(KeyError::KeyExists.code(), None);
        assert_eq!(KeyError::NoMasterKey.to_string(), NO_MASTER_KEY);
    }
}
