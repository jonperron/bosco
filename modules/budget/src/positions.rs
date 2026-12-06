//! Open positions: a planned hire's title, start month and estimated yearly cost (never a
//! person's salary), and its state. The headcount line sums the open and filled positions
//! starting in the year.

use bosco_contract::axum::Json;
use bosco_contract::axum::extract::{Path, Query, State};
use bosco_contract::axum::http::StatusCode;
use bosco_contract::axum::response::{IntoResponse, Response};
use bosco_contract::http::{JsonFields, path_uuid};
use bosco_contract::{CoreContract, ModuleDatabase};
use serde::Serialize;
use serde_json::{Map, Value};
use sqlx::postgres::PgRow;
use sqlx::{PgExecutor, Row};
use time::Date;
use utoipa::ToSchema;
use uuid::Uuid;

#[allow(unused_imports)] // utoipa's path macro names it
use crate::common::RetryAfter;
use crate::common::{
    NAME_MAX_LENGTH, begin_write, cents, changed_fields, check_change, checked, choice, coded,
    create_fields, database, keep, month, owned_team, owned_team_ids, show_month, team_id,
    team_year, text, year_bounds,
};
use crate::routes::TeamYearParams;

const FIELDS: [&str; 5] = ["teamId", "title", "startsOn", "yearlyCostCents", "state"];
pub const STATES: [&str; 3] = ["open", "filled", "cancelled"];

/// A stored position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Position {
    pub id: Uuid,
    pub team_id: Uuid,
    pub title: String,
    /// The first day of the start month.
    pub starts_on: Date,
    pub yearly_cost_cents: i64,
    pub state: String,
}

/// A position as its team's owner sees it.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(rename_all = "camelCase")]
pub struct PositionResponse {
    #[schema(format = "uuid")]
    id: String,
    #[schema(format = "uuid")]
    team_id: String,
    title: String,
    /// `YYYY-MM`, the start month.
    starts_on: String,
    /// An estimate for the position, in cents.
    yearly_cost_cents: i64,
    #[schema(value_type = String, pattern = "^(open|filled|cancelled)$")]
    state: String,
}

/// A create body; a change may give any subset but teamId.
#[derive(ToSchema)]
#[schema(rename_all = "camelCase")]
#[allow(dead_code)] // documents the body; [`parse`] reads it
pub struct PositionBody {
    /// Required on create; a team you own.
    #[schema(format = "uuid")]
    team_id: Option<String>,
    #[schema(min_length = 1, max_length = 200, nullable = false)]
    title: Option<String>,
    /// `YYYY-MM`, from 2000 to 2100.
    #[schema(pattern = "^[0-9]{4}-[0-9]{2}$", nullable = false)]
    starts_on: Option<String>,
    #[schema(minimum = 0, maximum = 999_999_999_999_i64, nullable = false)]
    yearly_cost_cents: Option<i64>,
    /// Defaults to open.
    #[schema(pattern = "^(open|filled|cancelled)$", nullable = false)]
    state: Option<String>,
}

pub fn view(row: &Position) -> PositionResponse {
    PositionResponse {
        id: row.id.to_string(),
        team_id: row.team_id.to_string(),
        title: row.title.clone(),
        starts_on: show_month(row.starts_on),
        yearly_cost_cents: row.yearly_cost_cents,
        state: row.state.clone(),
    }
}

/// A whole position from body fields (a change's merged over the current row).
pub fn parse(fields: &Map<String, Value>, id: Uuid) -> Result<Position, Response> {
    let mut messages = Vec::new();
    let team_id = keep(&mut messages, team_id(fields.get("teamId")));
    let title = keep(
        &mut messages,
        text("title", fields.get("title"), 1, NAME_MAX_LENGTH),
    );
    let starts_on = keep(&mut messages, month("startsOn", fields.get("startsOn")));
    let yearly_cost_cents = keep(
        &mut messages,
        cents("yearlyCostCents", fields.get("yearlyCostCents")),
    );
    let state = match fields.get("state") {
        None => Some("open".to_owned()),
        value => keep(&mut messages, choice("state", value, &STATES)),
    };
    let position = match (team_id, title, starts_on, yearly_cost_cents, state) {
        (Some(team_id), Some(title), Some(starts_on), Some(yearly_cost_cents), Some(state)) => {
            Some(Position {
                id,
                team_id,
                title,
                starts_on,
                yearly_cost_cents,
                state,
            })
        }
        _ => None,
    };
    checked(messages, position)
}

fn position_not_found() -> Response {
    coded(
        StatusCode::NOT_FOUND,
        "position_not_found",
        "No such position on your teams.",
    )
}

pub fn row(row: &PgRow) -> Result<Position, sqlx::Error> {
    Ok(Position {
        id: row.try_get("id")?,
        team_id: row.try_get("team_id")?,
        title: row.try_get("title")?,
        starts_on: row.try_get("starts_on")?,
        yearly_cost_cents: row.try_get("yearly_cost_cents")?,
        state: row.try_get("state")?,
    })
}

/// The team's positions starting in the year, by start month then title.
pub async fn list_rows(
    db: impl PgExecutor<'_>,
    team: Uuid,
    year: i32,
) -> Result<Vec<Position>, Response> {
    let (start, end) = year_bounds(year)?;
    let rows = sqlx::query(
        "select id, team_id, title, starts_on, yearly_cost_cents, state from position \
         where team_id = $1 and starts_on >= $2 and starts_on < $3 \
         order by starts_on, title, id",
    )
    .bind(team)
    .bind(start)
    .bind(end)
    .fetch_all(db)
    .await
    .map_err(database)?;
    rows.iter()
        .map(row)
        .collect::<Result<_, _>>()
        .map_err(database)
}

async fn write(
    db: impl PgExecutor<'_>,
    manager: Uuid,
    position: &Position,
) -> Result<Position, sqlx::Error> {
    let written = sqlx::query(
        "insert into position (id, team_id, manager_id, title, starts_on, yearly_cost_cents, \
         state) values ($1, $2, $3, $4, $5, $6, $7) \
         on conflict (id) do update set manager_id = excluded.manager_id, \
         title = excluded.title, starts_on = excluded.starts_on, \
         yearly_cost_cents = excluded.yearly_cost_cents, state = excluded.state \
         where position.team_id = excluded.team_id \
         returning id, team_id, title, starts_on, yearly_cost_cents, state",
    )
    .bind(position.id)
    .bind(position.team_id)
    .bind(manager)
    .bind(&position.title)
    .bind(position.starts_on)
    .bind(position.yearly_cost_cents)
    .bind(&position.state)
    .fetch_one(db)
    .await?;
    row(&written)
}

#[utoipa::path(
    get,
    path = "/positions",
    operation_id = "BudgetController_listPositions",
    tag = "module: budget",
    security(("cookie" = [])),
    params(TeamYearParams),
    responses(
        (status = 200, description = "The team's positions starting in the year.",
            body = [PositionResponse]),
        (status = 400, description = "Give team (a UUID) and year (from 2000 to 2100)."),
        (status = 401, description = "No valid session."),
        (status = 403, description = "Not sent by the app itself, or the account is linked \
            to no person."),
        (status = 404, description = "team_not_found: not one of your teams."),
    ),
)]
pub async fn list(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Query(params): Query<TeamYearParams>,
) -> Result<Json<Vec<PositionResponse>>, Response> {
    let (team, year) = team_year(params.team.as_deref(), params.year.as_deref())?;
    owned_team(&core, team).await?;
    let rows = list_rows(db.pool(), team, year).await?;
    Ok(Json(rows.iter().map(view).collect()))
}

#[utoipa::path(
    post,
    path = "/positions",
    operation_id = "BudgetController_createPosition",
    tag = "module: budget",
    security(("cookie" = [])),
    request_body(content = PositionBody, content_type = "application/json"),
    responses(
        (status = 201, description = "The new position.", body = PositionResponse),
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
    fields: JsonFields,
) -> Result<(StatusCode, Json<PositionResponse>), Response> {
    let position = parse(&create_fields(&fields, &FIELDS)?, Uuid::new_v4())?;
    let mut tx = begin_write(&core, db.pool()).await?;
    owned_team(&core, position.team_id).await?;
    let row = write(&mut *tx, core.manager_id().0, &position)
        .await
        .map_err(database)?;
    tx.commit().await.map_err(database)?;
    Ok((StatusCode::CREATED, Json(view(&row))))
}

#[utoipa::path(
    patch,
    path = "/positions/{id}",
    operation_id = "BudgetController_changePosition",
    tag = "module: budget",
    security(("cookie" = [])),
    params(("id" = String, Path)),
    request_body(content = PositionBody, content_type = "application/json"),
    responses(
        (status = 200, description = "The changed position.", body = PositionResponse),
        (status = 400, description = "A field breaks its rule, or teamId was given."),
        (status = 401, description = "No valid session."),
        (status = 403, description = "Not sent by the app itself, or the account is linked \
            to no person."),
        (status = 404, description = "No such position on your teams."),
        (status = 429, description = "Too many writes from your account.",
            headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
        (status = 503, description = "Another people write is in progress; retry.",
            headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
    ),
)]
pub async fn change(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path(id): Path<String>,
    fields: JsonFields,
) -> Result<Json<PositionResponse>, Response> {
    let id = path_uuid(&id).map_err(IntoResponse::into_response)?;
    check_change(&fields, &FIELDS)?;
    let mut tx = begin_write(&core, db.pool()).await?;
    let owned = owned_team_ids(&core).await?;
    let current = sqlx::query(
        "select id, team_id, title, starts_on, yearly_cost_cents, state from position \
         where id = $1 and team_id = any($2) for update",
    )
    .bind(id)
    .bind(&owned)
    .fetch_optional(&mut *tx)
    .await
    .map_err(database)?
    .as_ref()
    .map(row)
    .transpose()
    .map_err(database)?
    .ok_or_else(position_not_found)?;
    let position = parse(&changed_fields(&fields, &FIELDS, &view(&current))?, id)?;
    let row = write(&mut *tx, core.manager_id().0, &position)
        .await
        .map_err(database)?;
    tx.commit().await.map_err(database)?;
    Ok(Json(view(&row)))
}

#[utoipa::path(
    delete,
    path = "/positions/{id}",
    operation_id = "BudgetController_removePosition",
    tag = "module: budget",
    security(("cookie" = [])),
    params(("id" = String, Path)),
    responses(
        (status = 204, description = "Deleted."),
        (status = 400, description = "The id is not a UUID."),
        (status = 401, description = "No valid session."),
        (status = 403, description = "Not sent by the app itself, or the account is linked \
            to no person."),
        (status = 404, description = "No such position on your teams."),
        (status = 429, description = "Too many writes from your account.",
            headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
    ),
)]
pub async fn remove(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path(id): Path<String>,
) -> Result<StatusCode, Response> {
    let id = path_uuid(&id).map_err(IntoResponse::into_response)?;
    let owned = owned_team_ids(&core).await?;
    let deleted = sqlx::query("delete from position where id = $1 and team_id = any($2)")
        .bind(id)
        .bind(&owned)
        .execute(db.pool())
        .await
        .map_err(database)?;
    match deleted.rows_affected() {
        0 => Err(position_not_found()),
        _ => Ok(StatusCode::NO_CONTENT),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn fields(body: Value) -> Map<String, Value> {
        match body {
            Value::Object(map) => map,
            _ => Map::new(),
        }
    }

    #[test]
    fn a_position_needs_its_fields_and_defaults_to_open() {
        let team = "00000000-0000-4000-8000-000000000000";
        let body = json!({"teamId": team, "title": "SRE", "startsOn": "2027-04",
            "yearlyCostCents": 5});
        let position = parse(&fields(body.clone()), Uuid::nil()).unwrap();
        assert_eq!(
            (position.state.as_str(), show_month(position.starts_on)),
            ("open", "2027-04".to_owned()),
            "open by default"
        );
        for (field, broken) in [
            ("teamId", json!("nope")),
            ("title", json!("")),
            ("startsOn", json!("2027-04-01")),
            ("yearlyCostCents", json!(-5)),
            ("state", json!("closed")),
        ] {
            let mut body = fields(body.clone());
            body.insert(field.to_owned(), broken.clone());
            assert!(parse(&body, Uuid::nil()).is_err(), "{field}: {broken}");
        }
        assert!(parse(&Map::new(), Uuid::nil()).is_err(), "empty body");
    }
}
