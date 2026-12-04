//! The plan builder routes (`plan-builder.controller.ts`), relative to `/api/modules/career`:
//! a person's gap on a path, and the save of a plan built from it.

use bosco_contract::axum::extract::{Path, Query, State};
use bosco_contract::axum::http::StatusCode;
use bosco_contract::axum::routing::{get, post};
use bosco_contract::axum::{Json, Router};
use bosco_contract::http::{JsonFields, path_uuid};
use bosco_contract::{CoreContract, ModuleDatabase};

use crate::errors::CareerError;
use crate::one_on_ones_routes::{FORBIDDEN, NO_SESSION, RetryAfter, TOO_MANY};
use crate::plan_builder;
use crate::plan_builder_dto::{GapQuery, GapResponse, PlanBody, PlanResponse};

const NOT_FOUND: &str = "person_not_managed, path_not_found, or level_not_found (not in the path).";
const SAVE_NOT_FOUND: &str = "person_not_managed, path_not_found, or level_not_found (not in \
    the path). Or competency_not_found, team_not_found.";
const SAVE_CONFLICT: &str = "skill_not_pickable, no_manager_key, too_many_items (agenda of the \
    next 1:1 full), too_many_training_items, one_on_one_read_only. Nothing is written.";

type Answer<T> = Result<T, CareerError>;

pub fn router() -> Router<ModuleDatabase> {
    Router::new()
        .route("/people/{personId}/plan-builder/gap", get(gap))
        .route("/people/{personId}/plan-builder", post(save))
}

#[utoipa::path(
    get,
    path = "/people/{personId}/plan-builder/gap",
    operation_id = "PlanBuilderController_gap",
    tag = "module: career",
    security(("cookie" = [])),
    params(
        ("personId" = String, Path, format = "uuid"),
        ("pathId" = String, Query, format = "uuid", description = "The career path."),
        ("currentLevelId" = String, Query, format = "uuid",
            description = "A level of the path: where the person is now."),
        ("targetLevelId" = String, Query, format = "uuid", description = "A level of the path: \
            the target, whose expected levels the gaps are measured to."),
    ),
    responses(
        (status = 200, description = "Per competency of the path, the gap.", body = GapResponse),
        (status = 400, description = "Invalid query."),
        (status = 401, description = NO_SESSION),
        (status = 403, description = FORBIDDEN),
        (status = 404, description = NOT_FOUND),
    ),
)]
pub async fn gap(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path(person): Path<String>,
    Query(query): Query<Vec<(String, String)>>,
) -> Answer<Json<GapResponse>> {
    let person = path_uuid(&person)?;
    let query = GapQuery::parse_query(&query)?;
    Ok(Json(
        plan_builder::gap(&core, db.pool(), person, query).await?,
    ))
}

#[utoipa::path(
    post,
    path = "/people/{personId}/plan-builder",
    operation_id = "PlanBuilderController_save",
    tag = "module: career",
    security(("cookie" = [])),
    params(("personId" = String, Path, format = "uuid")),
    request_body(content = PlanBody, content_type = "application/json"),
    responses(
        (status = 201, description = "Draft skills and training items saved, one agenda item \
            added to the next 1:1.", body = PlanResponse),
        (status = 400, description = "Invalid body, or budget_team_required."),
        (status = 401, description = NO_SESSION),
        (status = 403, description = FORBIDDEN),
        (status = 404, description = SAVE_NOT_FOUND),
        (status = 409, description = SAVE_CONFLICT),
        (status = 429, description = TOO_MANY, headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
        (status = 501, description = "encryption_not_configured."),
    ),
)]
pub async fn save(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path(person): Path<String>,
    fields: JsonFields,
) -> Answer<(StatusCode, Json<PlanResponse>)> {
    let person = path_uuid(&person)?;
    let body = PlanBody::parse(&fields)?;
    let saved = plan_builder::save(&core, db.pool(), person, body).await?;
    Ok((StatusCode::CREATED, Json(saved)))
}
