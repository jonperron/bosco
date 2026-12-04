//! The career section of a person's profile (`profile.controller.ts`, `profile.service.ts`,
//! `profile.dto.ts`). It stores nothing: it counts what the other routes list, so every number
//! traces back to a list the manager can open.

use bosco_contract::axum::Json;
use bosco_contract::axum::Router;
use bosco_contract::axum::extract::{Path, State};
use bosco_contract::axum::routing::get;
use bosco_contract::http::path_uuid;
use bosco_contract::{CoreContract, ModuleDatabase, PersonId};
use serde::Serialize;
use sqlx::Row;
use utoipa::ToSchema;
use utoipa::openapi::{ObjectBuilder, Type};

use crate::errors::{CareerError, PERSON_NOT_MANAGED};
use crate::one_on_ones;
use crate::one_on_ones_routes::{FORBIDDEN, NO_SESSION};

/// The newest history lines served; the objectives route lists every one by year.
pub const HISTORY_MAX: i64 = 50;

pub fn router() -> Router<ModuleDatabase> {
    Router::new().route("/people/{personId}/profile", get(read))
}

fn count(description: &'static str) -> ObjectBuilder {
    ObjectBuilder::new()
        .schema_type(Type::Number)
        .description(Some(description))
}

fn one_on_ones_count() -> ObjectBuilder {
    count("The 1:1s you can read, as the 1:1s list shows.")
}

fn objectives_count() -> ObjectBuilder {
    count("Objectives of every year.")
}

fn training_items_count() -> ObjectBuilder {
    count("Training items of every year, drafts included.")
}

fn year_schema() -> ObjectBuilder {
    count("The objective year.")
}

fn kind_schema() -> ObjectBuilder {
    ObjectBuilder::new()
        .schema_type(Type::String)
        .enum_values(Some(["objective_done"]))
}

// How many records the module keeps about the person; each one is listed by its own route.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(rename_all = "camelCase")]
pub struct ProfileCountsResponse {
    #[schema(schema_with = one_on_ones_count)]
    one_on_ones: usize,
    #[schema(schema_with = objectives_count)]
    objectives: i64,
    #[schema(schema_with = training_items_count)]
    training_items: i64,
}

#[derive(Serialize, ToSchema)]
pub struct HistoryLineResponse {
    #[schema(schema_with = kind_schema)]
    kind: &'static str,
    /// The day it happened.
    #[schema(format = Date)]
    on: String,
    /// The objective title.
    title: String,
    #[schema(schema_with = year_schema)]
    year: i32,
}

#[derive(Serialize, ToSchema)]
pub struct CareerProfileResponse {
    counts: ProfileCountsResponse,
    /// Newest first, at most the 50 newest lines.
    history: Vec<HistoryLineResponse>,
}

#[utoipa::path(
    get,
    path = "/people/{personId}/profile",
    operation_id = "ProfileController_read",
    tag = "module: career",
    security(("cookie" = [])),
    params(("personId" = String, Path, format = "uuid")),
    responses(
        (
            status = 200,
            description = "Counts of their career records and the objectives they completed.",
            body = CareerProfileResponse,
        ),
        (status = 400, description = "Invalid id."),
        (status = 401, description = NO_SESSION),
        (status = 403, description = FORBIDDEN),
        (status = 404, description = "person_not_managed: not someone you manage now."),
    ),
)]
pub async fn read(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path(person): Path<String>,
) -> Result<Json<CareerProfileResponse>, CareerError> {
    let person = path_uuid(&person)?;
    if core.find_person(PersonId(person)).await?.is_none() {
        return Err(PERSON_NOT_MANAGED);
    }
    let pool = db.pool();
    // One query at a time, as the other routes of the module run theirs.
    let one_on_ones = one_on_ones::list(&core, pool, person).await?.len();
    let objectives: i64 = sqlx::query_scalar("select count(*) from objective where person_id = $1")
        .bind(person)
        .fetch_one(pool)
        .await?;
    let training_items: i64 =
        sqlx::query_scalar("select count(*) from training_item where person_id = $1")
            .bind(person)
            .fetch_one(pool)
            .await?;
    let done = sqlx::query(
        "select closed_on::text as closed_on, title, year from objective \
         where person_id = $1 and status = 'done' and closed_on is not null \
         order by closed_on desc, title limit $2",
    )
    .bind(person)
    .bind(HISTORY_MAX)
    .fetch_all(pool)
    .await?;
    let history = done
        .iter()
        .map(|line| {
            Ok(HistoryLineResponse {
                kind: "objective_done",
                on: line.try_get("closed_on")?,
                title: line.try_get("title")?,
                year: line.try_get("year")?,
            })
        })
        .collect::<Result<_, sqlx::Error>>()?;
    Ok(Json(CareerProfileResponse {
        counts: ProfileCountsResponse {
            one_on_ones,
            objectives,
            training_items,
        },
        history,
    }))
}
