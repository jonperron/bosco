//! `POST /api/people/import` and `POST /api/people/{id}/handover` of Nest's `PeopleController`
//! (`apps/api/src/people/`), on the `bosco-contract` people service. Each reads its body before
//! the session, as Nest's body parsers run before its guards.

use std::sync::Arc;

use axum::body::{Body, Bytes, to_bytes};
use axum::extract::{FromRequestParts, Path, Request, State};
use axum::http::header::{CONTENT_ENCODING, CONTENT_LENGTH, CONTENT_TYPE, RETRY_AFTER};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use bosco_contract::module_jobs::{person_handed_over_queues, publish_person_handed_over};
use bosco_contract::people::{PEOPLE_WRITES_RETRY_AFTER_SECONDS, PeopleError, PeopleService};
use bosco_contract::people_csv::PEOPLE_CSV_MAX_BYTES;
use bosco_contract::validation::{Email, EmailRule};
use bosco_contract::{DriverError, PersonId, RightsError};
use serde::Serialize;
use serde_json::{Value, json};
use utoipa::openapi::schema::SchemaFormat;
use utoipa::openapi::{ObjectBuilder, RefOr, Schema, Type};
use utoipa::{PartialSchema, ToSchema};

use crate::error::{ApiError, nest_body};
use crate::session::routes::RetryAfterSeconds;
use crate::session::{AuthState, Manager};

/// body-parser's default JSON bound, which Nest keeps: 100 KiB.
const JSON_MAX_BYTES: usize = 100 * 1024;

/// How long a body may take to arrive: Node's default `server.requestTimeout`, 300 s.
const BODY_READ_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(300);

/// The two routes' state: the session state and the queues `person.handed-over` goes to.
#[derive(Clone)]
struct PeopleImportState {
    auth: AuthState,
    handed_over_queues: Arc<[String]>,
}

/// The import and handover routes; `enabled_modules` is `BOSCO_MODULES`.
pub fn router(auth: AuthState, enabled_modules: &[String]) -> Router {
    let state = PeopleImportState {
        auth,
        handed_over_queues: person_handed_over_queues(enabled_modules).into(),
    };
    Router::new()
        .route("/api/people/import", post(import_csv))
        .route("/api/people/{id}/handover", post(hand_over))
        .with_state(state)
}

// Plain comments on the schema types: utoipa turns doc comments into descriptions.
#[derive(Serialize, ToSchema)]
#[schema(as = PeopleImportResponse)]
pub struct ImportResponse {
    #[schema(schema_with = created_schema)]
    created: usize,
    #[schema(schema_with = updated_schema)]
    updated: usize,
}

fn created_schema() -> ObjectBuilder {
    ObjectBuilder::new()
        .schema_type(Type::Number)
        .description(Some("People created, managed by you."))
}

fn updated_schema() -> ObjectBuilder {
    ObjectBuilder::new()
        .schema_type(Type::Number)
        .description(Some("People you manage whose name changed."))
}

// Documents the body only: it is read by `handover_email`, with Nest's validation messages.
#[derive(ToSchema)]
#[schema(as = HandoverBody, rename_all = "camelCase")]
#[expect(dead_code, reason = "the OpenAPI schema of a body read as JSON")]
pub struct HandoverRequest {
    /// Email of the new manager: an account that signed in (case-insensitive).
    #[schema(format = Email, max_length = 320, example = "alex.doe@example.com")]
    to_manager_email: String,
}

/// The `id` path parameter: a uuid string, as Nest's `ParseUUIDPipe` documents it.
struct UuidParam;

impl PartialSchema for UuidParam {
    fn schema() -> RefOr<Schema> {
        ObjectBuilder::new()
            .schema_type(Type::String)
            .format(Some(SchemaFormat::Custom("uuid".to_owned())))
            .into()
    }
}

impl ToSchema for UuidParam {}

#[utoipa::path(
    post,
    path = "/api/people/import",
    operation_id = "PeopleController_importCsv",
    tag = "People",
    security(("cookie" = [])),
    request_body(
        content = String,
        content_type = "text/csv",
        description = "UTF-8 CSV, at most 1048576 bytes and 5000 rows: a header naming exactly \
            display_name and email (any order), then one person per row.",
    ),
    responses(
        (status = 200, description = "The whole file was imported.", body = ImportResponse),
        (status = 401, description = "No valid session."),
        (status = 403, description = "Not sent by the app itself, or the account is linked to no person."),
        (status = 413, description = "Above the size bound: code payload_too_large."),
        (status = 415, description = "Not a text/csv body: code unsupported_media_type."),
        (
            status = 422,
            description = "Nothing imported: code people_csv_invalid, with problems as { line, code }. \
                A row naming a person you do not manage is not_managed.",
        ),
        (
            status = 429,
            description = "Too many writes from your account; retry after Retry-After seconds.",
            headers(("Retry-After" = inline(RetryAfterSeconds), description = "Seconds to wait before retrying.")),
        ),
        (
            status = 503,
            description = "Another people write holds the lock, or an import statement timed out; \
                nothing imported.",
            headers(("Retry-After" = inline(RetryAfterSeconds), description = "Seconds to wait before retrying.")),
        ),
    ),
)]
async fn import_csv(State(state): State<PeopleImportState>, request: Request) -> Response {
    let (mut parts, body) = request.into_parts();
    let csv = match read_body(&parts.headers, body, "text/csv", PEOPLE_CSV_MAX_BYTES).await {
        Ok(csv) => csv,
        Err(refusal) => return refusal,
    };
    let manager = match Manager::from_request_parts(&mut parts, &state.auth).await {
        Ok(Manager(manager)) => manager,
        Err(error) => return error.into_response(),
    };
    // Nest's route gets no string: another type, or a request without a body.
    let Some(csv) = csv else {
        return code_body(StatusCode::UNSUPPORTED_MEDIA_TYPE, "unsupported_media_type");
    };
    // body-parser decodes as iconv-lite does: invalid bytes replaced, a leading BOM dropped.
    let text = String::from_utf8_lossy(&csv);
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let service = PeopleService::new(state.auth.pool.clone());
    match service.import_csv(&manager, text).await {
        Ok(imported) => Json(ImportResponse {
            created: imported.created,
            updated: imported.updated,
        })
        .into_response(),
        Err(error) => people_error(error),
    }
}

#[utoipa::path(
    post,
    path = "/api/people/{id}/handover",
    operation_id = "PeopleController_handOver",
    tag = "People",
    security(("cookie" = [])),
    params(("id" = inline(UuidParam), Path)),
    request_body = HandoverRequest,
    responses(
        (status = 204, description = "The new manager now manages this person; you no longer do."),
        (status = 400, description = "Invalid id or body."),
        (status = 401, description = "No valid session."),
        (status = 403, description = "Not sent by the app itself, or the account is linked to no person."),
        (status = 404, description = "No such person among the people you manage."),
        (status = 409, description = "The new manager reports to this person."),
        (
            status = 422,
            description = "No manager who can take over has this email. Code \
                new_manager_not_eligible: no signed-in manager has this email, or it is yours or \
                the person's.",
        ),
        (
            status = 429,
            description = "Too many writes from your account; retry after Retry-After seconds.",
            headers(("Retry-After" = inline(RetryAfterSeconds), description = "Seconds to wait before retrying.")),
        ),
        (
            status = 503,
            description = "Another people write is in progress; retry after Retry-After seconds.",
            headers(("Retry-After" = inline(RetryAfterSeconds), description = "Seconds to wait before retrying.")),
        ),
    ),
)]
async fn hand_over(
    State(state): State<PeopleImportState>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    let (mut parts, body) = request.into_parts();
    let body = match read_body(&parts.headers, body, "application/json", JSON_MAX_BYTES).await {
        Ok(body) => body,
        Err(refusal) => return refusal,
    };
    // body-parser's strict JSON: an empty body is `{}`, a top-level scalar is refused.
    let json = match body.as_deref() {
        None => None,
        Some([]) => Some(json!({})),
        Some(bytes) => match serde_json::from_slice::<Value>(bytes) {
            Ok(value) if value.is_object() || value.is_array() => Some(value),
            _ => return bad_request(json!("Invalid JSON body.")),
        },
    };
    let manager = match Manager::from_request_parts(&mut parts, &state.auth).await {
        Ok(Manager(manager)) => manager,
        Err(error) => return error.into_response(),
    };
    let Some(person_id) = parse_uuid(&id) else {
        return bad_request(json!("Validation failed (uuid is expected)"));
    };
    let email = match handover_email(json.as_ref()) {
        Ok(email) => email,
        Err(messages) => return bad_request(json!(messages)),
    };
    let person = match state
        .auth
        .rights
        .managed(&manager, PersonId(person_id))
        .await
    {
        Ok(person) => person,
        // First, so a caller who is not the manager gets 404 whatever the new manager named.
        Err(RightsError::NotFound) => return people_error(PeopleError::NotManaged),
        Err(error) => return ApiError::from(error).into_response(),
    };
    let mut tx = match state.auth.pool.begin().await {
        Ok(tx) => tx,
        Err(error) => return internal("handover transaction", &DriverError::from(error)),
    };
    let event = match PeopleService::hand_over(&mut tx, &person, &email).await {
        Ok(event) => event,
        Err(error) => return people_error(error),
    };
    // The event joins the handover's transaction: a rolled back handover publishes nothing.
    if let Err(error) = publish_person_handed_over(&mut tx, &state.handed_over_queues, &event).await
    {
        return internal("person.handed-over publication", &error);
    }
    match tx.commit().await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => internal("handover commit", &DriverError::from(error)),
    }
}

/// The body if it has `media_type` (`None` for another type or no body, as body-parser leaves
/// it unparsed), or body-parser's refusal: 415 for a charset or encoding it cannot decode, 413
/// past `limit`, before anything else runs.
async fn read_body(
    headers: &HeaderMap,
    body: Body,
    media_type: &str,
    limit: usize,
) -> Result<Option<Bytes>, Response> {
    let content_type = headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    let mut params = content_type.split(';').map(str::trim);
    if !params
        .next()
        .is_some_and(|essence| essence.eq_ignore_ascii_case(media_type))
    {
        return Ok(None);
    }
    // shortcut: UTF-8 only and no Content-Encoding, where body-parser also decodes other
    // charsets and inflates gzip; widen if a client needs them.
    let charset_ok = params
        .filter_map(|param| param.split_once('='))
        .filter(|(name, _)| name.trim().eq_ignore_ascii_case("charset"))
        .all(|(_, value)| {
            let value = value.trim().trim_matches('"');
            value.eq_ignore_ascii_case("utf-8") || value.eq_ignore_ascii_case("utf8")
        });
    let encoded = headers
        .get(CONTENT_ENCODING)
        .is_some_and(|value| !value.as_bytes().eq_ignore_ascii_case(b"identity"));
    if !charset_ok || encoded {
        return Err(code_body(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "unsupported_media_type",
        ));
    }
    let length = headers.get(CONTENT_LENGTH);
    if length.is_none() && !headers.contains_key("transfer-encoding") {
        return Ok(None);
    }
    let declared = length
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<usize>().ok());
    if declared.is_some_and(|declared| declared > limit) {
        return Err(code_body(
            StatusCode::PAYLOAD_TOO_LARGE,
            "payload_too_large",
        ));
    }
    // Past the limit, or a body cut short: a client that dropped the connection reads no answer.
    // The body is read before the session: a client sending it slowly is cut off, as Node's
    // `requestTimeout` does.
    match tokio::time::timeout(BODY_READ_TIMEOUT, to_bytes(body, limit)).await {
        Ok(Ok(bytes)) => Ok(Some(bytes)),
        Ok(Err(_)) => Err(code_body(
            StatusCode::PAYLOAD_TOO_LARGE,
            "payload_too_large",
        )),
        Err(_) => Err(StatusCode::REQUEST_TIMEOUT.into_response()),
    }
}

/// Nest's `ParseUUIDPipe`: any 8-4-4-4-12 hexadecimal uuid, in any case.
fn parse_uuid(raw: &str) -> Option<uuid::Uuid> {
    let shaped = raw.len() == 36
        && raw.char_indices().all(|(index, character)| match index {
            8 | 13 | 18 | 23 => character == '-',
            _ => character.is_ascii_hexdigit(),
        });
    shaped.then(|| uuid::Uuid::parse_str(raw).ok()).flatten()
}

/// `HandoverBody` through Nest's `ValidationPipe` (whitelist, forbidNonWhitelisted), with
/// class-validator's messages: unknown properties first, then the decorators bottom-up.
fn handover_email(body: Option<&Value>) -> Result<Email, Vec<String>> {
    const FIELD: &str = "toManagerEmail";
    const TOO_LONG: &str = "toManagerEmail must be shorter than or equal to 320 characters";
    const NOT_ASCII: &str = "toManagerEmail must be ASCII";
    const NOT_EMAIL: &str = "toManagerEmail must be an email";
    let object = body.and_then(Value::as_object);
    let mut messages: Vec<String> = object
        .into_iter()
        .flat_map(|object| object.keys())
        .filter(|key| *key != FIELD)
        .map(|key| format!("property {key} should not exist"))
        .collect();
    let rules = match object.and_then(|object| object.get(FIELD)) {
        Some(Value::String(raw)) => match Email::parse(raw) {
            Ok(email) if messages.is_empty() => return Ok(email),
            Ok(_) => Vec::new(),
            Err(rules) => rules,
        },
        // Not a string: every decorator fails.
        _ => vec![EmailRule::TooLong, EmailRule::NotAscii, EmailRule::NotEmail],
    };
    for (rule, message) in [
        (EmailRule::TooLong, TOO_LONG),
        (EmailRule::NotAscii, NOT_ASCII),
        (EmailRule::NotEmail, NOT_EMAIL),
    ] {
        if rules.contains(&rule) {
            messages.push(message.to_owned());
        }
    }
    Err(messages)
}

/// Each refusal as Nest answers it (`openwiki/architecture/rust-contract-people.md`).
fn people_error(error: PeopleError) -> Response {
    let message = error.to_string();
    match error {
        PeopleError::NotManaged => nest_body(StatusCode::NOT_FOUND, &message, Some("Not Found")),
        PeopleError::EmailTaken | PeopleError::LinkedPersonEmail | PeopleError::ManagerCycle => {
            nest_body(StatusCode::CONFLICT, &message, Some("Conflict"))
        }
        PeopleError::NewManagerNotEligible => (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({ "statusCode": 422, "code": "new_manager_not_eligible", "message": message })),
        )
            .into_response(),
        PeopleError::CsvTooLarge => code_body(StatusCode::PAYLOAD_TOO_LARGE, "payload_too_large"),
        PeopleError::CsvInvalid { problems } => {
            let problems: Vec<Value> = problems
                .iter()
                .map(|problem| json!({ "line": problem.line, "code": problem.code.as_str() }))
                .collect();
            (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(json!({ "statusCode": 422, "code": "people_csv_invalid", "problems": problems })),
            )
                .into_response()
        }
        PeopleError::Busy => busy("people_writes_busy", &message),
        PeopleError::ImportTimeout => busy("people_import_timeout", &message),
        PeopleError::Database(error) => internal("people query", &error),
    }
}

/// 503 with `Retry-After`, as Nest's `PeopleWritesBusyFilter`.
fn busy(code: &str, message: &str) -> Response {
    // So an operator sees contention; the request body is never logged.
    tracing::warn!("People writes busy: answered 503 ({code})");
    let mut response = (
        StatusCode::SERVICE_UNAVAILABLE,
        Json(json!({ "statusCode": 503, "code": code, "message": message })),
    )
        .into_response();
    response
        .headers_mut()
        .insert(RETRY_AFTER, PEOPLE_WRITES_RETRY_AFTER_SECONDS.into());
    response
}

/// `{ statusCode, code }`: body-parser's refusals and the import's media type.
fn code_body(status: StatusCode, code: &str) -> Response {
    (
        status,
        Json(json!({ "statusCode": status.as_u16(), "code": code })),
    )
        .into_response()
}

fn bad_request(message: Value) -> Response {
    let body = json!({ "message": message, "error": "Bad Request", "statusCode": 400 });
    (StatusCode::BAD_REQUEST, Json(body)).into_response()
}

fn internal(context: &str, error: &dyn std::fmt::Display) -> Response {
    // `DriverError` shows the kind and SQLSTATE only, never row values (bosco-db).
    tracing::error!("{context} failed: {error}");
    ApiError::Internal.into_response()
}

#[cfg(test)]
mod tests;
