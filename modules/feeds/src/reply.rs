//! What the feed routes share: the error replies, the people-locked write transaction and the
//! request body schemas.

use bosco_contract::axum::Json;
use bosco_contract::axum::http::StatusCode;
use bosco_contract::axum::http::header::RETRY_AFTER;
use bosco_contract::axum::response::{IntoResponse, Response};
use bosco_contract::http::HttpError;
use bosco_contract::{CoreContract, ManagerHold, ModuleDatabase, ModuleError};
use serde_json::json;
use sqlx::{Postgres, Transaction};
use utoipa::ToSchema;

use crate::jobs;

pub fn coded(status: StatusCode, code: &str, message: &str) -> Response {
    let body = json!({ "statusCode": status.as_u16(), "code": code, "message": message });
    (status, Json(body)).into_response()
}

pub fn feed_not_found() -> Response {
    coded(
        StatusCode::NOT_FOUND,
        "feed_not_found",
        "No such feed of yours.",
    )
}

pub fn database(error: sqlx::Error) -> Response {
    ModuleError::from(error).into_response()
}

pub fn invalid(message: &str) -> Response {
    HttpError::InvalidBody(vec![message.to_owned()]).into_response()
}

pub fn contract(error: impl IntoResponse) -> Response {
    error.into_response()
}

/// A write transaction no erasure can outlive (the core's people lock, held shared): 401 once
/// the manager is erased, 503 while a people write holds the lock.
pub async fn begin_write(
    core: &CoreContract,
    db: &ModuleDatabase,
) -> Result<Transaction<'static, Postgres>, Response> {
    let mut tx = jobs::begin(db).await.map_err(database)?;
    match core.hold_manager(&mut tx).await.map_err(contract)? {
        ManagerHold::Held => Ok(tx),
        ManagerHold::Gone => Err(coded(
            StatusCode::UNAUTHORIZED,
            "manager_gone",
            "Your account no longer exists.",
        )),
        ManagerHold::Busy => {
            let body = json!({
                "statusCode": 503,
                "code": "people_writes_busy",
                "message": "Another people write is in progress; try again shortly.",
            });
            Err((
                StatusCode::SERVICE_UNAVAILABLE,
                [(RETRY_AFTER, "5")],
                Json(body),
            )
                .into_response())
        }
    }
}

/// The `Retry-After` header: whole seconds, a plain `integer`, as the other modules declare it.
pub struct RetryAfter;

impl utoipa::PartialSchema for RetryAfter {
    fn schema() -> utoipa::openapi::RefOr<utoipa::openapi::Schema> {
        utoipa::openapi::ObjectBuilder::new()
            .schema_type(utoipa::openapi::Type::Integer)
            .into()
    }
}

impl ToSchema for RetryAfter {}

/// The body of `POST feeds`.
#[derive(ToSchema)]
#[allow(dead_code)] // the schema only; the route reads [`JsonFields`]
pub struct FeedBody {
    /// An http or https address of an RSS, Atom or JSON feed, at most 2000 characters.
    #[schema(max_length = 2000)]
    pub url: String,
}

/// The body of `PATCH feeds/{id}`; give either field or both.
#[derive(ToSchema)]
#[schema(rename_all = "camelCase")]
#[allow(dead_code)] // the schema only; the route reads [`JsonFields`]
pub struct FeedChangeBody {
    #[schema(min_length = 1, max_length = 200)]
    title: Option<String>,
    /// false resumes a paused feed and refreshes it at once.
    paused: Option<bool>,
}
