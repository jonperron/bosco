//! The routes of Nest's `TeamsController`, on `bosco_contract::teams::TeamsService`. Every
//! route is behind [`Manager`]; a team route asks `RightsService::manager_of` for its proof
//! first, then `managed` for the person, as Nest checks the team first.

use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use bosco_contract::teams::{Team, TeamMember, TeamsError, TeamsService};
use bosco_contract::validation::Name;
use bosco_contract::{Managed, ManagerContext, ManagerOf, PersonId, RightsError, TeamId};
use serde::Serialize;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::body::{JSON_BODY_LIMIT, JsonFields, collect, name_field, path_uuid, uuid_field};
use crate::error::ApiError;
use crate::people::UuidString;
use crate::session::routes::RetryAfterSeconds;
use crate::session::{AuthState, Manager};

/// The team routes, on their state.
pub fn router(state: AuthState) -> Router {
    Router::new()
        .route("/api/teams", get(list).post(create))
        .route("/api/teams/{id}", get(read).patch(rename))
        .route("/api/teams/{id}/members", post(add_member))
        .route(
            "/api/teams/{id}/members/{person_id}",
            delete(end_membership),
        )
        .layer(DefaultBodyLimit::max(JSON_BODY_LIMIT))
        .with_state(state)
}

// Plain comments on the schema types: utoipa would turn doc comments into descriptions the
// Nest contract does not carry.

// A team the signed-in manager owns.
#[derive(Serialize, ToSchema)]
pub struct TeamResponse {
    #[schema(format = "uuid")]
    pub id: String,
    #[schema(example = "Platform")]
    pub name: String,
}

impl From<Team> for TeamResponse {
    fn from(team: Team) -> Self {
        Self {
            id: team.id.to_string(),
            name: team.name,
        }
    }
}

// A current member of the team, among the people the signed-in manager manages now.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TeamMemberResponse {
    #[schema(format = "uuid")]
    pub person_id: String,
    #[schema(example = "Sam Doe")]
    pub display_name: String,
    #[schema(format = "date-time")]
    pub started_at: String,
}

impl From<TeamMember> for TeamMemberResponse {
    fn from(member: TeamMember) -> Self {
        let started = member.started_at.to_offset(time::UtcOffset::UTC);
        Self {
            person_id: member.person_id.to_string(),
            display_name: member.display_name,
            // JavaScript's Date#toISOString, as Nest serialises the column.
            started_at: format!(
                "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
                started.year(),
                u8::from(started.month()),
                started.day(),
                started.hour(),
                started.minute(),
                started.second(),
                started.millisecond(),
            ),
        }
    }
}

#[derive(Serialize, ToSchema)]
pub struct TeamDetailResponse {
    #[schema(format = "uuid")]
    pub id: String,
    #[schema(example = "Platform")]
    pub name: String,
    /// Current members you manage now; someone handed over to another manager is hidden.
    pub members: Vec<TeamMemberResponse>,
}

// Body of create and rename.
#[derive(ToSchema)]
pub struct TeamNameBody {
    #[schema(value_type = String, max_length = 200, example = "Platform")]
    pub name: Name,
}

impl TeamNameBody {
    fn parse(fields: &JsonFields) -> Result<Self, ApiError> {
        let mut messages = fields.unknown(&["name"]);
        let name = collect(&mut messages, name_field("name", fields.get("name")));
        match name {
            Some(name) if messages.is_empty() => Ok(Self { name }),
            _ => Err(ApiError::InvalidBody(messages)),
        }
    }
}

#[derive(ToSchema)]
#[schema(rename_all = "camelCase")]
pub struct AddTeamMemberBody {
    /// A person you manage now.
    #[schema(value_type = String, format = "uuid")]
    pub person_id: Uuid,
}

impl AddTeamMemberBody {
    fn parse(fields: &JsonFields) -> Result<Self, ApiError> {
        let mut messages = fields.unknown(&["personId"]);
        let person_id = collect(
            &mut messages,
            uuid_field("personId", fields.get("personId")),
        );
        match person_id {
            Some(person_id) if messages.is_empty() => Ok(Self { person_id }),
            _ => Err(ApiError::InvalidBody(messages)),
        }
    }
}

/// The proof that the manager owns the team; refused as "no team".
async fn owned(
    state: &AuthState,
    manager: &ManagerContext,
    id: Uuid,
) -> Result<ManagerOf<TeamId>, ApiError> {
    proof(
        state.rights.manager_of(manager, TeamId(id)).await,
        TeamsError::NoTeam,
    )
}

/// A proof, or `refusal` in place of the rights core's 404 (Nest's message per route).
fn proof<T>(found: Result<T, RightsError>, refusal: TeamsError) -> Result<T, ApiError> {
    found.map_err(|error| match error {
        RightsError::NotFound => refusal.into(),
        other => other.into(),
    })
}

#[utoipa::path(
    get,
    path = "/api/teams",
    operation_id = "TeamsController_list",
    tag = "Teams",
    security(("cookie" = [])),
    responses(
        (status = 200, description = "The teams you own, by name.", body = [TeamResponse]),
        (status = 401, description = "No valid session."),
        (status = 403, description = "Not sent by the app itself, or the account is linked to no person."),
    ),
)]
pub async fn list(
    State(state): State<AuthState>,
    Manager(manager): Manager,
) -> Result<Json<Vec<TeamResponse>>, ApiError> {
    let teams = TeamsService::new(state.pool).list(&manager).await?;
    Ok(Json(teams.into_iter().map(TeamResponse::from).collect()))
}

#[utoipa::path(
    post,
    path = "/api/teams",
    operation_id = "TeamsController_create",
    tag = "Teams",
    security(("cookie" = [])),
    request_body(content = TeamNameBody, content_type = "application/json"),
    responses(
        (status = 201, description = "Created, owned by you.", body = TeamResponse),
        (status = 400, description = "Invalid body."),
        (status = 401, description = "No valid session."),
        (status = 403, description = "Not sent by the app itself, or the account is linked to no person."),
        (
            status = 429,
            description = "Too many writes from your account; retry after Retry-After seconds.",
            headers(("Retry-After" = inline(RetryAfterSeconds), description = "Seconds to wait before retrying.")),
        ),
    ),
)]
pub async fn create(
    State(state): State<AuthState>,
    Manager(manager): Manager,
    fields: JsonFields,
) -> Result<(StatusCode, Json<TeamResponse>), ApiError> {
    let body = TeamNameBody::parse(&fields)?;
    let team = TeamsService::new(state.pool)
        .create(&manager, &body.name)
        .await?;
    Ok((StatusCode::CREATED, Json(team.into())))
}

#[utoipa::path(
    get,
    path = "/api/teams/{id}",
    operation_id = "TeamsController_read",
    tag = "Teams",
    security(("cookie" = [])),
    params(("id" = inline(UuidString), Path)),
    responses(
        (status = 200, description = "", body = TeamDetailResponse),
        (status = 400, description = "Invalid id."),
        (status = 401, description = "No valid session."),
        (status = 403, description = "Not sent by the app itself, or the account is linked to no person."),
        (status = 404, description = "No such team among your teams."),
    ),
)]
pub async fn read(
    State(state): State<AuthState>,
    Manager(manager): Manager,
    Path(id): Path<String>,
) -> Result<Json<TeamDetailResponse>, ApiError> {
    let team = owned(&state, &manager, path_uuid(&id)?).await?;
    let detail = TeamsService::new(state.pool).read(&team).await?;
    Ok(Json(TeamDetailResponse {
        id: detail.team.id.to_string(),
        name: detail.team.name,
        members: detail
            .members
            .into_iter()
            .map(TeamMemberResponse::from)
            .collect(),
    }))
}

#[utoipa::path(
    patch,
    path = "/api/teams/{id}",
    operation_id = "TeamsController_rename",
    tag = "Teams",
    security(("cookie" = [])),
    params(("id" = inline(UuidString), Path)),
    request_body(content = TeamNameBody, content_type = "application/json"),
    responses(
        (status = 200, description = "", body = TeamResponse),
        (status = 400, description = "Invalid id or body."),
        (status = 401, description = "No valid session."),
        (status = 403, description = "Not sent by the app itself, or the account is linked to no person."),
        (status = 404, description = "No such team among your teams."),
        (
            status = 429,
            description = "Too many writes from your account; retry after Retry-After seconds.",
            headers(("Retry-After" = inline(RetryAfterSeconds), description = "Seconds to wait before retrying.")),
        ),
    ),
)]
pub async fn rename(
    State(state): State<AuthState>,
    Manager(manager): Manager,
    Path(id): Path<String>,
    fields: JsonFields,
) -> Result<Json<TeamResponse>, ApiError> {
    let id = path_uuid(&id)?;
    let body = TeamNameBody::parse(&fields)?;
    let team = owned(&state, &manager, id).await?;
    let renamed = TeamsService::new(state.pool)
        .rename(&team, &body.name)
        .await?;
    Ok(Json(renamed.into()))
}

#[utoipa::path(
    post,
    path = "/api/teams/{id}/members",
    operation_id = "TeamsController_addMember",
    tag = "Teams",
    security(("cookie" = [])),
    params(("id" = inline(UuidString), Path)),
    request_body(content = AddTeamMemberBody, content_type = "application/json"),
    responses(
        (status = 201, description = "The person is a member from now.", body = TeamMemberResponse),
        (status = 400, description = "Invalid id or body."),
        (status = 401, description = "No valid session."),
        (status = 403, description = "Not sent by the app itself, or the account is linked to no person."),
        (status = 404, description = "Not your team, or not a person you manage now."),
        (status = 409, description = "The person is already a member of this team."),
        (
            status = 429,
            description = "Too many writes from your account; retry after Retry-After seconds.",
            headers(("Retry-After" = inline(RetryAfterSeconds), description = "Seconds to wait before retrying.")),
        ),
        (
            status = 503,
            description = "A handover, import or add of this person is in progress; retry after Retry-After.",
            headers(("Retry-After" = inline(RetryAfterSeconds), description = "Seconds to wait before retrying.")),
        ),
    ),
)]
pub async fn add_member(
    State(state): State<AuthState>,
    Manager(manager): Manager,
    Path(id): Path<String>,
    fields: JsonFields,
) -> Result<(StatusCode, Json<TeamMemberResponse>), ApiError> {
    let id = path_uuid(&id)?;
    let body = AddTeamMemberBody::parse(&fields)?;
    let team = owned(&state, &manager, id).await?;
    let person: Managed<PersonId> = proof(
        state
            .rights
            .managed(&manager, PersonId(body.person_id))
            .await,
        TeamsError::NotManaged,
    )?;
    let member = TeamsService::new(state.pool)
        .add_member(&team, &person)
        .await?;
    Ok((StatusCode::CREATED, Json(member.into())))
}

#[utoipa::path(
    delete,
    path = "/api/teams/{id}/members/{personId}",
    operation_id = "TeamsController_endMembership",
    tag = "Teams",
    security(("cookie" = [])),
    params(("id" = inline(UuidString), Path), ("personId" = inline(UuidString), Path)),
    responses(
        (status = 204, description = "The membership ended; it stays in the history."),
        (status = 400, description = "Invalid id."),
        (status = 401, description = "No valid session."),
        (status = 403, description = "Not sent by the app itself, or the account is linked to no person."),
        (status = 404, description = "No such team among your teams. Or: No such current member in this team among the people you manage."),
        (
            status = 429,
            description = "Too many writes from your account; retry after Retry-After seconds.",
            headers(("Retry-After" = inline(RetryAfterSeconds), description = "Seconds to wait before retrying.")),
        ),
    ),
)]
pub async fn end_membership(
    State(state): State<AuthState>,
    Manager(manager): Manager,
    Path((id, person_id)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    let (id, person_id) = (path_uuid(&id)?, path_uuid(&person_id)?);
    let team = owned(&state, &manager, id).await?;
    let person = proof(
        state.rights.managed(&manager, PersonId(person_id)).await,
        TeamsError::NotMember,
    )?;
    TeamsService::new(state.pool)
        .end_membership(&team, &person)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
