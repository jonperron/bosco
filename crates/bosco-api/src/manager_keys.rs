//! The routes of Nest's `ManagerKeysController`: the signed-in manager's own encryption key,
//! whether it exists, and its one-time creation. Both routes are behind [`Manager`]; their
//! errors go through `ApiError`, which also answers what Nest's `MasterKeyStateFilter` does.

use std::sync::Arc;

use axum::extract::Extension;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use bosco_contract::ManagerKeys;
use serde::Serialize;
use utoipa::ToSchema;

use crate::error::ApiError;
use crate::session::routes::RetryAfterSeconds;
use crate::session::{AuthState, Manager};

/// The manager key routes, on their state and the keys service built at startup.
pub fn router(state: AuthState, keys: Arc<ManagerKeys>) -> Router {
    Router::new()
        .route("/api/manager-key", get(status).post(create))
        .layer(Extension(keys))
        .with_state(state)
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ManagerKeyStatusResponse {
    /// You have an encryption key.
    pub has_key: bool,
    /// The install has a master key; false: no key can be created.
    pub encryption_available: bool,
}

#[utoipa::path(
    get,
    path = "/api/manager-key",
    operation_id = "ManagerKeysController_status",
    tag = "ManagerKeys",
    security(("cookie" = [])),
    responses(
        (status = 200, description = "", body = ManagerKeyStatusResponse),
        (status = 401, description = "No valid session."),
        (status = 403, description = "Not sent by the app itself, or the account is linked to no person."),
    ),
)]
pub async fn status(
    Extension(keys): Extension<Arc<ManagerKeys>>,
    Manager(manager): Manager,
) -> Result<Json<ManagerKeyStatusResponse>, ApiError> {
    let status = keys.status(&manager).await?;
    Ok(Json(ManagerKeyStatusResponse {
        has_key: status.has_key,
        encryption_available: status.encryption_available,
    }))
}

#[utoipa::path(
    post,
    path = "/api/manager-key",
    operation_id = "ManagerKeysController_create",
    tag = "ManagerKeys",
    security(("cookie" = [])),
    responses(
        (status = 204, description = "Your key was created."),
        (status = 401, description = "No valid session."),
        (status = 403, description = "Not sent by the app itself, or the account is linked to no person."),
        (status = 409, description = "You already have an encryption key."),
        (
            status = 429,
            description = "Too many writes from your account; retry after Retry-After seconds.",
            headers(("Retry-After" = inline(RetryAfterSeconds), description = "Seconds to wait before retrying.")),
        ),
        (status = 501, description = "Encryption is not configured: set BOSCO_MASTER_KEY_FILE."),
        (
            status = 503,
            description = "A master key rotation is running, or the API runs with a rotated master key; retry after Retry-After seconds.",
            headers(("Retry-After" = inline(RetryAfterSeconds), description = "Seconds to wait before retrying.")),
        ),
    ),
)]
pub async fn create(
    Extension(keys): Extension<Arc<ManagerKeys>>,
    Manager(manager): Manager,
) -> Result<StatusCode, ApiError> {
    keys.create(&manager).await?;
    Ok(StatusCode::NO_CONTENT)
}
