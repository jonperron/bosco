//! The HTTP edge a module's routes share with the core: request bodies and path ids as Nest
//! reads them (Express's JSON parser, `application/json` only, 100 kb, any other body an empty
//! object; class-validator's `forbidNonWhitelisted`; `ParseUUIDPipe`), and Nest's error bodies.
//!
//! A contract error never shows its text (R5 decision 8): [`ContractError`] and [`ModuleError`]
//! answer a plain 500, except the fixed 503s Nest answers for them, so a handler can return them
//! with `?` and leak nothing. A module maps the errors it can act on (no key, no encryption) to
//! its own [`HttpError`] first.

use std::collections::HashMap;
use std::fmt;

use axum::Json;
use axum::body::Bytes;
use axum::extract::{FromRequest, Request};
use axum::http::StatusCode;
use axum::http::header::{CONTENT_TYPE, HeaderValue, RETRY_AFTER, WWW_AUTHENTICATE};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde::de::{Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::{Value, json};
use uuid::Uuid;

use super::{ContractError, ModuleError};
#[cfg(test)]
use crate::KeyError;
use crate::MASTER_KEY_RETRY_AFTER_SECONDS;

/// body-parser's default `limit: '100kb'`; a router applies it as its body limit.
pub const JSON_BODY_LIMIT: usize = 100 * 1024;

/// What a request can be refused with, as Nest's exceptions answer it.
#[derive(Debug, PartialEq, Eq)]
pub enum HttpError {
    /// A request body that breaks the DTO rules: class-validator's message list.
    InvalidBody(Vec<String>),
    /// A path id that is not a uuid (Nest's `ParseUUIDPipe`).
    InvalidId,
    /// A JSON body that does not parse.
    MalformedJson,
    /// A body above the parser's bound (Nest's body-parser filter).
    PayloadTooLarge,
    /// Nest's bare `UnauthorizedException`, with `WWW-Authenticate: Bearer` (RFC 6750): an
    /// ingest route's missing, malformed, unknown or revoked bearer token.
    Unauthorized,
    /// Nest's bare `NotFoundException`.
    NotFound,
    /// Nest's `ConflictException(message)`.
    Conflict(&'static str),
    /// Nest's `NotImplementedException(message)`.
    NotImplemented(&'static str),
    /// Nest's unhandled error: `Internal server error`, nothing else.
    Internal,
}

impl IntoResponse for HttpError {
    fn into_response(self) -> Response {
        match self {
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
            Self::PayloadTooLarge => (
                StatusCode::PAYLOAD_TOO_LARGE,
                Json(json!({ "code": "payload_too_large", "statusCode": 413 })),
            )
                .into_response(),
            Self::Unauthorized => {
                let mut response = nest_body(StatusCode::UNAUTHORIZED, "Unauthorized", None);
                response
                    .headers_mut()
                    .insert(WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
                response
            }
            Self::NotFound => nest_body(StatusCode::NOT_FOUND, "Not Found", None),
            Self::Conflict(message) => nest_body(StatusCode::CONFLICT, message, Some("Conflict")),
            Self::NotImplemented(message) => nest_body(
                StatusCode::NOT_IMPLEMENTED,
                message,
                Some("Not Implemented"),
            ),
            Self::Internal => internal(),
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

fn internal() -> Response {
    nest_body(
        StatusCode::INTERNAL_SERVER_ERROR,
        "Internal server error",
        None,
    )
}

/// The variant only: the text of a contract error may quote a driver message or personal data.
fn kind(error: &ContractError) -> &'static str {
    match error {
        ContractError::MissingRight { .. } => "missing_right",
        ContractError::PurposeRequired => "purpose_required",
        ContractError::PurposeReserved => "purpose_reserved",
        ContractError::PurposeTooLong => "purpose_too_long",
        ContractError::EncryptionNotConfigured => "encryption_not_configured",
        ContractError::NoManagerKey => "no_manager_key",
        ContractError::NotDecryptable => "not_decryptable",
        ContractError::AuditUnavailable => "audit_unavailable",
        ContractError::UnknownJob { .. } => "unknown_job",
        ContractError::JobDataTooLarge => "job_data_too_large",
        ContractError::JobDataNotIds => "job_data_not_ids",
        ContractError::ManagerGone => "manager_gone",
        ContractError::PersonErased => "person_erased",
        ContractError::PeopleWritesBusy => "people_writes_busy",
        ContractError::Job(_) => "job",
        ContractError::Key(_) => "key",
        ContractError::Rights(_) => "rights",
        ContractError::Access(_) => "access",
        ContractError::Team(_) => "team",
        ContractError::MailNotConfigured => "mail_not_configured",
        ContractError::MailInvalid => "mail_invalid",
        ContractError::MailRejected => "mail_rejected",
        ContractError::MailFailed => "mail_failed",
        ContractError::MailRateLimited { .. } => "mail_rate_limited",
        ContractError::Fetch(_) => "fetch",
    }
}

impl IntoResponse for ContractError {
    /// Nest's answers for the contract's own exceptions (the audit log's and the master key's
    /// 503s, fixed texts); every other error is a plain 500 that names nothing.
    fn into_response(self) -> Response {
        match self {
            Self::AuditUnavailable => {
                tracing::warn!("module call refused: audit log unavailable");
                nest_body(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "Private data cannot be opened: the audit log is unavailable.",
                    Some("Service Unavailable"),
                )
            }
            Self::Key(key) => match key.code() {
                Some(code) => {
                    tracing::warn!("module call refused: {code}");
                    // A fixed text per variant: no driver message reaches these two.
                    let message = key.to_string();
                    let mut response = (
                        StatusCode::SERVICE_UNAVAILABLE,
                        Json(json!({ "code": code, "message": message, "statusCode": 503 })),
                    )
                        .into_response();
                    response
                        .headers_mut()
                        .insert(RETRY_AFTER, MASTER_KEY_RETRY_AFTER_SECONDS.into());
                    response
                }
                None => contract_failure(&Self::Key(key)),
            },
            Self::MailRateLimited {
                retry_after_seconds,
            } => {
                tracing::warn!("module call refused: mail_rate_limited");
                let message = self.to_string();
                let body =
                    json!({ "code": "mail_rate_limited", "message": message, "statusCode": 429 });
                let mut response = (StatusCode::TOO_MANY_REQUESTS, Json(body)).into_response();
                response
                    .headers_mut()
                    .insert(RETRY_AFTER, retry_after_seconds.into());
                response
            }
            // As the core's own routes answer a vanished manager, an erased person, a busy lock.
            Self::ManagerGone => coded(StatusCode::UNAUTHORIZED, "manager_gone", &self),
            Self::PersonErased => nest_body(StatusCode::NOT_FOUND, "Not Found", None),
            Self::PeopleWritesBusy => {
                let mut response =
                    coded(StatusCode::SERVICE_UNAVAILABLE, "people_writes_busy", &self);
                response
                    .headers_mut()
                    .insert(RETRY_AFTER, PEOPLE_LOCK_RETRY_AFTER_SECONDS.into());
                response
            }
            other => contract_failure(&other),
        }
    }
}

/// The people-writes lock's wait bound, as the `Retry-After` of a busy answer.
const PEOPLE_LOCK_RETRY_AFTER_SECONDS: u64 = 5;

/// `{ code, message, statusCode }` with the error's fixed text (no driver message in these).
fn coded(status: StatusCode, code: &str, error: &ContractError) -> Response {
    let body = json!({ "code": code, "message": error.to_string(), "statusCode": status.as_u16() });
    (status, Json(body)).into_response()
}

fn contract_failure(error: &ContractError) -> Response {
    tracing::error!("module call failed: contract error {}", kind(error));
    internal()
}

impl IntoResponse for ModuleError {
    fn into_response(self) -> Response {
        match self {
            Self::Contract(contract) => contract.into_response(),
            Self::Database(_) => {
                tracing::error!("module call failed: module database error");
                internal()
            }
            // Only the erasure reseals; never from a route.
            Self::Reseal(_) => {
                tracing::error!("module call failed: reseal error");
                internal()
            }
            // A fixed label: the module's own text may carry personal data. No route runs a
            // background handler, so `NoHandler` never comes from one.
            Self::NoHandler | Self::Other(_) => {
                tracing::error!("module call failed: module error other");
                internal()
            }
        }
    }
}

/// A JSON body's top-level fields, in the order sent. A repeated key keeps its first place and
/// its last value, as `JSON.parse` does; an array's fields are its indexes.
#[derive(Debug, Default)]
pub struct JsonFields(Vec<(String, Value)>);

impl JsonFields {
    pub fn get(&self, field: &str) -> Option<&Value> {
        self.0
            .iter()
            .find(|(key, _)| key == field)
            .map(|(_, value)| value)
    }

    /// `forbidNonWhitelisted`: one message per field the DTO does not declare.
    pub fn unknown(&self, known: &[&str]) -> Vec<String> {
        self.0
            .iter()
            .filter(|(key, _)| !known.contains(&key.as_str()))
            .map(|(key, _)| format!("property {key} should not exist"))
            .collect()
    }
}

impl<S: Send + Sync> FromRequest<S> for JsonFields {
    type Rejection = HttpError;

    async fn from_request(request: Request, state: &S) -> Result<Self, HttpError> {
        let is_json = request
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(is_json_media_type);
        if !is_json {
            return Ok(Self::default());
        }
        let bytes =
            Bytes::from_request(request, state)
                .await
                .map_err(|rejection| match rejection.status() {
                    StatusCode::PAYLOAD_TOO_LARGE => HttpError::PayloadTooLarge,
                    _ => HttpError::MalformedJson,
                })?;
        parse_fields(&bytes)
    }
}

/// type-is `application/json`: the media type, any parameters, any case.
fn is_json_media_type(value: &str) -> bool {
    value
        .split(';')
        .next()
        .is_some_and(|media| media.trim().eq_ignore_ascii_case("application/json"))
}

/// body-parser's strict mode: an empty body is `{}`, a top level other than an object or an
/// array is refused.
pub fn parse_fields(bytes: &[u8]) -> Result<JsonFields, HttpError> {
    match bytes.iter().find(|byte| !byte.is_ascii_whitespace()) {
        None => Ok(JsonFields::default()),
        Some(b'{' | b'[') => serde_json::from_slice(bytes).map_err(|_| HttpError::MalformedJson),
        Some(_) => Err(HttpError::MalformedJson),
    }
}

impl<'de> Deserialize<'de> for JsonFields {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(FieldsVisitor)
    }
}

struct FieldsVisitor;

impl<'de> Visitor<'de> for FieldsVisitor {
    type Value = JsonFields;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a JSON object or array")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<JsonFields, A::Error> {
        let mut fields = Vec::new();
        // Linear in the body size: a 100 kb body can hold tens of thousands of keys.
        let mut positions = HashMap::new();
        while let Some((key, value)) = map.next_entry::<String, Value>()? {
            match positions.get(&key).and_then(|&index| fields.get_mut(index)) {
                Some((_, slot)) => *slot = value,
                None => {
                    positions.insert(key.clone(), fields.len());
                    fields.push((key, value));
                }
            }
        }
        Ok(JsonFields(fields))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<JsonFields, A::Error> {
        let mut fields = Vec::new();
        while let Some(value) = seq.next_element::<Value>()? {
            fields.push((fields.len().to_string(), value));
        }
        Ok(JsonFields(fields))
    }
}

/// Keeps the value of a valid field; appends a broken field's messages.
pub fn collect<T>(messages: &mut Vec<String>, field: Result<T, Vec<String>>) -> Option<T> {
    match field {
        Ok(value) => Some(value),
        Err(broken) => {
            messages.extend(broken);
            None
        }
    }
}

/// `ParseUUIDPipe`: any hyphenated hex uuid, else 400.
pub fn path_uuid(raw: &str) -> Result<Uuid, HttpError> {
    hyphenated_uuid(raw).ok_or(HttpError::InvalidId)
}

/// 8-4-4-4-12 hex digits only: `Uuid::parse_str` also takes braces, urns and the simple form.
pub fn hyphenated_uuid(raw: &str) -> Option<Uuid> {
    let shaped = raw.len() == 36
        && raw.bytes().enumerate().all(|(index, byte)| match index {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        });
    shaped.then(|| Uuid::parse_str(raw).ok()).flatten()
}

#[cfg(test)]
mod tests {
    use axum::body::to_bytes;
    use bosco_db::DriverError;

    use super::*;

    fn fields(body: &str) -> JsonFields {
        parse_fields(body.as_bytes()).unwrap()
    }

    async fn answer(response: Response) -> (StatusCode, Value) {
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap())
    }

    #[test]
    fn keeps_the_order_sent_and_the_last_value_of_a_repeated_key() {
        let parsed = fields(r#"{"zz": 1, "displayName": null, "aa": 2, "zz": 3}"#);
        assert_eq!(
            parsed.unknown(&["displayName", "email"]),
            [
                "property zz should not exist",
                "property aa should not exist"
            ]
        );
        assert_eq!(parsed.get("zz"), Some(&json!(3)));
        assert_eq!(
            fields("[1]").unknown(&["personId"]),
            ["property 0 should not exist"]
        );
        assert!(fields("  ").0.is_empty(), "an empty body is {{}}");
    }

    #[test]
    fn refuses_what_strict_body_parser_refuses() {
        for body in [r#""str""#, "null", "5", "{", r#"{"a":}"#] {
            assert_eq!(
                parse_fields(body.as_bytes()).err(),
                Some(HttpError::MalformedJson),
                "{body}"
            );
        }
    }

    #[test]
    fn reads_only_json_media_types() {
        assert!(is_json_media_type("application/json"));
        assert!(is_json_media_type("Application/JSON; charset=utf-8"));
        assert!(!is_json_media_type("text/plain"));
        assert!(!is_json_media_type("application/merge-patch+json"));
    }

    #[test]
    fn path_ids_follow_parse_uuid_pipe() {
        assert!(
            path_uuid("0d5c5a3e-7c7a-0c44-0b1a-0e4f3a1b2c3d").is_ok(),
            "any hex uuid"
        );
        for refused in [
            "not-a-uuid",
            "{0d5c5a3e-7c7a-4c44-8b1a-0e4f3a1b2c3d}",
            "0d5c5a3e7c7a4c448b1a0e4f3a1b2c3d",
            "0d5c5a3e-7c7a-4c44-8b1a-0e4f3a1b2c3g",
        ] {
            assert_eq!(path_uuid(refused), Err(HttpError::InvalidId), "{refused}");
        }
    }

    // R5 step 1 follow-up: the transparent variants carry driver or rights text.
    #[tokio::test]
    async fn a_contract_error_answers_a_plain_500_without_its_text() {
        let driver = DriverError::from(sqlx::Error::Protocol("secret driver text".into()));
        let errors = [
            ContractError::Job(bosco_db::jobs::JobError::Query(driver)),
            ContractError::Key(KeyError::Query(DriverError::from(sqlx::Error::Protocol(
                "secret key text".into(),
            )))),
            ContractError::MissingRight {
                module: "secret-module",
                right: super::super::ModuleRight::Crypto,
            },
            ContractError::NotDecryptable,
        ];
        for error in errors {
            let case = kind(&error);
            let (status, body) = answer(error.into_response()).await;
            assert_eq!(
                (status, body),
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    json!({"message": "Internal server error", "statusCode": 500})
                ),
                "{case}"
            );
        }
        let module = ModuleError::Other("secret module text".into());
        let (status, body) = answer(module.into_response()).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "module error");
        assert_eq!(body["message"], "Internal server error", "module error");
    }

    #[tokio::test]
    async fn keeps_nest_503s_for_the_audit_log_and_the_master_key() {
        let (status, body) = answer(ContractError::AuditUnavailable.into_response()).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "audit");
        assert_eq!(body["error"], "Service Unavailable", "audit");
        let response = ContractError::Key(KeyError::MasterKeyBusy).into_response();
        assert!(response.headers().contains_key(RETRY_AFTER), "busy retry");
        let (status, body) = answer(response).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "busy");
        assert_eq!(body["code"], "master_key_busy", "busy");
    }

    #[tokio::test]
    async fn a_mail_rate_limit_is_a_429_with_retry_after() {
        let error = ContractError::MailRateLimited {
            retry_after_seconds: 42,
        };
        let response = error.into_response();
        assert_eq!(response.headers()[RETRY_AFTER], "42", "retry after");
        let (status, body) = answer(response).await;
        assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "status");
        assert_eq!(body["code"], "mail_rate_limited", "code");
    }

    #[tokio::test]
    async fn an_enqueue_refused_by_an_erasure_answers_as_the_core_does() {
        let (status, body) = answer(ContractError::ManagerGone.into_response()).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "manager gone");
        assert_eq!(body["code"], "manager_gone", "manager gone");
        let (status, _) = answer(ContractError::PersonErased.into_response()).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "person erased");
        let response = ContractError::PeopleWritesBusy.into_response();
        assert_eq!(response.headers()[RETRY_AFTER], "5", "busy retry");
        let (status, body) = answer(response).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "busy");
        assert_eq!(body["code"], "people_writes_busy", "busy");
    }

    #[tokio::test]
    async fn unauthorized_asks_for_a_bearer_token() {
        let response = HttpError::Unauthorized.into_response();
        assert_eq!(response.headers()[WWW_AUTHENTICATE], "Bearer", "challenge");
        let (status, body) = answer(response).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "status");
        assert_eq!(
            body,
            json!({"message": "Unauthorized", "statusCode": 401}),
            "Nest's bare body"
        );
    }
}
