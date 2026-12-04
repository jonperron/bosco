//! Write transactions that must not outlive an erasure. The erasure holds the core's people
//! lock from before its module step until the core commit; a write here takes it shared first,
//! then its own row locks, then checks again what it writes about. Lock order: the people lock,
//! then module rows, as the erasure takes them, so no cycle can form.

use bosco_contract::{CoreContract, ManagerHold, PersonId};
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

use crate::errors::{CareerError, MANAGER_GONE, PERSON_NOT_MANAGED};

/// `set local lock_timeout` at [`crate::errors::PATH_LOCK_SECONDS`]; a unit test keeps the two
/// in step.
pub const LOCK_TIMEOUT: &str = "set local lock_timeout = '5s'";

/// Bounds any statement of the transaction. Above the lock wait, or Postgres cancels a lock
/// wait as a statement timeout first and the busy answer becomes a plain 500.
const STATEMENT_TIMEOUT: &str = "set local statement_timeout = '10s'";

/// Opens a write transaction that records the manager: their erasure waits for it to end, and
/// once they are erased it is refused ([`MANAGER_GONE`]), so no row names them afterwards.
/// `busy` answers a people write holding the lock past [`LOCK_TIMEOUT`].
pub async fn begin_as_manager(
    core: &CoreContract,
    db: &PgPool,
    busy: CareerError,
) -> Result<Transaction<'static, Postgres>, CareerError> {
    let mut tx = db.begin().await?;
    // Bounds every lock wait of the transaction: a stuck writer must not hang the others.
    sqlx::query(LOCK_TIMEOUT).execute(&mut *tx).await?;
    sqlx::query(STATEMENT_TIMEOUT).execute(&mut *tx).await?;
    match core.hold_manager(&mut tx).await? {
        ManagerHold::Held => Ok(tx),
        ManagerHold::Gone => Err(MANAGER_GONE),
        ManagerHold::Busy => Err(busy),
    }
}

/// [`begin_as_manager`] for a write about `person`, checked under the lock: neither the
/// person's nor the manager's erasure can commit before this transaction ends, and a write
/// about a person erased (or handed over) meanwhile is refused ([`PERSON_NOT_MANAGED`]).
pub async fn begin_for_person(
    core: &CoreContract,
    db: &PgPool,
    person: Uuid,
) -> Result<Transaction<'static, Postgres>, CareerError> {
    let tx = begin_as_manager(core, db, CareerError::PeopleBusy).await?;
    if core.find_person(PersonId(person)).await?.is_none() {
        return Err(PERSON_NOT_MANAGED);
    }
    Ok(tx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::errors::PATH_LOCK_SECONDS;

    #[test]
    fn lock_timeout_matches_the_retry_after_seconds() {
        assert_eq!(
            LOCK_TIMEOUT,
            format!("set local lock_timeout = '{PATH_LOCK_SECONDS}s'"),
            "lock timeout and Retry-After agree"
        );
    }

    #[test]
    fn statement_timeout_outlasts_the_lock_wait() {
        let seconds = |statement: &str| -> u64 {
            statement
                .trim_end_matches("s'")
                .rsplit('\'')
                .next()
                .and_then(|value| value.parse().ok())
                .unwrap_or(0)
        };
        assert!(
            seconds(STATEMENT_TIMEOUT) > seconds(LOCK_TIMEOUT),
            "a lock wait times out as a lock wait, not as a statement"
        );
    }
}
