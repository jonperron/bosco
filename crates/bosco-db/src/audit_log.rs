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
}

impl AuditAction {
    pub const ALL: [Self; 6] = [
        Self::Decrypt,
        Self::Export,
        Self::Erase,
        Self::Reencrypt,
        Self::Discard,
        Self::Purge,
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

/// Appends one entry to the audit log; the database stamps the time. Entries are never updated.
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
