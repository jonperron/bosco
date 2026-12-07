//! The core side of a GDPR erasure and the retention purge (port of
//! `packages/db/src/person-erase.ts`, lot 8).

use sqlx::{PgPool, Postgres, Transaction};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::DriverError;
use crate::access::{AccessError, is_managed_by};
use crate::audit_log::{AuditAction, AuditEntry, append_audit_entry};
use crate::people_lock::{PeopleLockError, busy_or_query, lock_people_writes, lock_person_erasure};

/// Why an erasure was refused; [`ErasureRefusal::code`] gives the stable code Nest uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErasureRefusal {
    /// The manager neither is the person nor manages them now (or the person does not exist).
    NotManaged,
    /// The person manages someone now; they must hand them over first.
    StillManages,
    /// The retention purge found the person attached or signed up again meanwhile.
    NotDeparted,
}

impl ErasureRefusal {
    pub fn code(self) -> &'static str {
        match self {
            Self::NotManaged => "not_managed",
            Self::StillManages => "still_manages",
            Self::NotDeparted => "not_departed",
        }
    }
}

/// What can go wrong while erasing a person.
#[derive(Debug, thiserror::Error)]
pub enum ErasureError {
    #[error("erasure refused: {}", .0.code())]
    Refused(ErasureRefusal),
    #[error(transparent)]
    PeopleLock(#[from] PeopleLockError),
    /// The manager check failed (a database failure only: it reads).
    #[error(transparent)]
    Access(#[from] AccessError),
    #[error("database query failed: {0}")]
    Query(#[from] DriverError),
}

impl From<sqlx::Error> for ErasureError {
    fn from(error: sqlx::Error) -> Self {
        Self::Query(error.into())
    }
}

/// Who asks for the erasure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Eraser {
    /// A manager: the person's current manager, or the person themselves.
    Manager(Uuid),
    /// The retention purge (system, no actor): erases only a person departed before the date.
    RetentionPurge { departed_before: OffsetDateTime },
}

/// An erasure whose checks passed, holding its transaction and the people lock. Run the module
/// erasures, then [`CheckedErasure::erase_core`]; dropping it instead rolls everything back.
pub struct CheckedErasure {
    tx: Transaction<'static, Postgres>,
    person_id: Uuid,
    eraser: Eraser,
}

/// The people the retention purge erases: departed before the date (see [`Eraser`]), by id.
/// Departed: created before it, no account, no current report, no team, and no manager
/// attachment as the person that is current or ended on or after it.
pub async fn find_departed_people(
    pool: &PgPool,
    before: OffsetDateTime,
) -> Result<Vec<Uuid>, DriverError> {
    Ok(sqlx::query_scalar!(
        "select p.id from core.person p where p.created_at < $1
           and not exists (select 1 from core.account a where a.person_id = p.id)
           and not exists (select 1 from core.manager_attachment m where m.person_id = p.id
                           and (m.ended_at is null or m.ended_at >= $1))
           and not exists (select 1 from core.manager_attachment m where m.manager_id = p.id
                           and m.ended_at is null)
           and not exists (select 1 from core.team t where t.manager_person_id = p.id)
         order by p.id",
        before,
    )
    .fetch_all(pool)
    .await?)
}

/// Opens the erasure transaction, takes the people lock and checks the eraser may erase the
/// person: [`ErasureRefusal::NotManaged`] then [`ErasureRefusal::StillManages`] for a manager,
/// [`ErasureRefusal::NotDeparted`] for the retention purge (checked again under the lock: the
/// person may have been attached since the purge listed them).
pub async fn begin_person_erasure(
    pool: &PgPool,
    person_id: Uuid,
    eraser: Eraser,
) -> Result<CheckedErasure, ErasureError> {
    let mut tx = pool.begin().await?;
    // The person's own lock first (fixed order: person, then people-writes): it waits for the
    // exports that show them without holding off every other people write meanwhile.
    lock_person_erasure(&mut tx, person_id).await?;
    lock_people_writes(&mut tx).await?;
    match eraser {
        Eraser::RetentionPurge { departed_before } => {
            let departed = sqlx::query_scalar!(
                r#"select exists (select 1 from core.person p where p.id = $2 and p.created_at < $1
                   and not exists (select 1 from core.account a where a.person_id = p.id)
                   and not exists (select 1 from core.manager_attachment m
                                   where m.person_id = p.id
                                   and (m.ended_at is null or m.ended_at >= $1))
                   and not exists (select 1 from core.manager_attachment m
                                   where m.manager_id = p.id and m.ended_at is null)
                   and not exists (select 1 from core.team t where t.manager_person_id = p.id))
                   as "departed!""#,
                departed_before,
                person_id,
            )
            .fetch_one(&mut *tx)
            .await?;
            if !departed {
                return Err(ErasureError::Refused(ErasureRefusal::NotDeparted));
            }
        }
        Eraser::Manager(manager_id) => {
            if manager_id != person_id && !is_managed_by(&mut *tx, person_id, manager_id).await? {
                return Err(ErasureError::Refused(ErasureRefusal::NotManaged));
            }
            let manages = sqlx::query_scalar!(
                r#"select exists (select 1 from core.manager_attachment
                   where manager_id = $1 and ended_at is null) as "manages!""#,
                person_id,
            )
            .fetch_one(&mut *tx)
            .await?;
            if manages {
                return Err(ErasureError::Refused(ErasureRefusal::StillManages));
            }
        }
    }
    Ok(CheckedErasure {
        tx,
        person_id,
        eraser,
    })
}

impl CheckedErasure {
    /// Erases everything the core holds about the person: the teams they own (with every
    /// membership), their memberships, every manager attachment naming them (as the person or
    /// as the manager), the jobs queued for them or naming them, their encryption key, their
    /// account (sessions cascade) and the person; then appends an `erase` audit entry. Audit rows
    /// are kept. Answers the transaction, still holding the people lock, for the caller to
    /// commit.
    pub async fn erase_core(self) -> Result<Transaction<'static, Postgres>, ErasureError> {
        let Self {
            mut tx,
            person_id,
            eraser,
        } = self;
        sqlx::query!(
            "delete from core.team_membership
             where team_id in (select id from core.team where manager_person_id = $1)",
            person_id,
        )
        .execute(&mut *tx)
        .await?;
        sqlx::query!(
            "delete from core.team where manager_person_id = $1",
            person_id
        )
        .execute(&mut *tx)
        .await?;
        sqlx::query!(
            "delete from core.team_membership where person_id = $1",
            person_id
        )
        .execute(&mut *tx)
        .await?;
        sqlx::query!(
            "delete from core.manager_attachment where person_id = $1 or manager_id = $1",
            person_id,
        )
        .execute(&mut *tx)
        .await?;
        sqlx::query!(
            "delete from core.manager_key where manager_person_id = $1",
            person_id
        )
        .execute(&mut *tx)
        .await?;
        // Jobs queued for the manager, and jobs whose data holds the id as any string value
        // (the shape varies by module), pending and finished alike. A job runner holds job rows
        // while it claims or records one: bounded, so it cannot stall an erasure holding the
        // people lock (Busy, retry later).
        sqlx::query!("set local lock_timeout = '5s'")
            .execute(&mut *tx)
            .await?;
        sqlx::query!(
            r#"delete from bosco_jobs.job
               where manager_id = $1
                  or last_error like '%' || $1::text || '%'
                  or exists (
                    select 1 from jsonb_path_query(data, 'strict $.** ? (@.type() == "string")') as value
                    where lower(value #>> '{}') = $1::text)"#,
            person_id,
        )
        .execute(&mut *tx)
        .await
        .map_err(busy_or_query)?;
        sqlx::query!("set local lock_timeout = default")
            .execute(&mut *tx)
            .await?;
        sqlx::query!("delete from core.account where person_id = $1", person_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query!("delete from core.person where id = $1", person_id)
            .execute(&mut *tx)
            .await?;
        let actor_person_id = match eraser {
            Eraser::Manager(manager_id) => Some(manager_id),
            Eraser::RetentionPurge { .. } => None,
        };
        append_audit_entry(
            &mut *tx,
            &AuditEntry {
                actor_person_id,
                action: AuditAction::Erase,
                subject_person_id: Some(person_id),
                module: None,
                purpose: None,
            },
        )
        .await?;
        Ok(tx)
    }
}
