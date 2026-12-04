//! The career path routes (`career-paths.controller.ts`), relative to `/api/modules/career`:
//! the paths and their matrix, shared by the install, so every manager reads and edits them.

use bosco_contract::axum::extract::{Path, State};
use bosco_contract::axum::http::StatusCode;
use bosco_contract::axum::routing::{get, patch, post, put};
use bosco_contract::axum::{Json, Router};
use bosco_contract::http::{JsonFields, path_uuid};
use bosco_contract::{CoreContract, ModuleDatabase};
use uuid::Uuid;

use crate::career_paths::{self, Kind};
use crate::career_paths_dto::{
    CareerCellResponse, CareerCompetencyResponse, CareerLevelResponse, CareerPathResponse,
    CareerPathSummaryResponse, CellBody, CompetencyBody, NameBody, ReorderCompetenciesBody,
    ReorderLevelsBody,
};
use crate::errors::CareerError;
use crate::objectives_routes::TOO_MANY_TWICE;
use crate::one_on_ones_routes::{FORBIDDEN, NO_SESSION, RetryAfter};

const INVALID: &str = "Invalid body or id.";
const PATH_NOT_FOUND: &str = "path_not_found.";
const LEVEL_NOT_FOUND: &str = "path_not_found or level_not_found.";
const COMPETENCY_NOT_FOUND: &str = "path_not_found or competency_not_found.";
const BUSY: &str = "path_busy: another change held the path too long; retry after Retry-After.";

type Answer<T> = Result<T, CareerError>;

pub fn router() -> Router<ModuleDatabase> {
    Router::new()
        .route("/career-paths", get(list).post(create))
        .route(
            "/career-paths/{pathId}",
            get(read).patch(rename).delete(remove),
        )
        .route("/career-paths/{pathId}/levels", post(add_level))
        .route("/career-paths/{pathId}/levels/order", put(reorder_levels))
        .route(
            "/career-paths/{pathId}/levels/{levelId}",
            patch(rename_level).delete(remove_level),
        )
        .route("/career-paths/{pathId}/competencies", post(add_competency))
        .route(
            "/career-paths/{pathId}/competencies/order",
            put(reorder_competencies),
        )
        .route(
            "/career-paths/{pathId}/competencies/{competencyId}",
            patch(rename_competency).delete(remove_competency),
        )
        .route(
            "/career-paths/{pathId}/cells/{levelId}/{competencyId}",
            get(read_cell).put(update_cell),
        )
}

fn uuid(raw: &str) -> Result<Uuid, CareerError> {
    Ok(path_uuid(raw)?)
}

#[utoipa::path(
    get,
    path = "/career-paths",
    operation_id = "CareerPathsController_list",
    tag = "module: career",
    security(("cookie" = [])),
    responses(
        (status = 200, description = "Every path, by name.", body = [CareerPathSummaryResponse]),
        (status = 401, description = NO_SESSION),
        (status = 403, description = FORBIDDEN),
    ),
)]
pub async fn list(
    _core: CoreContract,
    State(db): State<ModuleDatabase>,
) -> Answer<Json<Vec<CareerPathSummaryResponse>>> {
    Ok(Json(career_paths::list(db.pool()).await?))
}

#[utoipa::path(
    post,
    path = "/career-paths",
    operation_id = "CareerPathsController_create",
    tag = "module: career",
    security(("cookie" = [])),
    request_body(content = NameBody, content_type = "application/json"),
    responses(
        (status = 201, description = "Created, empty.", body = CareerPathResponse),
        (status = 400, description = INVALID),
        (status = 401, description = NO_SESSION),
        (status = 403, description = FORBIDDEN),
        (status = 409, description = "too_many_paths."),
        (status = 429, description = TOO_MANY_TWICE, headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
    ),
)]
pub async fn create(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    fields: JsonFields,
) -> Answer<(StatusCode, Json<CareerPathResponse>)> {
    let name = NameBody::parse(&fields)?;
    let created = career_paths::create(&core, db.pool(), &name).await?;
    Ok((StatusCode::CREATED, Json(created)))
}

#[utoipa::path(
    get,
    path = "/career-paths/{pathId}",
    operation_id = "CareerPathsController_read",
    tag = "module: career",
    security(("cookie" = [])),
    params(("pathId" = String, Path, format = "uuid")),
    responses(
        (status = 200, description = "The path and its matrix.", body = CareerPathResponse),
        (status = 400, description = INVALID),
        (status = 401, description = NO_SESSION),
        (status = 403, description = FORBIDDEN),
        (status = 404, description = PATH_NOT_FOUND),
    ),
)]
pub async fn read(
    _core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path(path): Path<String>,
) -> Answer<Json<CareerPathResponse>> {
    Ok(Json(career_paths::read(db.pool(), uuid(&path)?).await?))
}

#[utoipa::path(
    patch,
    path = "/career-paths/{pathId}",
    operation_id = "CareerPathsController_rename",
    tag = "module: career",
    security(("cookie" = [])),
    params(("pathId" = String, Path, format = "uuid")),
    request_body(content = NameBody, content_type = "application/json"),
    responses(
        (status = 204, description = "Renamed."),
        (status = 400, description = INVALID),
        (status = 401, description = NO_SESSION),
        (status = 403, description = FORBIDDEN),
        (status = 404, description = PATH_NOT_FOUND),
        (status = 429, description = TOO_MANY_TWICE, headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
        (status = 503, description = BUSY, headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
    ),
)]
pub async fn rename(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path(path): Path<String>,
    fields: JsonFields,
) -> Answer<StatusCode> {
    let path = uuid(&path)?;
    let name = NameBody::parse(&fields)?;
    career_paths::rename(&core, db.pool(), path, &name).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    delete,
    path = "/career-paths/{pathId}",
    operation_id = "CareerPathsController_remove",
    tag = "module: career",
    security(("cookie" = [])),
    params(("pathId" = String, Path, format = "uuid")),
    responses(
        (status = 204, description = "Removed, with its levels, competencies and cells."),
        (status = 400, description = INVALID),
        (status = 401, description = NO_SESSION),
        (status = 403, description = FORBIDDEN),
        (status = 404, description = PATH_NOT_FOUND),
        (status = 409, description = "path_in_use: people are placed on it, or assessed or \
            training on its competencies."),
        (status = 429, description = TOO_MANY_TWICE, headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
        (status = 503, description = BUSY, headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
    ),
)]
pub async fn remove(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path(path): Path<String>,
) -> Answer<StatusCode> {
    career_paths::remove(&core, db.pool(), uuid(&path)?).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    post,
    path = "/career-paths/{pathId}/levels",
    operation_id = "CareerPathsController_addLevel",
    tag = "module: career",
    security(("cookie" = [])),
    params(("pathId" = String, Path, format = "uuid")),
    request_body(content = NameBody, content_type = "application/json"),
    responses(
        (status = 201, description = "Added as the highest level.", body = CareerLevelResponse),
        (status = 400, description = INVALID),
        (status = 401, description = NO_SESSION),
        (status = 403, description = FORBIDDEN),
        (status = 404, description = PATH_NOT_FOUND),
        (status = 409, description = "too_many_levels."),
        (status = 429, description = TOO_MANY_TWICE, headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
        (status = 503, description = BUSY, headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
    ),
)]
pub async fn add_level(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path(path): Path<String>,
    fields: JsonFields,
) -> Answer<(StatusCode, Json<CareerLevelResponse>)> {
    let path = uuid(&path)?;
    let name = NameBody::parse(&fields)?;
    let added = career_paths::add_level(&core, db.pool(), path, &name).await?;
    Ok((StatusCode::CREATED, Json(added)))
}

#[utoipa::path(
    put,
    path = "/career-paths/{pathId}/levels/order",
    operation_id = "CareerPathsController_reorderLevels",
    tag = "module: career",
    security(("cookie" = [])),
    params(("pathId" = String, Path, format = "uuid")),
    request_body(content = ReorderLevelsBody, content_type = "application/json"),
    responses(
        (status = 204, description = "Reordered."),
        (status = 400, description = INVALID),
        (status = 401, description = NO_SESSION),
        (status = 403, description = FORBIDDEN),
        (status = 404, description = PATH_NOT_FOUND),
        (status = 409, description = "order_changed: the list is not every level once."),
        (status = 429, description = TOO_MANY_TWICE, headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
        (status = 503, description = BUSY, headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
    ),
)]
pub async fn reorder_levels(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path(path): Path<String>,
    fields: JsonFields,
) -> Answer<StatusCode> {
    let path = uuid(&path)?;
    let ids = ReorderLevelsBody::parse(&fields)?;
    career_paths::reorder(&core, db.pool(), Kind::Levels, path, &ids).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    patch,
    path = "/career-paths/{pathId}/levels/{levelId}",
    operation_id = "CareerPathsController_renameLevel",
    tag = "module: career",
    security(("cookie" = [])),
    params(
        ("pathId" = String, Path, format = "uuid"),
        ("levelId" = String, Path, format = "uuid"),
    ),
    request_body(content = NameBody, content_type = "application/json"),
    responses(
        (status = 204, description = "Renamed."),
        (status = 400, description = INVALID),
        (status = 401, description = NO_SESSION),
        (status = 403, description = FORBIDDEN),
        (status = 404, description = LEVEL_NOT_FOUND),
        (status = 429, description = TOO_MANY_TWICE, headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
        (status = 503, description = BUSY, headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
    ),
)]
pub async fn rename_level(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path((path, level)): Path<(String, String)>,
    fields: JsonFields,
) -> Answer<StatusCode> {
    let ids = (uuid(&path)?, uuid(&level)?);
    let name = NameBody::parse(&fields)?;
    career_paths::change(&core, db.pool(), Kind::Levels, ids, &name, "").await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    delete,
    path = "/career-paths/{pathId}/levels/{levelId}",
    operation_id = "CareerPathsController_removeLevel",
    tag = "module: career",
    security(("cookie" = [])),
    params(
        ("pathId" = String, Path, format = "uuid"),
        ("levelId" = String, Path, format = "uuid"),
    ),
    responses(
        (status = 204, description = "Removed, with its cells."),
        (status = 400, description = INVALID),
        (status = 401, description = NO_SESSION),
        (status = 403, description = FORBIDDEN),
        (status = 404, description = LEVEL_NOT_FOUND),
        (status = 409, description = "level_in_use: people are placed at it or aim for it."),
        (status = 429, description = TOO_MANY_TWICE, headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
        (status = 503, description = BUSY, headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
    ),
)]
pub async fn remove_level(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path((path, level)): Path<(String, String)>,
) -> Answer<StatusCode> {
    let (path, level) = (uuid(&path)?, uuid(&level)?);
    career_paths::remove_ordered(&core, db.pool(), Kind::Levels, path, level).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    post,
    path = "/career-paths/{pathId}/competencies",
    operation_id = "CareerPathsController_addCompetency",
    tag = "module: career",
    security(("cookie" = [])),
    params(("pathId" = String, Path, format = "uuid")),
    request_body(content = CompetencyBody, content_type = "application/json"),
    responses(
        (status = 201, description = "Added at the end.", body = CareerCompetencyResponse),
        (status = 400, description = INVALID),
        (status = 401, description = NO_SESSION),
        (status = 403, description = FORBIDDEN),
        (status = 404, description = PATH_NOT_FOUND),
        (status = 409, description = "too_many_competencies."),
        (status = 429, description = TOO_MANY_TWICE, headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
        (status = 503, description = BUSY, headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
    ),
)]
pub async fn add_competency(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path(path): Path<String>,
    fields: JsonFields,
) -> Answer<(StatusCode, Json<CareerCompetencyResponse>)> {
    let path = uuid(&path)?;
    let body = CompetencyBody::parse(&fields)?;
    let added =
        career_paths::add_competency(&core, db.pool(), path, &body.name, &body.hint).await?;
    Ok((StatusCode::CREATED, Json(added)))
}

#[utoipa::path(
    put,
    path = "/career-paths/{pathId}/competencies/order",
    operation_id = "CareerPathsController_reorderCompetencies",
    tag = "module: career",
    security(("cookie" = [])),
    params(("pathId" = String, Path, format = "uuid")),
    request_body(content = ReorderCompetenciesBody, content_type = "application/json"),
    responses(
        (status = 204, description = "Reordered."),
        (status = 400, description = INVALID),
        (status = 401, description = NO_SESSION),
        (status = 403, description = FORBIDDEN),
        (status = 404, description = PATH_NOT_FOUND),
        (status = 409, description = "order_changed: the list is not every competency once."),
        (status = 429, description = TOO_MANY_TWICE, headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
        (status = 503, description = BUSY, headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
    ),
)]
pub async fn reorder_competencies(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path(path): Path<String>,
    fields: JsonFields,
) -> Answer<StatusCode> {
    let path = uuid(&path)?;
    let ids = ReorderCompetenciesBody::parse(&fields)?;
    career_paths::reorder(&core, db.pool(), Kind::Competencies, path, &ids).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    patch,
    path = "/career-paths/{pathId}/competencies/{competencyId}",
    operation_id = "CareerPathsController_renameCompetency",
    tag = "module: career",
    security(("cookie" = [])),
    params(
        ("pathId" = String, Path, format = "uuid"),
        ("competencyId" = String, Path, format = "uuid"),
    ),
    request_body(content = CompetencyBody, content_type = "application/json"),
    responses(
        (status = 204, description = "Renamed; the hint is replaced too."),
        (status = 400, description = INVALID),
        (status = 401, description = NO_SESSION),
        (status = 403, description = FORBIDDEN),
        (status = 404, description = COMPETENCY_NOT_FOUND),
        (status = 429, description = TOO_MANY_TWICE, headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
        (status = 503, description = BUSY, headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
    ),
)]
pub async fn rename_competency(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path((path, competency)): Path<(String, String)>,
    fields: JsonFields,
) -> Answer<StatusCode> {
    let ids = (uuid(&path)?, uuid(&competency)?);
    let body = CompetencyBody::parse(&fields)?;
    let kind = Kind::Competencies;
    career_paths::change(&core, db.pool(), kind, ids, &body.name, &body.hint).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    delete,
    path = "/career-paths/{pathId}/competencies/{competencyId}",
    operation_id = "CareerPathsController_removeCompetency",
    tag = "module: career",
    security(("cookie" = [])),
    params(
        ("pathId" = String, Path, format = "uuid"),
        ("competencyId" = String, Path, format = "uuid"),
    ),
    responses(
        (status = 204, description = "Removed, with its cells."),
        (status = 400, description = INVALID),
        (status = 401, description = NO_SESSION),
        (status = 403, description = FORBIDDEN),
        (status = 404, description = COMPETENCY_NOT_FOUND),
        (status = 409, description = "competency_in_use: assessments, skills to grow or \
            training items name it."),
        (status = 429, description = TOO_MANY_TWICE, headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
        (status = 503, description = BUSY, headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
    ),
)]
pub async fn remove_competency(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path((path, competency)): Path<(String, String)>,
) -> Answer<StatusCode> {
    let (path, competency) = (uuid(&path)?, uuid(&competency)?);
    let kind = Kind::Competencies;
    career_paths::remove_ordered(&core, db.pool(), kind, path, competency).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    get,
    path = "/career-paths/{pathId}/cells/{levelId}/{competencyId}",
    operation_id = "CareerPathsController_readCell",
    tag = "module: career",
    security(("cookie" = [])),
    params(
        ("pathId" = String, Path, format = "uuid"),
        ("levelId" = String, Path, format = "uuid"),
        ("competencyId" = String, Path, format = "uuid"),
    ),
    responses(
        (status = 200, description = "", body = CareerCellResponse),
        (status = 400, description = INVALID),
        (status = 401, description = NO_SESSION),
        (status = 403, description = FORBIDDEN),
        (status = 404, description = "level_not_found, competency_not_found or cell_not_found."),
    ),
)]
pub async fn read_cell(
    _core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path((path, level, competency)): Path<(String, String, String)>,
) -> Answer<Json<CareerCellResponse>> {
    let (path, level, competency) = (uuid(&path)?, uuid(&level)?, uuid(&competency)?);
    Ok(Json(
        career_paths::read_cell(db.pool(), path, level, competency).await?,
    ))
}

#[utoipa::path(
    put,
    path = "/career-paths/{pathId}/cells/{levelId}/{competencyId}",
    operation_id = "CareerPathsController_updateCell",
    tag = "module: career",
    security(("cookie" = [])),
    params(
        ("pathId" = String, Path, format = "uuid"),
        ("levelId" = String, Path, format = "uuid"),
        ("competencyId" = String, Path, format = "uuid"),
    ),
    request_body(content = CellBody, content_type = "application/json"),
    responses(
        (status = 200, description = "Saved, filled in if it was empty.",
            body = CareerCellResponse),
        (status = 400, description = INVALID),
        (status = 401, description = NO_SESSION),
        (status = 403, description = FORBIDDEN),
        (status = 404, description = "path_not_found, level_not_found or competency_not_found."),
        (status = 429, description = TOO_MANY_TWICE, headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
        (status = 503, description = BUSY, headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
    ),
)]
pub async fn update_cell(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path((path, level, competency)): Path<(String, String, String)>,
    fields: JsonFields,
) -> Answer<Json<CareerCellResponse>> {
    let ids = (uuid(&path)?, uuid(&level)?, uuid(&competency)?);
    let body = CellBody::parse(&fields)?;
    let saved = career_paths::update_cell(
        &core,
        db.pool(),
        ids,
        body.expected_level,
        &body.description,
    )
    .await?;
    Ok(Json(saved))
}
