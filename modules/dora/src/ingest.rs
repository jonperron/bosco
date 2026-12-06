//! The ingest routes, relative to `/api/ingest/modules/dora`: CI posts a team's production
//! deployments and incidents with `Authorization: Bearer <token>`. The core refuses a request
//! without a well-formed bearer token and hands over its hash; the token row names the team.
//! Both writes are upserts on (team, external id): a CI step posts again to update. The DTOs
//! refuse any field they do not declare, so a payload naming a person (an author, a title) is a
//! 400 and nothing is stored.

use bosco_contract::axum::Router;
use bosco_contract::axum::body::Bytes;
use bosco_contract::axum::extract::{Extension, State};
use bosco_contract::axum::http::StatusCode;
use bosco_contract::axum::response::{IntoResponse, Response};
use bosco_contract::axum::routing::post;
use bosco_contract::http::HttpError;
use bosco_contract::{IngestBearer, ModuleDatabase};
use serde::Deserialize;
use sqlx::{Postgres, Row, Transaction};
use time::OffsetDateTime;
use utoipa::openapi::security::{Http, HttpAuthScheme, SecurityScheme};
use utoipa::{Modify, OpenApi, ToSchema};
use uuid::Uuid;

#[allow(unused_imports)] // utoipa's path macro names it
use crate::common::RetryAfter;
use crate::common::{bounded, database, invalid, parse_body, text};

/// The module's ingest part of the OpenAPI document, nested under `/api/ingest/modules/dora`.
#[derive(OpenApi)]
#[openapi(paths(post_deployment, post_incident), modifiers(&BearerScheme))]
pub struct DoraIngestApi;

struct BearerScheme;

impl Modify for BearerScheme {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        openapi
            .components
            .get_or_insert_with(Default::default)
            .add_security_scheme(
                "bearer",
                SecurityScheme::Http(Http::new(HttpAuthScheme::Bearer)),
            );
    }
}

pub fn router(db: ModuleDatabase) -> Router {
    Router::new()
        .route("/deployments", post(post_deployment))
        .route("/incidents", post(post_incident))
        .with_state(db)
}

const EXTERNAL_ID_MAX_LENGTH: usize = 200;
const SERVICE_MAX_LENGTH: usize = 100;
const URL_MAX_LENGTH: usize = 2000;
const CHANGES_MAX: usize = 1000;

#[derive(Deserialize, ToSchema, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum DoraOutcome {
    Success,
    Failure,
}

impl DoraOutcome {
    fn as_str(self) -> &'static str {
        match self {
            Self::Success => "success",
            Self::Failure => "failure",
        }
    }
}

/// A commit a deployment shipped.
#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(rename_all = "camelCase")]
pub struct DoraChangeBody {
    /// 7 to 64 hexadecimal characters, stored in lowercase.
    #[schema(pattern = "^[0-9a-fA-F]{7,64}$")]
    sha: String,
    /// Not after `deployedAt`.
    #[serde(with = "time::serde::rfc3339")]
    #[schema(value_type = String, format = DateTime)]
    committed_at: OffsetDateTime,
}

/// A production deployment. No field names a person: any other field is refused.
#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(rename_all = "camelCase")]
pub struct DoraDeploymentBody {
    /// Your CI's id for the deployment; posting it again updates the row.
    #[schema(min_length = 1, max_length = 200)]
    external_id: String,
    #[schema(min_length = 1, max_length = 100)]
    service: String,
    #[serde(with = "time::serde::rfc3339")]
    #[schema(value_type = String, format = DateTime)]
    deployed_at: OffsetDateTime,
    /// failure: the change needed an intervention (rollback, hotfix, failed rollout).
    outcome: DoraOutcome,
    /// An unplanned deployment made to fix a production incident.
    rework: bool,
    /// The CI run, https only.
    #[serde(default)]
    #[schema(max_length = 2000, pattern = "^https://")]
    url: Option<String>,
    /// The commits shipped, from 0 to 1000; a new post replaces them.
    #[serde(default)]
    #[schema(max_items = 1000)]
    changes: Vec<DoraChangeBody>,
}

/// An incident. No title: free text names people. Any other field is refused.
#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(rename_all = "camelCase")]
pub struct DoraIncidentBody {
    /// Your tracker's id for the incident; posting it again updates the row.
    #[schema(min_length = 1, max_length = 200)]
    external_id: String,
    #[schema(min_length = 1, max_length = 100)]
    service: String,
    #[serde(with = "time::serde::rfc3339")]
    #[schema(value_type = String, format = DateTime)]
    started_at: OffsetDateTime,
    /// Not before `startedAt`; null while open.
    #[serde(default, with = "time::serde::rfc3339::option")]
    #[schema(value_type = Option<String>, format = DateTime)]
    resolved_at: Option<OffsetDateTime>,
    /// The incident in your tracker, https only.
    #[serde(default)]
    #[schema(max_length = 2000, pattern = "^https://")]
    url: Option<String>,
}

/// An https link of at most [`URL_MAX_LENGTH`] printable ASCII characters (no space, no bidi
/// trick), with a host and no userinfo: the web app shows it as a link.
fn url(value: Option<&str>) -> Result<(), Response> {
    let Some(value) = value else { return Ok(()) };
    let rest = value.strip_prefix("https://").unwrap_or_default();
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let (host, port) = authority.split_once(':').unwrap_or((authority, "1"));
    if host.is_empty()
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
        || port.is_empty()
        || port.len() > 5
        || !port.bytes().all(|b| b.is_ascii_digit())
        || authority.contains('@')
        || value.contains('\\')
        || value.len() > URL_MAX_LENGTH
        || !value.bytes().all(|b| b.is_ascii_graphic())
    {
        return Err(invalid(format!(
            "url must be an https link with a host, of at most {URL_MAX_LENGTH} characters"
        )));
    }
    Ok(())
}

fn sha(value: &str) -> Result<String, Response> {
    if (7..=64).contains(&value.len()) && value.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(value.to_ascii_lowercase())
    } else {
        Err(invalid("sha must be 7 to 64 hexadecimal characters"))
    }
}

/// The team and manager of the bearer token, in a bounded transaction holding the token row: a
/// concurrent revocation or erasure waits for this write, and one that committed first leaves
/// no row, answered 401 like an unknown token.
async fn authorize(
    db: &ModuleDatabase,
    bearer: IngestBearer,
) -> Result<(Transaction<'static, Postgres>, Uuid, Uuid), Response> {
    let mut tx = db.pool().begin().await.map_err(database)?;
    bounded(&mut tx).await?;
    let row = sqlx::query(
        "update ingest_token set last_used_at = now() where token_hash = $1 \
         returning team_id, manager_id",
    )
    .bind(bearer.0.as_bytes().as_slice())
    .fetch_optional(&mut *tx)
    .await
    .map_err(database)?
    .ok_or_else(|| HttpError::Unauthorized.into_response())?;
    let team: Uuid = row.try_get("team_id").map_err(database)?;
    let manager: Uuid = row.try_get("manager_id").map_err(database)?;
    Ok((tx, team, manager))
}

#[utoipa::path(
    post,
    path = "/deployments",
    operation_id = "DoraIngestController_postDeployment",
    tag = "module: dora",
    security(("bearer" = [])),
    request_body(content = DoraDeploymentBody, content_type = "application/json"),
    responses(
        (status = 204, description = "Stored, or updated if the external id was posted before."),
        (status = 400, description = "A field breaks its rule, or is not declared."),
        (status = 401, description = "Missing, unknown or revoked token."),
        (status = 413, description = "Body over 100 KiB."),
        (status = 429, description = "Too many writes from this address.",
            headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
    ),
)]
async fn post_deployment(
    State(db): State<ModuleDatabase>,
    Extension(bearer): Extension<IngestBearer>,
    body: Bytes,
) -> Result<StatusCode, Response> {
    let (mut tx, team, manager) = authorize(&db, bearer).await?;
    let body: DoraDeploymentBody = parse_body(&body)?;
    text("externalId", &body.external_id, EXTERNAL_ID_MAX_LENGTH)?;
    text("service", &body.service, SERVICE_MAX_LENGTH)?;
    url(body.url.as_deref())?;
    if body.changes.len() > CHANGES_MAX {
        return Err(invalid(format!(
            "changes holds at most {CHANGES_MAX} commits"
        )));
    }
    let mut shas = Vec::with_capacity(body.changes.len());
    let mut committed = Vec::with_capacity(body.changes.len());
    for change in &body.changes {
        if change.committed_at > body.deployed_at {
            return Err(invalid(
                "a change's committedAt must not be after deployedAt",
            ));
        }
        shas.push(sha(&change.sha)?);
        committed.push(change.committed_at);
    }
    let id: Uuid = sqlx::query_scalar(
        "insert into deployment \
         (team_id, manager_id, external_id, service, deployed_at, outcome, rework, url) \
         values ($1, $2, $3, $4, $5, $6, $7, $8) on conflict (team_id, external_id) do update set \
         service = excluded.service, deployed_at = excluded.deployed_at, \
         outcome = excluded.outcome, rework = excluded.rework, url = excluded.url, \
         received_at = now() returning id",
    )
    .bind(team)
    .bind(manager)
    .bind(&body.external_id)
    .bind(&body.service)
    .bind(body.deployed_at)
    .bind(body.outcome.as_str())
    .bind(body.rework)
    .bind(&body.url)
    .fetch_one(&mut *tx)
    .await
    .map_err(database)?;
    sqlx::query("delete from change where deployment_id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(database)?;
    // A sha sent twice keeps its first commit time.
    sqlx::query(
        "insert into change (deployment_id, sha, committed_at) \
         select $1, sha, committed_at from unnest($2::text[], $3::timestamptz[]) \
         as t(sha, committed_at) on conflict do nothing",
    )
    .bind(id)
    .bind(&shas)
    .bind(&committed)
    .execute(&mut *tx)
    .await
    .map_err(database)?;
    tx.commit().await.map_err(database)?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    post,
    path = "/incidents",
    operation_id = "DoraIngestController_postIncident",
    tag = "module: dora",
    security(("bearer" = [])),
    request_body(content = DoraIncidentBody, content_type = "application/json"),
    responses(
        (status = 204, description = "Stored, or updated if the external id was posted before."),
        (status = 400, description = "A field breaks its rule, or is not declared."),
        (status = 401, description = "Missing, unknown or revoked token."),
        (status = 413, description = "Body over 100 KiB."),
        (status = 429, description = "Too many writes from this address.",
            headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
    ),
)]
async fn post_incident(
    State(db): State<ModuleDatabase>,
    Extension(bearer): Extension<IngestBearer>,
    body: Bytes,
) -> Result<StatusCode, Response> {
    let (mut tx, team, manager) = authorize(&db, bearer).await?;
    let body: DoraIncidentBody = parse_body(&body)?;
    text("externalId", &body.external_id, EXTERNAL_ID_MAX_LENGTH)?;
    text("service", &body.service, SERVICE_MAX_LENGTH)?;
    url(body.url.as_deref())?;
    if body
        .resolved_at
        .is_some_and(|resolved| resolved < body.started_at)
    {
        return Err(invalid("resolvedAt must not be before startedAt"));
    }
    sqlx::query(
        "insert into incident \
         (team_id, manager_id, external_id, service, started_at, resolved_at, url) \
         values ($1, $2, $3, $4, $5, $6, $7) on conflict (team_id, external_id) do update set \
         service = excluded.service, started_at = excluded.started_at, \
         resolved_at = excluded.resolved_at, url = excluded.url, received_at = now()",
    )
    .bind(team)
    .bind(manager)
    .bind(&body.external_id)
    .bind(&body.service)
    .bind(body.started_at)
    .bind(body.resolved_at)
    .bind(&body.url)
    .execute(&mut *tx)
    .await
    .map_err(database)?;
    tx.commit().await.map_err(database)?;
    Ok(StatusCode::NO_CONTENT)
}
