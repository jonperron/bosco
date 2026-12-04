//! What a verified sign-in writes (port of the database half of `AuthService.finishLogin`):
//! the account, created at first login, and a new session. The HTTP layer calls only this, so
//! it never reaches `bosco-db` itself.

use bosco_db::accounts::{self, AccountError, OidcIdentity};
use bosco_db::sessions::{self, SessionError};
use sqlx::PgPool;

use bosco_contract::SESSION_LIFETIME_SECONDS;

/// Why a verified identity got no session.
#[derive(Debug, thiserror::Error)]
pub enum SignInError {
    /// Refused for good: the email or its person already belongs to another account. The
    /// message names the case, never the email.
    #[error("{0}")]
    Denied(AccountError),
    /// The writes failed (database, people-writes lock); trying again may work.
    #[error(transparent)]
    Account(AccountError),
    #[error(transparent)]
    Session(#[from] SessionError),
}

impl From<AccountError> for SignInError {
    fn from(error: AccountError) -> Self {
        match error {
            AccountError::EmailConflict | AccountError::PersonLinked => Self::Denied(error),
            other => Self::Account(other),
        }
    }
}

/// Creates or updates the account of `identity`, ends the browser's previous session (if any),
/// then opens a new one and returns its token. A failure opens no session; it may leave the
/// previous one ended (signed out, never a live session nobody holds a token for).
pub async fn sign_in(
    pool: &PgPool,
    identity: &OidcIdentity,
    previous_token: Option<&str>,
) -> Result<String, SignInError> {
    let account = accounts::upsert_account_from_oidc(pool, identity).await?;
    // Opportunistic purge: logins are rare enough, and no scheduler exists yet.
    sessions::delete_expired_sessions(pool, Some(SESSION_LIFETIME_SECONDS)).await?;
    // Before the new session: a new sign-in in this browser ends the one it replaces, so a
    // copied cookie dies too, and a failure here leaves no session nobody holds a token for.
    if let Some(token) = previous_token {
        sessions::delete_session(pool, token).await?;
    }
    let created = sessions::create_session(pool, account.id, SESSION_LIFETIME_SECONDS).await?;
    Ok(created.token)
}
