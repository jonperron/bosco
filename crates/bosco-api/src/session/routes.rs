//! `GET /api/auth/me`, `POST /api/auth/logout` and `POST /api/auth/logout-everywhere`: the
//! routes of Nest's `AuthController` that need no identity provider.

use axum::extract::State;
use axum::http::header::SET_COOKIE;
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use bosco_core::sessions;
use serde::Serialize;
use utoipa::openapi::schema::{AllOfBuilder, SchemaFormat, SchemaType};
use utoipa::openapi::{Object, ObjectBuilder, Ref, RefOr, Schema, Type};
use utoipa::{PartialSchema, ToSchema};

use super::guard::assert_own_origin_on_write;
use super::{AuthMode, AuthState, GoogleModeOnly, SESSION_COOKIE, SignedIn, read_cookie};
use crate::error::ApiError;

/// Express's `clearCookie(SESSION_COOKIE, COOKIE_BASE)`: same flags as the cookie it ends.
pub(crate) const CLEARED_SESSION_COOKIE: &str = "__Host-bosco_session=; Path=/; \
     Expires=Thu, 01 Jan 1970 00:00:00 GMT; HttpOnly; Secure; SameSite=Lax";

/// The session routes, on their state.
pub fn router(state: AuthState) -> Router {
    Router::new()
        .route("/api/auth/me", get(me))
        .route("/api/auth/logout", post(logout))
        .route("/api/auth/logout-everywhere", post(logout_everywhere))
        .with_state(state)
}

// Plain comments on the schema types: utoipa would turn doc comments into descriptions the
// Nest contract does not carry.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
#[schema(
    as = AuthMode,
    description = "local: one implicit manager, no sign-in or sign-out; google: Google sign-in."
)]
pub enum ModeName {
    Local,
    Google,
}

// The signed-in manager's account, and whether the app has sign-in at all.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MeResponse {
    #[schema(format = "uuid")]
    pub id: String,
    #[schema(example = "manager@example.com")]
    pub email: String,
    #[schema(example = "Alex Martin")]
    pub display_name: String,
    #[schema(schema_with = mode_schema)]
    pub mode: ModeName,
    #[schema(schema_with = person_id_schema, required = true)]
    pub person_id: Option<String>,
}

const MODE_DESCRIPTION: &str =
    "local: one implicit manager, no sign-in or sign-out; google: Google sign-in.";

/// Nest wraps a described reference in `allOf`.
fn mode_schema() -> Schema {
    AllOfBuilder::new()
        .item(Ref::from_schema_name("AuthMode"))
        .description(Some(MODE_DESCRIPTION))
        .build()
        .into()
}

/// A nullable uuid; `openapi::document` writes the null as Nest's `nullable: true`.
fn person_id_schema() -> Object {
    ObjectBuilder::new()
        .schema_type(SchemaType::from_iter([Type::String, Type::Null]))
        .format(Some(SchemaFormat::Custom("uuid".to_owned())))
        .description(Some(concat!(
            "The person this account is linked to: its own export and erasure use this id ",
            "(/api/people/{id}). Null when the account is linked to no person."
        )))
        .build()
}

/// The `Retry-After` header: whole seconds, a plain `integer` as in Nest's contract.
pub struct RetryAfterSeconds;

impl PartialSchema for RetryAfterSeconds {
    fn schema() -> RefOr<Schema> {
        ObjectBuilder::new().schema_type(Type::Integer).into()
    }
}

impl ToSchema for RetryAfterSeconds {}

#[utoipa::path(
    get,
    path = "/api/auth/me",
    operation_id = "AuthController_me",
    tag = "Auth",
    security(("cookie" = [])),
    responses(
        (status = 200, description = "", body = MeResponse),
        (status = 401, description = "No valid session."),
    ),
)]
pub async fn me(State(state): State<AuthState>, signed_in: SignedIn) -> Json<MeResponse> {
    let account = signed_in.account;
    Json(MeResponse {
        id: account.id.to_string(),
        email: account.email,
        display_name: account.display_name,
        mode: match state.mode {
            AuthMode::Local { .. } => ModeName::Local,
            AuthMode::Google { .. } => ModeName::Google,
        },
        person_id: account.person_id.map(|id| id.to_string()),
    })
}

#[utoipa::path(
    post,
    path = "/api/auth/logout",
    operation_id = "AuthController_logout",
    tag = "Auth",
    responses(
        (status = 204, description = "Signed out; the session no longer exists."),
        (status = 403, description = "Not sent by the app itself (Origin check)."),
        (status = 404, description = "Local mode: there is no sign-in."),
    ),
)]
pub async fn logout(
    google: GoogleModeOnly,
    State(state): State<AuthState>,
    method: Method,
    headers: HeaderMap,
) -> Result<impl IntoResponse, ApiError> {
    assert_own_origin_on_write(&method, &headers, &google.public_url)?;
    if let Some(token) = read_cookie(&headers, SESSION_COOKIE) {
        sessions::delete_session(&state.pool, &token).await?;
    }
    Ok(signed_out())
}

#[utoipa::path(
    post,
    path = "/api/auth/logout-everywhere",
    operation_id = "AuthController_logoutEverywhere",
    tag = "Auth",
    security(("cookie" = [])),
    responses(
        (status = 204, description = "Signed out everywhere: every session of the account ended."),
        (status = 401, description = "No valid session."),
        (status = 403, description = "Not sent by the app itself (Origin check)."),
        (status = 404, description = "Local mode: there is no sign-in."),
        (
            status = 429,
            description = "Too many writes from your account; retry after Retry-After seconds.",
            headers(("Retry-After" = inline(RetryAfterSeconds), description = "Seconds to wait before retrying.")),
        ),
    ),
)]
pub async fn logout_everywhere(
    _google: GoogleModeOnly,
    State(state): State<AuthState>,
    signed_in: SignedIn,
) -> Result<impl IntoResponse, ApiError> {
    sessions::delete_account_sessions(&state.pool, signed_in.account.id).await?;
    Ok(signed_out())
}

fn signed_out() -> impl IntoResponse {
    (
        StatusCode::NO_CONTENT,
        [(SET_COOKIE, CLEARED_SESSION_COOKIE)],
    )
}
