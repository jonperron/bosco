//! Master key rotation over every stored manager key (port of
//! `apps/api/src/crypto/master-key-rotation.ts`). Data is untouched: the manager keys themselves
//! do not change, only their wrapping.

use bosco_crypto::{CryptoError, MasterKey, rewrap_manager_key};
use bosco_db::manager_keys::{self, ManagerKeyError, WrappedManagerKey};
use bosco_db::{DbError, DriverError};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use crate::master_key::same_bytes;

/// Keys rewrapped per transaction, as in Nest.
pub const DEFAULT_ROTATION_BATCH_SIZE: u32 = 100;

/// What a rotation did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MasterKeyRotationResult {
    /// Keys moved from the old master key to the new one by this run.
    pub rewrapped: u64,
    /// Keys already under the new master key (an earlier, interrupted run), or deleted meanwhile.
    pub already_current: u64,
}

/// Why a rotation stopped. Messages are fixed text plus a manager id, never key material.
#[derive(Debug, thiserror::Error)]
pub enum MasterKeyRotationError {
    #[error("the old and new master keys are the same key")]
    SameKey,
    #[error("--batch-size must be a positive integer")]
    ZeroBatchSize,
    #[error("cannot rewrap the key of manager {manager}: it opens under neither key file")]
    Unopenable { manager: Uuid },
    /// The old key file is not the master key the database is under.
    #[error("the old key file is not the master key the database is under")]
    MasterKeyMismatch,
    #[error("A master key rotation or a key write is in progress; try again shortly.")]
    MasterKeyBusy,
    #[error(transparent)]
    Crypto(#[from] CryptoError),
    /// A database or connection failure; [`DriverError`] shows no parameter values.
    #[error(transparent)]
    Query(DriverError),
    #[error(transparent)]
    Connect(DbError),
}

impl MasterKeyRotationError {
    /// The SQLSTATE of a database failure, for an operator message. `None` for the other
    /// variants and for a connection failure (the pool reports a timeout, not Node's errno).
    pub fn database_code(&self) -> Option<String> {
        match self {
            Self::Query(driver)
            | Self::Connect(DbError::Connect(driver) | DbError::Query(driver)) => driver.code(),
            _ => None,
        }
    }
}

impl From<ManagerKeyError> for MasterKeyRotationError {
    fn from(error: ManagerKeyError) -> Self {
        match error {
            ManagerKeyError::MasterKeyMismatch => Self::MasterKeyMismatch,
            ManagerKeyError::MasterKeyBusy => Self::MasterKeyBusy,
            ManagerKeyError::Query(driver) => Self::Query(driver),
        }
    }
}

impl From<sqlx::Error> for MasterKeyRotationError {
    fn from(error: sqlx::Error) -> Self {
        ManagerKeyError::from(error).into()
    }
}

fn rewrap(
    wrapped_key: &[u8],
    manager: Uuid,
    old_master_key: &MasterKey,
    new_master_key: &MasterKey,
) -> Result<Vec<u8>, MasterKeyRotationError> {
    rewrap_manager_key(
        wrapped_key,
        &manager.to_string(),
        old_master_key,
        new_master_key,
    )
    .map_err(|_| MasterKeyRotationError::Unopenable { manager })
}

/// Rewraps one key with a compare-and-swap; true when this run moved it. When another writer
/// changed the row since it was read (a concurrent run), re-reads it and decides again.
async fn rewrap_row(
    conn: &mut PgConnection,
    row: WrappedManagerKey,
    old_master_key: &MasterKey,
    new_master_key: &MasterKey,
) -> Result<bool, MasterKeyRotationError> {
    let id = row.manager_person_id;
    let mut current = Some(row.wrapped_key);
    while let Some(bytes) = current {
        let next = rewrap(&bytes, id, old_master_key, new_master_key)?;
        // A fresh wrap has a fresh random nonce: equal bytes mean already under the new key.
        if next == bytes {
            return Ok(false);
        }
        if manager_keys::replace_wrapped_key(&mut *conn, id, &bytes, &next).await? {
            return Ok(true);
        }
        current = manager_keys::find_manager_key(&mut *conn, id)
            .await?
            .map(|key| key.wrapped_key);
    }
    // The row was deleted meanwhile: nothing left to rewrap.
    Ok(false)
}

/// Rotates the master key of every stored manager key. First checks the old key against a
/// stored key, then switches the stored fingerprint, so a process still holding the old key can
/// no longer create keys (mismatch) and creation waits for the end (busy). Then rewraps the
/// keys in manager order, one transaction per batch, and reopens creation. Interrupted, it is
/// resumed by running it again with the same files: keys already under the new key are skipped.
pub async fn rotate_master_key(
    pool: &PgPool,
    old_master_key: &MasterKey,
    new_master_key: &MasterKey,
    batch_size: u32,
) -> Result<MasterKeyRotationResult, MasterKeyRotationError> {
    let old_fingerprint = old_master_key.fingerprint()?;
    let new_fingerprint = new_master_key.fingerprint()?;
    if same_bytes(&old_fingerprint, &new_fingerprint) {
        return Err(MasterKeyRotationError::SameKey);
    }
    // A zero batch reads no rows: the run would finish without rewrapping anything.
    if batch_size == 0 {
        return Err(MasterKeyRotationError::ZeroBatchSize);
    }
    // Fails before any change when a stored key opens under neither file (wrong old key file).
    let mut tx = manager_keys::begin_manager_key_transaction(pool).await?;
    let sample = manager_keys::list_manager_keys_after(&mut *tx, None, 1).await?;
    tx.commit().await?;
    if let Some(row) = sample.first() {
        rewrap(
            &row.wrapped_key,
            row.manager_person_id,
            old_master_key,
            new_master_key,
        )?;
    }
    manager_keys::switch_master_key(pool, &old_fingerprint, &new_fingerprint).await?;
    let mut result = MasterKeyRotationResult {
        rewrapped: 0,
        already_current: 0,
    };
    let mut after = None;
    loop {
        let mut tx = manager_keys::begin_manager_key_transaction(pool).await?;
        let rows = manager_keys::list_manager_keys_after(&mut *tx, after, batch_size).await?;
        let Some(last) = rows.last().map(|row| row.manager_person_id) else {
            break;
        };
        for row in rows {
            if rewrap_row(&mut tx, row, old_master_key, new_master_key).await? {
                result.rewrapped += 1;
            } else {
                result.already_current += 1;
            }
        }
        tx.commit().await?;
        after = Some(last);
    }
    manager_keys::finish_master_key_rotation(pool, &new_fingerprint).await?;
    Ok(result)
}

/// [`rotate_master_key`] on its own pool to `database_url`, closed afterwards: the operator
/// command's entry point, so it needs no database crate of its own.
pub async fn rotate_master_key_at(
    database_url: &str,
    old_master_key: &MasterKey,
    new_master_key: &MasterKey,
    batch_size: u32,
) -> Result<MasterKeyRotationResult, MasterKeyRotationError> {
    let pool = bosco_db::connect(database_url)
        .await
        .map_err(MasterKeyRotationError::Connect)?;
    let result = rotate_master_key(&pool, old_master_key, new_master_key, batch_size).await;
    pool.close().await;
    result
}
