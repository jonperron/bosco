//! The session routes, relative to `/api/modules/dora`: the five metrics of a team over a period
//! and the rows each rests on, plus the token routes. The core mounts them behind its session,
//! origin, write-limit and manager checks; another manager's team answers 404, as a missing one.
//! Medians are computed by Postgres (`percentile_cont`); each value says how many rows it rests
//! on and is null on none, never 0.

use bosco_contract::axum::extract::{DefaultBodyLimit, Query, State};
use bosco_contract::axum::response::Response;
use bosco_contract::axum::routing::{delete, get};
use bosco_contract::axum::{Json, Router};
use bosco_contract::http::JSON_BODY_LIMIT;
use bosco_contract::{CoreContract, ModuleDatabase};
use serde::{Deserialize, Serialize};
use sqlx::Row;
use sqlx::postgres::PgRow;
use time::OffsetDateTime;
use utoipa::{IntoParams, OpenApi, ToSchema};
use uuid::Uuid;

use crate::common::{Period, database, owned_team, period, team_param};
use crate::tokens;

/// The module's session part of the OpenAPI document, nested under `/api/modules/dora`.
#[derive(OpenApi)]
#[openapi(paths(
    overview,
    deployments,
    incidents,
    tokens::create,
    tokens::list,
    tokens::revoke,
))]
pub struct DoraApi;

pub fn router(db: ModuleDatabase) -> Router {
    Router::new()
        .route("/overview", get(overview))
        .route("/deployments", get(deployments))
        .route("/incidents", get(incidents))
        .route("/tokens", get(tokens::list).post(tokens::create))
        .route("/tokens/{id}", delete(tokens::revoke))
        .layer(DefaultBodyLimit::max(JSON_BODY_LIMIT))
        .with_state(db)
}

/// Most rows a drill-down returns, newest first; `truncated` says when there were more.
const DRILL_DOWN_LIMIT: i64 = 500;
/// Most changes a drill-down lists per deployment, oldest first; `changeCount` counts them all.
const CHANGES_SHOWN: i32 = 100;

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PeriodParams {
    /// A team you own.
    #[param(format = "uuid", required = true)]
    pub team: Option<String>,
    /// First day (YYYY-MM-DD, UTC), included; default 27 days before `to`.
    #[param(format = "date")]
    pub from: Option<String>,
    /// Last day (YYYY-MM-DD, UTC), included; default today. At most 366 days from `from`.
    #[param(format = "date")]
    pub to: Option<String>,
}

/// A metric and the number of rows it rests on; `value` is null when `rows` is 0.
#[derive(Serialize, ToSchema)]
pub struct DoraMetric {
    value: Option<f64>,
    rows: i64,
}

impl DoraMetric {
    fn new(value: Option<f64>, rows: i64) -> Self {
        Self {
            value: value.filter(|_| rows > 0),
            rows,
        }
    }
}

/// A team's five DORA metrics over a period.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(rename_all = "camelCase")]
pub struct DoraOverviewResponse {
    #[schema(format = "uuid", value_type = String)]
    team_id: Uuid,
    #[schema(value_type = String, format = Date)]
    from: String,
    #[schema(value_type = String, format = Date)]
    to: String,
    /// Days in the period, both ends included.
    days: i64,
    /// Deployments per week; rows: the deployments.
    deployment_frequency: DoraMetric,
    /// Median seconds from commit to deployment; rows: the changes of the deployments.
    lead_time: DoraMetric,
    /// Share of deployments with outcome failure, from 0 to 1; rows: the deployments.
    change_failure_rate: DoraMetric,
    /// Share of deployments made to fix an incident, from 0 to 1; rows: the deployments.
    rework_rate: DoraMetric,
    /// Median seconds from start to resolution; rows: the incidents resolved in the period.
    time_to_restore: DoraMetric,
}

async fn owned_period(
    core: &CoreContract,
    params: &PeriodParams,
) -> Result<(Uuid, Period), Response> {
    let team = team_param(params.team.as_deref())?;
    let period = period(params.from.as_deref(), params.to.as_deref())?;
    owned_team(core, team).await?;
    Ok((team, period))
}

#[utoipa::path(
    get,
    path = "/overview",
    operation_id = "DoraController_overview",
    tag = "module: dora",
    security(("cookie" = [])),
    params(PeriodParams),
    responses(
        (status = 200, description = "The team's metrics over the period.",
            body = DoraOverviewResponse),
        (status = 400, description = "Give team (a UUID), and from and to as dates at most \
            366 days apart."),
        (status = 401, description = "No valid session."),
        (status = 403, description = "Not sent by the app itself, or the account is linked \
            to no person."),
        (status = 404, description = "team_not_found: not one of your teams."),
    ),
)]
async fn overview(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Query(params): Query<PeriodParams>,
) -> Result<Json<DoraOverviewResponse>, Response> {
    let (team, period) = owned_period(&core, &params).await?;
    let row = sqlx::query(
        "with deployed as ( \
           select id, deployed_at, outcome, rework from deployment \
           where team_id = $1 and deployed_at >= $2 and deployed_at < $3), \
         lead as ( \
           select extract(epoch from d.deployed_at - c.committed_at)::float8 as seconds \
           from change c join deployed d on d.id = c.deployment_id), \
         restored as ( \
           select extract(epoch from resolved_at - started_at)::float8 as seconds \
           from incident where team_id = $1 and resolved_at >= $2 and resolved_at < $3) \
         select \
           (select count(*) from deployed) as deployments, \
           (select count(*) filter (where outcome = 'failure') from deployed) as failures, \
           (select count(*) filter (where rework) from deployed) as reworks, \
           (select count(*) from lead) as changes, \
           (select percentile_cont(0.5) within group (order by seconds) from lead) as lead, \
           (select count(*) from restored) as incidents, \
           (select percentile_cont(0.5) within group (order by seconds) from restored) \
             as restore",
    )
    .bind(team)
    .bind(period.start)
    .bind(period.end)
    .fetch_one(db.pool())
    .await
    .map_err(database)?;
    let count = |name: &str| row.try_get::<i64, _>(name).map_err(database);
    let deployments = count("deployments")?;
    // Counts stay far below 2^53: exact as f64.
    #[allow(clippy::cast_precision_loss)]
    let share = |part: i64| (deployments > 0).then(|| part as f64 / deployments as f64);
    #[allow(clippy::cast_precision_loss)]
    let per_week = Some(deployments as f64 * 7.0 / period.days() as f64);
    Ok(Json(DoraOverviewResponse {
        team_id: team,
        from: period.from.to_string(),
        to: period.to.to_string(),
        days: period.days(),
        deployment_frequency: DoraMetric::new(per_week, deployments),
        lead_time: DoraMetric::new(row.try_get("lead").map_err(database)?, count("changes")?),
        change_failure_rate: DoraMetric::new(share(count("failures")?), deployments),
        rework_rate: DoraMetric::new(share(count("reworks")?), deployments),
        time_to_restore: DoraMetric::new(
            row.try_get("restore").map_err(database)?,
            count("incidents")?,
        ),
    }))
}

/// A commit of a deployment.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(rename_all = "camelCase")]
pub struct DoraChangeView {
    sha: String,
    #[serde(with = "time::serde::rfc3339")]
    #[schema(value_type = String, format = DateTime)]
    committed_at: OffsetDateTime,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(rename_all = "camelCase")]
pub struct DoraDeploymentView {
    #[schema(format = "uuid", value_type = String)]
    id: Uuid,
    external_id: String,
    service: String,
    #[serde(with = "time::serde::rfc3339")]
    #[schema(value_type = String, format = DateTime)]
    deployed_at: OffsetDateTime,
    #[schema(pattern = "^(success|failure)$")]
    outcome: String,
    rework: bool,
    url: Option<String>,
    /// The first 100 commits, oldest first.
    changes: Vec<DoraChangeView>,
    /// Every commit of the deployment, also those past the first 100.
    change_count: i64,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(rename_all = "camelCase")]
pub struct DoraDeploymentsResponse {
    /// The period's deployments, newest first.
    deployments: Vec<DoraDeploymentView>,
    /// More than 500 deployments: the oldest are left out.
    truncated: bool,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(rename_all = "camelCase")]
pub struct DoraIncidentView {
    #[schema(format = "uuid", value_type = String)]
    id: Uuid,
    external_id: String,
    service: String,
    #[serde(with = "time::serde::rfc3339")]
    #[schema(value_type = String, format = DateTime)]
    started_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    #[schema(value_type = Option<String>, format = DateTime)]
    resolved_at: Option<OffsetDateTime>,
    url: Option<String>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(rename_all = "camelCase")]
pub struct DoraIncidentsResponse {
    /// The incidents time to restore rests on: resolved in the period, newest resolution
    /// first. Its length is the metric's `rows` unless `resolvedTruncated`.
    resolved: Vec<DoraIncidentView>,
    /// More than 500 resolved incidents: the oldest are left out.
    resolved_truncated: bool,
    /// Incidents started before the end of the period and not resolved by then, newest
    /// first. Time to restore does not count them.
    open: Vec<DoraIncidentView>,
    /// More than 500 open incidents: the oldest are left out.
    open_truncated: bool,
}

/// The first [`DRILL_DOWN_LIMIT`] rows, and whether there were more.
fn truncate<T>(mut rows: Vec<T>) -> (Vec<T>, bool) {
    let limit = usize::try_from(DRILL_DOWN_LIMIT).unwrap_or(usize::MAX);
    let truncated = rows.len() > limit;
    rows.truncate(limit);
    (rows, truncated)
}

fn deployment_view(row: &PgRow) -> Result<DoraDeploymentView, sqlx::Error> {
    let shas: Vec<String> = row.try_get("shas")?;
    let committed: Vec<OffsetDateTime> = row.try_get("committed")?;
    Ok(DoraDeploymentView {
        id: row.try_get("id")?,
        external_id: row.try_get("external_id")?,
        service: row.try_get("service")?,
        deployed_at: row.try_get("deployed_at")?,
        outcome: row.try_get("outcome")?,
        rework: row.try_get("rework")?,
        url: row.try_get("url")?,
        change_count: row.try_get("change_count")?,
        changes: shas
            .into_iter()
            .zip(committed)
            .map(|(sha, committed_at)| DoraChangeView { sha, committed_at })
            .collect(),
    })
}

#[utoipa::path(
    get,
    path = "/deployments",
    operation_id = "DoraController_deployments",
    tag = "module: dora",
    security(("cookie" = [])),
    params(PeriodParams),
    responses(
        (status = 200, description = "The period's deployments with their changes.",
            body = DoraDeploymentsResponse),
        (status = 400, description = "Give team (a UUID), and from and to as dates at most \
            366 days apart."),
        (status = 401, description = "No valid session."),
        (status = 403, description = "Not sent by the app itself, or the account is linked \
            to no person."),
        (status = 404, description = "team_not_found: not one of your teams."),
    ),
)]
async fn deployments(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Query(params): Query<PeriodParams>,
) -> Result<Json<DoraDeploymentsResponse>, Response> {
    let (team, period) = owned_period(&core, &params).await?;
    let rows = sqlx::query(
        "select d.id, d.external_id, d.service, d.deployed_at, d.outcome, d.rework, d.url, \
           count(c.sha) as change_count, \
           coalesce((array_agg(c.sha order by c.committed_at, c.sha) \
             filter (where c.sha is not null))[1:$5], '{}') as shas, \
           coalesce((array_agg(c.committed_at order by c.committed_at, c.sha) \
             filter (where c.sha is not null))[1:$5], '{}') as committed \
         from deployment d left join change c on c.deployment_id = d.id \
         where d.team_id = $1 and d.deployed_at >= $2 and d.deployed_at < $3 \
         group by d.id order by d.deployed_at desc, d.id limit $4",
    )
    .bind(team)
    .bind(period.start)
    .bind(period.end)
    .bind(DRILL_DOWN_LIMIT + 1)
    .bind(CHANGES_SHOWN)
    .fetch_all(db.pool())
    .await
    .map_err(database)?
    .iter()
    .map(deployment_view)
    .collect::<Result<Vec<_>, _>>()
    .map_err(database)?;
    let (deployments, truncated) = truncate(rows);
    Ok(Json(DoraDeploymentsResponse {
        deployments,
        truncated,
    }))
}

#[utoipa::path(
    get,
    path = "/incidents",
    operation_id = "DoraController_incidents",
    tag = "module: dora",
    security(("cookie" = [])),
    params(PeriodParams),
    responses(
        (status = 200, description = "The incidents resolved in the period, and those still \
            open at its end.",
            body = DoraIncidentsResponse),
        (status = 400, description = "Give team (a UUID), and from and to as dates at most \
            366 days apart."),
        (status = 401, description = "No valid session."),
        (status = 403, description = "Not sent by the app itself, or the account is linked \
            to no person."),
        (status = 404, description = "team_not_found: not one of your teams."),
    ),
)]
async fn incidents(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Query(params): Query<PeriodParams>,
) -> Result<Json<DoraIncidentsResponse>, Response> {
    let (team, period) = owned_period(&core, &params).await?;
    // Same bounds as the overview's `restored`, so the list is the figure's source.
    let (resolved, resolved_truncated) = incident_list(
        &db,
        "select id, external_id, service, started_at, resolved_at, url from incident \
         where team_id = $1 and resolved_at >= $2 and resolved_at < $3 \
         order by resolved_at desc, id limit $4",
        team,
        &period,
    )
    .await?;
    let (open, open_truncated) = incident_list(
        &db,
        "select id, external_id, service, started_at, resolved_at, url from incident \
         where team_id = $1 and started_at < $3 and (resolved_at is null or resolved_at >= $3) \
         order by started_at desc, id limit $4",
        team,
        &period,
    )
    .await?;
    Ok(Json(DoraIncidentsResponse {
        resolved,
        resolved_truncated,
        open,
        open_truncated,
    }))
}

/// The incidents `query` selects for the team (`$1`) over the period (`$2`, `$3`), at most
/// [`DRILL_DOWN_LIMIT`] (`$4` asks for one more), and whether there were more.
async fn incident_list(
    db: &ModuleDatabase,
    query: &'static str,
    team: Uuid,
    period: &Period,
) -> Result<(Vec<DoraIncidentView>, bool), Response> {
    let rows = sqlx::query(query)
        .bind(team)
        .bind(period.start)
        .bind(period.end)
        .bind(DRILL_DOWN_LIMIT + 1)
        .fetch_all(db.pool())
        .await
        .map_err(database)?
        .iter()
        .map(|row| {
            Ok(DoraIncidentView {
                id: row.try_get("id")?,
                external_id: row.try_get("external_id")?,
                service: row.try_get("service")?,
                started_at: row.try_get("started_at")?,
                resolved_at: row.try_get("resolved_at")?,
                url: row.try_get("url")?,
            })
        })
        .collect::<Result<Vec<_>, sqlx::Error>>()
        .map_err(database)?;
    Ok(truncate(rows))
}
