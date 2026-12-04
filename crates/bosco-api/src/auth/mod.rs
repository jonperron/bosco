//! Google sign-in: `GET /api/auth/login` and `GET /api/auth/callback` (port of the sign-in half
//! of `apps/api/src/auth/auth.controller.ts` and `auth.service.ts`). The session they open is
//! Nest's: same row (`sha256(token)` hex), same `__Host-bosco_session` cookie, same lifetime.

pub mod issuer;
mod oidc;
mod web;

use std::sync::Arc;

use axum::Router;
use axum::extract::{RawQuery, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use bosco_contract::{OidcIdentity, PgPool, SESSION_LIFETIME_SECONDS};
use bosco_core::{SignInError, sign_in};
use serde_json::{Map, Value, json};
use utoipa::ToSchema;

pub use oidc::ClientSettings;
use oidc::{OidcFailure, Provider};
use web::{LoginTransaction, clear_cookie, read_cookie, redirect, set_cookie, to_display_name};
pub use web::{SESSION_COOKIE, TRANSACTION_COOKIE};

/// Time allowed between the redirect to Google and the callback.
const LOGIN_TRANSACTION_SECONDS: u32 = 10 * 60;

const NO_SIGN_IN: &str = "Local mode: there is no sign-in.";

/// Google sign-in, set up only in Google mode.
pub struct GoogleSignIn {
    provider: Provider,
    pool: PgPool,
    public_url: String,
    workspace_domain: String,
}

impl GoogleSignIn {
    /// `public_url` has no trailing slash; `workspace_domain` is lowercase (both validated).
    pub fn new(
        issuer: String,
        client_id: String,
        client_secret: String,
        workspace_domain: String,
        public_url: String,
        pool: PgPool,
    ) -> Result<Self, openidconnect::reqwest::Error> {
        let provider = Provider::new(ClientSettings {
            issuer,
            client_id,
            client_secret,
            redirect_uri: format!("{public_url}/api/auth/callback"),
            workspace_domain: workspace_domain.clone(),
        })?;
        Ok(Self {
            provider,
            pool,
            public_url,
            workspace_domain,
        })
    }

    /// Back to the web app; the error code says nothing about which check failed.
    fn to_web_app(&self, refusal: Option<&str>, cookies: &[String]) -> Response {
        let query = refusal.map_or(String::new(), |code| format!("?auth_error={code}"));
        redirect(&format!("{}/{query}", self.public_url), cookies)
    }
}

/// `None` in local mode: the routes answer 404.
type AuthState = Option<Arc<GoogleSignIn>>;

/// The sign-in routes; in local mode they exist but answer Nest's guard 404.
pub fn routes(google: Option<GoogleSignIn>) -> Router {
    Router::new()
        .route("/api/auth/login", get(login))
        .route("/api/auth/callback", get(callback))
        .with_state(google.map(Arc::new))
}

/// What Nest's `GoogleModeOnly` guard answers in local mode.
fn local_mode_not_found() -> Response {
    let body = json!({ "message": "Not Found", "statusCode": 404 });
    (StatusCode::NOT_FOUND, axum::Json(body)).into_response()
}

// The `silent` query value Nest documents: only `1` asks for a silent sign-in. A plain comment:
// utoipa would put a doc comment into the schema.
#[derive(ToSchema)]
#[allow(dead_code)]
enum Silent {
    #[schema(rename = "1")]
    One,
}

#[utoipa::path(
    get,
    path = "/api/auth/login",
    operation_id = "AuthController_login",
    tag = "Auth",
    params((
        "silent" = inline(Option<Silent>),
        Query,
        description = "Re-sign-in after an expired session: asks Google for no prompt \
                       (prompt=none); if Google needs the manager to act, the app comes back \
                       signed out, with no error."
    )),
    responses(
        (status = 302, description = "Redirect to Google, or back to the app on failure."),
        (status = 404, description = NO_SIGN_IN),
    ),
)]
pub async fn login(State(google): State<AuthState>, RawQuery(query): RawQuery) -> Response {
    let Some(google) = google else {
        return local_mode_not_found();
    };
    // Express's query parser: a repeated `silent` is an array, not `1`.
    let query = query.unwrap_or_default();
    let silent_values: Vec<_> = url::form_urlencoded::parse(query.as_bytes())
        .filter(|(key, _)| key == "silent")
        .map(|(_, value)| value)
        .collect();
    let silent = silent_values.len() == 1 && silent_values.first().is_some_and(|v| v == "1");
    let started = google.provider.start_login(silent).await;
    let (url, transaction) = match started {
        Ok(started) => started,
        Err(failure) => {
            tracing::warn!("Sign-in could not start: {failure:?}");
            return google.to_web_app(Some("failed"), &[]);
        }
    };
    match transaction.encode() {
        Ok(value) => {
            let cookie = set_cookie(TRANSACTION_COOKIE, &value, LOGIN_TRANSACTION_SECONDS);
            redirect(&url, &[cookie])
        }
        Err(error) => {
            tracing::warn!("Sign-in could not start: {error}");
            google.to_web_app(Some("failed"), &[])
        }
    }
}

#[utoipa::path(
    get,
    path = "/api/auth/callback",
    operation_id = "AuthController_callback",
    tag = "Auth",
    responses(
        (status = 302, description = "Back to the app, signed in or with ?auth_error=."),
        (status = 404, description = NO_SIGN_IN),
    ),
)]
pub async fn callback(
    State(google): State<AuthState>,
    RawQuery(query): RawQuery,
    headers: HeaderMap,
) -> Response {
    let Some(google) = google else {
        return local_mode_not_found();
    };
    let cleared = [clear_cookie(TRANSACTION_COOKIE)];
    let transaction = LoginTransaction::parse(read_cookie(&headers, TRANSACTION_COOKIE).as_deref());
    let Some(transaction) = transaction else {
        return google.to_web_app(Some("failed"), &cleared);
    };
    let previous = read_cookie(&headers, SESSION_COOKIE);
    match finish_login(&google, &query.unwrap_or_default(), &transaction, previous).await {
        Ok(token) => google.to_web_app(
            None,
            &[
                clear_cookie(TRANSACTION_COOKIE),
                set_cookie(SESSION_COOKIE, &token, SESSION_LIFETIME_SECONDS),
            ],
        ),
        // A silent sign-in that did not work shows the plain signed-out app, no error.
        Err(Refusal::SignedOut) => google.to_web_app(None, &cleared),
        Err(Refusal::Denied) => google.to_web_app(Some("denied"), &cleared),
        Err(Refusal::Failed) => google.to_web_app(Some("failed"), &cleared),
    }
}

/// `Denied`: not allowed to sign in; `Failed`: try again; `SignedOut`: a silent sign-in found
/// no usable Google session or account.
enum Refusal {
    Denied,
    Failed,
    SignedOut,
}

/// Exchanges the code, checks the ID token and the company domain, then ends the browser's
/// previous session (if any) and opens a new one.
async fn finish_login(
    google: &GoogleSignIn,
    query: &str,
    transaction: &LoginTransaction,
    previous_token: Option<String>,
) -> Result<String, Refusal> {
    let denied = || {
        if transaction.silent {
            Refusal::SignedOut
        } else {
            Refusal::Denied
        }
    };
    let claims = match google.provider.finish_login(query, transaction).await {
        Ok(claims) => claims,
        Err(OidcFailure::SilentRefused) => return Err(Refusal::SignedOut),
        Err(failure) => {
            tracing::warn!("Sign-in failed: {failure:?}");
            return Err(Refusal::Failed);
        }
    };
    let Some(identity) = company_identity(&claims, &google.workspace_domain) else {
        tracing::info!("Sign-in denied: not a verified account of the company domain");
        return Err(denied());
    };
    match sign_in(&google.pool, &identity, previous_token.as_deref()).await {
        Ok(token) => Ok(token),
        Err(SignInError::Denied(reason)) => {
            // The message names the case (email or person already taken), never the email.
            tracing::info!("Sign-in denied: {reason}");
            Err(denied())
        }
        Err(error) => {
            // Only the error's kind: bosco-db errors print no driver detail or claim.
            tracing::warn!("Sign-in failed: {error}");
            Err(Refusal::Failed)
        }
    }
}

/// The identity, when the token is a verified account of the company domain. The email suffix
/// proves nothing: only Google's `hd` claim says the account is the company's.
fn company_identity(claims: &Map<String, Value>, domain: &str) -> Option<OidcIdentity> {
    let email = claims.get("email")?.as_str()?;
    let company = claims.get("email_verified") == Some(&Value::Bool(true))
        && claims
            .get("hd")
            .and_then(Value::as_str)
            .is_some_and(|hd| hd.to_lowercase() == domain);
    let subject = claims.get("sub")?.as_str()?;
    company.then(|| OidcIdentity {
        subject: subject.to_owned(),
        email: email.to_owned(),
        // A missing name, or one the people routes would refuse, falls back to the email.
        display_name: to_display_name(claims.get("name")).unwrap_or_else(|| email.to_owned()),
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn claims(overrides: Value) -> Map<String, Value> {
        let mut base = json!({
            "sub": "google-subject-1", "email": "manager.one@example.test",
            "email_verified": true, "hd": "example.test", "name": "Manager One",
        });
        for (key, value) in overrides.as_object().unwrap() {
            if value.is_null() {
                base.as_object_mut().unwrap().remove(key);
            } else {
                base[key] = value.clone();
            }
        }
        base.as_object().unwrap().clone()
    }

    #[test]
    fn a_verified_company_account_gets_an_identity() {
        let identity = company_identity(&claims(json!({"hd": "Example.TEST"})), "example.test");
        let identity = identity.unwrap();
        assert_eq!(
            (identity.subject.as_str(), identity.email.as_str()),
            ("google-subject-1", "manager.one@example.test")
        );
        assert_eq!(identity.display_name, "Manager One");
        let unnamed = company_identity(&claims(json!({"name": null})), "example.test").unwrap();
        assert_eq!(unnamed.display_name, "manager.one@example.test");
    }

    #[test]
    fn anything_else_is_denied() {
        for overrides in [
            json!({"hd": "other.test"}),
            json!({"hd": null}),
            json!({"hd": "evil.test", "email": "manager.one@example.test"}),
            json!({"email_verified": false}),
            json!({"email_verified": "true"}),
            json!({"email": null}),
            json!({"email": 7}),
        ] {
            let identity = company_identity(&claims(overrides.clone()), "example.test");
            assert!(identity.is_none(), "{overrides}");
        }
    }
}
