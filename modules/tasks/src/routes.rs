//! The task routes, relative to `/api/modules/tasks`; the core mounts them behind its session,
//! origin, write-limit and manager checks and hands each request its [`CoreContract`]. Only the
//! author ever sees a task: another manager's task answers 404, like a missing one.

use std::collections::HashMap;

use bosco_contract::axum::extract::{DefaultBodyLimit, Path, Query, State};
use bosco_contract::axum::http::StatusCode;
use bosco_contract::axum::http::header::RETRY_AFTER;
use bosco_contract::axum::response::{IntoResponse, Response};
use bosco_contract::axum::routing::{get, patch};
use bosco_contract::axum::{Json, Router};
use bosco_contract::http::{JSON_BODY_LIMIT, JsonFields, path_uuid};
use bosco_contract::{CoreContract, JsTime, ManagerHold, ModuleDatabase, ModuleError, PersonId};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{PgPool, Postgres, Transaction};
use utoipa::{IntoParams, OpenApi, ToSchema};
use uuid::Uuid;

use crate::body::{Schedule, TaskChanges, TaskQuery};
use crate::store::{self, TaskRow};

/// The module's part of the OpenAPI document, nested under `/api/modules/tasks` by `bosco-api`.
#[derive(OpenApi)]
#[openapi(paths(list, create, change, remove))]
pub struct TasksApi;

pub fn router(db: ModuleDatabase) -> Router {
    Router::new()
        .route("/tasks", get(list).post(create))
        .route("/tasks/{id}", patch(change).delete(remove))
        .layer(DefaultBodyLimit::max(JSON_BODY_LIMIT))
        .with_state(db)
}

/// A task as its author sees it.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(rename_all = "camelCase")]
pub struct TaskResponse {
    #[schema(format = "uuid")]
    id: String,
    title: String,
    notes: String,
    /// The linked person, if any.
    #[schema(format = "uuid")]
    person_id: Option<String>,
    /// The linked person's name while you manage them; null once they are a former report.
    person_name: Option<String>,
    /// `YYYY-MM-DD`, as entered.
    due_date: Option<String>,
    /// `HH:MM`, as entered; needs a due date.
    start_time: Option<String>,
    /// Minutes, a multiple of 15; needs a start time.
    duration_minutes: Option<i32>,
    #[schema(value_type = Option<String>, format = DateTime)]
    done_at: Option<JsTime>,
    #[schema(value_type = String, format = DateTime)]
    created_at: JsTime,
}

/// A create or change body (a change may give any subset). Null clears a field, except the
/// title, the notes and done, which take a value.
#[derive(ToSchema)]
#[schema(rename_all = "camelCase")]
#[allow(dead_code)] // documents the body; [`TaskChanges`] parses it
pub struct TaskBody {
    /// Required on create.
    #[schema(min_length = 1, max_length = 200, nullable = false)]
    title: Option<String>,
    #[schema(max_length = 4000, nullable = false)]
    notes: Option<String>,
    /// A person you manage now.
    #[schema(format = "uuid")]
    person_id: Option<String>,
    #[schema(format = Date)]
    due_date: Option<String>,
    #[schema(pattern = "^([01][0-9]|2[0-3]):(00|15|30|45)$")]
    start_time: Option<String>,
    #[schema(minimum = 15, maximum = 1440, multiple_of = 15)]
    duration_minutes: Option<i32>,
    #[schema(nullable = false)]
    done: Option<bool>,
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ListParams {
    /// First day, `YYYY-MM-DD` (with `to`).
    from: Option<String>,
    /// Last day, included, `YYYY-MM-DD` (with `from`).
    to: Option<String>,
    /// `true` lists the undated tasks instead of a range.
    undated: Option<String>,
}

fn view(row: TaskRow, names: &HashMap<Uuid, String>) -> TaskResponse {
    TaskResponse {
        id: row.id.to_string(),
        person_id: row.person_id.map(|id| id.to_string()),
        person_name: row.person_id.and_then(|id| names.get(&id).cloned()),
        title: row.title,
        notes: row.notes,
        due_date: row.schedule.due_date,
        start_time: row.schedule.start_time,
        duration_minutes: row.schedule.duration_minutes,
        done_at: row.done_at.map(JsTime),
        created_at: JsTime(row.created_at),
    }
}

fn coded(status: StatusCode, code: &str, message: &str) -> Response {
    let body = json!({ "statusCode": status.as_u16(), "code": code, "message": message });
    (status, Json(body)).into_response()
}

fn task_not_found() -> Response {
    coded(
        StatusCode::NOT_FOUND,
        "task_not_found",
        "No such task of yours.",
    )
}

fn person_not_managed() -> Response {
    coded(
        StatusCode::NOT_FOUND,
        "person_not_managed",
        "No such person among the people you manage.",
    )
}

fn database(error: sqlx::Error) -> Response {
    ModuleError::from(error).into_response()
}

/// The names of the people the manager manages now, by id.
async fn names(core: &CoreContract) -> Result<HashMap<Uuid, String>, Response> {
    let people = core.people().await.map_err(IntoResponse::into_response)?;
    Ok(people
        .into_iter()
        .map(|p| (p.id.0, p.display_name))
        .collect())
}

/// Seconds a write waits for the people lock, and tells a client to wait before it retries.
const PEOPLE_LOCK_SECONDS: u64 = 5;

/// A write transaction no erasure can outlive: it holds the core's people lock shared (an
/// erasure takes it exclusively), so neither the author's nor a linked person's erasure commits
/// while it runs. 401 once the manager is erased, 503 while a people write holds the lock.
async fn begin_write(
    core: &CoreContract,
    db: &PgPool,
) -> Result<Transaction<'static, Postgres>, Response> {
    let mut tx = db.begin().await.map_err(database)?;
    // The lock wait answers 503 first; the statement bound stays above it.
    for bound in [
        "set local lock_timeout = '5s'",
        "set local statement_timeout = '10s'",
    ] {
        sqlx::query(bound)
            .execute(&mut *tx)
            .await
            .map_err(database)?;
    }
    match core
        .hold_manager(&mut tx)
        .await
        .map_err(IntoResponse::into_response)?
    {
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
            let retry = [(RETRY_AFTER, PEOPLE_LOCK_SECONDS.to_string())];
            Err((StatusCode::SERVICE_UNAVAILABLE, retry, Json(body)).into_response())
        }
    }
}

/// A newly linked person must be one the author manages now, checked under the people lock;
/// sending back the `current` link (a former report included) changes nothing.
async fn check_person(
    core: &CoreContract,
    changes: &TaskChanges,
    current: Option<Uuid>,
) -> Result<(), Response> {
    let Some(Some(person)) = changes.person_id else {
        return Ok(());
    };
    if current == Some(person) {
        return Ok(());
    }
    match core.find_person(PersonId(person)).await {
        Ok(Some(_)) => Ok(()),
        Ok(None) => Err(person_not_managed()),
        Err(error) => Err(error.into_response()),
    }
}

#[utoipa::path(
    get,
    path = "/tasks",
    operation_id = "TasksController_list",
    tag = "module: tasks",
    security(("cookie" = [])),
    params(ListParams),
    responses(
        (status = 200, description = "Your tasks due in the range, or your undated tasks.",
            body = [TaskResponse]),
        (status = 400, description = "Give from and to (dates), or undated=true."),
        (status = 401, description = "No valid session."),
        (status = 403, description = "Not sent by the app itself, or the account is linked \
            to no person."),
    ),
)]
async fn list(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Query(params): Query<ListParams>,
) -> Result<Json<Vec<TaskResponse>>, Response> {
    let query = TaskQuery::parse(
        params.from.as_deref(),
        params.to.as_deref(),
        params.undated.as_deref(),
    )
    .map_err(IntoResponse::into_response)?;
    let author = core.manager_id().0;
    let rows = match query {
        TaskQuery::Range { from, to } => store::dated(db.pool(), author, &from, &to).await,
        TaskQuery::Undated => store::undated(db.pool(), author).await,
    }
    .map_err(database)?;
    let names = names(&core).await?;
    Ok(Json(
        rows.into_iter().map(|row| view(row, &names)).collect(),
    ))
}

#[utoipa::path(
    post,
    path = "/tasks",
    operation_id = "TasksController_create",
    tag = "module: tasks",
    security(("cookie" = [])),
    request_body(content = TaskBody, content_type = "application/json"),
    responses(
        (status = 201, description = "The new task.", body = TaskResponse),
        (status = 400, description = "A field breaks its rule."),
        (status = 401, description = "No valid session."),
        (status = 403, description = "Not sent by the app itself, or the account is linked \
            to no person."),
        (status = 404, description = "personId is not a person you manage."),
        (status = 429, description = "Too many writes from your account.",
            headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
        (status = 503, description = "Another people write is in progress; retry.",
            headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
    ),
)]
async fn create(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    fields: JsonFields,
) -> Result<(StatusCode, Json<TaskResponse>), Response> {
    let changes = TaskChanges::parse(&fields, true).map_err(IntoResponse::into_response)?;
    let schedule = changes.schedule(&Schedule::default());
    schedule.check().map_err(IntoResponse::into_response)?;
    let mut tx = begin_write(&core, db.pool()).await?;
    check_person(&core, &changes, None).await?;
    // Read before the commit: a failure after it would report a saved task as failed.
    let names = names(&core).await?;
    let row = store::insert(&mut tx, core.manager_id().0, &changes, &schedule)
        .await
        .map_err(database)?;
    tx.commit().await.map_err(database)?;
    Ok((StatusCode::CREATED, Json(view(row, &names))))
}

#[utoipa::path(
    patch,
    path = "/tasks/{id}",
    operation_id = "TasksController_change",
    tag = "module: tasks",
    security(("cookie" = [])),
    params(("id" = String, Path)),
    request_body(content = TaskBody, content_type = "application/json"),
    responses(
        (status = 200, description = "The changed task.", body = TaskResponse),
        (status = 400, description = "A field breaks its rule."),
        (status = 401, description = "No valid session."),
        (status = 403, description = "Not sent by the app itself, or the account is linked \
            to no person."),
        (status = 404, description = "No such task of yours, or personId is not a person \
            you manage."),
        (status = 429, description = "Too many writes from your account.",
            headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
        (status = 503, description = "Another people write is in progress; retry.",
            headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
    ),
)]
async fn change(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path(id): Path<String>,
    fields: JsonFields,
) -> Result<Json<TaskResponse>, Response> {
    let id = path_uuid(&id).map_err(IntoResponse::into_response)?;
    let changes = TaskChanges::parse(&fields, false).map_err(IntoResponse::into_response)?;
    let mut tx = begin_write(&core, db.pool()).await?;
    let current = store::lock(&mut tx, core.manager_id().0, id)
        .await
        .map_err(database)?
        .ok_or_else(task_not_found)?;
    let schedule = changes.schedule(&current.schedule);
    schedule.check().map_err(IntoResponse::into_response)?;
    check_person(&core, &changes, current.person_id).await?;
    let names = names(&core).await?;
    let row = store::update(&mut tx, &current, &changes, &schedule)
        .await
        .map_err(database)?;
    tx.commit().await.map_err(database)?;
    Ok(Json(view(row, &names)))
}

#[utoipa::path(
    delete,
    path = "/tasks/{id}",
    operation_id = "TasksController_remove",
    tag = "module: tasks",
    security(("cookie" = [])),
    params(("id" = String, Path)),
    responses(
        (status = 204, description = "Deleted."),
        (status = 401, description = "No valid session."),
        (status = 403, description = "Not sent by the app itself, or the account is linked \
            to no person."),
        (status = 404, description = "No such task of yours."),
        (status = 429, description = "Too many writes from your account.",
            headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
    ),
)]
async fn remove(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path(id): Path<String>,
) -> Result<StatusCode, Response> {
    let id = path_uuid(&id).map_err(IntoResponse::into_response)?;
    match store::delete(db.pool(), core.manager_id().0, id).await {
        Ok(true) => Ok(StatusCode::NO_CONTENT),
        Ok(false) => Err(task_not_found()),
        Err(error) => Err(database(error)),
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
