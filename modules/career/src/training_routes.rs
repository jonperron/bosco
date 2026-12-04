//! The training plan routes (`training.controller.ts`), relative to `/api/modules/career`: a
//! person's training items and a team's pool for a year.

use bosco_contract::axum::extract::{Path, State};
use bosco_contract::axum::http::StatusCode;
use bosco_contract::axum::routing::{get, put};
use bosco_contract::axum::{Json, Router};
use bosco_contract::http::{JsonFields, path_uuid};
use bosco_contract::{CoreContract, ModuleDatabase};
use utoipa::ToSchema;
use utoipa::openapi::{ObjectBuilder, Type};
use uuid::Uuid;

use crate::errors::{CareerError, INVALID_YEAR};
use crate::one_on_ones_routes::{FORBIDDEN, NO_SESSION, RetryAfter, TOO_MANY};
use crate::training;
use crate::training_dto::{
    TeamBudgetBody, TeamBudgetResponse, TrainingItemBody, TrainingItemResponse, YEAR_MAX, YEAR_MIN,
};

const ITEM_WRITE_NOT_FOUND: &str = "person_not_managed, training_item_not_found, \
    competency_not_found (the skill), or team_not_found (budgetTeamId is not one of your teams).";
const BAD_ITEM: &str = "Invalid body, or budget_team_required: a cost with no team pool to charge.";
const CHARGE_LOCKED: &str = "training_charge_locked: charged to a team pool that is not yours; \
    cost, status, year and draft stay, and only a planned item may move to one of your teams or \
    be removed.";
const BUDGET_READ: &str =
    "The pool and its totals, computed from the confirmed items charged to it.";
const NOT_YOUR_TEAM: &str = "team_not_found: not one of your teams.";

type Answer<T> = Result<T, CareerError>;

pub fn router() -> Router<ModuleDatabase> {
    Router::new()
        .route(
            "/people/{personId}/training-items",
            get(list_items).post(create_item),
        )
        .route(
            "/people/{personId}/training-items/{id}",
            put(update_item).delete(remove_item),
        )
        .route(
            "/teams/{teamId}/budgets/{year}",
            get(read_budget).put(set_budget),
        )
}

fn uuid(raw: &str) -> Result<Uuid, CareerError> {
    Ok(path_uuid(raw)?)
}

/// The `year` path parameter: an integer in Nest's contract.
pub struct YearParam;

impl utoipa::PartialSchema for YearParam {
    fn schema() -> utoipa::openapi::RefOr<utoipa::openapi::Schema> {
        ObjectBuilder::new()
            .schema_type(Type::Integer)
            .minimum(Some(YEAR_MIN))
            .maximum(Some(YEAR_MAX))
            .into()
    }
}

impl ToSchema for YearParam {}

/// `ParseIntPipe`: `/^-?\d+$/`, else Nest's 400.
fn parse_int(raw: &str) -> Result<i64, CareerError> {
    let digits = raw.strip_prefix('-').unwrap_or(raw);
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        let message = "Validation failed (numeric string is expected)";
        return Err(CareerError::BadRequest(message.to_owned()));
    }
    // Past i64, the number is out of range anyway.
    Ok(raw.parse::<i64>().unwrap_or(i64::MAX))
}

/// The controller's range check, after the body's validation, as Nest runs them.
fn budget_year(year: i64) -> Result<i32, CareerError> {
    if (YEAR_MIN..=YEAR_MAX).contains(&year) {
        i32::try_from(year).map_err(|_| INVALID_YEAR)
    } else {
        Err(INVALID_YEAR)
    }
}

#[utoipa::path(
    get,
    path = "/people/{personId}/training-items",
    operation_id = "TrainingController_listItems",
    tag = "module: career",
    security(("cookie" = [])),
    params(("personId" = String, Path, format = "uuid")),
    responses(
        (status = 200, description = "Latest year first.", body = [TrainingItemResponse]),
        (status = 401, description = NO_SESSION),
        (status = 403, description = FORBIDDEN),
        (status = 404, description = "person_not_managed: not someone you manage now."),
    ),
)]
pub async fn list_items(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path(person): Path<String>,
) -> Answer<Json<Vec<TrainingItemResponse>>> {
    let listed = training::list_items(&core, db.pool(), uuid(&person)?).await?;
    Ok(Json(listed))
}

#[utoipa::path(
    post,
    path = "/people/{personId}/training-items",
    operation_id = "TrainingController_createItem",
    tag = "module: career",
    security(("cookie" = [])),
    params(("personId" = String, Path, format = "uuid")),
    request_body(content = TrainingItemBody, content_type = "application/json"),
    responses(
        (status = 201, description = "Added.", body = TrainingItemResponse),
        (status = 400, description = BAD_ITEM),
        (status = 401, description = NO_SESSION),
        (status = 403, description = FORBIDDEN),
        (status = 404, description = ITEM_WRITE_NOT_FOUND),
        (status = 409, description = "too_many_training_items."),
        (status = 429, description = TOO_MANY, headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
    ),
)]
pub async fn create_item(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path(person): Path<String>,
    fields: JsonFields,
) -> Answer<(StatusCode, Json<TrainingItemResponse>)> {
    let person = uuid(&person)?;
    let body = TrainingItemBody::parse(&fields)?;
    let created = training::create_item(&core, db.pool(), person, &body).await?;
    Ok((StatusCode::CREATED, Json(created)))
}

#[utoipa::path(
    put,
    path = "/people/{personId}/training-items/{id}",
    operation_id = "TrainingController_updateItem",
    tag = "module: career",
    security(("cookie" = [])),
    params(
        ("personId" = String, Path, format = "uuid"),
        ("id" = String, Path, format = "uuid"),
    ),
    request_body(content = TrainingItemBody, content_type = "application/json"),
    responses(
        (status = 200, description = "Every field replaced.", body = TrainingItemResponse),
        (status = 400, description = BAD_ITEM),
        (status = 401, description = NO_SESSION),
        (status = 403, description = FORBIDDEN),
        (status = 404, description = ITEM_WRITE_NOT_FOUND),
        (status = 409, description = CHARGE_LOCKED),
        (status = 429, description = TOO_MANY, headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
    ),
)]
pub async fn update_item(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path((person, id)): Path<(String, String)>,
    fields: JsonFields,
) -> Answer<Json<TrainingItemResponse>> {
    let (person, id) = (uuid(&person)?, uuid(&id)?);
    let body = TrainingItemBody::parse(&fields)?;
    let saved = training::update_item(&core, db.pool(), person, id, &body).await?;
    Ok(Json(saved))
}

#[utoipa::path(
    delete,
    path = "/people/{personId}/training-items/{id}",
    operation_id = "TrainingController_removeItem",
    tag = "module: career",
    security(("cookie" = [])),
    params(
        ("personId" = String, Path, format = "uuid"),
        ("id" = String, Path, format = "uuid"),
    ),
    responses(
        (status = 204, description = "Removed."),
        (status = 401, description = NO_SESSION),
        (status = 403, description = FORBIDDEN),
        (status = 404, description = "person_not_managed, or training_item_not_found."),
        (status = 409, description = CHARGE_LOCKED),
        (status = 429, description = TOO_MANY, headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
    ),
)]
pub async fn remove_item(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path((person, id)): Path<(String, String)>,
) -> Answer<StatusCode> {
    let (person, id) = (uuid(&person)?, uuid(&id)?);
    training::remove_item(&core, db.pool(), person, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    get,
    path = "/teams/{teamId}/budgets/{year}",
    operation_id = "TrainingController_readBudget",
    tag = "module: career",
    security(("cookie" = [])),
    params(
        ("teamId" = String, Path, format = "uuid"),
        ("year" = inline(YearParam), Path),
    ),
    responses(
        (status = 200, description = BUDGET_READ, body = TeamBudgetResponse),
        (status = 400, description = "invalid_year."),
        (status = 401, description = NO_SESSION),
        (status = 403, description = FORBIDDEN),
        (status = 404, description = NOT_YOUR_TEAM),
    ),
)]
pub async fn read_budget(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path((team, year)): Path<(String, String)>,
) -> Answer<Json<TeamBudgetResponse>> {
    let (team, year) = (uuid(&team)?, parse_int(&year)?);
    let read = training::read_budget(&core, db.pool(), team, budget_year(year)?).await?;
    Ok(Json(read))
}

#[utoipa::path(
    put,
    path = "/teams/{teamId}/budgets/{year}",
    operation_id = "TrainingController_setBudget",
    tag = "module: career",
    security(("cookie" = [])),
    params(
        ("teamId" = String, Path, format = "uuid"),
        ("year" = inline(YearParam), Path),
    ),
    request_body(content = TeamBudgetBody, content_type = "application/json"),
    responses(
        (status = 200, description = "Allocated amount saved.", body = TeamBudgetResponse),
        (status = 400, description = "Invalid body, or invalid_year."),
        (status = 401, description = NO_SESSION),
        (status = 403, description = FORBIDDEN),
        (status = 404, description = NOT_YOUR_TEAM),
        (status = 429, description = TOO_MANY, headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
    ),
)]
pub async fn set_budget(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path((team, year)): Path<(String, String)>,
    fields: JsonFields,
) -> Answer<Json<TeamBudgetResponse>> {
    let (team, year) = (uuid(&team)?, parse_int(&year)?);
    let body = TeamBudgetBody::parse(&fields)?;
    let year = budget_year(year)?;
    let saved = training::set_budget(&core, db.pool(), team, year, body.allocated_cents).await?;
    Ok(Json(saved))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn year_follows_parse_int_pipe_then_the_range() {
        assert_eq!(parse_int("2026").ok(), Some(2026), "numeric");
        assert_eq!(parse_int("-5").ok(), Some(-5), "negative");
        for raw in ["soon", "", "-", "20.5", "+2026", " 2026"] {
            assert!(parse_int(raw).is_err(), "not numeric: {raw:?}");
        }
        assert_eq!(budget_year(2000).ok(), Some(2000), "lowest");
        assert_eq!(budget_year(2100).ok(), Some(2100), "highest");
        for year in [1999, 2101, i64::MAX] {
            assert!(budget_year(year).is_err(), "out of range: {year}");
        }
        assert!(
            budget_year(parse_int("99999999999999999999").unwrap()).is_err(),
            "huge"
        );
    }
}
