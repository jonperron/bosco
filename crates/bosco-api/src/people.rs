//! The people routes of Nest's `PeopleController` (list, create, read, update), on
//! `bosco_contract::people::PeopleService`. Every route is behind [`Manager`]; a person route
//! asks `RightsService::managed` for its proof, refused as Nest's "not managed" 404.

use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use bosco_contract::people::{PeopleError, PeopleService};
use bosco_contract::validation::{Email, Name};
use bosco_contract::{Managed, ManagerContext, PersonId, RightsError};
use serde::Serialize;
use utoipa::openapi::schema::SchemaFormat;
use utoipa::openapi::{ObjectBuilder, RefOr, Schema, Type};
use utoipa::{PartialSchema, ToSchema};
use uuid::Uuid;

use crate::body::{JSON_BODY_LIMIT, JsonFields, collect, email_field, name_field, path_uuid};
use crate::error::ApiError;
use crate::session::routes::RetryAfterSeconds;
use crate::session::{AuthState, Manager};

/// The people routes, on their state.
pub fn router(state: AuthState) -> Router {
    Router::new()
        .route("/api/people", get(list).post(create))
        .route("/api/people/{id}", get(read).patch(update))
        .layer(DefaultBodyLimit::max(JSON_BODY_LIMIT))
        .with_state(state)
}

/// A path id: a `uuid` string, as Nest's `ApiParam`.
pub struct UuidString;

impl PartialSchema for UuidString {
    fn schema() -> RefOr<Schema> {
        ObjectBuilder::new()
            .schema_type(Type::String)
            .format(Some(SchemaFormat::Custom("uuid".to_owned())))
            .into()
    }
}

impl ToSchema for UuidString {}

// Plain comments on the schema types: utoipa would turn doc comments into descriptions the
// Nest contract does not carry.

// A person the signed-in manager manages.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PersonResponse {
    #[schema(format = "uuid")]
    pub id: String,
    #[schema(example = "Sam Doe")]
    pub display_name: String,
    #[schema(example = "sam.doe@example.com")]
    pub email: String,
}

impl From<bosco_contract::people::Person> for PersonResponse {
    fn from(person: bosco_contract::people::Person) -> Self {
        Self {
            id: person.id.to_string(),
            display_name: person.display_name,
            email: person.email,
        }
    }
}

#[derive(ToSchema)]
#[schema(rename_all = "camelCase")]
pub struct CreatePersonBody {
    #[schema(value_type = String, max_length = 200, example = "Sam Doe")]
    pub display_name: Name,
    #[schema(value_type = String, format = "email", max_length = 320, example = "sam.doe@example.com")]
    pub email: Email,
}

impl CreatePersonBody {
    fn parse(fields: &JsonFields) -> Result<Self, ApiError> {
        let mut messages = fields.unknown(&["displayName", "email"]);
        let display_name = collect(
            &mut messages,
            name_field("displayName", fields.get("displayName")),
        );
        let email = collect(&mut messages, email_field("email", fields.get("email")));
        match (display_name, email) {
            (Some(display_name), Some(email)) if messages.is_empty() => Ok(Self {
                display_name,
                email,
            }),
            _ => Err(ApiError::InvalidBody(messages)),
        }
    }
}

// Only the fields given change; null is validated, as the columns are not null.
#[derive(ToSchema)]
#[schema(rename_all = "camelCase")]
pub struct UpdatePersonBody {
    #[schema(value_type = String, required = false, max_length = 200, example = "Sam Doe")]
    pub display_name: Option<Name>,
    #[schema(value_type = String, required = false, format = "email", max_length = 320)]
    pub email: Option<Email>,
}

impl UpdatePersonBody {
    fn parse(fields: &JsonFields) -> Result<Self, ApiError> {
        let mut messages = fields.unknown(&["displayName", "email"]);
        let display_name = fields
            .get("displayName")
            .and_then(|value| collect(&mut messages, name_field("displayName", Some(value))));
        let email = fields
            .get("email")
            .and_then(|value| collect(&mut messages, email_field("email", Some(value))));
        if messages.is_empty() {
            Ok(Self {
                display_name,
                email,
            })
        } else {
            Err(ApiError::InvalidBody(messages))
        }
    }
}

/// The proof that the manager manages the person; refused as "not managed".
async fn managed(
    state: &AuthState,
    manager: &ManagerContext,
    id: Uuid,
) -> Result<Managed<PersonId>, ApiError> {
    state
        .rights
        .managed(manager, PersonId(id))
        .await
        .map_err(|error| match error {
            RightsError::NotFound => PeopleError::NotManaged.into(),
            other => other.into(),
        })
}

#[utoipa::path(
    get,
    path = "/api/people",
    operation_id = "PeopleController_list",
    tag = "People",
    security(("cookie" = [])),
    responses(
        (status = 200, description = "The people you manage, by name.", body = [PersonResponse]),
        (status = 401, description = "No valid session."),
        (status = 403, description = "Not sent by the app itself, or the account is linked to no person."),
    ),
)]
pub async fn list(
    State(state): State<AuthState>,
    Manager(manager): Manager,
) -> Result<Json<Vec<PersonResponse>>, ApiError> {
    let people = PeopleService::new(state.pool).list(&manager).await?;
    Ok(Json(people.into_iter().map(PersonResponse::from).collect()))
}

#[utoipa::path(
    post,
    path = "/api/people",
    operation_id = "PeopleController_create",
    tag = "People",
    security(("cookie" = [])),
    request_body(content = CreatePersonBody, content_type = "application/json"),
    responses(
        (status = 201, description = "Created, managed by you.", body = PersonResponse),
        (status = 400, description = "Invalid body."),
        (status = 401, description = "No valid session."),
        (status = 403, description = "Not sent by the app itself, or the account is linked to no person."),
        (status = 409, description = "Another person already has this email."),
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
pub async fn create(
    State(state): State<AuthState>,
    Manager(manager): Manager,
    fields: JsonFields,
) -> Result<(StatusCode, Json<PersonResponse>), ApiError> {
    let body = CreatePersonBody::parse(&fields)?;
    let person = PeopleService::new(state.pool)
        .create(&manager, &body.display_name, &body.email)
        .await?;
    Ok((StatusCode::CREATED, Json(person.into())))
}

#[utoipa::path(
    get,
    path = "/api/people/{id}",
    operation_id = "PeopleController_read",
    tag = "People",
    security(("cookie" = [])),
    params(("id" = inline(UuidString), Path)),
    responses(
        (status = 200, description = "", body = PersonResponse),
        (status = 400, description = "Invalid id."),
        (status = 401, description = "No valid session."),
        (status = 403, description = "Not sent by the app itself, or the account is linked to no person."),
        (status = 404, description = "No such person among the people you manage."),
    ),
)]
pub async fn read(
    State(state): State<AuthState>,
    Manager(manager): Manager,
    Path(id): Path<String>,
) -> Result<Json<PersonResponse>, ApiError> {
    let person = managed(&state, &manager, path_uuid(&id)?).await?;
    let found = PeopleService::new(state.pool).read(&person).await?;
    Ok(Json(found.into()))
}

#[utoipa::path(
    patch,
    path = "/api/people/{id}",
    operation_id = "PeopleController_update",
    tag = "People",
    security(("cookie" = [])),
    params(("id" = inline(UuidString), Path)),
    request_body(content = UpdatePersonBody, content_type = "application/json"),
    responses(
        (status = 200, description = "", body = PersonResponse),
        (status = 400, description = "Invalid body."),
        (status = 401, description = "No valid session."),
        (status = 403, description = "Not sent by the app itself, or the account is linked to no person."),
        (status = 404, description = "No such person among the people you manage."),
        (status = 409, description = "Another person already has this email, or this person signs in with theirs."),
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
pub async fn update(
    State(state): State<AuthState>,
    Manager(manager): Manager,
    Path(id): Path<String>,
    fields: JsonFields,
) -> Result<Json<PersonResponse>, ApiError> {
    // Nest's pipes: the id, then the body, then the service's rights check.
    let id = path_uuid(&id)?;
    let body = UpdatePersonBody::parse(&fields)?;
    let person = managed(&state, &manager, id).await?;
    let updated = PeopleService::new(state.pool)
        .update(&person, body.display_name.as_ref(), body.email.as_ref())
        .await?;
    Ok(Json(updated.into()))
}
