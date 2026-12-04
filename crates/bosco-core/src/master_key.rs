//! The installation master key at startup (port of `apps/api/src/crypto/master-key.ts`):
//! load the configured file and check it against the stored state.

use std::ffi::OsStr;

use bosco_crypto::{CryptoError, MasterKey, load_master_key_from_file};
use bosco_db::manager_keys::{self, ManagerKeyError};
use sqlx::PgPool;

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_bytes_compares_length_and_content() {
        assert!(same_bytes(b"abc", b"abc"), "equal");
        assert!(!same_bytes(b"abc", b"abd"), "one byte differs");
        assert!(!same_bytes(b"abc", b"ab"), "lengths differ");
    }
}
