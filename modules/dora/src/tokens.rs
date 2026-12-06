//! Ingest tokens, on the session routes: a team's owner creates one (the token is in that answer
//! only; the module keeps its SHA-256), lists them (label and dates, never the token) and
//! revokes one (the row goes, so the token answers 401 at once). Also the GDPR export of a
//! manager's tokens.

use bosco_contract::axum::Json;
use bosco_contract::axum::body::Bytes;
use bosco_contract::axum::extract::{Path, Query, State};
use bosco_contract::axum::http::StatusCode;
use bosco_contract::axum::http::header::CACHE_CONTROL;
use bosco_contract::axum::response::{IntoResponse, Response};
use bosco_contract::http::path_uuid;
use bosco_contract::{CoreContract, ModuleDatabase, ModuleError, PersonId, PublicToken};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::Row;
use sqlx::postgres::PgRow;
use time::OffsetDateTime;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

#[allow(unused_imports)] // utoipa's path macro names it
use crate::common::RetryAfter;
use crate::common::{
    begin_write, bounded, database, owned_team, owned_team_ids, parse_body, team_param, text,
};

const LABEL_MAX_LENGTH: usize = 100;

/// The body of `POST tokens`.
#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(rename_all = "camelCase")]
pub struct DoraCreateTokenBody {
    /// A team you own; its deployments and incidents are what the token posts.
    #[schema(format = "uuid", value_type = String)]
    team_id: Uuid,
    /// Where the token is used, for example the CI pipeline.
    #[schema(min_length = 1, max_length = 100)]
    label: String,
}

/// An ingest token, without the token itself.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(rename_all = "camelCase")]
pub struct DoraTokenView {
    #[schema(format = "uuid", value_type = String)]
    id: Uuid,
    #[schema(format = "uuid", value_type = String)]
    team_id: Uuid,
    label: String,
    #[serde(with = "time::serde::rfc3339")]
    #[schema(value_type = String, format = DateTime)]
    created_at: OffsetDateTime,
    /// The last push with this token; null if never used.
    #[serde(with = "time::serde::rfc3339::option")]
    #[schema(value_type = Option<String>, format = DateTime)]
    last_used_at: Option<OffsetDateTime>,
}

/// A new ingest token: `token` is shown in this answer only.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(rename_all = "camelCase")]
pub struct DoraCreatedToken {
    #[serde(flatten)]
    #[schema(inline)]
    view: DoraTokenView,
    /// Send it as `Authorization: Bearer <token>`; it cannot be read again.
    token: String,
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct TeamParams {
    /// A team you own.
    #[param(format = "uuid", required = true)]
    pub team: Option<String>,
}

fn view(row: &PgRow) -> Result<DoraTokenView, sqlx::Error> {
    Ok(DoraTokenView {
        id: row.try_get("id")?,
        team_id: row.try_get("team_id")?,
        label: row.try_get("label")?,
        created_at: row.try_get("created_at")?,
        last_used_at: row.try_get("last_used_at")?,
    })
}

#[utoipa::path(
    post,
    path = "/tokens",
    operation_id = "DoraController_createToken",
    tag = "module: dora",
    security(("cookie" = [])),
    request_body(content = DoraCreateTokenBody, content_type = "application/json"),
    responses(
        (status = 201, description = "The token, shown once.", body = DoraCreatedToken),
        (status = 400, description = "A field breaks its rule."),
        (status = 401, description = "No valid session."),
        (status = 403, description = "Not sent by the app itself, or the account is linked \
            to no person."),
        (status = 404, description = "team_not_found: not one of your teams."),
        (status = 429, description = "Too many writes from your account.",
            headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
        (status = 503, description = "Another people write is in progress; retry.",
            headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
    ),
)]
pub async fn create(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    body: Bytes,
) -> Result<Response, Response> {
    let body: DoraCreateTokenBody = parse_body(&body)?;
    text("label", &body.label, LABEL_MAX_LENGTH)?;
    let token =
        PublicToken::generate().map_err(|error| ModuleError::from(error).into_response())?;
    let mut tx = begin_write(&core, db.pool()).await?;
    owned_team(&core, body.team_id).await?;
    let row = sqlx::query(
        "insert into ingest_token (team_id, manager_id, label, token_hash) \
         values ($1, $2, $3, $4) returning id, team_id, label, created_at, last_used_at",
    )
    .bind(body.team_id)
    .bind(core.manager_id().0)
    .bind(&body.label)
    .bind(token.hash.as_bytes().as_slice())
    .fetch_one(&mut *tx)
    .await
    .map_err(database)?;
    let view = view(&row).map_err(database)?;
    tx.commit().await.map_err(database)?;
    let created = DoraCreatedToken {
        view,
        token: token.link,
    };
    // The answer carries the token: no cache may keep it.
    let no_store = [(CACHE_CONTROL, "no-store")];
    Ok((StatusCode::CREATED, no_store, Json(created)).into_response())
}

#[utoipa::path(
    get,
    path = "/tokens",
    operation_id = "DoraController_listTokens",
    tag = "module: dora",
    security(("cookie" = [])),
    params(TeamParams),
    responses(
        (status = 200, description = "The team's ingest tokens, newest first.",
            body = Vec<DoraTokenView>),
        (status = 400, description = "Give team (a UUID)."),
        (status = 401, description = "No valid session."),
        (status = 403, description = "Not sent by the app itself, or the account is linked \
            to no person."),
        (status = 404, description = "team_not_found: not one of your teams."),
    ),
)]
pub async fn list(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Query(params): Query<TeamParams>,
) -> Result<Json<Vec<DoraTokenView>>, Response> {
    let team = team_param(params.team.as_deref())?;
    owned_team(&core, team).await?;
    let tokens = sqlx::query(
        "select id, team_id, label, created_at, last_used_at from ingest_token \
         where team_id = $1 order by created_at desc, id",
    )
    .bind(team)
    .fetch_all(db.pool())
    .await
    .map_err(database)?
    .iter()
    .map(view)
    .collect::<Result<Vec<_>, _>>()
    .map_err(database)?;
    Ok(Json(tokens))
}

#[utoipa::path(
    delete,
    path = "/tokens/{id}",
    operation_id = "DoraController_revokeToken",
    tag = "module: dora",
    security(("cookie" = [])),
    params(("id" = String, Path)),
    responses(
        (status = 204, description = "Revoked: the token answers 401 from now on."),
        (status = 400, description = "Validation failed (uuid is expected)"),
        (status = 401, description = "No valid session."),
        (status = 403, description = "Not sent by the app itself, or the account is linked \
            to no person."),
        (status = 404, description = "No such token on your teams."),
        (status = 429, description = "Too many writes from your account.",
            headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
    ),
)]
pub async fn revoke(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path(id): Path<String>,
) -> Result<StatusCode, Response> {
    let id = path_uuid(&id).map_err(IntoResponse::into_response)?;
    let teams = owned_team_ids(&core).await?;
    // Bounded: it waits for an ingest holding the token row.
    let mut tx = db.pool().begin().await.map_err(database)?;
    bounded(&mut tx).await?;
    let deleted = sqlx::query("delete from ingest_token where id = $1 and team_id = any($2)")
        .bind(id)
        .bind(&teams)
        .execute(&mut *tx)
        .await
        .map_err(database)?
        .rows_affected();
    tx.commit().await.map_err(database)?;
    if deleted == 0 {
        return Err(bosco_contract::http::HttpError::NotFound.into_response());
    }
    Ok(StatusCode::NO_CONTENT)
}

/// The exporting manager's tokens (team, label, dates); `None` for anyone else.
pub async fn export(
    person: PersonId,
    core: &CoreContract,
    db: &ModuleDatabase,
) -> Result<Option<Value>, ModuleError> {
    if person != core.manager_id() {
        return Ok(None);
    }
    let tokens = sqlx::query(
        "select id, team_id, label, created_at, last_used_at from ingest_token \
         where manager_id = $1 order by team_id, created_at, id",
    )
    .bind(person.0)
    .fetch_all(db.pool())
    .await?
    .iter()
    .map(view)
    .collect::<Result<Vec<_>, _>>()?;
    Ok(Some(serde_json::json!({ "tokens": tokens })))
}
