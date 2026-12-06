//! Expenses: a dated amount with a label and a free category. The expenses line sums the year's
//! expenses; the team's earlier categories are offered again.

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
    NAME_MAX_LENGTH, begin_write, cents, changed_fields, check_change, checked, coded,
    create_fields, database, day, keep, owned_team, owned_team_ids, show_day, team_id, team_year,
    text, year_bounds,
};
use crate::routes::TeamYearParams;

const FIELDS: [&str; 5] = ["teamId", "spentOn", "label", "category", "amountCents"];
pub const CATEGORY_MAX_LENGTH: usize = 60;

/// A stored expense.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Expense {
    pub id: Uuid,
    pub team_id: Uuid,
    pub spent_on: Date,
    pub label: String,
    pub category: String,
    pub amount_cents: i64,
}

/// An expense as its team's owner sees it.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(rename_all = "camelCase")]
pub struct ExpenseResponse {
    #[schema(format = "uuid")]
    id: String,
    #[schema(format = "uuid")]
    team_id: String,
    #[schema(format = Date)]
    spent_on: String,
    label: String,
    /// Empty when none.
    category: String,
    amount_cents: i64,
}

/// A create body; a change may give any subset but teamId.
#[derive(ToSchema)]
#[schema(rename_all = "camelCase")]
#[allow(dead_code)] // documents the body; [`parse`] reads it
pub struct ExpenseBody {
    /// Required on create; a team you own.
    #[schema(format = "uuid")]
    team_id: Option<String>,
    /// `YYYY-MM-DD`, from 2000 to 2100.
    #[schema(format = Date, nullable = false)]
    spent_on: Option<String>,
    #[schema(min_length = 1, max_length = 200, nullable = false)]
    label: Option<String>,
    #[schema(max_length = 60, nullable = false)]
    category: Option<String>,
    #[schema(minimum = 0, maximum = 999_999_999_999_i64, nullable = false)]
    amount_cents: Option<i64>,
}

pub fn view(row: &Expense) -> ExpenseResponse {
    ExpenseResponse {
        id: row.id.to_string(),
        team_id: row.team_id.to_string(),
        spent_on: show_day(row.spent_on),
        label: row.label.clone(),
        category: row.category.clone(),
        amount_cents: row.amount_cents,
    }
}

/// A whole expense from body fields (a change's merged over the current row).
pub fn parse(fields: &Map<String, Value>, id: Uuid) -> Result<Expense, Response> {
    let mut messages = Vec::new();
    let team_id = keep(&mut messages, team_id(fields.get("teamId")));
    let spent_on = keep(&mut messages, day("spentOn", fields.get("spentOn")));
    let label = keep(
        &mut messages,
        text("label", fields.get("label"), 1, NAME_MAX_LENGTH),
    );
    let category = keep(
        &mut messages,
        text("category", fields.get("category"), 0, CATEGORY_MAX_LENGTH),
    );
    let amount_cents = keep(
        &mut messages,
        cents("amountCents", fields.get("amountCents")),
    );
    let expense = match (team_id, spent_on, label, category, amount_cents) {
        (Some(team_id), Some(spent_on), Some(label), Some(category), Some(amount_cents)) => {
            Some(Expense {
                id,
                team_id,
                spent_on,
                label,
                category,
                amount_cents,
            })
        }
        _ => None,
    };
    checked(messages, expense)
}

fn expense_not_found() -> Response {
    coded(
        StatusCode::NOT_FOUND,
        "expense_not_found",
        "No such expense on your teams.",
    )
}

pub fn row(row: &PgRow) -> Result<Expense, sqlx::Error> {
    Ok(Expense {
        id: row.try_get("id")?,
        team_id: row.try_get("team_id")?,
        spent_on: row.try_get("spent_on")?,
        label: row.try_get("label")?,
        category: row.try_get("category")?,
        amount_cents: row.try_get("amount_cents")?,
    })
}

/// The team's expenses of the year, latest first.
pub async fn list_rows(
    db: impl PgExecutor<'_>,
    team: Uuid,
    year: i32,
) -> Result<Vec<Expense>, Response> {
    let (start, end) = year_bounds(year)?;
    let rows = sqlx::query(
        "select id, team_id, spent_on, label, category, amount_cents from expense \
         where team_id = $1 and spent_on >= $2 and spent_on < $3 \
         order by spent_on desc, created_at desc, id",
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

/// The team's distinct non-empty categories, every year, sorted.
pub async fn categories(db: impl PgExecutor<'_>, team: Uuid) -> Result<Vec<String>, Response> {
    sqlx::query_scalar(
        "select distinct category from expense where team_id = $1 and category <> '' \
         order by category",
    )
    .bind(team)
    .fetch_all(db)
    .await
    .map_err(database)
}

async fn write(
    db: impl PgExecutor<'_>,
    manager: Uuid,
    expense: &Expense,
) -> Result<Expense, sqlx::Error> {
    let written = sqlx::query(
        "insert into expense (id, team_id, manager_id, spent_on, label, category, amount_cents) \
         values ($1, $2, $3, $4, $5, $6, $7) \
         on conflict (id) do update set manager_id = excluded.manager_id, \
         spent_on = excluded.spent_on, label = excluded.label, category = excluded.category, \
         amount_cents = excluded.amount_cents \
         where expense.team_id = excluded.team_id \
         returning id, team_id, spent_on, label, category, amount_cents",
    )
    .bind(expense.id)
    .bind(expense.team_id)
    .bind(manager)
    .bind(expense.spent_on)
    .bind(&expense.label)
    .bind(&expense.category)
    .bind(expense.amount_cents)
    .fetch_one(db)
    .await?;
    row(&written)
}

#[utoipa::path(
    get,
    path = "/expenses",
    operation_id = "BudgetController_listExpenses",
    tag = "module: budget",
    security(("cookie" = [])),
    params(TeamYearParams),
    responses(
        (status = 200, description = "The team's expenses of the year, latest first.",
            body = [ExpenseResponse]),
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
) -> Result<Json<Vec<ExpenseResponse>>, Response> {
    let (team, year) = team_year(params.team.as_deref(), params.year.as_deref())?;
    owned_team(&core, team).await?;
    let rows = list_rows(db.pool(), team, year).await?;
    Ok(Json(rows.iter().map(view).collect()))
}

#[utoipa::path(
    post,
    path = "/expenses",
    operation_id = "BudgetController_createExpense",
    tag = "module: budget",
    security(("cookie" = [])),
    request_body(content = ExpenseBody, content_type = "application/json"),
    responses(
        (status = 201, description = "The new expense.", body = ExpenseResponse),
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
) -> Result<(StatusCode, Json<ExpenseResponse>), Response> {
    let expense = parse(&create_fields(&fields, &FIELDS)?, Uuid::new_v4())?;
    let mut tx = begin_write(&core, db.pool()).await?;
    owned_team(&core, expense.team_id).await?;
    let row = write(&mut *tx, core.manager_id().0, &expense)
        .await
        .map_err(database)?;
    tx.commit().await.map_err(database)?;
    Ok((StatusCode::CREATED, Json(view(&row))))
}

#[utoipa::path(
    patch,
    path = "/expenses/{id}",
    operation_id = "BudgetController_changeExpense",
    tag = "module: budget",
    security(("cookie" = [])),
    params(("id" = String, Path)),
    request_body(content = ExpenseBody, content_type = "application/json"),
    responses(
        (status = 200, description = "The changed expense.", body = ExpenseResponse),
        (status = 400, description = "A field breaks its rule, or teamId was given."),
        (status = 401, description = "No valid session."),
        (status = 403, description = "Not sent by the app itself, or the account is linked \
            to no person."),
        (status = 404, description = "No such expense on your teams."),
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
) -> Result<Json<ExpenseResponse>, Response> {
    let id = path_uuid(&id).map_err(IntoResponse::into_response)?;
    check_change(&fields, &FIELDS)?;
    let mut tx = begin_write(&core, db.pool()).await?;
    let owned = owned_team_ids(&core).await?;
    let current = sqlx::query(
        "select id, team_id, spent_on, label, category, amount_cents from expense \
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
    .ok_or_else(expense_not_found)?;
    let expense = parse(&changed_fields(&fields, &FIELDS, &view(&current))?, id)?;
    let row = write(&mut *tx, core.manager_id().0, &expense)
        .await
        .map_err(database)?;
    tx.commit().await.map_err(database)?;
    Ok(Json(view(&row)))
}

#[utoipa::path(
    delete,
    path = "/expenses/{id}",
    operation_id = "BudgetController_removeExpense",
    tag = "module: budget",
    security(("cookie" = [])),
    params(("id" = String, Path)),
    responses(
        (status = 204, description = "Deleted."),
        (status = 400, description = "The id is not a UUID."),
        (status = 401, description = "No valid session."),
        (status = 403, description = "Not sent by the app itself, or the account is linked \
            to no person."),
        (status = 404, description = "No such expense on your teams."),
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
    let deleted = sqlx::query("delete from expense where id = $1 and team_id = any($2)")
        .bind(id)
        .bind(&owned)
        .execute(db.pool())
        .await
        .map_err(database)?;
    match deleted.rows_affected() {
        0 => Err(expense_not_found()),
        _ => Ok(StatusCode::NO_CONTENT),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn an_expense_needs_its_fields_and_defaults_its_category() {
        let Value::Object(body) = json!({"teamId": "00000000-0000-4000-8000-000000000000",
            "spentOn": "2027-03-01", "label": "Books", "amountCents": 0})
        else {
            panic!("an object");
        };
        assert_eq!(
            parse(&body, Uuid::nil()).unwrap().category,
            "",
            "no category"
        );
        for (field, broken) in [
            ("teamId", json!(1)),
            ("spentOn", json!("2027-03")),
            ("label", json!("")),
            ("category", json!("x".repeat(61))),
            ("amountCents", json!(-1)),
        ] {
            let mut fields = body.clone();
            fields.insert(field.to_owned(), broken.clone());
            assert!(parse(&fields, Uuid::nil()).is_err(), "{field}: {broken}");
        }
    }
}
