//! Sessions: who is asking. The extractors port Nest's `SessionGuard` and `ManagerGuard`; the
//! routes are the session routes of `AuthController` that need no identity provider.

mod guard;
pub(crate) mod routes;
mod write_limit;

use std::sync::Arc;
use std::time::Instant;

use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use axum::http::{HeaderMap, Method};
use bosco_contract::{ManagerContext, PgPool, RightsService, SESSION_LIFETIME_SECONDS};
use bosco_core::accounts::Account;
use bosco_core::sessions;

use crate::error::ApiError;

pub(crate) use guard::is_safe;
pub use guard::{SESSION_COOKIE, read_cookie};
pub use routes::{MeResponse, router};
pub use write_limit::{LimitKey, WRITE_LIMIT, WRITE_WINDOW, WriteLimiter};

/// How managers sign in, with what each mode needs.
#[derive(Clone)]
pub enum AuthMode {
    /// One implicit manager, no sign-in: its account, created at startup.
    Local { account: Account },
    /// Google sign-in; `public_url` is the app's own origin.
    Google { public_url: String },
}

/// What the session extractors and routes share. In local mode `rights` must come from
/// [`RightsService::local`], in Google mode from [`RightsService::new`].
#[derive(Clone)]
pub struct AuthState {
    pub mode: AuthMode,
    pub rights: RightsService,
    pub pool: PgPool,
    pub write_limiter: Arc<WriteLimiter>,
}

/// The request comes from the app itself: in Google mode a write carries `PUBLIC_URL` as its
/// Origin (CSRF); in local mode every request passes the own-loopback-origin rule. 403 otherwise.
pub(crate) fn assert_from_the_app(
    mode: &AuthMode,
    method: &Method,
    headers: &HeaderMap,
) -> Result<(), ApiError> {
    match mode {
        AuthMode::Local { .. } if !guard::is_own_loopback_request(headers) => {
            Err(ApiError::Forbidden)
        }
        AuthMode::Local { .. } => Ok(()),
        AuthMode::Google { public_url } => {
            guard::assert_own_origin_on_write(method, headers, public_url)
        }
    }
}

/// The signed-in account (Nest's `SessionGuard`): 401 without a valid session, 403 for a write
/// from another origin, 429 past the write limit. In local mode every request from the app's own
/// loopback origin is the local manager's (403 otherwise), and no cookie is read.
pub struct SignedIn {
    pub account: Account,
    /// The session token; `None` in local mode.
    token: Option<String>,
}

impl FromRequestParts<AuthState> for SignedIn {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AuthState) -> Result<Self, ApiError> {
        assert_from_the_app(&state.mode, &parts.method, &parts.headers)?;
        let signed_in = match &state.mode {
            AuthMode::Local { account } => Self {
                account: account.clone(),
                token: None,
            },
            AuthMode::Google { .. } => {
                let token =
                    read_cookie(&parts.headers, SESSION_COOKIE).ok_or(ApiError::Unauthorized)?;
                let lifetime = Some(SESSION_LIFETIME_SECONDS);
                let found = sessions::find_session(&state.pool, &token, lifetime)
                    .await?
                    .ok_or(ApiError::Unauthorized)?;
                Self {
                    account: found.account,
                    token: Some(token),
                }
            }
        };
        if !guard::is_safe(&parts.method)
            && let Some(retry_after) = state
                .write_limiter
                .hit(signed_in.account.id, Instant::now())
        {
            return Err(ApiError::TooManyWrites { retry_after });
        }
        Ok(signed_in)
    }
}

/// The signed-in manager (Nest's `SessionGuard` then `ManagerGuard`): what [`SignedIn`] refuses,
/// plus 403 when the account is linked to no person. The context comes from [`RightsService`]
/// only: the session token in Google mode, the local manager in local mode.
pub struct Manager(pub ManagerContext);

impl FromRequestParts<AuthState> for Manager {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AuthState) -> Result<Self, ApiError> {
        let signed_in = SignedIn::from_request_parts(parts, state).await?;
        if signed_in.account.person_id.is_none() {
            return Err(ApiError::Unlinked);
        }
        // shortcut: Google mode reads the session twice (here and in SignedIn); fold it into one
        // RightsService call if it ever shows in the latency.
        let manager = match signed_in.token {
            Some(token) => state.rights.manager_for_session(&token).await?,
            None => state.rights.local_manager().await?,
        };
        Ok(Self(manager))
    }
}

/// The Google-only routes do not exist in local mode: 404 before anything else is checked.
/// Yields the app's own origin.
pub struct GoogleModeOnly {
    pub public_url: String,
}

impl FromRequestParts<AuthState> for GoogleModeOnly {
    type Rejection = ApiError;

    async fn from_request_parts(_: &mut Parts, state: &AuthState) -> Result<Self, ApiError> {
        match &state.mode {
            AuthMode::Google { public_url } => Ok(Self {
                public_url: public_url.clone(),
            }),
            AuthMode::Local { .. } => Err(ApiError::NotFound),
        }
    }
}
