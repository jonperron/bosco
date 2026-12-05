//! Manager accounts, created or updated at each sign-in (port of `packages/db/src/accounts.ts`).

use sqlx::{PgExecutor, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::people_lock::{PeopleLockError, lock_people_writes};
use crate::{DriverError, violated_constraint};

/// A row of `core.account`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub id: Uuid,
    pub oidc_subject: String,
    pub email: String,
    pub display_name: String,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
    pub person_id: Option<Uuid>,
}

/// Permission for the core-only constructors of `bosco-contract`: `RightsService::local` (mints
/// a manager without a session) and `ManagerKeys::new` (holds the master key). Only crates
/// allowed to depend on this one build it: `deny.toml` bans `bosco-db` from `bosco-api` and the
/// module crates, so in practice `bosco-core`. No `Default`: `Default::default()` would build it
/// without naming this crate.
#[derive(Debug)]
pub struct CoreGrant(());

impl CoreGrant {
    pub fn issue() -> Self {
        Self(())
    }
}

/// Claims of an ID token the caller has already verified (signature, issuer, domain, email).
#[derive(Debug, Clone)]
pub struct OidcIdentity {
    pub subject: String,
    pub email: String,
    pub display_name: String,
}

/// What can go wrong at sign-in. Both conflicts are refused the same way; the variant tells the
/// logs which case it is. Neither carries the driver error: its detail quotes the email.
#[derive(Debug, thiserror::Error)]
pub enum AccountError {
    /// The email belongs to an account with another OIDC subject; accounts are never merged.
    #[error("this email already belongs to another account")]
    EmailConflict,
    /// The person with this email is already linked to another account, for example one whose
    /// email has since changed.
    #[error("the person with this email is already linked to another account")]
    PersonLinked,
    #[error(transparent)]
    PeopleLock(#[from] PeopleLockError),
    #[error("database query failed: {0}")]
    Query(DriverError),
}

impl From<sqlx::Error> for AccountError {
    fn from(error: sqlx::Error) -> Self {
        match violated_constraint(&error) {
            Some("account_email_lower_unique") => Self::EmailConflict,
            Some("account_person_id_unique") => Self::PersonLinked,
            _ => Self::Query(error.into()),
        }
    }
}

/// Creates the account at first login, or updates the email and display name of the account
/// with this subject. An account not yet linked to a person is linked to the person with its
/// email (case-insensitive), created if missing, unless that person has a current manager: then
/// the account stays unlinked (no person, no access). The link then stays when the email
/// changes. Refuses an email held by an account with another subject
/// ([`AccountError::EmailConflict`]) and a person already linked to another account
/// ([`AccountError::PersonLinked`]).
pub async fn upsert_account_from_oidc(
    pool: &PgPool,
    identity: &OidcIdentity,
) -> Result<Account, AccountError> {
    match upsert_once(pool, identity).await {
        // Two first logins of one subject at once: the upsert's speculative inserts can deadlock
        // or trip the email index, which is not the conflict target. The other has committed by
        // now, so the retry takes the update path; a real email conflict fails again.
        Err(AccountError::EmailConflict) => upsert_once(pool, identity).await,
        Err(AccountError::Query(error)) if is_deadlock(&error) => upsert_once(pool, identity).await,
        outcome => outcome,
    }
}

/// SQLSTATE `deadlock_detected`.
const DEADLOCK_DETECTED: &str = "40P01";

fn is_deadlock(error: &DriverError) -> bool {
    error.code().is_some_and(|code| code == DEADLOCK_DETECTED)
}

async fn upsert_once(pool: &PgPool, identity: &OidcIdentity) -> Result<Account, AccountError> {
    let OidcIdentity {
        subject,
        email,
        display_name,
    } = identity;
    let mut tx = pool.begin().await?;
    // updated_at moves at every login.
    let row = sqlx::query_as!(
        Account,
        "insert into core.account (oidc_subject, email, display_name) values ($1, $2, $3)
         on conflict (oidc_subject) do update set email = $2, display_name = $3, updated_at = now()
         returning id, oidc_subject, email, display_name, created_at, updated_at, person_id",
        subject,
        email,
        display_name,
    )
    .fetch_one(&mut *tx)
    .await?;
    if row.person_id.is_some() {
        tx.commit().await?;
        return Ok(row);
    }

    // A concurrent writer of people waits here, then the select reads its row.
    lock_people_writes(&mut tx).await?;
    sqlx::query!(
        "insert into core.person (display_name, email) values ($1, $2) on conflict do nothing",
        display_name,
        email,
    )
    .execute(&mut *tx)
    .await?;
    let person_id = sqlx::query_scalar!(
        "select id from core.person where lower(email) = lower($1)",
        email,
    )
    .fetch_one(&mut *tx)
    .await?;
    // A person a manager already keeps is not this account's to claim: a recycled or guessed
    // email must not hand over someone's record. The email stays taken, so the account has no
    // person and no access; it is tried again at the next sign-in.
    let managed = sqlx::query_scalar!(
        r#"select exists (
             select 1 from core.manager_attachment where person_id = $1 and ended_at is null
           ) as "managed!""#,
        person_id,
    )
    .fetch_one(&mut *tx)
    .await?;
    if managed {
        tx.commit().await?;
        return Ok(row);
    }
    let linked = sqlx::query_as!(
        Account,
        "update core.account set person_id = $1, updated_at = now() where id = $2
         returning id, oidc_subject, email, display_name, created_at, updated_at, person_id",
        person_id,
        row.id,
    )
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(linked)
}

/// Whether an account is linked to `person_id`, so the person is a manager (Nest's
/// `ManagerGuard`). The job runner asks before it runs a job for its stored manager: an erased
/// manager has no account left.
pub async fn is_manager(
    executor: impl PgExecutor<'_>,
    person_id: Uuid,
) -> Result<bool, AccountError> {
    Ok(sqlx::query_scalar!(
        r#"select exists (select 1 from core.account where person_id = $1) as "exists!""#,
        person_id,
    )
    .fetch_one(executor)
    .await?)
}
