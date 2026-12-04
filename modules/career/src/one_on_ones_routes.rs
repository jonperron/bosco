//! The 1:1 routes (`one-on-ones.controller.ts`, `one-on-ones.dto.ts`), relative to
//! `/api/modules/career`; the core mounts them behind its session, origin, write-limit and
//! manager checks and hands each request its [`CoreContract`].

use bosco_contract::axum::extract::{Path, State};
use bosco_contract::axum::http::StatusCode;
use bosco_contract::axum::routing::{delete, get, patch, post, put};
use bosco_contract::axum::{Json, Router};
use bosco_contract::http::{HttpError, JsonFields, collect, path_uuid};
use bosco_contract::{CoreContract, JsTime, ModuleDatabase};
use serde::Serialize;
use time::OffsetDateTime;
use utoipa::ToSchema;
use utoipa::openapi::{ObjectBuilder, Type};
use uuid::Uuid;

use crate::body::{self, Field};
use crate::errors::CareerError;
use crate::one_on_ones::{self, ITEMS_MAX, OneOnOneChanges, OneOnOneRow};

pub const NOTES_MAX_LENGTH: usize = 20_000;
pub const ITEM_MAX_LENGTH: usize = 500;

// The descriptions of Nest's contract, shared by the routes (the core adds 401, 403, 429).
pub const NO_SESSION: &str = "No valid session.";
pub const FORBIDDEN: &str = "Not sent by the app itself, or the account is linked to no person.";
pub const TOO_MANY: &str = "Too many writes from your account; retry after Retry-After seconds.";
const NOT_FOUND: &str = "No such 1:1 or item that you can read (code in the body).";
const READ_ONLY: &str = "one_on_one_read_only (archived, or not yours), agenda_changed, \
    too_many_items or no_manager_key (create your encryption key first), or \
    one_on_one_unreadable (stored data that does not open: moved or altered).";
const NO_ENCRYPTION: &str = "encryption_not_configured: the install has no master key.";

type Answer<T> = Result<T, CareerError>;

pub fn router() -> Router<ModuleDatabase> {
    Router::new()
        .route("/people/{personId}/one-on-ones", get(list).post(create))
        .route("/one-on-ones/{id}", get(read).patch(update))
        .route("/one-on-ones/{id}/agenda", post(add_agenda_item))
        .route("/one-on-ones/{id}/agenda/order", put(reorder_agenda))
        .route(
            "/one-on-ones/{id}/agenda/{itemId}",
            delete(remove_agenda_item),
        )
        .route("/one-on-ones/{id}/action-items", post(add_action_item))
        .route(
            "/one-on-ones/{id}/action-items/{itemId}",
            patch(set_action_item_done),
        )
}

pub fn number() -> ObjectBuilder {
    ObjectBuilder::new().schema_type(Type::Number)
}

// Plain comments on the schema types: utoipa turns doc comments into descriptions.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(rename_all = "camelCase")]
pub struct AgendaItemResponse {
    #[schema(value_type = String, format = "uuid")]
    id: Uuid,
    text: String,
    #[schema(schema_with = source_schema)]
    source: String,
}

fn source_schema() -> ObjectBuilder {
    ObjectBuilder::new()
        .schema_type(Type::String)
        .enum_values(Some(["manual", "plan_builder"]))
}

impl AgendaItemResponse {
    pub fn new(id: Uuid, text: String, source: String) -> Self {
        Self { id, text, source }
    }
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(rename_all = "camelCase")]
pub struct ActionItemResponse {
    #[schema(value_type = String, format = "uuid")]
    id: Uuid,
    text: String,
    #[schema(value_type = Option<String>, format = DateTime, required = true)]
    done_at: Option<JsTime>,
}

impl ActionItemResponse {
    pub fn new(id: Uuid, text: String, done_at: Option<OffsetDateTime>) -> Self {
        Self {
            id,
            text,
            done_at: done_at.map(JsTime),
        }
    }
}

// A 1:1 as listed: nothing decrypted.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(rename_all = "camelCase")]
pub struct OneOnOneSummaryResponse {
    #[schema(value_type = String, format = "uuid")]
    id: Uuid,
    #[schema(value_type = String, format = "uuid")]
    person_id: Uuid,
    #[schema(value_type = String, format = DateTime)]
    scheduled_at: JsTime,
    #[schema(value_type = Option<String>, format = DateTime, required = true)]
    archived_at: Option<JsTime>,
    /// True unless you wrote it and still manage the person: it can only be read.
    read_only: bool,
    #[schema(schema_with = number)]
    action_item_count: i64,
}

impl OneOnOneSummaryResponse {
    pub fn new(row: &OneOnOneRow, writable: bool, action_item_count: i64) -> Self {
        Self {
            id: row.id,
            person_id: row.person_id,
            scheduled_at: JsTime(row.scheduled_at),
            archived_at: row.archived_at.map(JsTime),
            read_only: !writable,
            action_item_count,
        }
    }
}

impl OneOnOneResponse {
    /// The summary of `row`, then its decrypted fields.
    pub fn new(
        row: &OneOnOneRow,
        writable: bool,
        private_notes: String,
        shared_summary: String,
        agenda: Vec<AgendaItemResponse>,
        action_items: Vec<ActionItemResponse>,
    ) -> Self {
        let summary = OneOnOneSummaryResponse::new(row, writable, 0);
        Self {
            id: summary.id,
            person_id: summary.person_id,
            scheduled_at: summary.scheduled_at,
            archived_at: summary.archived_at,
            read_only: summary.read_only,
            action_item_count: i64::try_from(action_items.len()).unwrap_or(i64::MAX),
            private_notes,
            shared_summary,
            agenda,
            action_items,
        }
    }
}

// Nest's `OneOnOneResponse extends OneOnOneSummaryResponse`: one flat object, the summary's
// fields repeated (a flattened field would publish an `allOf`).
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(rename_all = "camelCase")]
pub struct OneOnOneResponse {
    #[schema(value_type = String, format = "uuid")]
    id: Uuid,
    #[schema(value_type = String, format = "uuid")]
    person_id: Uuid,
    #[schema(value_type = String, format = DateTime)]
    scheduled_at: JsTime,
    #[schema(value_type = Option<String>, format = DateTime, required = true)]
    archived_at: Option<JsTime>,
    /// True unless you wrote it and still manage the person: it can only be read.
    read_only: bool,
    #[schema(schema_with = number)]
    action_item_count: i64,
    pub private_notes: String,
    pub shared_summary: String,
    pub agenda: Vec<AgendaItemResponse>,
    pub action_items: Vec<ActionItemResponse>,
}

#[derive(ToSchema)]
#[schema(rename_all = "camelCase")]
pub struct CreateOneOnOneBody {
    #[schema(value_type = String, format = DateTime)]
    scheduled_at: OffsetDateTime,
}

impl CreateOneOnOneBody {
    fn parse(fields: &JsonFields) -> Result<Self, HttpError> {
        let mut messages = fields.unknown(&["scheduledAt"]);
        let at = collect(
            &mut messages,
            body::instant("scheduledAt", fields.get("scheduledAt")),
        );
        match at {
            Some(scheduled_at) if messages.is_empty() => Ok(Self { scheduled_at }),
            _ => Err(HttpError::InvalidBody(messages)),
        }
    }
}

// Only the fields given change.
#[derive(ToSchema)]
#[schema(rename_all = "camelCase")]
pub struct UpdateOneOnOneBody {
    #[schema(value_type = String, format = DateTime, required = false)]
    scheduled_at: Option<OffsetDateTime>,
    #[schema(value_type = String, max_length = 20000, required = false)]
    private_notes: Option<String>,
    #[schema(value_type = String, max_length = 20000, required = false)]
    shared_summary: Option<String>,
}

/// A field given (even `null`) is validated; a missing one is skipped (`ValidateIf(isPresent)`).
fn present<T>(
    messages: &mut Vec<String>,
    fields: &JsonFields,
    name: &str,
    rule: impl Fn(&str, Option<&serde_json::Value>) -> Field<T>,
) -> Option<T> {
    let value = fields.get(name)?;
    collect(messages, rule(name, Some(value)))
}

impl UpdateOneOnOneBody {
    fn parse(fields: &JsonFields) -> Result<OneOnOneChanges, HttpError> {
        let mut messages = fields.unknown(&["scheduledAt", "privateNotes", "sharedSummary"]);
        let notes = |name: &str, value: Option<&serde_json::Value>| {
            body::text(name, value, NOTES_MAX_LENGTH, false, false)
        };
        let body = Self {
            scheduled_at: present(&mut messages, fields, "scheduledAt", body::instant),
            private_notes: present(&mut messages, fields, "privateNotes", notes),
            shared_summary: present(&mut messages, fields, "sharedSummary", notes),
        };
        if !messages.is_empty() {
            return Err(HttpError::InvalidBody(messages));
        }
        Ok(OneOnOneChanges {
            scheduled_at: body.scheduled_at,
            private_notes: body.private_notes,
            shared_summary: body.shared_summary,
        })
    }
}

#[derive(ToSchema)]
pub struct ItemTextBody {
    #[schema(min_length = 1, max_length = 500)]
    text: String,
}

impl ItemTextBody {
    fn parse(fields: &JsonFields) -> Result<String, HttpError> {
        let mut messages = fields.unknown(&["text"]);
        let text = body::text("text", fields.get("text"), ITEM_MAX_LENGTH, true, true);
        match collect(&mut messages, text) {
            Some(text) if messages.is_empty() => Ok(Self { text }.text),
            _ => Err(HttpError::InvalidBody(messages)),
        }
    }
}

#[derive(ToSchema)]
#[schema(rename_all = "camelCase")]
pub struct ReorderAgendaBody {
    /// Every agenda item id of the 1:1, once each, in the new order.
    #[schema(value_type = Vec<String>, format = "uuid", max_items = 100)]
    item_ids: Vec<Uuid>,
}

impl ReorderAgendaBody {
    fn parse(fields: &JsonFields) -> Result<Vec<Uuid>, HttpError> {
        let mut messages = fields.unknown(&["itemIds"]);
        let max = usize::try_from(ITEMS_MAX).unwrap_or(usize::MAX);
        let ids = collect(
            &mut messages,
            body::uuid_list("itemIds", fields.get("itemIds"), max),
        );
        match ids {
            Some(item_ids) if messages.is_empty() => Ok(Self { item_ids }.item_ids),
            _ => Err(HttpError::InvalidBody(messages)),
        }
    }
}

#[derive(ToSchema)]
pub struct ActionItemStateBody {
    done: bool,
}

impl ActionItemStateBody {
    fn parse(fields: &JsonFields) -> Result<bool, HttpError> {
        let mut messages = fields.unknown(&["done"]);
        match collect(&mut messages, body::boolean("done", fields.get("done"))) {
            Some(done) if messages.is_empty() => Ok(Self { done }.done),
            _ => Err(HttpError::InvalidBody(messages)),
        }
    }
}

fn ids(id: &str) -> Result<Uuid, CareerError> {
    Ok(path_uuid(id)?)
}

#[utoipa::path(
    get,
    path = "/people/{personId}/one-on-ones",
    operation_id = "OneOnOnesController_list",
    tag = "module: career",
    security(("cookie" = [])),
    params(("personId" = String, Path, format = "uuid")),
    responses(
        (
            status = 200,
            description = "The person's 1:1s you can read, latest first: yours, and with \
                ONE_ON_ONE_SHARING on, the archived ones of their previous managers.",
            body = [OneOnOneSummaryResponse],
        ),
        (status = 401, description = NO_SESSION),
        (status = 403, description = FORBIDDEN),
        (status = 404, description = "person_not_managed: not yours, and no 1:1 of yours."),
    ),
)]
pub async fn list(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path(person): Path<String>,
) -> Answer<Json<Vec<OneOnOneSummaryResponse>>> {
    Ok(Json(
        one_on_ones::list(&core, db.pool(), ids(&person)?).await?,
    ))
}

#[utoipa::path(
    post,
    path = "/people/{personId}/one-on-ones",
    operation_id = "OneOnOnesController_create",
    tag = "module: career",
    security(("cookie" = [])),
    params(("personId" = String, Path, format = "uuid")),
    request_body(content = CreateOneOnOneBody, content_type = "application/json"),
    responses(
        (status = 201, description = "Created, written by you.", body = OneOnOneResponse),
        (status = 400, description = "Invalid body."),
        (status = 401, description = NO_SESSION),
        (status = 403, description = FORBIDDEN),
        (status = 404, description = "person_not_managed."),
        (status = 429, description = TOO_MANY, headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
    ),
)]
pub async fn create(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path(person): Path<String>,
    fields: JsonFields,
) -> Answer<(StatusCode, Json<OneOnOneResponse>)> {
    let person = ids(&person)?;
    let body = CreateOneOnOneBody::parse(&fields)?;
    let created = one_on_ones::create(&core, db.pool(), person, body.scheduled_at).await?;
    Ok((StatusCode::CREATED, Json(created)))
}

#[utoipa::path(
    get,
    path = "/one-on-ones/{id}",
    operation_id = "OneOnOnesController_read",
    tag = "module: career",
    security(("cookie" = [])),
    params(("id" = String, Path, format = "uuid")),
    responses(
        (status = 200, description = "Decrypted with its author key.", body = OneOnOneResponse),
        (status = 401, description = NO_SESSION),
        (status = 403, description = FORBIDDEN),
        (status = 404, description = NOT_FOUND),
        (status = 409, description = READ_ONLY),
        (status = 501, description = NO_ENCRYPTION),
    ),
)]
pub async fn read(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path(id): Path<String>,
) -> Answer<Json<OneOnOneResponse>> {
    let (row, writable) = one_on_ones::access(&core, db.pool(), ids(&id)?).await?;
    Ok(Json(
        one_on_ones::read_one_on_one(db.pool(), &core, &row, writable).await?,
    ))
}

#[utoipa::path(
    patch,
    path = "/one-on-ones/{id}",
    operation_id = "OneOnOnesController_update",
    tag = "module: career",
    security(("cookie" = [])),
    params(("id" = String, Path, format = "uuid")),
    request_body(content = UpdateOneOnOneBody, content_type = "application/json"),
    responses(
        (status = 204, description = "Saved; notes and summary encrypted with your key."),
        (status = 400, description = "Invalid body."),
        (status = 401, description = NO_SESSION),
        (status = 403, description = FORBIDDEN),
        (status = 404, description = NOT_FOUND),
        (status = 409, description = READ_ONLY),
        (status = 429, description = TOO_MANY, headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
        (status = 501, description = NO_ENCRYPTION),
    ),
)]
pub async fn update(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path(id): Path<String>,
    fields: JsonFields,
) -> Answer<StatusCode> {
    let id = ids(&id)?;
    let changes = UpdateOneOnOneBody::parse(&fields)?;
    one_on_ones::update(&core, db.pool(), id, changes).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    post,
    path = "/one-on-ones/{id}/agenda",
    operation_id = "OneOnOnesController_addAgendaItem",
    tag = "module: career",
    security(("cookie" = [])),
    params(("id" = String, Path, format = "uuid")),
    request_body(content = ItemTextBody, content_type = "application/json"),
    responses(
        (status = 201, description = "Added at the end.", body = AgendaItemResponse),
        (status = 400, description = "Invalid body."),
        (status = 401, description = NO_SESSION),
        (status = 403, description = FORBIDDEN),
        (status = 404, description = NOT_FOUND),
        (status = 409, description = READ_ONLY),
        (status = 429, description = TOO_MANY, headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
        (status = 501, description = NO_ENCRYPTION),
    ),
)]
pub async fn add_agenda_item(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path(id): Path<String>,
    fields: JsonFields,
) -> Answer<(StatusCode, Json<AgendaItemResponse>)> {
    let id = ids(&id)?;
    let text = ItemTextBody::parse(&fields)?;
    let added = one_on_ones::add_agenda_item(&core, db.pool(), id, text).await?;
    Ok((StatusCode::CREATED, Json(added)))
}

#[utoipa::path(
    put,
    path = "/one-on-ones/{id}/agenda/order",
    operation_id = "OneOnOnesController_reorderAgenda",
    tag = "module: career",
    security(("cookie" = [])),
    params(("id" = String, Path, format = "uuid")),
    request_body(content = ReorderAgendaBody, content_type = "application/json"),
    responses(
        (status = 204, description = "Reordered."),
        (status = 400, description = "Invalid body."),
        (status = 401, description = NO_SESSION),
        (status = 403, description = FORBIDDEN),
        (status = 404, description = NOT_FOUND),
        (status = 409, description = READ_ONLY),
        (status = 429, description = TOO_MANY, headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
    ),
)]
pub async fn reorder_agenda(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path(id): Path<String>,
    fields: JsonFields,
) -> Answer<StatusCode> {
    let id = ids(&id)?;
    let order = ReorderAgendaBody::parse(&fields)?;
    one_on_ones::reorder_agenda(&core, db.pool(), id, &order).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    delete,
    path = "/one-on-ones/{id}/agenda/{itemId}",
    operation_id = "OneOnOnesController_removeAgendaItem",
    tag = "module: career",
    security(("cookie" = [])),
    params(("id" = String, Path, format = "uuid"), ("itemId" = String, Path, format = "uuid")),
    responses(
        (status = 204, description = "Removed."),
        (status = 401, description = NO_SESSION),
        (status = 403, description = FORBIDDEN),
        (status = 404, description = NOT_FOUND),
        (status = 409, description = READ_ONLY),
        (status = 429, description = TOO_MANY, headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
    ),
)]
pub async fn remove_agenda_item(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path((id, item)): Path<(String, String)>,
) -> Answer<StatusCode> {
    let (id, item) = (ids(&id)?, ids(&item)?);
    one_on_ones::remove_agenda_item(&core, db.pool(), id, item).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    post,
    path = "/one-on-ones/{id}/action-items",
    operation_id = "OneOnOnesController_addActionItem",
    tag = "module: career",
    security(("cookie" = [])),
    params(("id" = String, Path, format = "uuid")),
    request_body(content = ItemTextBody, content_type = "application/json"),
    responses(
        (status = 201, description = "Added, not done.", body = ActionItemResponse),
        (status = 400, description = "Invalid body."),
        (status = 401, description = NO_SESSION),
        (status = 403, description = FORBIDDEN),
        (status = 404, description = NOT_FOUND),
        (status = 409, description = READ_ONLY),
        (status = 429, description = TOO_MANY, headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
        (status = 501, description = NO_ENCRYPTION),
    ),
)]
pub async fn add_action_item(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path(id): Path<String>,
    fields: JsonFields,
) -> Answer<(StatusCode, Json<ActionItemResponse>)> {
    let id = ids(&id)?;
    let text = ItemTextBody::parse(&fields)?;
    let added = one_on_ones::add_action_item(&core, db.pool(), id, text).await?;
    Ok((StatusCode::CREATED, Json(added)))
}

#[utoipa::path(
    patch,
    path = "/one-on-ones/{id}/action-items/{itemId}",
    operation_id = "OneOnOnesController_setActionItemDone",
    tag = "module: career",
    security(("cookie" = [])),
    params(("id" = String, Path, format = "uuid"), ("itemId" = String, Path, format = "uuid")),
    request_body(content = ActionItemStateBody, content_type = "application/json"),
    responses(
        (status = 204, description = "Ticked done, or back to open."),
        (status = 400, description = "Invalid body."),
        (status = 401, description = NO_SESSION),
        (status = 403, description = FORBIDDEN),
        (status = 404, description = NOT_FOUND),
        (status = 409, description = READ_ONLY),
        (status = 429, description = TOO_MANY, headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
    ),
)]
pub async fn set_action_item_done(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path((id, item)): Path<(String, String)>,
    fields: JsonFields,
) -> Answer<StatusCode> {
    let (id, item) = (ids(&id)?, ids(&item)?);
    let done = ActionItemStateBody::parse(&fields)?;
    one_on_ones::set_action_item_done(&core, db.pool(), id, item, done).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The `Retry-After` header: whole seconds, a plain `integer` as in Nest's contract.
pub struct RetryAfter;

impl utoipa::PartialSchema for RetryAfter {
    fn schema() -> utoipa::openapi::RefOr<utoipa::openapi::Schema> {
        ObjectBuilder::new().schema_type(Type::Integer).into()
    }
}

impl ToSchema for RetryAfter {}
