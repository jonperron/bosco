//! The people-writes lock: one advisory lock every people writer takes.

use sqlx::{PgConnection, Postgres, Transaction};
use uuid::Uuid;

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
/// wait is bounded (5 s); the key is the one the removed Nest API took.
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

/// The per-person erasure lock, exclusive, until `tx` ends: an erasure takes it on the erased
/// person before the people-writes lock (always in that order: no one holding the people-writes
/// lock waits for a person lock), so it waits for every export that shows the person
/// ([`share_person_locks`]) without stalling other people writes, 5 s at most
/// ([`PeopleLockError::Busy`]).
pub(crate) async fn lock_person_erasure(
    tx: &mut Transaction<'_, Postgres>,
    person_id: Uuid,
) -> Result<(), PeopleLockError> {
    let conn: &mut PgConnection = tx;
    sqlx::query("set local lock_timeout = '5s'")
        .execute(&mut *conn)
        .await?;
    sqlx::query(
        "select pg_advisory_xact_lock(hashtext('bosco.person_erasure'), hashtext($1::text))",
    )
    .bind(person_id)
    .execute(&mut *conn)
    .await
    .map_err(busy_or_query)?;
    sqlx::query("set local lock_timeout = default")
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// The per-person erasure locks of `people` in shared mode, in id order, on `connection` until
/// its transaction ends: their erasures wait, nothing else does. The two-key form is a key
/// space of its own, apart from the one-key people-writes lock; two ids hashing alike only make
/// an erasure wait needlessly. The wait is bounded by the caller's `lock_timeout`.
pub(crate) async fn share_person_locks(
    connection: &mut PgConnection,
    people: &[Uuid],
) -> Result<(), PeopleLockError> {
    let mut sorted = people.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    for person_id in sorted {
        sqlx::query(
            "select pg_advisory_xact_lock_shared(hashtext('bosco.person_erasure'), \
             hashtext($1::text))",
        )
        .bind(person_id)
        .execute(&mut *connection)
        .await
        .map_err(busy_or_query)?;
    }
    Ok(())
}

pub(crate) fn busy_or_query(error: sqlx::Error) -> PeopleLockError {
    match error.as_database_error().and_then(|db| db.code()) {
        Some(code) if code == LOCK_NOT_AVAILABLE => PeopleLockError::Busy,
        _ => PeopleLockError::from(error),
    }
}
