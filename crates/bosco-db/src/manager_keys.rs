//! Manager keys and the master key state (port of `packages/db/src/manager-keys.ts`). The
//! database stores bytes only: wrapped keys and fingerprints are opaque, versioned byte strings
//! made by the crypto layer, compared here byte for byte.

use std::fmt;

use sqlx::{PgConnection, PgExecutor, PgPool, Postgres, Transaction};
use uuid::Uuid;

use crate::DriverError;
use crate::migrate::LOCK_NOT_AVAILABLE;

const QUERY_CANCELED: &str = "57014";

/// What can go wrong with a manager key or the master key state.
#[derive(Debug, thiserror::Error)]
pub enum ManagerKeyError {
    /// The stored master key fingerprint is not the caller's: the master key was rotated.
    #[error("the database is under another master key: restart with the current master key file")]
    MasterKeyMismatch,
    /// A rotation runs or was interrupted, or a lock or statement went past its bound (5 s lock
    /// wait, 30 s statement) inside a manager key transaction. Any lock timeout (55P03) or
    /// cancelled statement (57014) maps here, also from a caller's own executor: the batch
    /// reads and swaps run on the caller's transaction, so the mapping cannot be narrower.
    #[error("a master key rotation or a key write is in progress; try again shortly")]
    MasterKeyBusy,
    #[error("database query failed: {0}")]
    Query(DriverError),
}

impl ManagerKeyError {
    /// Stable code for HTTP error bodies, as in Nest; `None` for a database failure.
    pub fn code(&self) -> Option<&'static str> {
        match self {
            Self::MasterKeyMismatch => Some("master_key_mismatch"),
            Self::MasterKeyBusy => Some("master_key_busy"),
            Self::Query(_) => None,
        }
    }
}

impl From<sqlx::Error> for ManagerKeyError {
    fn from(error: sqlx::Error) -> Self {
        // The bounds of begin_manager_key_transaction; see MasterKeyBusy.
        match error.as_database_error().and_then(|db| db.code()) {
            Some(code) if code == LOCK_NOT_AVAILABLE || code == QUERY_CANCELED => {
                Self::MasterKeyBusy
            }
            _ => Self::Query(error.into()),
        }
    }
}

/// A manager's key as stored: an opaque, versioned byte string. Debug prints its length only.
#[derive(Clone, PartialEq, Eq)]
pub struct StoredManagerKey {
    pub wrapped_key: Vec<u8>,
}

impl fmt::Debug for StoredManagerKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StoredManagerKey")
            .field("wrapped_key", &ByteCount(&self.wrapped_key))
            .finish()
    }
}

/// One row of a rotation page. Debug prints the key's length only.
#[derive(Clone, PartialEq, Eq)]
pub struct WrappedManagerKey {
    pub manager_person_id: Uuid,
    pub wrapped_key: Vec<u8>,
}

impl fmt::Debug for WrappedManagerKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WrappedManagerKey")
            .field("manager_person_id", &self.manager_person_id)
            .field("wrapped_key", &ByteCount(&self.wrapped_key))
            .finish()
    }
}

struct ByteCount<'a>(&'a [u8]);

impl fmt::Debug for ByteCount<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} bytes", self.0.len())
    }
}

/// Begins a transaction on the manager keys whose waits are bounded: 5 s per lock, 30 s per
/// statement. A wait past the bound fails with [`ManagerKeyError::MasterKeyBusy`] (through the
/// error conversion), so a busy row fails a rotation batch instead of stalling it. The caller
/// commits; dropping the transaction rolls it back.
pub async fn begin_manager_key_transaction(
    pool: &PgPool,
) -> Result<Transaction<'static, Postgres>, ManagerKeyError> {
    let mut tx = pool.begin().await?;
    sqlx::query!("set local lock_timeout = '5s'")
        .execute(&mut *tx)
        .await?;
    sqlx::query!("set local statement_timeout = '30s'")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

struct MasterKeyState {
    fingerprint: Vec<u8>,
    rotating: bool,
}

/// Records `fingerprint` when there is no state row yet, then locks the row and returns it.
async fn lock_state(
    conn: &mut PgConnection,
    fingerprint: &[u8],
    exclusive: bool,
) -> Result<MasterKeyState, ManagerKeyError> {
    sqlx::query!(
        "insert into core.master_key_state (fingerprint) values ($1) on conflict do nothing",
        fingerprint,
    )
    .execute(&mut *conn)
    .await?;
    let state = if exclusive {
        sqlx::query_as!(
            MasterKeyState,
            "select fingerprint, rotating from core.master_key_state for update"
        )
        .fetch_one(&mut *conn)
        .await?
    } else {
        sqlx::query_as!(
            MasterKeyState,
            "select fingerprint, rotating from core.master_key_state for share"
        )
        .fetch_one(&mut *conn)
        .await?
    };
    Ok(state)
}

/// Stores the manager's first key. Returns false, writing nothing, when they already have one:
/// of concurrent first creations exactly one wins, decided by the primary key. Refuses with
/// [`ManagerKeyError::MasterKeyMismatch`] when the database is under another master key than the
/// one whose fingerprint is given (a rotation ran: the key would be unreadable after the switch),
/// and with [`ManagerKeyError::MasterKeyBusy`] while a rotation has not finished.
pub async fn insert_manager_key(
    pool: &PgPool,
    manager_person_id: Uuid,
    key: &StoredManagerKey,
    master_key_fingerprint: &[u8],
) -> Result<bool, ManagerKeyError> {
    let mut tx = begin_manager_key_transaction(pool).await?;
    let state = lock_state(&mut tx, master_key_fingerprint, false).await?;
    if state.fingerprint != master_key_fingerprint {
        return Err(ManagerKeyError::MasterKeyMismatch);
    }
    if state.rotating {
        return Err(ManagerKeyError::MasterKeyBusy);
    }
    let inserted = sqlx::query!(
        "insert into core.manager_key (manager_person_id, wrapped_key) values ($1, $2)
         on conflict (manager_person_id) do nothing",
        manager_person_id,
        key.wrapped_key,
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(inserted.rows_affected() == 1)
}

/// The manager's stored key, or `None` before their first.
pub async fn find_manager_key(
    executor: impl PgExecutor<'_>,
    manager_person_id: Uuid,
) -> Result<Option<StoredManagerKey>, ManagerKeyError> {
    let key = sqlx::query_as!(
        StoredManagerKey,
        "select wrapped_key from core.manager_key where manager_person_id = $1",
        manager_person_id,
    )
    .fetch_optional(executor)
    .await?;
    Ok(key)
}

/// The fingerprint of the master key the database is under, or `None` before any key was
/// written.
pub async fn find_master_key_fingerprint(
    executor: impl PgExecutor<'_>,
) -> Result<Option<Vec<u8>>, ManagerKeyError> {
    let fingerprint = sqlx::query_scalar!("select fingerprint from core.master_key_state")
        .fetch_optional(executor)
        .await?;
    Ok(fingerprint)
}

/// First step of a master key rotation: the state moves from the old fingerprint to the new
/// one, after every key write in flight under the old key has committed. A state already on the
/// new fingerprint is a resumed rotation; any other fingerprint means the old key file is wrong
/// ([`ManagerKeyError::MasterKeyMismatch`]). Key creation stays refused until
/// [`finish_master_key_rotation`].
pub async fn switch_master_key(
    pool: &PgPool,
    old_fingerprint: &[u8],
    new_fingerprint: &[u8],
) -> Result<(), ManagerKeyError> {
    let mut tx = begin_manager_key_transaction(pool).await?;
    let state = lock_state(&mut tx, new_fingerprint, true).await?;
    if state.fingerprint != old_fingerprint && state.fingerprint != new_fingerprint {
        return Err(ManagerKeyError::MasterKeyMismatch);
    }
    sqlx::query!(
        "update core.master_key_state set fingerprint = $1, rotating = true, updated_at = now()",
        new_fingerprint,
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Last step of a master key rotation, once every key is rewrapped: key creation reopens. A
/// state under another fingerprint is left as it is.
pub async fn finish_master_key_rotation(
    pool: &PgPool,
    new_fingerprint: &[u8],
) -> Result<(), ManagerKeyError> {
    let mut tx = begin_manager_key_transaction(pool).await?;
    sqlx::query!(
        "update core.master_key_state set rotating = false, updated_at = now()
         where fingerprint = $1",
        new_fingerprint,
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// One page of wrapped keys in manager order, after `after_manager_id` (`None`: from the start).
/// A rotation batch passes the transaction of [`begin_manager_key_transaction`], so its waits
/// stay bounded; [`replace_wrapped_key`] likewise.
pub async fn list_manager_keys_after(
    executor: impl PgExecutor<'_>,
    after_manager_id: Option<Uuid>,
    limit: u32,
) -> Result<Vec<WrappedManagerKey>, ManagerKeyError> {
    let keys = sqlx::query_as!(
        WrappedManagerKey,
        "select manager_person_id, wrapped_key from core.manager_key
         where $1::uuid is null or manager_person_id > $1
         order by manager_person_id limit $2",
        after_manager_id,
        i64::from(limit),
    )
    .fetch_all(executor)
    .await?;
    Ok(keys)
}

/// Compare-and-swap: replaces the wrapped key only while the row still holds `expected`, the
/// bytes the caller read. False means another writer changed it first; re-read and decide again.
pub async fn replace_wrapped_key(
    executor: impl PgExecutor<'_>,
    manager_person_id: Uuid,
    expected: &[u8],
    wrapped_key: &[u8],
) -> Result<bool, ManagerKeyError> {
    let replaced = sqlx::query!(
        "update core.manager_key set wrapped_key = $3, updated_at = now()
         where manager_person_id = $1 and wrapped_key = $2",
        manager_person_id,
        expected,
        wrapped_key,
    )
    .execute(executor)
    .await?;
    Ok(replaced.rows_affected() == 1)
}
