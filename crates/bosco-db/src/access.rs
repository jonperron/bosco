//! The data behind the rights (port of `packages/db/src/access.ts`). Every id is a
//! `core.person` id: a manager is the person their account is linked to
//! ([`Account::person_id`](crate::accounts::Account::person_id)).

use sqlx::{PgExecutor, PgPool, Postgres, Transaction};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::people_lock::{
    PeopleLockError, lock_people_writes, share_people_lock, share_person_locks,
};
use crate::{DriverError, violated_constraint};

/// A row of `core.person`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Person {
    pub id: Uuid,
    pub display_name: String,
    pub email: String,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

/// Why a handover was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandoverRefusal {
    /// The caller is not the person's current manager (checked first, so they learn nothing
    /// about the new manager).
    NotCurrentManager,
    /// No account linked to a person has this email, or it is the caller or the person.
    NewManagerNotEligible,
}

/// What can go wrong reading or writing people and their manager attachments. No variant
/// carries the driver error of a conflict: its detail quotes the email.
#[derive(Debug, thiserror::Error)]
pub enum AccessError {
    /// The write would close a cycle of current manager attachments (A manages B manages A).
    #[error("this change would make people manage each other in a cycle")]
    ManagerCycle,
    /// Another person already has this email (case-insensitive).
    #[error("this email already belongs to another person")]
    PersonEmailConflict,
    /// The person signs in with an account: their email follows the account, not the manager.
    #[error("this person signs in with an account; their email cannot be changed here")]
    LinkedPersonEmail,
    #[error("handover refused: {0:?}")]
    HandoverRefused(HandoverRefusal),
    #[error(transparent)]
    PeopleLock(#[from] PeopleLockError),
    #[error("database query failed: {0}")]
    Query(DriverError),
}

impl From<sqlx::Error> for AccessError {
    fn from(error: sqlx::Error) -> Self {
        match violated_constraint(&error) {
            Some("manager_attachment_no_cycle") => Self::ManagerCycle,
            Some("person_email_lower_unique") => Self::PersonEmailConflict,
            _ => Self::Query(error.into()),
        }
    }
}

/// The ids a handover changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PersonHandedOver {
    pub person_id: Uuid,
    pub previous_manager_id: Uuid,
    pub new_manager_id: Uuid,
}

/// The new manager of a handover, named by the email of their account.
#[derive(Debug, Clone)]
pub struct Handover {
    pub person_id: Uuid,
    pub from_manager_id: Uuid,
    pub to_manager_email: String,
}

/// A change to a person; `None` leaves the field as it is.
#[derive(Debug, Clone, Default)]
pub struct PersonChanges {
    pub display_name: Option<String>,
    pub email: Option<String>,
}

/// Holds off every people writer, erasure included, until `connection`'s transaction ends
/// (the people-writes lock, shared), then answers whether the person still exists, read on
/// `check` (another connection or transaction). A write that records the person's id there cannot land after their erasure: either
/// it commits first and the erasure clears it, or it sees the person gone.
pub async fn hold_person(
    connection: &mut Transaction<'_, Postgres>,
    check: impl PgExecutor<'_>,
    person_id: Uuid,
) -> Result<bool, AccessError> {
    // A transaction, not a bare connection: outside one the lock would end with the statement.
    share_people_lock(&mut *connection).await?;
    person_exists(check, person_id).await
}

/// [`hold_person`] for a transaction on the core pool: the person is read on that transaction,
/// so the hold needs no second connection.
pub async fn hold_person_in_core(
    transaction: &mut Transaction<'_, Postgres>,
    person_id: Uuid,
) -> Result<bool, AccessError> {
    share_people_lock(&mut *transaction).await?;
    person_exists(&mut **transaction, person_id).await
}

/// Holds off the erasure of everyone whose erasure removes rows a GDPR export of `person_id`
/// by `manager_id` shows, until `transaction` ends (their per-person erasure locks, shared),
/// then answers whether the person still exists. Those are the person, the exporting manager
/// and every manager in the person's attachment history: module rows about a person are written
/// by a manager who managed them then (1:1s and notes of previous managers, surveys). Other
/// people writes do not wait. Shortcut: a manager attached after the history is read is not
/// held; they cannot be erased while they manage the person, so it takes a handover to them,
/// their rows, a handover away and their erasure inside that window: the export then shows
/// their attachment without their rows (incomplete, nothing leaks). Upgrade if exports must be
/// exact under concurrent handovers: read the history again after the locks and lock the rest.
pub async fn hold_export_people(
    transaction: &mut Transaction<'_, Postgres>,
    manager_id: Uuid,
    person_id: Uuid,
) -> Result<bool, AccessError> {
    let mut people: Vec<Uuid> = sqlx::query_scalar(
        "select distinct manager_id from core.manager_attachment where person_id = $1",
    )
    .bind(person_id)
    .fetch_all(&mut **transaction)
    .await?;
    people.extend([manager_id, person_id]);
    share_person_locks(&mut *transaction, &people).await?;
    person_exists(&mut **transaction, person_id).await
}

async fn person_exists(
    executor: impl PgExecutor<'_>,
    person_id: Uuid,
) -> Result<bool, AccessError> {
    let exists: bool =
        sqlx::query_scalar("select exists (select 1 from core.person where id = $1)")
            .bind(person_id)
            .fetch_one(executor)
            .await?;
    Ok(exists)
}

/// The people the manager currently manages directly, by name. Their own reports are not in it.
pub async fn list_managed_persons(
    executor: impl PgExecutor<'_>,
    manager_id: Uuid,
) -> Result<Vec<Person>, AccessError> {
    Ok(sqlx::query_as!(
        Person,
        "select p.id, p.display_name, p.email, p.created_at, p.updated_at
         from core.person p join core.manager_attachment m on m.person_id = p.id
         where m.manager_id = $1 and m.ended_at is null
         order by p.display_name, p.id",
        manager_id,
    )
    .fetch_all(executor)
    .await?)
}

/// Whether the person's current attachment names this manager.
pub async fn is_managed_by(
    executor: impl PgExecutor<'_>,
    person_id: Uuid,
    manager_id: Uuid,
) -> Result<bool, AccessError> {
    Ok(managed_since(executor, manager_id, person_id)
        .await?
        .is_some())
}

/// The person's current manager, `None` when they have none.
pub async fn current_manager_of(
    executor: impl PgExecutor<'_>,
    person_id: Uuid,
) -> Result<Option<Uuid>, AccessError> {
    Ok(sqlx::query_scalar!(
        "select manager_id from core.manager_attachment
         where person_id = $1 and ended_at is null limit 1",
        person_id,
    )
    .fetch_optional(executor)
    .await?)
}

/// Whether this manager managed the person once, in an attachment that has ended.
pub async fn was_manager_of(
    executor: impl PgExecutor<'_>,
    person_id: Uuid,
    manager_id: Uuid,
) -> Result<bool, AccessError> {
    Ok(sqlx::query_scalar!(
        r#"select exists (
             select 1 from core.manager_attachment
             where person_id = $1 and manager_id = $2 and ended_at is not null
           ) as "was!""#,
        person_id,
        manager_id,
    )
    .fetch_one(executor)
    .await?)
}

/// When the manager's current attachment to the person started, `None` if there is none.
pub async fn managed_since(
    executor: impl PgExecutor<'_>,
    manager_id: Uuid,
    person_id: Uuid,
) -> Result<Option<OffsetDateTime>, AccessError> {
    Ok(sqlx::query_scalar!(
        "select started_at from core.manager_attachment
         where person_id = $1 and manager_id = $2 and ended_at is null limit 1",
        person_id,
        manager_id,
    )
    .fetch_optional(executor)
    .await?)
}

/// The person, if the manager currently manages them; `None` otherwise, whether or not it
/// exists.
pub async fn find_managed_person(
    executor: impl PgExecutor<'_>,
    manager_id: Uuid,
    person_id: Uuid,
) -> Result<Option<Person>, AccessError> {
    Ok(sqlx::query_as!(
        Person,
        "select p.id, p.display_name, p.email, p.created_at, p.updated_at
         from core.person p
         where p.id = $1 and exists (
           select 1 from core.manager_attachment m
           where m.person_id = p.id and m.manager_id = $2 and m.ended_at is null
         )",
        person_id,
        manager_id,
    )
    .fetch_optional(executor)
    .await?)
}

/// Updates the person's name or email if the manager currently manages them; `None` if not
/// managed. Under the people-writes lock, so no handover, import or sign-in link runs between
/// the check and the write. The email of a person linked to an account is refused
/// ([`AccessError::LinkedPersonEmail`]): an account links by email at first sign-in, and its
/// person must not drift from it.
pub async fn update_managed_person(
    pool: &PgPool,
    manager_id: Uuid,
    person_id: Uuid,
    changes: &PersonChanges,
) -> Result<Option<Person>, AccessError> {
    let PersonChanges {
        display_name,
        email,
    } = changes;
    if display_name.is_none() && email.is_none() {
        return find_managed_person(pool, manager_id, person_id).await;
    }
    let mut tx = pool.begin().await?;
    lock_people_writes(&mut tx).await?;
    let found = sqlx::query!(
        r#"select p.email, a.id as "account_id?"
         from core.person p left join core.account a on a.person_id = p.id
         where p.id = $1 and exists (
           select 1 from core.manager_attachment m
           where m.person_id = p.id and m.manager_id = $2 and m.ended_at is null
         )"#,
        person_id,
        manager_id,
    )
    .fetch_optional(&mut *tx)
    .await?;
    let Some(found) = found else {
        return Ok(None);
    };
    let email_changes = email
        .as_ref()
        .is_some_and(|email| email.to_lowercase() != found.email.to_lowercase());
    if email_changes && found.account_id.is_some() {
        return Err(AccessError::LinkedPersonEmail);
    }
    // The lock, which every attachment writer takes, keeps the check above valid here.
    let updated = sqlx::query_as!(
        Person,
        "update core.person
         set display_name = coalesce($2, display_name), email = coalesce($3, email),
             updated_at = now()
         where id = $1
         returning id, display_name, email, created_at, updated_at",
        person_id,
        display_name.as_deref(),
        email.as_deref(),
    )
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(updated)
}

/// Creates a person attached to the manager, in one transaction.
pub async fn create_managed_person(
    pool: &PgPool,
    manager_id: Uuid,
    display_name: &str,
    email: &str,
) -> Result<Person, AccessError> {
    let mut tx = pool.begin().await?;
    lock_people_writes(&mut tx).await?;
    let created = sqlx::query_as!(
        Person,
        "insert into core.person (display_name, email) values ($1, $2)
         returning id, display_name, email, created_at, updated_at",
        display_name,
        email,
    )
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query!(
        "insert into core.manager_attachment (person_id, manager_id) values ($1, $2)",
        created.id,
        manager_id,
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(created)
}

/// The current manager hands the person over to another manager, named by the email of their
/// account (case-insensitive; an account linked to a person): their attachment ends and the new
/// one starts at the same instant. The person's open memberships in teams the previous manager
/// owns end at that instant too; the rows stay, as history. The row lock on the open attachment
/// makes a concurrent handover of the same person find it ended and fail with
/// [`HandoverRefusal::NotCurrentManager`]; the cycle trigger refuses a new manager who reports
/// to the person ([`AccessError::ManagerCycle`]).
///
/// Runs in the caller's transaction, which writes what must commit or roll back with the
/// handover (the core's event jobs) and then commits.
pub async fn hand_over_person(
    tx: &mut Transaction<'_, Postgres>,
    handover: &Handover,
) -> Result<PersonHandedOver, AccessError> {
    let Handover {
        person_id,
        from_manager_id,
        to_manager_email,
    } = handover;
    lock_people_writes(tx).await?;
    // The clock once the row is locked, so the end is never before a concurrent writer's start.
    let ended_at = sqlx::query_scalar!(
        r#"update core.manager_attachment set ended_at = clock_timestamp(), updated_at = now()
         where person_id = $1 and manager_id = $2 and ended_at is null
         returning ended_at as "ended_at!""#,
        person_id,
        from_manager_id,
    )
    .fetch_optional(&mut **tx)
    .await?
    // Checked first, so a caller who is not the manager learns nothing about the new manager.
    .ok_or(AccessError::HandoverRefused(
        HandoverRefusal::NotCurrentManager,
    ))?;
    let to_manager_id = sqlx::query_scalar!(
        r#"select person_id as "person_id!" from core.account
         where lower(email) = lower($1) and person_id is not null"#,
        to_manager_email,
    )
    .fetch_optional(&mut **tx)
    .await?
    .filter(|to| to != from_manager_id && to != person_id)
    .ok_or(AccessError::HandoverRefused(
        HandoverRefusal::NewManagerNotEligible,
    ))?;
    sqlx::query!(
        "insert into core.manager_attachment (person_id, manager_id, started_at)
         values ($1, $2, $3)",
        person_id,
        to_manager_id,
        ended_at,
    )
    .execute(&mut **tx)
    .await?;
    sqlx::query!(
        "update core.team_membership set ended_at = $3, updated_at = now()
         where person_id = $1 and ended_at is null
           and team_id in (select id from core.team where manager_person_id = $2)",
        person_id,
        from_manager_id,
        ended_at,
    )
    .execute(&mut **tx)
    .await?;
    Ok(PersonHandedOver {
        person_id: *person_id,
        previous_manager_id: *from_manager_id,
        new_manager_id: to_manager_id,
    })
}

/// Whether the team belongs to this manager. A team with no owner belongs to no one.
pub async fn is_team_owner(
    executor: impl PgExecutor<'_>,
    team_id: Uuid,
    manager_id: Uuid,
) -> Result<bool, AccessError> {
    Ok(sqlx::query_scalar!(
        r#"select exists (
             select 1 from core.team where id = $1 and manager_person_id = $2
           ) as "owned!""#,
        team_id,
        manager_id,
    )
    .fetch_one(executor)
    .await?)
}
