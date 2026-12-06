//! Licences: seats at a unit cost, billed monthly or yearly, with an optional renewal date. The
//! licences line sums the yearly cost of the year's licences; the renewal window feeds the home
//! page.

use bosco_contract::axum::Json;
use bosco_contract::axum::extract::{Path, Query, State};
use bosco_contract::axum::http::StatusCode;
use bosco_contract::axum::response::{IntoResponse, Response};
use bosco_contract::http::{JsonFields, path_uuid};
use bosco_contract::{CoreContract, ModuleDatabase};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sqlx::postgres::PgRow;
use sqlx::{PgExecutor, Row};
use time::Date;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

#[allow(unused_imports)] // utoipa's path macro names it
use crate::common::RetryAfter;
use crate::common::{
    NAME_MAX_LENGTH, begin_write, cents, changed_fields, check_change, checked, choice, coded,
    create_fields, database, day, integer, invalid, keep, owned_team, owned_team_ids, parse_day,
    show_day, team_id, team_year, text, year,
};

const FIELDS: [&str; 8] = [
    "teamId",
    "year",
    "name",
    "vendor",
    "seats",
    "unitCostCents",
    "billing",
    "renewsOn",
];
const BILLINGS: [&str; 2] = ["monthly", "yearly"];
pub const MAX_SEATS: i32 = 100_000;
/// The longest renewal window, in days, both ends included.
pub const MAX_WINDOW_DAYS: i64 = 366;

/// A stored licence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Licence {
    pub id: Uuid,
    pub team_id: Uuid,
    pub year: i32,
    pub name: String,
    pub vendor: String,
    pub seats: i32,
    pub unit_cost_cents: i64,
    pub billing: String,
    pub renews_on: Option<Date>,
}

impl Licence {
    /// Seats times the unit cost, times 12 when billed monthly; saturates rather than wraps.
    pub fn yearly_cost_cents(&self) -> i64 {
        let months = if self.billing == "monthly" { 12 } else { 1 };
        self.unit_cost_cents
            .saturating_mul(i64::from(self.seats))
            .saturating_mul(months)
    }
}

/// A licence as its team's owner sees it.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(rename_all = "camelCase")]
pub struct LicenceResponse {
    #[schema(format = "uuid")]
    id: String,
    #[schema(format = "uuid")]
    team_id: String,
    year: i32,
    name: String,
    vendor: String,
    seats: i32,
    unit_cost_cents: i64,
    #[schema(value_type = String, pattern = "^(monthly|yearly)$")]
    billing: String,
    /// `YYYY-MM-DD`, or null.
    #[schema(format = Date)]
    renews_on: Option<String>,
    /// Seats times the unit cost, times 12 when billed monthly.
    yearly_cost_cents: i64,
}

/// A create body; a change may give any subset but teamId. Null clears renewsOn.
#[derive(ToSchema)]
#[schema(rename_all = "camelCase")]
#[allow(dead_code)] // documents the body; [`parse`] reads it
pub struct LicenceBody {
    /// Required on create; a team you own.
    #[schema(format = "uuid")]
    team_id: Option<String>,
    #[schema(minimum = 2000, maximum = 2100, nullable = false)]
    year: Option<i32>,
    #[schema(min_length = 1, max_length = 200, nullable = false)]
    name: Option<String>,
    #[schema(max_length = 200, nullable = false)]
    vendor: Option<String>,
    #[schema(minimum = 1, maximum = 100_000, nullable = false)]
    seats: Option<i32>,
    #[schema(minimum = 0, maximum = 999_999_999_999_i64, nullable = false)]
    unit_cost_cents: Option<i64>,
    #[schema(pattern = "^(monthly|yearly)$", nullable = false)]
    billing: Option<String>,
    #[schema(format = Date)]
    renews_on: Option<String>,
}

#[derive(Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query, rename_all = "camelCase")]
pub struct LicenceParams {
    /// A team you own (with `year`).
    #[param(format = "uuid")]
    team: Option<String>,
    /// From 2000 to 2100 (with `team`).
    #[param(value_type = Option<i32>, minimum = 2000, maximum = 2100)]
    year: Option<String>,
    /// First renewal day, `YYYY-MM-DD` (with `renewingTo`; instead of team and year).
    #[param(format = Date)]
    renewing_from: Option<String>,
    /// Last renewal day, included, at most 366 days on.
    #[param(format = Date)]
    renewing_to: Option<String>,
}

pub fn view(row: &Licence) -> LicenceResponse {
    LicenceResponse {
        id: row.id.to_string(),
        team_id: row.team_id.to_string(),
        year: row.year,
        name: row.name.clone(),
        vendor: row.vendor.clone(),
        seats: row.seats,
        unit_cost_cents: row.unit_cost_cents,
        billing: row.billing.clone(),
        renews_on: row.renews_on.map(show_day),
        yearly_cost_cents: row.yearly_cost_cents(),
    }
}

/// A whole licence from body fields (a change's merged over the current row).
pub fn parse(fields: &Map<String, Value>, id: Uuid) -> Result<Licence, Response> {
    let mut messages = Vec::new();
    let team_id = keep(&mut messages, team_id(fields.get("teamId")));
    let year = keep(&mut messages, year(fields.get("year")));
    let name = keep(
        &mut messages,
        text("name", fields.get("name"), 1, NAME_MAX_LENGTH),
    );
    let vendor = keep(
        &mut messages,
        text("vendor", fields.get("vendor"), 0, NAME_MAX_LENGTH),
    );
    let seats = keep(
        &mut messages,
        integer("seats", fields.get("seats"), 1, MAX_SEATS),
    );
    let unit_cost_cents = keep(
        &mut messages,
        cents("unitCostCents", fields.get("unitCostCents")),
    );
    let billing = keep(
        &mut messages,
        choice("billing", fields.get("billing"), &BILLINGS),
    );
    let renews_on = match fields.get("renewsOn") {
        None | Some(Value::Null) => Some(None),
        value => keep(&mut messages, day("renewsOn", value)).map(Some),
    };
    let licence = match (
        team_id,
        year,
        name,
        vendor,
        seats,
        unit_cost_cents,
        billing,
        renews_on,
    ) {
        (
            Some(team_id),
            Some(year),
            Some(name),
            Some(vendor),
            Some(seats),
            Some(unit_cost_cents),
            Some(billing),
            Some(renews_on),
        ) => Some(Licence {
            id,
            team_id,
            year,
            name,
            vendor,
            seats,
            unit_cost_cents,
            billing,
            renews_on,
        }),
        _ => None,
    };
    checked(messages, licence)
}

/// The renewal window's days, both included, at most [`MAX_WINDOW_DAYS`] days.
pub fn window(from: &str, to: &str) -> Result<(Date, Date), Response> {
    match (parse_day(from), parse_day(to)) {
        (Some(start), Some(end))
            if start <= end && (end - start).whole_days() < MAX_WINDOW_DAYS =>
        {
            Ok((start, end))
        }
        (Some(_), Some(_)) => Err(invalid(
            "renewingTo must be on or after renewingFrom, at most 366 days counting both",
        )),
        _ => Err(invalid(
            "renewingFrom and renewingTo must be dates, YYYY-MM-DD",
        )),
    }
}

fn licence_not_found() -> Response {
    coded(
        StatusCode::NOT_FOUND,
        "licence_not_found",
        "No such licence on your teams.",
    )
}

macro_rules! columns {
    () => {
        "id, team_id, year, name, vendor, seats, unit_cost_cents, billing, renews_on"
    };
}

pub fn row(row: &PgRow) -> Result<Licence, sqlx::Error> {
    Ok(Licence {
        id: row.try_get("id")?,
        team_id: row.try_get("team_id")?,
        year: row.try_get("year")?,
        name: row.try_get("name")?,
        vendor: row.try_get("vendor")?,
        seats: row.try_get("seats")?,
        unit_cost_cents: row.try_get("unit_cost_cents")?,
        billing: row.try_get("billing")?,
        renews_on: row.try_get("renews_on")?,
    })
}

fn rows(rows: &[PgRow]) -> Result<Vec<Licence>, Response> {
    rows.iter()
        .map(row)
        .collect::<Result<_, _>>()
        .map_err(database)
}

/// The team's licences of the year, by renewal date (undated last) then name.
pub async fn list_rows(
    db: impl PgExecutor<'_>,
    team: Uuid,
    year: i32,
) -> Result<Vec<Licence>, Response> {
    let found = sqlx::query(concat!(
        "select ",
        columns!(),
        " from licence where team_id = $1 and year = $2 order by renews_on, name, id"
    ))
    .bind(team)
    .bind(year)
    .fetch_all(db)
    .await
    .map_err(database)?;
    rows(&found)
}

async fn write(
    db: impl PgExecutor<'_>,
    manager: Uuid,
    licence: &Licence,
) -> Result<Licence, sqlx::Error> {
    let written = sqlx::query(concat!(
        "insert into licence (id, team_id, manager_id, year, name, vendor, seats, \
         unit_cost_cents, billing, renews_on) values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10) \
         on conflict (id) do update set manager_id = excluded.manager_id, \
         year = excluded.year, name = excluded.name, vendor = excluded.vendor, \
         seats = excluded.seats, unit_cost_cents = excluded.unit_cost_cents, \
         billing = excluded.billing, renews_on = excluded.renews_on \
         where licence.team_id = excluded.team_id returning ",
        columns!()
    ))
    .bind(licence.id)
    .bind(licence.team_id)
    .bind(manager)
    .bind(licence.year)
    .bind(&licence.name)
    .bind(&licence.vendor)
    .bind(licence.seats)
    .bind(licence.unit_cost_cents)
    .bind(&licence.billing)
    .bind(licence.renews_on)
    .fetch_one(db)
    .await?;
    row(&written)
}

#[utoipa::path(
    get,
    path = "/licences",
    operation_id = "BudgetController_listLicences",
    tag = "module: budget",
    security(("cookie" = [])),
    params(LicenceParams),
    responses(
        (status = 200, description = "The team's licences of the year, or every licence of \
            your teams renewing in the window; by renewal date, then name.",
            body = [LicenceResponse]),
        (status = 400, description = "Give team and year, or renewingFrom and renewingTo \
            (at most 366 days)."),
        (status = 401, description = "No valid session."),
        (status = 403, description = "Not sent by the app itself, or the account is linked \
            to no person."),
        (status = 404, description = "team_not_found: not one of your teams."),
    ),
)]
pub async fn list(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Query(params): Query<LicenceParams>,
) -> Result<Json<Vec<LicenceResponse>>, Response> {
    let found = match (&params.renewing_from, &params.renewing_to) {
        (None, None) => {
            let (team, year) = team_year(params.team.as_deref(), params.year.as_deref())?;
            owned_team(&core, team).await?;
            list_rows(db.pool(), team, year).await?
        }
        (Some(from), Some(to)) if params.team.is_none() && params.year.is_none() => {
            let (start, end) = window(from, to)?;
            let owned = owned_team_ids(&core).await?;
            let found = sqlx::query(concat!(
                "select ",
                columns!(),
                " from licence where team_id = any($1) and renews_on between $2 and $3 \
                 order by renews_on, name, id"
            ))
            .bind(&owned)
            .bind(start)
            .bind(end)
            .fetch_all(db.pool())
            .await
            .map_err(database)?;
            rows(&found)?
        }
        _ => {
            return Err(invalid(
                "give team and year, or renewingFrom and renewingTo",
            ));
        }
    };
    Ok(Json(found.iter().map(view).collect()))
}

#[utoipa::path(
    post,
    path = "/licences",
    operation_id = "BudgetController_createLicence",
    tag = "module: budget",
    security(("cookie" = [])),
    request_body(content = LicenceBody, content_type = "application/json"),
    responses(
        (status = 201, description = "The new licence.", body = LicenceResponse),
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
) -> Result<(StatusCode, Json<LicenceResponse>), Response> {
    let licence = parse(&create_fields(&fields, &FIELDS)?, Uuid::new_v4())?;
    let mut tx = begin_write(&core, db.pool()).await?;
    owned_team(&core, licence.team_id).await?;
    let row = write(&mut *tx, core.manager_id().0, &licence)
        .await
        .map_err(database)?;
    tx.commit().await.map_err(database)?;
    Ok((StatusCode::CREATED, Json(view(&row))))
}

#[utoipa::path(
    patch,
    path = "/licences/{id}",
    operation_id = "BudgetController_changeLicence",
    tag = "module: budget",
    security(("cookie" = [])),
    params(("id" = String, Path)),
    request_body(content = LicenceBody, content_type = "application/json"),
    responses(
        (status = 200, description = "The changed licence.", body = LicenceResponse),
        (status = 400, description = "A field breaks its rule, or teamId was given."),
        (status = 401, description = "No valid session."),
        (status = 403, description = "Not sent by the app itself, or the account is linked \
            to no person."),
        (status = 404, description = "No such licence on your teams."),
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
) -> Result<Json<LicenceResponse>, Response> {
    let id = path_uuid(&id).map_err(IntoResponse::into_response)?;
    check_change(&fields, &FIELDS)?;
    let mut tx = begin_write(&core, db.pool()).await?;
    let owned = owned_team_ids(&core).await?;
    let current = sqlx::query(concat!(
        "select ",
        columns!(),
        " from licence where id = $1 and team_id = any($2) for update"
    ))
    .bind(id)
    .bind(&owned)
    .fetch_optional(&mut *tx)
    .await
    .map_err(database)?
    .as_ref()
    .map(row)
    .transpose()
    .map_err(database)?
    .ok_or_else(licence_not_found)?;
    let licence = parse(&changed_fields(&fields, &FIELDS, &view(&current))?, id)?;
    let row = write(&mut *tx, core.manager_id().0, &licence)
        .await
        .map_err(database)?;
    tx.commit().await.map_err(database)?;
    Ok(Json(view(&row)))
}

#[utoipa::path(
    delete,
    path = "/licences/{id}",
    operation_id = "BudgetController_removeLicence",
    tag = "module: budget",
    security(("cookie" = [])),
    params(("id" = String, Path)),
    responses(
        (status = 204, description = "Deleted."),
        (status = 400, description = "The id is not a UUID."),
        (status = 401, description = "No valid session."),
        (status = 403, description = "Not sent by the app itself, or the account is linked \
            to no person."),
        (status = 404, description = "No such licence on your teams."),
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
    let deleted = sqlx::query("delete from licence where id = $1 and team_id = any($2)")
        .bind(id)
        .bind(&owned)
        .execute(db.pool())
        .await
        .map_err(database)?;
    match deleted.rows_affected() {
        0 => Err(licence_not_found()),
        _ => Ok(StatusCode::NO_CONTENT),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn body() -> Map<String, Value> {
        match json!({"teamId": "00000000-0000-4000-8000-000000000000", "year": 2027,
            "name": "Editor", "seats": 10, "unitCostCents": 1_500, "billing": "monthly"})
        {
            Value::Object(map) => map,
            _ => Map::new(),
        }
    }

    #[test]
    fn a_licence_needs_its_fields_and_defaults_its_vendor_and_renewal() {
        let licence = parse(&body(), Uuid::nil()).unwrap();
        assert_eq!(
            (licence.vendor.as_str(), licence.renews_on),
            ("", None),
            "defaults"
        );
        for (field, broken) in [
            ("teamId", json!(null)),
            ("year", json!(1999)),
            ("name", json!(" ")),
            ("vendor", json!("x".repeat(201))),
            ("seats", json!(0)),
            ("unitCostCents", json!(1_000_000_000_000_i64)),
            ("billing", json!("weekly")),
            ("renewsOn", json!("2027-02-30")),
        ] {
            let mut fields = body();
            fields.insert(field.to_owned(), broken.clone());
            assert!(parse(&fields, Uuid::nil()).is_err(), "{field}: {broken}");
        }
    }

    #[test]
    fn the_yearly_cost_counts_twelve_months_for_monthly_billing() {
        let mut licence = parse(&body(), Uuid::nil()).unwrap();
        assert_eq!(licence.yearly_cost_cents(), 180_000, "10 x 1500 x 12");
        licence.billing = "yearly".into();
        assert_eq!(licence.yearly_cost_cents(), 15_000, "10 x 1500");
        licence.unit_cost_cents = i64::MAX;
        assert_eq!(licence.yearly_cost_cents(), i64::MAX, "saturates");
    }

    #[test]
    fn the_renewal_window_spans_at_most_366_days() {
        assert!(window("2027-01-01", "2027-01-31").is_ok(), "a month");
        assert!(
            window("2028-01-01", "2028-12-31").is_ok(),
            "a leap year, 366 days"
        );
        assert!(window("2027-01-01", "2028-01-01").is_ok(), "366 days");
        assert!(window("2027-01-01", "2028-01-02").is_err(), "367 days");
        assert!(window("2027-02-01", "2027-01-01").is_err(), "backwards");
        assert!(window("2027-1-1", "2027-01-31").is_err(), "not a date");
    }
}
