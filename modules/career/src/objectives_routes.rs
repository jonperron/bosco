//! The objective routes (`objectives.controller.ts`, `objectives.dto.ts`), relative to
//! `/api/modules/career`.

use bosco_contract::axum::extract::{Path, Query, State};
use bosco_contract::axum::http::StatusCode;
use bosco_contract::axum::routing::{patch, post, put};
use bosco_contract::axum::{Json, Router};
use bosco_contract::http::{HttpError, JsonFields, collect};
use bosco_contract::{CoreContract, JsTime, ModuleDatabase};
use serde::Serialize;
use serde_json::Value;
use utoipa::ToSchema;
use utoipa::openapi::{ObjectBuilder, Type};
use uuid::Uuid;

use crate::body::{self, Field};
use crate::errors::CareerError;
use crate::objectives::{self, NewObjective, ObjectiveChanges, STATUSES};
use crate::one_on_ones_routes::{FORBIDDEN, NO_SESSION, RetryAfter, number};

pub const TITLE_MAX_LENGTH: usize = 200;
pub const KEY_RESULT_MAX_LENGTH: usize = 500;
pub const YEAR_MIN: i64 = 2000;
pub const YEAR_MAX: i64 = 2100;

// Nest's contract repeats it on these routes: the controller declares it, the core adds it again.
pub const TOO_MANY_TWICE: &str = "Too many writes from your account; retry after Retry-After \
    seconds.\n\nToo many writes from your account; retry after Retry-After seconds.";

const NOT_FOUND: &str = "objective_not_found (not of a person you manage now) or item_not_found.";

type Answer<T> = Result<T, CareerError>;

pub fn router() -> Router<ModuleDatabase> {
    Router::new()
        .route("/people/{personId}/objectives", post(create).get(list))
        .route("/objectives/{id}", patch(update))
        .route("/objectives/{id}/key-results", post(add_key_result))
        .route(
            "/objectives/{id}/key-results/{resultId}",
            patch(update_key_result).delete(remove_key_result),
        )
        .route(
            "/objectives/{id}/one-on-ones/{oneOnOneId}",
            put(link).delete(unlink),
        )
}

#[derive(Serialize, ToSchema)]
pub struct KeyResultResponse {
    #[schema(value_type = String, format = "uuid")]
    pub id: Uuid,
    pub text: String,
}

fn status_schema() -> ObjectBuilder {
    ObjectBuilder::new()
        .schema_type(Type::String)
        .enum_values(Some(STATUSES))
}

fn progress_schema() -> ObjectBuilder {
    number().minimum(Some(0)).maximum(Some(100))
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(rename_all = "camelCase")]
pub struct ObjectiveResponse {
    #[schema(value_type = String, format = "uuid")]
    pub id: Uuid,
    #[schema(value_type = String, format = "uuid")]
    pub person_id: Uuid,
    #[schema(schema_with = number)]
    pub year: i32,
    pub title: String,
    #[schema(value_type = Option<String>, format = Date, required = true)]
    pub due_on: Option<String>,
    #[schema(format = Date)]
    pub set_on: String,
    /// The day the status became done or carried_over; null while open.
    #[schema(value_type = Option<String>, format = Date, required = true)]
    pub closed_on: Option<String>,
    #[schema(schema_with = status_schema)]
    pub status: String,
    #[schema(schema_with = progress_schema)]
    pub progress: i32,
    pub key_results: Vec<KeyResultResponse>,
    /// The 1:1s it was discussed in; archived ones stay linked.
    #[schema(value_type = Vec<String>, format = "uuid")]
    pub one_on_one_ids: Vec<Uuid>,
    #[schema(value_type = String, format = DateTime)]
    pub updated_at: JsTime,
}

fn status_create_schema() -> ObjectBuilder {
    status_schema().default(Some("on_track".into()))
}

fn progress_create_schema() -> ObjectBuilder {
    progress_schema().default(Some(0.into()))
}

/// The `year` query: a plain `number`, as Nest's contract has it.
pub struct YearQuery;

impl utoipa::PartialSchema for YearQuery {
    fn schema() -> utoipa::openapi::RefOr<utoipa::openapi::Schema> {
        year_schema().into()
    }
}

impl ToSchema for YearQuery {}

fn year_schema() -> ObjectBuilder {
    number().minimum(Some(2000)).maximum(Some(2100))
}

fn title_schema() -> ObjectBuilder {
    ObjectBuilder::new()
        .schema_type(Type::String)
        .min_length(Some(1))
        .max_length(Some(200))
}

#[derive(ToSchema)]
#[schema(rename_all = "camelCase")]
pub struct CreateObjectiveBody {
    #[schema(schema_with = year_schema)]
    year: i32,
    #[schema(schema_with = title_schema)]
    title: String,
    #[schema(value_type = Option<String>, format = Date, required = false)]
    due_on: Option<String>,
    #[schema(schema_with = status_create_schema, required = false)]
    status: Option<&'static str>,
    #[schema(schema_with = progress_create_schema, required = false)]
    progress: Option<i32>,
}

/// `ValidateIf(isPresent)`: a field given (even `null`) is validated, a missing one skipped.
fn present<T>(
    messages: &mut Vec<String>,
    fields: &JsonFields,
    name: &str,
    rule: impl Fn(&str, Option<&Value>) -> Field<T>,
) -> Option<T> {
    let value = fields.get(name)?;
    collect(messages, rule(name, Some(value)))
}

/// `ValidateIf(isSet)`: `null` clears the day; `Some(None)` then.
fn due_on(messages: &mut Vec<String>, fields: &JsonFields) -> Option<Option<String>> {
    match fields.get("dueOn") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(value) => collect(messages, body::day("dueOn", Some(value))).map(Some),
    }
}

fn year(name: &str, value: Option<&Value>) -> Field<i32> {
    body::integer(name, value, YEAR_MIN, YEAR_MAX)
}

fn progress(name: &str, value: Option<&Value>) -> Field<i32> {
    body::integer(name, value, 0, 100)
}

fn status(name: &str, value: Option<&Value>) -> Field<&'static str> {
    body::one_of(name, value, &STATUSES)
}

fn title(name: &str, value: Option<&Value>) -> Field<String> {
    body::text(name, value, TITLE_MAX_LENGTH, true, true)
}

const OBJECTIVE_FIELDS: [&str; 5] = ["year", "title", "dueOn", "status", "progress"];

impl CreateObjectiveBody {
    fn parse(fields: &JsonFields) -> Result<NewObjective, HttpError> {
        let mut messages = fields.unknown(&OBJECTIVE_FIELDS);
        let year = collect(&mut messages, year("year", fields.get("year")));
        let title = collect(&mut messages, title("title", fields.get("title")));
        let body = Self {
            year: year.unwrap_or_default(),
            title: title.clone().unwrap_or_default(),
            due_on: due_on(&mut messages, fields).flatten(),
            status: present(&mut messages, fields, "status", status),
            progress: present(&mut messages, fields, "progress", progress),
        };
        if !messages.is_empty() || year.is_none() || title.is_none() {
            return Err(HttpError::InvalidBody(messages));
        }
        Ok(NewObjective {
            year: body.year,
            title: body.title,
            due_on: body.due_on,
            status: body.status.unwrap_or("on_track"),
            progress: body.progress.unwrap_or(0),
        })
    }
}

fn status_update_schema() -> ObjectBuilder {
    status_schema().description(Some(
        "done or carried_over sets closedOn to today unless already closed; the others clear it.",
    ))
}

// Only the fields given change; a null dueOn clears it.
#[derive(ToSchema)]
#[schema(rename_all = "camelCase")]
pub struct UpdateObjectiveBody {
    #[schema(schema_with = year_schema, required = false)]
    year: Option<i32>,
    #[schema(schema_with = title_schema, required = false)]
    title: Option<String>,
    #[schema(value_type = Option<String>, format = Date, required = false)]
    due_on: Option<Option<String>>,
    #[schema(schema_with = status_update_schema, required = false)]
    status: Option<&'static str>,
    #[schema(schema_with = progress_schema, required = false)]
    progress: Option<i32>,
}

impl UpdateObjectiveBody {
    fn parse(fields: &JsonFields) -> Result<ObjectiveChanges, HttpError> {
        let mut messages = fields.unknown(&OBJECTIVE_FIELDS);
        let body = Self {
            year: present(&mut messages, fields, "year", year),
            title: present(&mut messages, fields, "title", title),
            due_on: due_on(&mut messages, fields),
            status: present(&mut messages, fields, "status", status),
            progress: present(&mut messages, fields, "progress", progress),
        };
        if !messages.is_empty() {
            return Err(HttpError::InvalidBody(messages));
        }
        Ok(ObjectiveChanges {
            year: body.year,
            title: body.title,
            due_on: body.due_on,
            status: body.status,
            progress: body.progress,
        })
    }
}

#[derive(ToSchema)]
pub struct KeyResultBody {
    #[schema(min_length = 1, max_length = 500)]
    text: String,
}

impl KeyResultBody {
    fn parse(fields: &JsonFields) -> Result<String, HttpError> {
        let mut messages = fields.unknown(&["text"]);
        let text = body::text(
            "text",
            fields.get("text"),
            KEY_RESULT_MAX_LENGTH,
            true,
            true,
        );
        match collect(&mut messages, text) {
            Some(text) if messages.is_empty() => Ok(Self { text }.text),
            _ => Err(HttpError::InvalidBody(messages)),
        }
    }
}

fn uuid(raw: &str) -> Result<Uuid, CareerError> {
    Ok(bosco_contract::http::path_uuid(raw)?)
}

/// `ParseIntPipe`, then the controller's range check.
fn year_query(query: &[(String, String)]) -> Result<i32, CareerError> {
    let given: Vec<&str> = query
        .iter()
        .filter(|(name, _)| name == "year")
        .map(|(_, value)| value.as_str())
        .collect();
    let numeric = match given.as_slice() {
        [raw] => raw
            .strip_prefix('-')
            .unwrap_or(raw)
            .bytes()
            .all(|byte| byte.is_ascii_digit())
            .then(|| raw.parse::<i64>().ok())
            .flatten(),
        _ => None,
    };
    let Some(year) = numeric else {
        let message = "Validation failed (numeric string is expected)";
        return Err(CareerError::BadRequest(message.to_owned()));
    };
    if !(YEAR_MIN..=YEAR_MAX).contains(&year) {
        let message = format!("year must be between {YEAR_MIN} and {YEAR_MAX}.");
        return Err(CareerError::BadRequest(message));
    }
    i32::try_from(year).map_err(|_| CareerError::BadRequest(String::new()))
}

#[utoipa::path(
    get,
    path = "/people/{personId}/objectives",
    operation_id = "ObjectivesController_list",
    tag = "module: career",
    security(("cookie" = [])),
    params(
        ("personId" = String, Path, format = "uuid"),
        ("year" = inline(YearQuery), Query),
    ),
    responses(
        (status = 200, description = "The person's objectives for the year.",
            body = [ObjectiveResponse]),
        (status = 400, description = "Invalid id or year."),
        (status = 401, description = NO_SESSION),
        (status = 403, description = FORBIDDEN),
        (status = 404, description = "person_not_managed."),
    ),
)]
pub async fn list(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path(person): Path<String>,
    Query(query): Query<Vec<(String, String)>>,
) -> Answer<Json<Vec<ObjectiveResponse>>> {
    let person = uuid(&person)?;
    let year = year_query(&query)?;
    Ok(Json(
        objectives::list(&core, db.pool(), person, year).await?,
    ))
}

#[utoipa::path(
    post,
    path = "/people/{personId}/objectives",
    operation_id = "ObjectivesController_create",
    tag = "module: career",
    security(("cookie" = [])),
    params(("personId" = String, Path, format = "uuid")),
    request_body(content = CreateObjectiveBody, content_type = "application/json"),
    responses(
        (status = 201, description = "Created.", body = ObjectiveResponse),
        (status = 400, description = "Invalid body."),
        (status = 401, description = NO_SESSION),
        (status = 403, description = FORBIDDEN),
        (status = 404, description = "person_not_managed."),
        (status = 429, description = TOO_MANY_TWICE, headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
    ),
)]
pub async fn create(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path(person): Path<String>,
    fields: JsonFields,
) -> Answer<(StatusCode, Json<ObjectiveResponse>)> {
    let person = uuid(&person)?;
    let body = CreateObjectiveBody::parse(&fields)?;
    let created = objectives::create(&core, db.pool(), person, body).await?;
    Ok((StatusCode::CREATED, Json(created)))
}

#[utoipa::path(
    patch,
    path = "/objectives/{id}",
    operation_id = "ObjectivesController_update",
    tag = "module: career",
    security(("cookie" = [])),
    params(("id" = String, Path, format = "uuid")),
    request_body(content = UpdateObjectiveBody, content_type = "application/json"),
    responses(
        (status = 204, description = "Saved."),
        (status = 400, description = "Invalid body."),
        (status = 401, description = NO_SESSION),
        (status = 403, description = FORBIDDEN),
        (status = 404, description = NOT_FOUND),
        (status = 429, description = TOO_MANY_TWICE, headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
    ),
)]
pub async fn update(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path(id): Path<String>,
    fields: JsonFields,
) -> Answer<StatusCode> {
    let id = uuid(&id)?;
    let changes = UpdateObjectiveBody::parse(&fields)?;
    objectives::update(&core, db.pool(), id, changes).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    post,
    path = "/objectives/{id}/key-results",
    operation_id = "ObjectivesController_addKeyResult",
    tag = "module: career",
    security(("cookie" = [])),
    params(("id" = String, Path, format = "uuid")),
    request_body(content = KeyResultBody, content_type = "application/json"),
    responses(
        (status = 201, description = "Added at the end.", body = KeyResultResponse),
        (status = 400, description = "Invalid body."),
        (status = 401, description = NO_SESSION),
        (status = 403, description = FORBIDDEN),
        (status = 404, description = NOT_FOUND),
        (status = 409, description = "too_many_items."),
        (status = 429, description = TOO_MANY_TWICE, headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
    ),
)]
pub async fn add_key_result(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path(id): Path<String>,
    fields: JsonFields,
) -> Answer<(StatusCode, Json<KeyResultResponse>)> {
    let id = uuid(&id)?;
    let text = KeyResultBody::parse(&fields)?;
    let added = objectives::add_key_result(&core, db.pool(), id, text).await?;
    Ok((StatusCode::CREATED, Json(added)))
}

#[utoipa::path(
    patch,
    path = "/objectives/{id}/key-results/{resultId}",
    operation_id = "ObjectivesController_updateKeyResult",
    tag = "module: career",
    security(("cookie" = [])),
    params(("id" = String, Path, format = "uuid"), ("resultId" = String, Path, format = "uuid")),
    request_body(content = KeyResultBody, content_type = "application/json"),
    responses(
        (status = 204, description = "Saved."),
        (status = 400, description = "Invalid body."),
        (status = 401, description = NO_SESSION),
        (status = 403, description = FORBIDDEN),
        (status = 404, description = NOT_FOUND),
        (status = 429, description = TOO_MANY_TWICE, headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
    ),
)]
pub async fn update_key_result(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path((id, result)): Path<(String, String)>,
    fields: JsonFields,
) -> Answer<StatusCode> {
    let (id, result) = (uuid(&id)?, uuid(&result)?);
    let text = KeyResultBody::parse(&fields)?;
    objectives::update_key_result(&core, db.pool(), id, result, text).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    delete,
    path = "/objectives/{id}/key-results/{resultId}",
    operation_id = "ObjectivesController_removeKeyResult",
    tag = "module: career",
    security(("cookie" = [])),
    params(("id" = String, Path, format = "uuid"), ("resultId" = String, Path, format = "uuid")),
    responses(
        (status = 204, description = "Removed."),
        (status = 401, description = NO_SESSION),
        (status = 403, description = FORBIDDEN),
        (status = 404, description = NOT_FOUND),
        (status = 429, description = TOO_MANY_TWICE, headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
    ),
)]
pub async fn remove_key_result(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path((id, result)): Path<(String, String)>,
) -> Answer<StatusCode> {
    let (id, result) = (uuid(&id)?, uuid(&result)?);
    objectives::remove_key_result(&core, db.pool(), id, result).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    put,
    path = "/objectives/{id}/one-on-ones/{oneOnOneId}",
    operation_id = "ObjectivesController_link",
    tag = "module: career",
    security(("cookie" = [])),
    params(("id" = String, Path, format = "uuid"), ("oneOnOneId" = String, Path, format = "uuid")),
    responses(
        (status = 204, description = "Linked (again, harmlessly, if it already was)."),
        (status = 401, description = NO_SESSION),
        (status = 403, description = FORBIDDEN),
        (status = 404, description = "objective_not_found, or one_on_one_not_found (no 1:1 of \
            yours by that id)."),
        (status = 409, description = "one_on_one_not_linkable: the 1:1 is archived or about \
            another person."),
        (status = 429, description = TOO_MANY_TWICE, headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
    ),
)]
pub async fn link(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path((id, one_on_one)): Path<(String, String)>,
) -> Answer<StatusCode> {
    let (id, one_on_one) = (uuid(&id)?, uuid(&one_on_one)?);
    objectives::link(&core, db.pool(), id, one_on_one).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    delete,
    path = "/objectives/{id}/one-on-ones/{oneOnOneId}",
    operation_id = "ObjectivesController_unlink",
    tag = "module: career",
    security(("cookie" = [])),
    params(("id" = String, Path, format = "uuid"), ("oneOnOneId" = String, Path, format = "uuid")),
    responses(
        (status = 204, description = "Unlinked; archived 1:1s can be unlinked too."),
        (status = 401, description = NO_SESSION),
        (status = 403, description = FORBIDDEN),
        (status = 404, description = NOT_FOUND),
        (status = 429, description = TOO_MANY_TWICE, headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
    ),
)]
pub async fn unlink(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path((id, one_on_one)): Path<(String, String)>,
) -> Answer<StatusCode> {
    let (id, one_on_one) = (uuid(&id)?, uuid(&one_on_one)?);
    objectives::unlink(&core, db.pool(), id, one_on_one).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn query(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect()
    }

    #[test]
    fn year_query_follows_parse_int_pipe_and_the_range() {
        assert_eq!(
            year_query(&query(&[("year", "2026")])).ok(),
            Some(2026),
            "a year"
        );
        for (case, pairs) in [
            ("missing", query(&[])),
            ("not numeric", query(&[("year", "soon")])),
            ("twice", query(&[("year", "2026"), ("year", "2027")])),
            ("too early", query(&[("year", "1999")])),
            ("too late", query(&[("year", "2101")])),
        ] {
            assert!(
                matches!(year_query(&pairs), Err(CareerError::BadRequest(_))),
                "{case}"
            );
        }
    }

    #[test]
    fn objective_bodies_follow_class_validator() {
        let parse = |body: Value| {
            let fields = bosco_contract::http::parse_fields(body.to_string().as_bytes()).unwrap();
            CreateObjectiveBody::parse(&fields)
        };
        let created = parse(serde_json::json!({"year": 2026, "title": " Ship "})).unwrap();
        assert_eq!(
            (created.title.as_str(), created.status),
            ("Ship", "on_track"),
            "defaults"
        );
        assert!(parse(serde_json::json!({"year": 2026, "title": "x", "dueOn": null})).is_ok());
        let refused = parse(serde_json::json!({"year": 1999, "title": "", "status": "late"}));
        let Err(HttpError::InvalidBody(messages)) = refused else {
            panic!("refused body");
        };
        assert_eq!(
            messages,
            [
                "year must not be less than 2000",
                "title should not be empty",
                "status must be one of the following values: on_track, at_risk, done, \
                 carried_over",
            ],
            "messages"
        );
    }
}
