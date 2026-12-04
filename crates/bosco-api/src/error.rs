//! Errors at the HTTP edge, with the statuses and bodies Nest answers. Database and session
//! failures become a plain 500 whose body says nothing about the cause; the log keeps the kind.

use axum::Json;
use axum::http::StatusCode;
use axum::http::header::RETRY_AFTER;
use std::sync::atomic::{AtomicBool, Ordering};

use axum::response::{IntoResponse, Response};
use bosco_contract::people::{PEOPLE_WRITES_RETRY_AFTER_SECONDS, PeopleError};
use bosco_contract::teams::TeamsError;
use bosco_contract::{KeyError, MASTER_KEY_RETRY_AFTER_SECONDS, RightsError};
use bosco_core::sessions::SessionError;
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
    /// Something the manager does not reach, with the message the route gives.
    NotFoundWith(String),
    /// A request body that breaks the DTO rules: class-validator's message list.
    InvalidBody(Vec<String>),
    /// A path id that is not a uuid (Nest's `ParseUUIDPipe`).
    InvalidId,
    /// A JSON body that does not parse.
    MalformedJson,
    /// A body above the parser's bound (Nest's body-parser filter).
    PayloadTooLarge,
    /// A write that conflicts with the current data.
    Conflict(String),
    /// A handover to someone who cannot take over.
    NewManagerNotEligible(String),
    /// A people CSV refused as a whole: `(line, code)` per problem.
    PeopleCsvInvalid(Vec<(usize, &'static str)>),
    /// Another people write holds the lock, or the import timed out: retry after a few seconds.
    PeopleBusy { code: &'static str, message: String },
    /// The install has no master key (Nest's `NotImplementedException`).
    NotImplemented(String),
    /// A rotation holds the master key state, or this process runs with a rotated master key
    /// (Nest's `MasterKeyStateFilter`): retry after a few seconds.
    MasterKeyState {
        code: &'static str,
        message: String,
        mismatch: bool,
    },
    /// A refusal Nest's routes build themselves: `{ statusCode, code, message }`.
    Refused {
        status: StatusCode,
        code: &'static str,
        message: &'static str,
    },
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
            Self::NotFoundWith(message) => {
                nest_body(StatusCode::NOT_FOUND, &message, Some("Not Found"))
            }
            Self::InvalidBody(messages) => (
                StatusCode::BAD_REQUEST,
                Json(json!({ "message": messages, "error": "Bad Request", "statusCode": 400 })),
            )
                .into_response(),
            Self::InvalidId => nest_body(
                StatusCode::BAD_REQUEST,
                "Validation failed (uuid is expected)",
                Some("Bad Request"),
            ),
            // shortcut: Nest answers V8's JSON.parse message, which serde cannot reproduce.
            Self::MalformedJson => nest_body(StatusCode::BAD_REQUEST, "Bad Request", None),
            Self::PayloadTooLarge => coded(
                StatusCode::PAYLOAD_TOO_LARGE,
                json!({ "code": "payload_too_large" }),
            ),
            Self::Conflict(message) => nest_body(StatusCode::CONFLICT, &message, Some("Conflict")),
            Self::NewManagerNotEligible(message) => coded(
                StatusCode::UNPROCESSABLE_ENTITY,
                json!({ "code": "new_manager_not_eligible", "message": message }),
            ),
            Self::PeopleCsvInvalid(problems) => {
                let problems: Vec<_> = problems
                    .into_iter()
                    .map(|(line, code)| json!({ "line": line, "code": code }))
                    .collect();
                coded(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    json!({ "code": "people_csv_invalid", "problems": problems }),
                )
            }
            Self::PeopleBusy { code, message } => {
                tracing::warn!("People writes busy: answered 503");
                let mut response = coded(
                    StatusCode::SERVICE_UNAVAILABLE,
                    json!({ "code": code, "message": message }),
                );
                response
                    .headers_mut()
                    .insert(RETRY_AFTER, PEOPLE_WRITES_RETRY_AFTER_SECONDS.into());
                response
            }
            Self::NotImplemented(message) => nest_body(
                StatusCode::NOT_IMPLEMENTED,
                &message,
                Some("Not Implemented"),
            ),
            Self::MasterKeyState {
                code,
                message,
                mismatch,
            } => {
                if mismatch {
                    let log = "The master key was rotated: restart the API with the new key file";
                    // Error once per process; every later request is the same condition.
                    if MISMATCH_REPORTED.swap(true, Ordering::Relaxed) {
                        tracing::warn!("{log}");
                    } else {
                        tracing::error!("{log}");
                    }
                } else {
                    tracing::warn!("Master key state busy: answered 503");
                }
                let mut response = coded(
                    StatusCode::SERVICE_UNAVAILABLE,
                    json!({ "code": code, "message": message }),
                );
                response
                    .headers_mut()
                    .insert(RETRY_AFTER, MASTER_KEY_RETRY_AFTER_SECONDS.into());
                response
            }
            Self::Refused {
                status,
                code,
                message,
            } => coded(status, json!({ "code": code, "message": message })),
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

/// Whether a master key mismatch was logged at error level yet (Nest's filter state).
static MISMATCH_REPORTED: AtomicBool = AtomicBool::new(false);

/// Nest's exception body: `{ message, statusCode }`, plus `error` (the status text) when the
/// exception was given its own message.
pub(crate) fn nest_body(status: StatusCode, message: &str, error: Option<&str>) -> Response {
    let body = match error {
        Some(error) => json!({ "message": message, "error": error, "statusCode": status.as_u16() }),
        None => json!({ "message": message, "statusCode": status.as_u16() }),
    };
    (status, Json(body)).into_response()
}

/// A body Nest's routes build themselves: `fields` plus `statusCode`.
fn coded(status: StatusCode, mut fields: serde_json::Value) -> Response {
    if let Some(object) = fields.as_object_mut() {
        object.insert("statusCode".to_owned(), status.as_u16().into());
    }
    (status, Json(fields)).into_response()
}

impl From<PeopleError> for ApiError {
    fn from(error: PeopleError) -> Self {
        let message = error.to_string();
        match error {
            PeopleError::NotManaged => Self::NotFoundWith(message),
            PeopleError::EmailTaken
            | PeopleError::LinkedPersonEmail
            | PeopleError::ManagerCycle => Self::Conflict(message),
            PeopleError::NewManagerNotEligible => Self::NewManagerNotEligible(message),
            PeopleError::CsvTooLarge => Self::PayloadTooLarge,
            PeopleError::CsvInvalid { problems } => Self::PeopleCsvInvalid(
                problems
                    .into_iter()
                    .map(|problem| (problem.line, problem.code.as_str()))
                    .collect(),
            ),
            PeopleError::Busy => Self::PeopleBusy {
                code: "people_writes_busy",
                message,
            },
            PeopleError::ImportTimeout => Self::PeopleBusy {
                code: "people_import_timeout",
                message,
            },
            PeopleError::Database(error) => internal("people query", &error),
        }
    }
}

impl From<TeamsError> for ApiError {
    fn from(error: TeamsError) -> Self {
        let message = error.to_string();
        match error {
            TeamsError::NoTeam | TeamsError::NotManaged | TeamsError::NotMember => {
                Self::NotFoundWith(message)
            }
            TeamsError::AlreadyMember => Self::Conflict(message),
            TeamsError::Busy => Self::PeopleBusy {
                code: "people_writes_busy",
                message,
            },
            TeamsError::Database(error) => internal("teams query", &error),
        }
    }
}

impl From<KeyError> for ApiError {
    fn from(error: KeyError) -> Self {
        let message = error.to_string();
        match error {
            KeyError::NoMasterKey => Self::NotImplemented(message),
            KeyError::KeyExists | KeyError::NoManagerKey => Self::Conflict(message),
            KeyError::MasterKeyBusy => Self::MasterKeyState {
                code: "master_key_busy",
                message,
                mismatch: false,
            },
            KeyError::MasterKeyMismatch => Self::MasterKeyState {
                code: "master_key_mismatch",
                message,
                mismatch: true,
            },
            // CryptoError never holds key material; DriverError shows no row values.
            KeyError::Crypto(error) => internal("manager key crypto", &error),
            KeyError::Query(error) => internal("manager key query", &error),
        }
    }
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
                ApiError::InvalidId,
                400,
                json!({"message": "Validation failed (uuid is expected)", "error": "Bad Request",
                       "statusCode": 400}),
            ),
            (
                ApiError::NotFoundWith("No such person among the people you manage.".to_owned()),
                404,
                json!({"message": "No such person among the people you manage.",
                       "error": "Not Found", "statusCode": 404}),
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

    #[tokio::test]
    async fn key_errors_answer_nest_bodies_and_retry_after() {
        let cases = [
            (
                KeyError::NoMasterKey,
                501,
                None,
                json!({"message": "Encryption is not configured: set BOSCO_MASTER_KEY_FILE.",
                       "error": "Not Implemented", "statusCode": 501}),
            ),
            (
                KeyError::KeyExists,
                409,
                None,
                json!({"message": "You already have an encryption key.", "error": "Conflict",
                       "statusCode": 409}),
            ),
            (
                KeyError::NoManagerKey,
                409,
                None,
                json!({"message": "This manager has no encryption key yet.", "error": "Conflict",
                       "statusCode": 409}),
            ),
            (
                KeyError::MasterKeyBusy,
                503,
                Some("5"),
                json!({"code": "master_key_busy", "statusCode": 503,
                       "message": "A master key rotation or a key write is in progress; try again shortly."}),
            ),
            (
                KeyError::MasterKeyMismatch,
                503,
                Some("5"),
                json!({"code": "master_key_mismatch", "statusCode": 503,
                       "message": "The database is under another master key: restart with the current master key file."}),
            ),
        ];
        for (error, status, retry, body) in cases {
            let name = format!("{error:?}");
            let (got_status, retry_after, got_body) = answer(error.into()).await;
            assert_eq!(got_status.as_u16(), status, "{name}");
            assert_eq!(retry_after.as_deref(), retry, "{name}");
            assert_eq!(got_body, body, "{name}");
        }
        // A malformed key: the one CryptoError a caller outside bosco-crypto can make.
        let crypto = bosco_core::MasterKey::from_bytes(&[0; 3]).err().unwrap();
        assert_eq!(ApiError::from(KeyError::Crypto(crypto)), ApiError::Internal);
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
