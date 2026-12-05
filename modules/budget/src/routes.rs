//! The budget routes, relative to `/api/modules/budget`; the core mounts them behind its
//! session, origin, write-limit and manager checks and hands each request its [`CoreContract`].
//! Only a team's owner sees its budget: another team answers 404, like a missing one.

use bosco_contract::axum::extract::{DefaultBodyLimit, Query, State};
use bosco_contract::axum::response::{IntoResponse, Response};
use bosco_contract::axum::routing::{get, patch, put};
use bosco_contract::axum::{Json, Router};
use bosco_contract::http::{JSON_BODY_LIMIT, JsonFields};
use bosco_contract::{CoreContract, ModuleDatabase, TeamId};
use serde::{Deserialize, Serialize};
use serde_json::Map;
use sqlx::Row;
use utoipa::{IntoParams, OpenApi, ToSchema};
use uuid::Uuid;

#[allow(unused_imports)] // utoipa's path macro names it
use crate::common::RetryAfter;
use crate::common::{
    begin_write, cents, checked, choice, create_fields, database, keep, owned_team, team_id,
    team_not_found, team_year, year,
};
use crate::{expenses, licences, positions};

/// The module's part of the OpenAPI document, nested under `/api/modules/budget` by `bosco-api`.
#[derive(OpenApi)]
#[openapi(paths(
    overview,
    set_allocation,
    positions::list,
    positions::create,
    positions::change,
    positions::remove,
    licences::list,
    licences::create,
    licences::change,
    licences::remove,
    expenses::list,
    expenses::create,
    expenses::change,
    expenses::remove,
))]
pub struct BudgetApi;

pub fn router(db: ModuleDatabase) -> Router {
    Router::new()
        .route("/overview", get(overview))
        .route("/allocations", put(set_allocation))
        .route("/positions", get(positions::list).post(positions::create))
        .route(
            "/positions/{id}",
            patch(positions::change).delete(positions::remove),
        )
        .route("/licences", get(licences::list).post(licences::create))
        .route(
            "/licences/{id}",
            patch(licences::change).delete(licences::remove),
        )
        .route("/expenses", get(expenses::list).post(expenses::create))
        .route(
            "/expenses/{id}",
            patch(expenses::change).delete(expenses::remove),
        )
        .layer(DefaultBodyLimit::max(JSON_BODY_LIMIT))
        .with_state(db)
}

/// The budget lines the module allocates, in the order the overview lists them.
pub const LINES: [&str; 3] = ["headcount", "licences", "expenses"];
const ALLOCATION_FIELDS: [&str; 4] = ["teamId", "year", "line", "allocatedCents"];

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct TeamYearParams {
    /// A team you own.
    #[param(format = "uuid")]
    pub team: Option<String>,
    /// From 2000 to 2100.
    #[param(value_type = Option<i32>, minimum = 2000, maximum = 2100)]
    pub year: Option<String>,
}

/// Allocated, used and left, in cents; left may be negative.
#[derive(Serialize, ToSchema, Default)]
#[serde(rename_all = "camelCase")]
#[schema(rename_all = "camelCase")]
pub struct BudgetAmounts {
    allocated_cents: i64,
    used_cents: i64,
    left_cents: i64,
}

impl BudgetAmounts {
    fn new(allocated_cents: i64, used_cents: i64) -> Self {
        Self {
            allocated_cents,
            used_cents,
            left_cents: allocated_cents.saturating_sub(used_cents),
        }
    }
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(rename_all = "camelCase")]
pub struct BudgetLineResponse {
    #[schema(value_type = String, pattern = "^(headcount|licences|expenses)$")]
    line: &'static str,
    #[serde(flatten)]
    #[schema(inline)]
    amounts: BudgetAmounts,
}

/// A team's budget for a year.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(rename_all = "camelCase")]
pub struct BudgetOverviewResponse {
    #[schema(format = "uuid")]
    team_id: String,
    team_name: String,
    year: i32,
    /// The install's ISO 4217 currency.
    currency: String,
    /// The team's open members you manage now.
    members: i64,
    /// Open positions starting in the year.
    open_positions: i64,
    /// headcount, licences, expenses, in that order. headcount: the estimated yearly cost of
    /// the open and filled positions starting in the year, not prorated; licences: their
    /// yearly cost; expenses: their sum.
    lines: Vec<BudgetLineResponse>,
    total: BudgetAmounts,
    /// The team's earlier expense categories, every year, sorted.
    expense_categories: Vec<String>,
}

/// An allocation, the body of `PUT allocations` and its answer.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(rename_all = "camelCase")]
pub struct BudgetAllocationBody {
    /// A team you own.
    #[schema(format = "uuid")]
    team_id: String,
    #[schema(minimum = 2000, maximum = 2100)]
    year: i32,
    #[schema(pattern = "^(headcount|licences|expenses)$")]
    line: String,
    #[schema(minimum = 0, maximum = 999_999_999_999_i64)]
    allocated_cents: i64,
}

/// Sums saturate: the CHECKs bound each row, not how many rows a team has.
fn sum(amounts: impl Iterator<Item = i64>) -> i64 {
    amounts.fold(0, i64::saturating_add)
}

#[utoipa::path(
    get,
    path = "/overview",
    operation_id = "BudgetController_overview",
    tag = "module: budget",
    security(("cookie" = [])),
    params(TeamYearParams),
    responses(
        (status = 200, description = "The team's budget lines for the year.",
            body = BudgetOverviewResponse),
        (status = 400, description = "Give team (a UUID) and year (from 2000 to 2100)."),
        (status = 401, description = "No valid session."),
        (status = 403, description = "Not sent by the app itself, or the account is linked \
            to no person."),
        (status = 404, description = "team_not_found: not one of your teams."),
    ),
)]
async fn overview(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Query(params): Query<TeamYearParams>,
) -> Result<Json<BudgetOverviewResponse>, Response> {
    let (team_id, year) = team_year(params.team.as_deref(), params.year.as_deref())?;
    let team = owned_team(&core, team_id).await?;
    let members = core
        .team_headcount(TeamId(team_id))
        .await
        .map_err(IntoResponse::into_response)?
        .ok_or_else(team_not_found)?;
    let pool = db.pool();
    let allocated = sqlx::query(
        "select line, allocated_cents from allocation where team_id = $1 and year = $2",
    )
    .bind(team_id)
    .bind(year)
    .fetch_all(pool)
    .await
    .map_err(database)?
    .iter()
    .map(|row| {
        Ok((
            row.try_get::<String, _>("line")?,
            row.try_get("allocated_cents")?,
        ))
    })
    .collect::<Result<Vec<(String, i64)>, sqlx::Error>>()
    .map_err(database)?;
    let positions = positions::list_rows(pool, team_id, year).await?;
    let licences = licences::list_rows(pool, team_id, year).await?;
    let expenses = expenses::list_rows(pool, team_id, year).await?;
    let used = [
        sum(positions
            .iter()
            .filter(|position| position.state != "cancelled")
            .map(|position| position.yearly_cost_cents)),
        sum(licences.iter().map(licences::Licence::yearly_cost_cents)),
        sum(expenses.iter().map(|expense| expense.amount_cents)),
    ];
    let lines: Vec<BudgetLineResponse> = LINES
        .iter()
        .zip(used)
        .map(|(&line, used)| {
            let allocated = sum(allocated
                .iter()
                .filter(|(name, _)| name == line)
                .map(|(_, cents)| *cents));
            BudgetLineResponse {
                line,
                amounts: BudgetAmounts::new(allocated, used),
            }
        })
        .collect();
    let total = BudgetAmounts::new(
        sum(lines.iter().map(|line| line.amounts.allocated_cents)),
        sum(lines.iter().map(|line| line.amounts.used_cents)),
    );
    let open_positions = positions
        .iter()
        .filter(|position| position.state == "open")
        .count();
    Ok(Json(BudgetOverviewResponse {
        team_id: team_id.to_string(),
        team_name: team.name,
        year,
        currency: core.currency().to_owned(),
        members,
        open_positions: i64::try_from(open_positions).unwrap_or(i64::MAX),
        lines,
        total,
        expense_categories: expenses::categories(pool, team_id).await?,
    }))
}

/// A whole allocation from its body, with its team id.
fn parse_allocation(
    fields: &Map<String, serde_json::Value>,
) -> Result<(Uuid, BudgetAllocationBody), Response> {
    let mut messages = Vec::new();
    let team: Option<Uuid> = keep(&mut messages, team_id(fields.get("teamId")));
    let year = keep(&mut messages, year(fields.get("year")));
    let line = keep(&mut messages, choice("line", fields.get("line"), &LINES));
    let allocated_cents = keep(
        &mut messages,
        cents("allocatedCents", fields.get("allocatedCents")),
    );
    let allocation = match (team, year, line, allocated_cents) {
        (Some(team), Some(year), Some(line), Some(allocated_cents)) => Some((
            team,
            BudgetAllocationBody {
                team_id: team.to_string(),
                year,
                line,
                allocated_cents,
            },
        )),
        _ => None,
    };
    checked(messages, allocation)
}

#[utoipa::path(
    put,
    path = "/allocations",
    operation_id = "BudgetController_setAllocation",
    tag = "module: budget",
    security(("cookie" = [])),
    request_body(content = BudgetAllocationBody, content_type = "application/json"),
    responses(
        (status = 200, description = "The allocation, set or replaced.",
            body = BudgetAllocationBody),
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
async fn set_allocation(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    fields: JsonFields,
) -> Result<Json<BudgetAllocationBody>, Response> {
    let (team, allocation) = parse_allocation(&create_fields(&fields, &ALLOCATION_FIELDS)?)?;
    let mut tx = begin_write(&core, db.pool()).await?;
    owned_team(&core, team).await?;
    sqlx::query(
        "insert into allocation (team_id, manager_id, year, line, allocated_cents) \
         values ($1, $2, $3, $4, $5) on conflict (team_id, year, line) do update set \
         manager_id = excluded.manager_id, allocated_cents = excluded.allocated_cents, \
         updated_at = now()",
    )
    .bind(team)
    .bind(core.manager_id().0)
    .bind(allocation.year)
    .bind(&allocation.line)
    .bind(allocation.allocated_cents)
    .execute(&mut *tx)
    .await
    .map_err(database)?;
    tx.commit().await.map_err(database)?;
    Ok(Json(allocation))
}
