//! Errors at the HTTP edge, with the statuses and bodies Nest answers. Database and session
//! failures become a plain 500 whose body says nothing about the cause; the log keeps the kind.

use axum::Json;
use axum::http::StatusCode;
use axum::http::header::RETRY_AFTER;
use axum::response::{IntoResponse, Response};
use bosco_contract::RightsError;
use bosco_contract::sessions::SessionError;
use serde_json::json;

/// What a request can be refused with.
#[derive(Debug, PartialEq, Eq)]
pub enum ApiError {
    /// No valid session (Nest's `UnauthorizedException`).
    Unauthorized,
    /// A write from another origin, or local mode reached from outside the app's own loopback
    /// origin (Nest's `ForbiddenException`).
    Forbidden,
    /// The account is linked to no person (Nest's `ManagerGuard`).
    Unlinked,
    /// Unknown route for this mode, or something the manager does not reach.
    NotFound,
    /// Past the write limit: retry after this many seconds.
    TooManyWrites { retry_after: u64 },
    /// A failure the caller cannot act on: nothing about it reaches the response.
    Internal,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        match self {
            Self::Unauthorized => nest_body(StatusCode::UNAUTHORIZED, "Unauthorized", None),
            Self::Forbidden => nest_body(StatusCode::FORBIDDEN, "Forbidden", None),
            Self::Unlinked => nest_body(
                StatusCode::FORBIDDEN,
                "This account is linked to no person.",
                Some("Forbidden"),
            ),
            Self::NotFound => nest_body(StatusCode::NOT_FOUND, "Not Found", None),
            Self::TooManyWrites { retry_after } => {
                let mut response = nest_body(
                    StatusCode::TOO_MANY_REQUESTS,
                    "Too many writes; retry after Retry-After seconds",
                    None,
                );
                response
                    .headers_mut()
                    .insert(RETRY_AFTER, retry_after.into());
                response
            }
            Self::Internal => nest_body(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Internal server error",
                None,
            ),
        }
    }
}

/// Nest's exception body: `{ message, statusCode }`, plus `error` (the status text) when the
/// exception was given its own message.
fn nest_body(status: StatusCode, message: &str, error: Option<&str>) -> Response {
    let body = match error {
        Some(error) => json!({ "message": message, "error": error, "statusCode": status.as_u16() }),
        None => json!({ "message": message, "statusCode": status.as_u16() }),
    };
    (status, Json(body)).into_response()
}

impl From<RightsError> for ApiError {
    fn from(error: RightsError) -> Self {
        match error {
            RightsError::NoSession => Self::Unauthorized,
            RightsError::Unlinked => Self::Unlinked,
            RightsError::NotFound => Self::NotFound,
            // Their Display shows the kind and SQLSTATE only, never row values (bosco-db).
            RightsError::Query(error) => internal("rights query", &error),
            RightsError::Session(error) => internal("session lookup", &error),
            RightsError::Account(error) => internal("local manager account", &error),
        }
    }
}

impl From<SessionError> for ApiError {
    fn from(error: SessionError) -> Self {
        internal("session query", &error)
    }
}

fn internal(context: &str, error: &dyn std::fmt::Display) -> ApiError {
    tracing::error!("{context} failed: {error}");
    ApiError::Internal
}

#[cfg(test)]
mod tests {
    use axum::body::to_bytes;
    use serde_json::Value;

    use super::*;

    async fn answer(error: ApiError) -> (StatusCode, Option<String>, Value) {
        let response = error.into_response();
        let status = response.status();
        let retry_after = response
            .headers()
            .get(RETRY_AFTER)
            .map(|value| value.to_str().unwrap().to_owned());
        let body = to_bytes(response.into_body(), 1024).await.unwrap();
        (status, retry_after, serde_json::from_slice(&body).unwrap())
    }

    #[tokio::test]
    async fn answers_nest_bodies() {
        let cases = [
            (
                ApiError::Unauthorized,
                401,
                json!({"message": "Unauthorized", "statusCode": 401}),
            ),
            (
                ApiError::Forbidden,
                403,
                json!({"message": "Forbidden", "statusCode": 403}),
            ),
            (
                ApiError::Unlinked,
                403,
                json!({"message": "This account is linked to no person.", "error": "Forbidden",
                       "statusCode": 403}),
            ),
            (
                ApiError::NotFound,
                404,
                json!({"message": "Not Found", "statusCode": 404}),
            ),
            (
                ApiError::Internal,
                500,
                json!({"message": "Internal server error", "statusCode": 500}),
            ),
        ];
        for (error, status, body) in cases {
            let name = format!("{error:?}");
            let (got_status, retry_after, got_body) = answer(error).await;
            assert_eq!(got_status.as_u16(), status, "{name}");
            assert_eq!(retry_after, None, "{name}");
            assert_eq!(got_body, body, "{name}");
        }
    }

    #[tokio::test]
    async fn too_many_writes_carries_retry_after() {
        let (status, retry_after, body) = answer(ApiError::TooManyWrites { retry_after: 42 }).await;
        assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(retry_after.as_deref(), Some("42"));
        assert_eq!(
            body,
            json!({"message": "Too many writes; retry after Retry-After seconds",
                   "statusCode": 429})
        );
    }

    #[test]
    fn rights_errors_keep_nest_statuses() {
        assert_eq!(
            ApiError::from(RightsError::NoSession),
            ApiError::Unauthorized
        );
        assert_eq!(ApiError::from(RightsError::Unlinked), ApiError::Unlinked);
        assert_eq!(ApiError::from(RightsError::NotFound), ApiError::NotFound);
        assert_eq!(
            ApiError::from(SessionError::InvalidLifetime),
            ApiError::Internal
        );
        assert_eq!(
            ApiError::from(RightsError::Session(SessionError::InvalidLifetime)),
            ApiError::Internal
        );
    }
}
