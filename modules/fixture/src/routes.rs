//! The fixture's routes (`fixture.controller.ts`), relative to `/api/modules/fixture`; the core
//! mounts them behind its session, origin and manager checks and hands each request its
//! [`CoreContract`].

use std::collections::HashMap;

use bosco_contract::axum::body::Bytes;
use bosco_contract::axum::extract::{Path, Query, State};
use bosco_contract::axum::http::StatusCode;
use bosco_contract::axum::response::{IntoResponse, Response};
use bosco_contract::axum::routing::{get, post};
use bosco_contract::axum::{Json, Router};
use bosco_contract::http::{HttpError, hyphenated_uuid, parse_fields};
use bosco_contract::{CoreContract, JsTime, ModuleDatabase, ModuleError, PersonId};
use serde_json::{Map, Value, json};
use sqlx::Row;
use utoipa::OpenApi;
use uuid::Uuid;

/// The fixture's part of the OpenAPI document (one route: enough to prove the nesting).
#[derive(OpenApi)]
#[openapi(paths(people))]
pub struct FixtureApi;

pub fn router(db: ModuleDatabase) -> Router {
    Router::new()
        .route("/people", get(people))
        .route("/people/{id}", get(person))
        .route("/jobs/{personId}", post(enqueue))
        .route("/notes/{personId}", post(add_note))
        .route("/items", get(items))
        // Not in Nest's fixture: proves a module's own fallback sits behind the core's checks.
        .fallback(|| async { StatusCode::NOT_FOUND })
        .with_state(db)
}

#[utoipa::path(
    get,
    path = "/people",
    operation_id = "FixtureController_people",
    tag = "module: fixture",
    security(("cookie" = [])),
    responses(
        (status = 200, description = "The people the manager manages."),
        (status = 401, description = "No valid session."),
        (
            status = 403,
            description = "Not sent by the app itself, or the account is linked to no \
                person.",
        ),
    ),
)]
async fn people(core: CoreContract) -> Answer<Json<Value>> {
    let people = core.people().await.map_err(fail)?;
    let list = people
        .into_iter()
        .map(|person| json!({ "id": person.id.0, "displayName": person.display_name }))
        .collect();
    Ok(Json(Value::Array(list)))
}

/// A person the manager manages, as the contract shows them; anyone else, or an id that is not
/// a uuid, is no one: 404.
async fn person(core: CoreContract, Path(id): Path<String>) -> Answer<Json<Value>> {
    let Some(id) = hyphenated_uuid(&id) else {
        return Err(fail(HttpError::NotFound));
    };
    let Some(found) = core.find_person(PersonId(id)).await.map_err(fail)? else {
        return Err(fail(HttpError::NotFound));
    };
    Ok(Json(json!({
        "id": found.id.0,
        "displayName": found.display_name,
        "managedSince": JsTime(found.managed_since),
    })))
}

/// Queues the `record` job; `claim` puts a manager id in the job data, which must not count.
async fn enqueue(
    core: CoreContract,
    Path(person): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Answer<StatusCode> {
    let mut data = Map::new();
    data.insert("personId".into(), Value::String(person));
    let claim = query
        .get("claim")
        .cloned()
        .map_or(Value::Null, Value::String);
    data.insert("managerId".into(), claim);
    core.enqueue("record", data).await.map_err(fail)?;
    Ok(StatusCode::CREATED)
}

/// Encrypts a note about a person the manager manages, with the manager's key.
async fn add_note(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path(person): Path<String>,
    body: Bytes,
) -> Answer<StatusCode> {
    let fields = parse_fields(&body).map_err(fail)?;
    let Some(Value::String(text)) = fields.get("text") else {
        return Err(fail(HttpError::InvalidBody(Vec::new())));
    };
    let found = match hyphenated_uuid(&person) {
        Some(id) => core.find_person(PersonId(id)).await.map_err(fail)?,
        None => None,
    };
    let Some(found) = found else {
        return Err(fail(HttpError::NotFound));
    };
    let purpose = format!("note:{}", Uuid::new_v4());
    let ciphertext = core
        .encrypt(text.as_bytes(), &purpose)
        .await
        .map_err(fail)?;
    sqlx::query("insert into note (person_id, purpose, ciphertext) values ($1, $2, $3)")
        .bind(found.id.0)
        .bind(&purpose)
        .bind(ciphertext)
        .execute(db.pool())
        .await
        .map_err(database)?;
    Ok(StatusCode::CREATED)
}

/// Its own table, through its own role: unqualified, the search path resolves it to its schema.
async fn items(State(db): State<ModuleDatabase>) -> Answer<Json<Value>> {
    let rows = sqlx::query("select label from item order by id")
        .fetch_all(db.pool())
        .await
        .map_err(database)?;
    let mut list = Vec::with_capacity(rows.len());
    for row in rows {
        let label: String = row.try_get("label").map_err(database)?;
        list.push(json!({ "label": label }));
    }
    Ok(Json(Value::Array(list)))
}

type Answer<T> = Result<T, Response>;

/// A contract or request error as the contract's HTTP answer (a plain 500 for the unexpected
/// ones, never their text).
fn fail(error: impl IntoResponse) -> Response {
    error.into_response()
}

/// A module database error: a plain 500.
fn database(error: sqlx::Error) -> Response {
    ModuleError::from(error).into_response()
}
