//! The audit log (port of `packages/db/src/audit-log.ts`): append-only, stamped by the database.

use sqlx::PgExecutor;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::DriverError;

/// The closed set of audited actions, the `audit_log_action_known` check of the schema.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuditAction {
    Decrypt,
    Export,
    Erase,
    Reencrypt,
    Discard,
    Purge,
    /// A module mailed a managed person through the contract (no body, no address stored).
    Mail,
}

impl AuditAction {
    pub const ALL: [Self; 7] = [
        Self::Decrypt,
        Self::Export,
        Self::Erase,
        Self::Reencrypt,
        Self::Discard,
        Self::Purge,
        Self::Mail,
    ];

    /// The value stored in `core.audit_log.action`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Decrypt => "decrypt",
            Self::Export => "export",
            Self::Erase => "erase",
            Self::Reencrypt => "reencrypt",
            Self::Discard => "discard",
            Self::Purge => "purge",
            Self::Mail => "mail",
        }
    }
}

/// One entry to append.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditEntry {
    /// The manager who acted; `None` for a system action, such as the retention purge.
    pub actor_person_id: Option<Uuid>,
    pub action: AuditAction,
    pub subject_person_id: Option<Uuid>,
    pub module: Option<String>,
    pub purpose: Option<String>,
}

/// Appends one entry to the audit log; the database stamps the time. Entries are never updated,
/// except a pending purge entry completed once ([`complete_pending_purge`]).
pub async fn append_audit_entry(
    executor: impl PgExecutor<'_>,
    entry: &AuditEntry,
) -> Result<(), DriverError> {
    sqlx::query!(
        "insert into core.audit_log (actor_person_id, action, subject_person_id, module, purpose)
         values ($1, $2, $3, $4, $5)",
        entry.actor_person_id,
        entry.action.as_str(),
        entry.subject_person_id,
        entry.module,
        entry.purpose,
    )
    .execute(executor)
    .await?;
    Ok(())
}

/// Appends a system `purge` entry for `module` that says the purge started (`<label> pending`),
/// before it deletes anything, and answers its id: a run that dies midway still leaves a trace.
pub async fn append_pending_purge(
    executor: impl PgExecutor<'_>,
    module: &str,
    label: &str,
) -> Result<Uuid, DriverError> {
    let id = sqlx::query_scalar!(
        "insert into core.audit_log (action, module, purpose) values ('purge', $1, $2)
         returning id",
        module,
        format!("{label} pending"),
    )
    .fetch_one(executor)
    .await?;
    Ok(id)
}

/// Completes a pending entry of [`append_pending_purge`] with the purge's counts. The only
/// update the audit log allows: a system `purge` entry's purpose, nothing else. Answers whether
/// the entry was still there, pending, to complete.
pub async fn complete_pending_purge(
    executor: impl PgExecutor<'_>,
    id: Uuid,
    purpose: &str,
) -> Result<bool, DriverError> {
    let completed = sqlx::query!(
        "update core.audit_log set purpose = $2
         where id = $1 and action = 'purge' and actor_person_id is null
           and subject_person_id is null and purpose like '% pending'",
        id,
        purpose,
    )
    .execute(executor)
    .await?;
    Ok(completed.rows_affected() == 1)
}

/// The retention purge: deletes the entries older than `before` and answers how many went.
pub async fn delete_audit_entries_before(
    executor: impl PgExecutor<'_>,
    before: OffsetDateTime,
) -> Result<u64, DriverError> {
    let deleted = sqlx::query!("delete from core.audit_log where occurred_at < $1", before)
        .execute(executor)
        .await?;
    Ok(deleted.rows_affected())
}
