//! Sign-in sessions (port of `packages/db/src/sessions.ts`). Rows are keyed by the sha256 hex
//! of the token, so a session opened by Nest is found here and the other way round.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sqlx::PgExecutor;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::DriverError;
use crate::accounts::Account;
use crate::migrate::sha256_hex;

/// What can go wrong with a session.
#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    /// At most 2^31 - 1 seconds, so the expiry always fits a Postgres timestamp.
    #[error("a session lifetime is a whole number of seconds, from 1 to 2^31 - 1")]
    InvalidLifetime,
    #[error("cannot draw a random session token: {0}")]
    Random(getrandom::Error),
    #[error("database query failed: {0}")]
    Query(#[from] DriverError),
}

impl From<sqlx::Error> for SessionError {
    fn from(error: sqlx::Error) -> Self {
        Self::Query(error.into())
    }
}

/// A session just opened. The raw token is never stored: this is the only time it can be read.
// No Debug: the token is a credential and must not reach logs.
pub struct CreatedSession {
    pub token: String,
    pub expires_at: OffsetDateTime,
}

/// The account a valid session belongs to, and when the session expires.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundSession {
    pub account: Account,
    pub expires_at: OffsetDateTime,
}

// The token carries 256 random bits, so a fast hash is enough: there is nothing to brute-force.
fn hash_token(token: &str) -> String {
    sha256_hex(token)
}

/// Opens a session for the account, expiring `lifetime_seconds` from now (database clock).
pub async fn create_session(
    executor: impl PgExecutor<'_>,
    account_id: Uuid,
    lifetime_seconds: u32,
) -> Result<CreatedSession, SessionError> {
    if lifetime_seconds < 1 || i32::try_from(lifetime_seconds).is_err() {
        return Err(SessionError::InvalidLifetime);
    }
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(SessionError::Random)?;
    let token = URL_SAFE_NO_PAD.encode(bytes);
    let expires_at = sqlx::query_scalar!(
        "insert into core.session (token_hash, account_id, expires_at)
         values ($1, $2, now() + make_interval(secs => $3))
         returning expires_at",
        hash_token(&token),
        account_id,
        f64::from(lifetime_seconds),
    )
    .fetch_one(executor)
    .await?;
    Ok(CreatedSession { token, expires_at })
}

/// The session's account and expiry, or `None` if the token is unknown or expired. With
/// `max_age_seconds`, a session created longer ago than that is expired too, whatever its
/// stored expiry: a shorter lifetime then also applies to the sessions opened before it.
pub async fn find_session(
    executor: impl PgExecutor<'_>,
    token: &str,
    max_age_seconds: Option<u32>,
) -> Result<Option<FoundSession>, SessionError> {
    let row = sqlx::query!(
        "select a.id, a.oidc_subject, a.email, a.display_name, a.created_at, a.updated_at,
                a.person_id, s.expires_at
         from core.session s join core.account a on a.id = s.account_id
         where s.token_hash = $1 and s.expires_at > now()
           and ($2::float8 is null or s.created_at > now() - make_interval(secs => $2))",
        hash_token(token),
        max_age_seconds.map(f64::from),
    )
    .fetch_optional(executor)
    .await?;
    Ok(row.map(|row| FoundSession {
        account: Account {
            id: row.id,
            oidc_subject: row.oidc_subject,
            email: row.email,
            display_name: row.display_name,
            created_at: row.created_at,
            updated_at: row.updated_at,
            person_id: row.person_id,
        },
        expires_at: row.expires_at,
    }))
}

/// Logout: deletes the session; false if the token matched none.
pub async fn delete_session(
    executor: impl PgExecutor<'_>,
    token: &str,
) -> Result<bool, SessionError> {
    let deleted = sqlx::query!(
        "delete from core.session where token_hash = $1",
        hash_token(token),
    )
    .execute(executor)
    .await?;
    Ok(deleted.rows_affected() > 0)
}

/// Logout everywhere: deletes every session of the account and returns how many.
pub async fn delete_account_sessions(
    executor: impl PgExecutor<'_>,
    account_id: Uuid,
) -> Result<u64, SessionError> {
    let deleted = sqlx::query!("delete from core.session where account_id = $1", account_id)
        .execute(executor)
        .await?;
    Ok(deleted.rows_affected())
}

/// Deletes every expired session and returns how many; with `max_age_seconds`, also those
/// created longer ago than that (the ones [`find_session`] no longer accepts).
pub async fn delete_expired_sessions(
    executor: impl PgExecutor<'_>,
    max_age_seconds: Option<u32>,
) -> Result<u64, SessionError> {
    // The row count only: a large backlog is never loaded into memory.
    let deleted = sqlx::query!(
        "delete from core.session
         where expires_at <= now()
            or ($1::float8 is not null and created_at <= now() - make_interval(secs => $1))",
        max_age_seconds.map(f64::from),
    )
    .execute(executor)
    .await?;
    Ok(deleted.rows_affected())
}
