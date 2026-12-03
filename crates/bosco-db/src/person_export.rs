//! The core side of a GDPR export (port of `packages/db/src/person-export.ts`, lot 8).

use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::access::{AccessError, is_managed_by};

/// The core rows a GDPR export holds about one person. No secret: no session, no key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonCoreExport {
    pub person: ExportedPerson,
    /// Their login account, if linked; never its OIDC subject or sessions.
    pub account: Option<ExportedAccount>,
    /// Who managed them, and when.
    pub manager_attachments: Vec<ExportedAttachment>,
    /// Their team memberships; the team name only for teams the exporting manager owns.
    pub team_memberships: Vec<ExportedMembership>,
    /// The teams they own: filled only when a manager exports themselves.
    pub owned_teams: Vec<ExportedTeam>,
    /// Audit entries about them; as actor too, only when a manager exports themselves.
    pub audit_entries: Vec<ExportedAuditEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportedPerson {
    pub id: Uuid,
    pub display_name: String,
    pub email: String,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportedAccount {
    pub id: Uuid,
    pub email: String,
    pub display_name: String,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportedAttachment {
    pub manager_id: Uuid,
    pub started_at: OffsetDateTime,
    pub ended_at: Option<OffsetDateTime>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportedMembership {
    pub team_id: Uuid,
    pub team_name: Option<String>,
    pub started_at: OffsetDateTime,
    pub ended_at: Option<OffsetDateTime>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportedTeam {
    pub id: Uuid,
    pub name: String,
    pub created_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportedAuditEntry {
    pub occurred_at: OffsetDateTime,
    pub action: String,
    pub actor_person_id: Option<Uuid>,
    pub subject_person_id: Option<Uuid>,
    pub module: Option<String>,
    pub purpose: Option<String>,
}

/// Reads the core rows about the person for the manager exporting them, in one snapshot
/// (repeatable read, read only): `None` unless the manager is the person or currently manages
/// them (whether or not the person exists).
pub async fn read_person_core_export(
    pool: &PgPool,
    manager_id: Uuid,
    person_id: Uuid,
) -> Result<Option<PersonCoreExport>, AccessError> {
    let mut tx = pool.begin().await?;
    sqlx::query!("set transaction isolation level repeatable read, read only")
        .execute(&mut *tx)
        .await?;
    let own = manager_id == person_id;
    if !own && !is_managed_by(&mut *tx, person_id, manager_id).await? {
        return Ok(None);
    }
    let Some(person) = sqlx::query_as!(
        ExportedPerson,
        "select id, display_name, email, created_at, updated_at from core.person where id = $1",
        person_id,
    )
    .fetch_optional(&mut *tx)
    .await?
    else {
        return Ok(None);
    };
    let account = sqlx::query_as!(
        ExportedAccount,
        "select id, email, display_name, created_at, updated_at from core.account
         where person_id = $1",
        person_id,
    )
    .fetch_optional(&mut *tx)
    .await?;
    let manager_attachments = sqlx::query_as!(
        ExportedAttachment,
        "select manager_id, started_at, ended_at from core.manager_attachment
         where person_id = $1 order by started_at, id",
        person_id,
    )
    .fetch_all(&mut *tx)
    .await?;
    // Another manager's team name is theirs to read, not the exporter's.
    let team_memberships = sqlx::query_as!(
        ExportedMembership,
        r#"select m.team_id, case when t.manager_person_id = $2 then t.name end as team_name,
                  m.started_at, m.ended_at
           from core.team_membership m join core.team t on t.id = m.team_id
           where m.person_id = $1 order by m.started_at, m.id"#,
        person_id,
        manager_id,
    )
    .fetch_all(&mut *tx)
    .await?;
    let owned_teams = if own {
        sqlx::query_as!(
            ExportedTeam,
            "select id, name, created_at from core.team where manager_person_id = $1
             order by created_at, id",
            person_id,
        )
        .fetch_all(&mut *tx)
        .await?
    } else {
        Vec::new()
    };
    // Their own activity as a manager (whom they opened notes about) is theirs alone: the N+2
    // has no access, so their manager's export holds only the entries about them.
    let audit_entries = sqlx::query_as!(
        ExportedAuditEntry,
        "select occurred_at, action, actor_person_id, subject_person_id, module, purpose
         from core.audit_log
         where subject_person_id = $1 or ($2 and actor_person_id = $1)
         order by occurred_at, id",
        person_id,
        own,
    )
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Some(PersonCoreExport {
        person,
        account,
        manager_attachments,
        team_memberships,
        owned_teams,
        audit_entries,
    }))
}
