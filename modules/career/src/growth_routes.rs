//! The growth routes (`growth.controller.ts`), relative to `/api/modules/career`: a person's
//! placement on a career path, assessments and skills to grow.

use bosco_contract::axum::extract::{Path, State};
use bosco_contract::axum::http::StatusCode;
use bosco_contract::axum::routing::{get, put};
use bosco_contract::axum::{Json, Router};
use bosco_contract::http::{JsonFields, path_uuid};
use bosco_contract::{CoreContract, ModuleDatabase};
use uuid::Uuid;

use crate::errors::CareerError;
use crate::growth::{self, PerCompetency};
use crate::growth_dto::{
    AssessmentBody, AssessmentResponse, PlacementBody, PlacementResponse, SkillBody, SkillResponse,
};
use crate::one_on_ones_routes::{FORBIDDEN, NO_SESSION, RetryAfter, TOO_MANY};

const INVALID: &str = "Invalid body.";
const NOT_MANAGED: &str = "person_not_managed: not someone you manage now.";
const PLACEMENT_MISSING: &str = "person_not_managed, or placement_not_found.";
const NOT_FOUND: &str = "person_not_managed, or the named row (code in the body) does not exist.";

type Answer<T> = Result<T, CareerError>;

pub fn router() -> Router<ModuleDatabase> {
    Router::new()
        .route(
            "/people/{personId}/placement",
            get(read_placement)
                .put(set_placement)
                .delete(remove_placement),
        )
        .route("/people/{personId}/assessments", get(list_assessments))
        .route(
            "/people/{personId}/assessments/{competencyId}",
            put(set_assessment).delete(remove_assessment),
        )
        .route("/people/{personId}/skills", get(list_skills))
        .route(
            "/people/{personId}/skills/{competencyId}",
            put(set_skill).delete(remove_skill),
        )
}

fn uuid(raw: &str) -> Result<Uuid, CareerError> {
    Ok(path_uuid(raw)?)
}

#[utoipa::path(
    get,
    path = "/people/{personId}/placement",
    operation_id = "GrowthController_readPlacement",
    tag = "module: career",
    security(("cookie" = [])),
    params(("personId" = String, Path, format = "uuid")),
    responses(
        (status = 200, description = "Their path, level and goal.", body = PlacementResponse),
        (status = 401, description = NO_SESSION),
        (status = 403, description = FORBIDDEN),
        (status = 404, description = PLACEMENT_MISSING),
    ),
)]
pub async fn read_placement(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path(person): Path<String>,
) -> Answer<Json<PlacementResponse>> {
    let read = growth::read_placement(&core, db.pool(), uuid(&person)?).await?;
    Ok(Json(read))
}

#[utoipa::path(
    put,
    path = "/people/{personId}/placement",
    operation_id = "GrowthController_setPlacement",
    tag = "module: career",
    security(("cookie" = [])),
    params(("personId" = String, Path, format = "uuid")),
    request_body(content = PlacementBody, content_type = "application/json"),
    responses(
        (status = 200, description = "Saved.", body = PlacementResponse),
        (status = 400, description = INVALID),
        (status = 401, description = NO_SESSION),
        (status = 403, description = FORBIDDEN),
        (status = 404, description = "person_not_managed, path_not_found, or level_not_found \
            (not in the path)."),
        (status = 429, description = TOO_MANY, headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
    ),
)]
pub async fn set_placement(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path(person): Path<String>,
    fields: JsonFields,
) -> Answer<Json<PlacementResponse>> {
    let person = uuid(&person)?;
    let body = PlacementBody::parse(&fields)?;
    Ok(Json(
        growth::set_placement(&core, db.pool(), person, &body).await?,
    ))
}

#[utoipa::path(
    delete,
    path = "/people/{personId}/placement",
    operation_id = "GrowthController_removePlacement",
    tag = "module: career",
    security(("cookie" = [])),
    params(("personId" = String, Path, format = "uuid")),
    responses(
        (status = 204, description = "Taken off the path."),
        (status = 401, description = NO_SESSION),
        (status = 403, description = FORBIDDEN),
        (status = 404, description = PLACEMENT_MISSING),
        (status = 429, description = TOO_MANY, headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
    ),
)]
pub async fn remove_placement(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path(person): Path<String>,
) -> Answer<StatusCode> {
    growth::remove_placement(&core, db.pool(), uuid(&person)?).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    get,
    path = "/people/{personId}/assessments",
    operation_id = "GrowthController_listAssessments",
    tag = "module: career",
    security(("cookie" = [])),
    params(("personId" = String, Path, format = "uuid")),
    responses(
        (status = 200, description = "One per assessed competency.",
            body = [AssessmentResponse]),
        (status = 401, description = NO_SESSION),
        (status = 403, description = FORBIDDEN),
        (status = 404, description = NOT_MANAGED),
    ),
)]
pub async fn list_assessments(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path(person): Path<String>,
) -> Answer<Json<Vec<AssessmentResponse>>> {
    let listed = growth::list_assessments(&core, db.pool(), uuid(&person)?).await?;
    Ok(Json(listed))
}

#[utoipa::path(
    put,
    path = "/people/{personId}/assessments/{competencyId}",
    operation_id = "GrowthController_setAssessment",
    tag = "module: career",
    security(("cookie" = [])),
    params(
        ("personId" = String, Path, format = "uuid"),
        ("competencyId" = String, Path, format = "uuid"),
    ),
    request_body(content = AssessmentBody, content_type = "application/json"),
    responses(
        (status = 200, description = "Saved, replacing the last one.", body = AssessmentResponse),
        (status = 400, description = INVALID),
        (status = 401, description = NO_SESSION),
        (status = 403, description = FORBIDDEN),
        (status = 404, description = NOT_FOUND),
        (status = 429, description = TOO_MANY, headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
    ),
)]
pub async fn set_assessment(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path((person, competency)): Path<(String, String)>,
    fields: JsonFields,
) -> Answer<Json<AssessmentResponse>> {
    let (person, competency) = (uuid(&person)?, uuid(&competency)?);
    let body = AssessmentBody::parse(&fields)?;
    let saved = growth::set_assessment(&core, db.pool(), person, competency, &body).await?;
    Ok(Json(saved))
}

#[utoipa::path(
    delete,
    path = "/people/{personId}/assessments/{competencyId}",
    operation_id = "GrowthController_removeAssessment",
    tag = "module: career",
    security(("cookie" = [])),
    params(
        ("personId" = String, Path, format = "uuid"),
        ("competencyId" = String, Path, format = "uuid"),
    ),
    responses(
        (status = 204, description = "Removed."),
        (status = 401, description = NO_SESSION),
        (status = 403, description = FORBIDDEN),
        (status = 404, description = NOT_FOUND),
        (status = 429, description = TOO_MANY, headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
    ),
)]
pub async fn remove_assessment(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path((person, competency)): Path<(String, String)>,
) -> Answer<StatusCode> {
    let (person, competency) = (uuid(&person)?, uuid(&competency)?);
    let table = PerCompetency::Assessment;
    growth::remove(&core, db.pool(), table, person, competency).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    get,
    path = "/people/{personId}/skills",
    operation_id = "GrowthController_listSkills",
    tag = "module: career",
    security(("cookie" = [])),
    params(("personId" = String, Path, format = "uuid")),
    responses(
        (status = 200, description = "Skills to grow, now and target level.",
            body = [SkillResponse]),
        (status = 401, description = NO_SESSION),
        (status = 403, description = FORBIDDEN),
        (status = 404, description = NOT_MANAGED),
    ),
)]
pub async fn list_skills(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path(person): Path<String>,
) -> Answer<Json<Vec<SkillResponse>>> {
    Ok(Json(
        growth::list_skills(&core, db.pool(), uuid(&person)?).await?,
    ))
}

#[utoipa::path(
    put,
    path = "/people/{personId}/skills/{competencyId}",
    operation_id = "GrowthController_setSkill",
    tag = "module: career",
    security(("cookie" = [])),
    params(
        ("personId" = String, Path, format = "uuid"),
        ("competencyId" = String, Path, format = "uuid"),
    ),
    request_body(content = SkillBody, content_type = "application/json"),
    responses(
        (status = 200, description = "Saved.", body = SkillResponse),
        (status = 400, description = INVALID),
        (status = 401, description = NO_SESSION),
        (status = 403, description = FORBIDDEN),
        (status = 404, description = NOT_FOUND),
        (status = 429, description = TOO_MANY, headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
    ),
)]
pub async fn set_skill(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path((person, competency)): Path<(String, String)>,
    fields: JsonFields,
) -> Answer<Json<SkillResponse>> {
    let (person, competency) = (uuid(&person)?, uuid(&competency)?);
    let body = SkillBody::parse(&fields)?;
    let saved = growth::set_skill(&core, db.pool(), person, competency, &body).await?;
    Ok(Json(saved))
}

#[utoipa::path(
    delete,
    path = "/people/{personId}/skills/{competencyId}",
    operation_id = "GrowthController_removeSkill",
    tag = "module: career",
    security(("cookie" = [])),
    params(
        ("personId" = String, Path, format = "uuid"),
        ("competencyId" = String, Path, format = "uuid"),
    ),
    responses(
        (status = 204, description = "Removed."),
        (status = 401, description = NO_SESSION),
        (status = 403, description = FORBIDDEN),
        (status = 404, description = NOT_FOUND),
        (status = 429, description = TOO_MANY, headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
    ),
)]
pub async fn remove_skill(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path((person, competency)): Path<(String, String)>,
) -> Answer<StatusCode> {
    let (person, competency) = (uuid(&person)?, uuid(&competency)?);
    growth::remove(&core, db.pool(), PerCompetency::Skill, person, competency).await?;
    Ok(StatusCode::NO_CONTENT)
}
