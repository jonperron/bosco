//! The notes routes (`notes.controller.ts`, `notes.service.ts`, `note.dto.ts`), relative to
//! `/api/modules/example-notes`; the core mounts them behind its session, origin, write-limit
//! and manager checks and hands each request its [`CoreContract`].

use bosco_contract::axum::extract::{DefaultBodyLimit, Path, State};
use bosco_contract::axum::http::StatusCode;
use bosco_contract::axum::http::header::RETRY_AFTER;
use bosco_contract::axum::response::{IntoResponse, Response};
use bosco_contract::axum::routing::get;
use bosco_contract::axum::{Json, Router};
use bosco_contract::http::{HttpError, JSON_BODY_LIMIT, JsonFields, collect, path_uuid};
use bosco_contract::{
    ContractError, CoreContract, JsTime, ManagerHold, ModuleDatabase, ModuleError, PersonId,
};
use serde::Serialize;
use serde_json::{Value, json};
use sqlx::{PgPool, Postgres, Transaction};
use time::OffsetDateTime;
use utoipa::openapi::{ObjectBuilder, RefOr, Schema, Type};
use utoipa::{OpenApi, PartialSchema, ToSchema};
use uuid::Uuid;

use crate::notes::{self, NoteRow, purpose_of};

/// Longest note, in UTF-16 code units as JavaScript counts (`NOTE_MAX_LENGTH`).
pub const NOTE_MAX_LENGTH: usize = 10_000;

pub const NO_KEY: &str = "Create your encryption key before writing notes.";
pub const NO_ENCRYPTION: &str = "Encryption is not configured on this install.";

/// The module's part of the OpenAPI document, nested under `/api/modules/example-notes` by
/// `bosco-api`.
#[derive(OpenApi)]
#[openapi(paths(list, add))]
pub struct NotesApi;

pub fn router(db: ModuleDatabase) -> Router {
    Router::new()
        .route("/people/{personId}/notes", get(list).post(add))
        .layer(DefaultBodyLimit::max(JSON_BODY_LIMIT))
        .with_state(db)
}

#[derive(ToSchema)]
pub struct CreateNoteBody {
    /// The note, in clear.
    // utoipa takes a literal only: keep it equal to NOTE_MAX_LENGTH.
    #[schema(max_length = 10000)]
    text: String,
}

impl CreateNoteBody {
    /// `@IsString @IsNotEmpty @MaxLength(10000)`, with class-validator's messages and order
    /// (decorators run bottom-up), after `forbidNonWhitelisted`.
    fn parse(fields: &JsonFields) -> Result<Self, HttpError> {
        let mut messages = fields.unknown(&["text"]);
        let text = collect(&mut messages, text_field(fields.get("text")));
        match text {
            Some(text) if messages.is_empty() => Ok(Self { text }),
            _ => Err(HttpError::InvalidBody(messages)),
        }
    }
}

fn text_field(value: Option<&Value>) -> Result<String, Vec<String>> {
    let too_long = format!("text must be shorter than or equal to {NOTE_MAX_LENGTH} characters");
    let empty = "text should not be empty".to_owned();
    match value {
        Some(Value::String(text)) if text.encode_utf16().count() > NOTE_MAX_LENGTH => {
            Err(vec![too_long])
        }
        Some(Value::String(text)) if text.is_empty() => Err(vec![empty]),
        Some(Value::String(text)) => Ok(text.clone()),
        other => {
            let mut messages = vec![too_long];
            if matches!(other, None | Some(Value::Null)) {
                messages.push(empty);
            }
            messages.push("text must be a string".to_owned());
            Err(messages)
        }
    }
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(rename_all = "camelCase")]
pub struct NoteResponse {
    #[schema(format = "uuid")]
    id: String,
    /// Decrypted for you; stored encrypted.
    text: String,
    #[schema(value_type = String, format = DateTime)]
    created_at: JsTime,
    /// Written before the person changed manager: read-only.
    archived: bool,
    /// You wrote it; false: a previous manager did (ONE_ON_ONE_SHARING).
    mine: bool,
}

fn view(row: &NoteRow, text: String, mine: bool, archived: bool) -> NoteResponse {
    NoteResponse {
        id: row.id.to_string(),
        text,
        created_at: JsTime(row.created_at),
        archived,
        mine,
    }
}

/// Active only if the author manages the person now and wrote the note during this
/// attachment; derived from the core's attachment, not from `archived_at` alone (the event may
/// never run, and a return A to B to A would revive a first-tenure note).
fn archived(row: &NoteRow, mine: bool, managed_since: Option<OffsetDateTime>) -> bool {
    match managed_since {
        Some(since) => !mine || row.created_at < since || row.archived_at.is_some(),
        None => true,
    }
}

/// The `Retry-After` header: whole seconds, a plain `integer` as in Nest's contract.
struct RetryAfterSeconds;

impl PartialSchema for RetryAfterSeconds {
    fn schema() -> RefOr<Schema> {
        ObjectBuilder::new().schema_type(Type::Integer).into()
    }
}

impl ToSchema for RetryAfterSeconds {}

/// The contract's encryption errors, as answers the manager can act on; any other is the
/// contract's own answer (a plain 500 for most, never its text).
fn map_key_error(error: ContractError) -> Response {
    match error {
        ContractError::NoManagerKey => HttpError::Conflict(NO_KEY).into_response(),
        ContractError::EncryptionNotConfigured => {
            HttpError::NotImplemented(NO_ENCRYPTION).into_response()
        }
        other => other.into_response(),
    }
}

fn map_database_error(error: sqlx::Error) -> Response {
    ModuleError::from(error).into_response()
}

/// Seconds a write waits for the people lock, and tells a client to wait before it retries.
const PEOPLE_LOCK_SECONDS: u64 = 5;

/// A write transaction no erasure can outlive: it holds the core's people lock shared (the
/// erasure takes it exclusively until its core commit), then checks the manager and the person
/// again under it. 401 once the manager is erased, 404 once the person is erased or handed over,
/// 503 while a people write holds the lock too long.
async fn hold_for_person(
    core: &CoreContract,
    db: &PgPool,
    person: Uuid,
) -> Result<Transaction<'static, Postgres>, Response> {
    let mut tx = db.begin().await.map_err(map_database_error)?;
    // The lock wait answers 503 first; the statement bound stays above it.
    sqlx::query("set local lock_timeout = '5s'")
        .execute(&mut *tx)
        .await
        .map_err(map_database_error)?;
    sqlx::query("set local statement_timeout = '10s'")
        .execute(&mut *tx)
        .await
        .map_err(map_database_error)?;
    match core
        .hold_manager(&mut tx)
        .await
        .map_err(IntoResponse::into_response)?
    {
        ManagerHold::Held => {}
        ManagerHold::Gone => {
            let body = json!({
                "statusCode": 401,
                "code": "manager_gone",
                "message": "Your account no longer exists.",
            });
            return Err((StatusCode::UNAUTHORIZED, Json(body)).into_response());
        }
        ManagerHold::Busy => {
            let body = json!({
                "statusCode": 503,
                "code": "people_writes_busy",
                "message": "Another people write is in progress; try again shortly.",
            });
            let retry = [(RETRY_AFTER, PEOPLE_LOCK_SECONDS.to_string())];
            return Err((StatusCode::SERVICE_UNAVAILABLE, retry, Json(body)).into_response());
        }
    }
    match core.find_person(PersonId(person)).await {
        Ok(Some(_)) => Ok(tx),
        Ok(None) => Err(HttpError::NotFound.into_response()),
        Err(error) => Err(error.into_response()),
    }
}

#[utoipa::path(
    get,
    path = "/people/{personId}/notes",
    operation_id = "NotesController_list",
    tag = "module: example-notes",
    security(("cookie" = [])),
    params(("personId" = String, Path)),
    responses(
        (
            status = 200,
            description = "Your notes on the person, and with sharing on the archived ones you \
                may read.",
            body = [NoteResponse],
        ),
        (status = 401, description = "No valid session."),
        (
            status = 403,
            description = "Not sent by the app itself, or the account is linked to no \
                person.",
        ),
        (status = 409, description = "Create your encryption key before writing notes."),
        (status = 501, description = "Encryption is not configured on this install."),
    ),
)]
// The manager's own notes on the person, active or archived, even once they no longer manage
// the person: the query names only their own rows, so it learns nothing about the person.
// Their current manager also gets the archived notes of previous managers the core lets them
// read. (Not doc comments: utoipa would publish them as the summary, which Nest has not.)
async fn list(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path(person): Path<String>,
) -> Result<Json<Vec<NoteResponse>>, Response> {
    let person = path_uuid(&person).map_err(IntoResponse::into_response)?;
    let me = core.manager_id();
    let managed_since = core
        .find_person(PersonId(person))
        .await
        .map_err(IntoResponse::into_response)?
        .map(|managed| managed.managed_since);
    let author = managed_since.is_none().then_some(me.0);
    let rows = notes::about(db.pool(), person, author)
        .await
        .map_err(map_database_error)?;
    let mut listed = Vec::new();
    for row in rows {
        let mine = row.author_manager_id == me.0;
        let plaintext = match core.one_on_one_decrypt(&row.stored()).await {
            Ok(Some(plaintext)) => plaintext,
            Ok(None) => continue,
            // A previous manager without a key any more: their notes are unreadable, not the list.
            Err(ContractError::NoManagerKey) if !mine => continue,
            Err(error) => return Err(map_key_error(error)),
        };
        // TextDecoder's replacement of invalid UTF-8, as Nest reads it.
        let text = String::from_utf8_lossy(plaintext.expose_secret()).into_owned();
        listed.push(view(&row, text, mine, archived(&row, mine, managed_since)));
    }
    Ok(Json(listed))
}

#[utoipa::path(
    post,
    path = "/people/{personId}/notes",
    operation_id = "NotesController_add",
    tag = "module: example-notes",
    security(("cookie" = [])),
    params(("personId" = String, Path)),
    request_body(content = CreateNoteBody, content_type = "application/json"),
    responses(
        (status = 201, description = "", body = NoteResponse),
        (status = 401, description = "No valid session."),
        (
            status = 403,
            description = "Not sent by the app itself, or the account is linked to no \
                person.",
        ),
        (status = 404, description = "You do not manage this person."),
        (status = 409, description = "Create your encryption key before writing notes."),
        (
            status = 429,
            description = "Too many writes from your account; retry after Retry-After seconds.",
            headers((
                "Retry-After" = inline(RetryAfterSeconds),
                description = "Seconds to wait before retrying."
            )),
        ),
        (status = 501, description = "Encryption is not configured on this install."),
    ),
)]
// A new note by the person's current manager; 404 for anyone else.
async fn add(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path(person): Path<String>,
    fields: JsonFields,
) -> Result<(StatusCode, Json<NoteResponse>), Response> {
    let person = path_uuid(&person).map_err(IntoResponse::into_response)?;
    let body = CreateNoteBody::parse(&fields).map_err(IntoResponse::into_response)?;
    let id = Uuid::new_v4();
    let ciphertext = core
        .one_on_one_encrypt(PersonId(person), body.text.as_bytes(), &purpose_of(id))
        .await
        .map_err(map_key_error)?
        .ok_or_else(|| HttpError::NotFound.into_response())?;
    let mut tx = hold_for_person(&core, db.pool(), person).await?;
    let row = notes::insert(&mut *tx, id, person, core.manager_id().0, &ciphertext)
        .await
        .map_err(map_database_error)?;
    tx.commit().await.map_err(map_database_error)?;
    Ok((
        StatusCode::CREATED,
        Json(view(&row, body.text, true, false)),
    ))
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use time::Duration;

    use super::*;

    fn messages(body: Value) -> Result<String, HttpError> {
        let fields = bosco_contract::http::parse_fields(body.to_string().as_bytes())?;
        CreateNoteBody::parse(&fields).map(|body| body.text)
    }

    fn invalid(list: &[&str]) -> Result<String, HttpError> {
        Err(HttpError::InvalidBody(
            list.iter().map(|&message| message.to_owned()).collect(),
        ))
    }

    const TOO_LONG: &str = "text must be shorter than or equal to 10000 characters";

    // The expected lists are Nest's answers (ValidationPipe on CreateNoteBody).
    #[test]
    fn note_bodies_follow_class_validator() {
        let cases = [
            (
                json!({"text": "Kim wants a mentor"}),
                Ok("Kim wants a mentor".to_owned()),
            ),
            (json!({"text": " "}), Ok(" ".to_owned())),
            (json!({"text": ""}), invalid(&["text should not be empty"])),
            (json!({"text": "x".repeat(10_001)}), invalid(&[TOO_LONG])),
            (json!({"text": "é".repeat(10_000)}), Ok("é".repeat(10_000))),
            // Counted in UTF-16 code units: each emoji is two.
            (
                json!({"text": "\u{1F600}".repeat(5_001)}),
                invalid(&[TOO_LONG]),
            ),
            (
                json!({}),
                invalid(&[
                    TOO_LONG,
                    "text should not be empty",
                    "text must be a string",
                ]),
            ),
            (
                json!({"text": null}),
                invalid(&[
                    TOO_LONG,
                    "text should not be empty",
                    "text must be a string",
                ]),
            ),
            (
                json!({"text": 5}),
                invalid(&[TOO_LONG, "text must be a string"]),
            ),
            (
                json!({"text": "ok", "personId": "x"}),
                invalid(&["property personId should not exist"]),
            ),
        ];
        for (body, expected) in cases {
            let case = body.to_string();
            assert_eq!(messages(body), expected, "{}", &case[..case.len().min(60)]);
        }
    }

    fn row(created_at: OffsetDateTime, archived_at: Option<OffsetDateTime>) -> NoteRow {
        NoteRow {
            id: Uuid::nil(),
            person_id: Uuid::nil(),
            author_manager_id: Uuid::nil(),
            ciphertext: Vec::new(),
            created_at,
            archived_at,
        }
    }

    #[test]
    fn archived_follows_the_core_attachment() {
        let since = OffsetDateTime::UNIX_EPOCH + Duration::days(10);
        let before = since - Duration::seconds(1);
        let after = since + Duration::seconds(1);
        let cases = [
            (
                "mine, this attachment",
                row(after, None),
                true,
                Some(since),
                false,
            ),
            (
                "mine, earlier tenure",
                row(before, None),
                true,
                Some(since),
                true,
            ),
            (
                "mine, flagged by the event",
                row(after, Some(after)),
                true,
                Some(since),
                true,
            ),
            (
                "another manager's",
                row(after, None),
                false,
                Some(since),
                true,
            ),
            ("no longer managed", row(after, None), true, None, true),
        ];
        for (case, row, mine, managed_since, expected) in cases {
            assert_eq!(archived(&row, mine, managed_since), expected, "{case}");
        }
    }
}
