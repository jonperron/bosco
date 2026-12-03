//! The import of one manager's people (port of `packages/db/src/managed-people-import.ts`).

use std::collections::HashMap;

use sqlx::PgPool;
use uuid::Uuid;

use crate::DriverError;
use crate::people_lock::{PeopleLockError, lock_people_writes};

/// SQLSTATE `query_canceled`, raised when a statement runs past `statement_timeout`.
const QUERY_CANCELED: &str = "57014";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManagedPersonInput {
    pub display_name: String,
    pub email: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ManagedImportResult {
    pub created: usize,
    pub updated: usize,
}

/// What can go wrong importing a manager's people.
#[derive(Debug, thiserror::Error)]
pub enum ManagedImportError {
    /// Some rows name a person the manager does not currently manage: someone else's report,
    /// someone with no manager, or the manager themselves. Carries the row indexes only, never
    /// who manages them.
    #[error("some rows name people you do not manage; nothing imported")]
    NotManaged { indexes: Vec<usize> },
    /// A statement of the import ran past its bound: retry later (HTTP 503, as a busy lock;
    /// code `people_import_timeout`).
    #[error("the people import took too long; try again shortly")]
    Timeout,
    #[error(transparent)]
    PeopleLock(#[from] PeopleLockError),
    #[error("database query failed: {0}")]
    Query(DriverError),
}

impl From<sqlx::Error> for ManagedImportError {
    fn from(error: sqlx::Error) -> Self {
        let error = DriverError::from(error);
        match error.code() {
            Some(code) if code == QUERY_CANCELED => Self::Timeout,
            _ => Self::Query(error),
        }
    }
}

/// The import of one manager, in one transaction: a new email creates a person attached to
/// them, an email of a person they currently manage renames that person, and any other email
/// refuses the whole import ([`ManagedImportError::NotManaged`]). No attachment of an existing
/// person changes, so the import can neither move someone else's report nor close a manager
/// cycle. Callers pass rows already validated, with unique emails (case-insensitive).
pub async fn import_managed_people(
    pool: &PgPool,
    manager_id: Uuid,
    rows: &[ManagedPersonInput],
) -> Result<ManagedImportResult, ManagedImportError> {
    if rows.is_empty() {
        return Ok(ManagedImportResult::default());
    }
    let key = |email: &str| email.to_lowercase();
    let emails: Vec<String> = rows.iter().map(|row| key(&row.email)).collect();

    let mut tx = pool.begin().await?;
    lock_people_writes(&mut tx).await?;
    // Bound on each statement once the lock is held, so the import cannot hold it for long.
    sqlx::query!("set local statement_timeout = '5s'")
        .execute(&mut *tx)
        .await?;
    let existing = sqlx::query!(
        r#"select p.id, lower(p.email) as "email!", p.display_name, m.manager_id as "manager_id?"
           from core.person p
           left join core.manager_attachment m on m.person_id = p.id and m.ended_at is null
           where lower(p.email) = any($1::text[])"#,
        &emails,
    )
    .fetch_all(&mut *tx)
    .await?;
    let by_email: HashMap<&str, _> = existing
        .iter()
        .map(|row| (row.email.as_str(), row))
        .collect();
    let refused: Vec<usize> = emails
        .iter()
        .enumerate()
        .filter(|(_, email)| {
            by_email
                .get(email.as_str())
                .is_some_and(|found| found.manager_id != Some(manager_id))
        })
        .map(|(index, _)| index)
        .collect();
    if !refused.is_empty() {
        return Err(ManagedImportError::NotManaged { indexes: refused });
    }

    let (new_names, new_emails): (Vec<String>, Vec<String>) = rows
        .iter()
        .filter(|row| !by_email.contains_key(key(&row.email).as_str()))
        .map(|row| (row.display_name.clone(), row.email.clone()))
        .unzip();
    if !new_names.is_empty() {
        sqlx::query!(
            "with inserted as (
               insert into core.person (display_name, email)
               select * from unnest($1::text[], $2::text[])
               returning id
             )
             insert into core.manager_attachment (person_id, manager_id) select id, $3 from inserted",
            &new_names,
            &new_emails,
            manager_id,
        )
        .execute(&mut *tx)
        .await?;
    }
    let (renamed_ids, renamed_names): (Vec<Uuid>, Vec<String>) = rows
        .iter()
        .filter_map(|row| {
            let found = by_email.get(key(&row.email).as_str())?;
            (found.display_name != row.display_name).then(|| (found.id, row.display_name.clone()))
        })
        .unzip();
    if !renamed_ids.is_empty() {
        // One statement, so the whole import runs a fixed number of bounded statements.
        sqlx::query!(
            "update core.person p set display_name = v.display_name, updated_at = now()
             from unnest($1::uuid[], $2::text[]) as v(id, display_name) where p.id = v.id",
            &renamed_ids,
            &renamed_names,
        )
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(ManagedImportResult {
        created: new_names.len(),
        updated: renamed_ids.len(),
    })
}
