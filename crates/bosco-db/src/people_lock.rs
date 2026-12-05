//! The people-writes lock, shared with the Nest API while both run side by side.

use sqlx::{PgConnection, Postgres, Transaction};

use crate::DriverError;
use crate::migrate::LOCK_NOT_AVAILABLE;

/// What can go wrong while taking the people-writes lock.
#[derive(Debug, thiserror::Error)]
pub enum PeopleLockError {
    /// The lock was not granted in time: another writer holds it. Retry later (HTTP 503).
    #[error("another people write is in progress; try again shortly")]
    Busy,
    #[error("database query failed: {0}")]
    Query(#[from] DriverError),
}

impl From<sqlx::Error> for PeopleLockError {
    fn from(error: sqlx::Error) -> Self {
        Self::Query(error.into())
    }
}

/// Every writer of people and manager attachments (CSV import, manual entry, handover, first
/// sign-in) queues here until commit, so none reads a state another is about to change. The
/// wait is bounded (5 s, as in Nest); the key is the one Nest takes.
pub(crate) async fn lock_people_writes(
    tx: &mut Transaction<'_, Postgres>,
) -> Result<(), PeopleLockError> {
    let conn: &mut PgConnection = tx;
    sqlx::query!("set local lock_timeout = '5s'")
        .execute(&mut *conn)
        .await?;
    sqlx::query!("select pg_advisory_xact_lock(hashtext('bosco.people_import'))")
        .execute(&mut *conn)
        .await
        .map_err(busy_or_query)?;
    // The bound covers this wait only: later row locks keep the session default.
    sqlx::query!("set local lock_timeout = default")
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// The people-writes lock in shared mode, on `connection` until its transaction ends: every
/// people writer (erasure included) waits for it, writers of other data do not wait for each
/// other. The wait is bounded by the caller's `lock_timeout` ([`PeopleLockError::Busy`]).
pub(crate) async fn share_people_lock(
    connection: &mut PgConnection,
) -> Result<(), PeopleLockError> {
    sqlx::query("select pg_advisory_xact_lock_shared(hashtext('bosco.people_import'))")
        .execute(connection)
        .await
        .map_err(busy_or_query)?;
    Ok(())
}

pub(crate) fn busy_or_query(error: sqlx::Error) -> PeopleLockError {
    match error.as_database_error().and_then(|db| db.code()) {
        Some(code) if code == LOCK_NOT_AVAILABLE => PeopleLockError::Busy,
        _ => PeopleLockError::from(error),
    }
}
