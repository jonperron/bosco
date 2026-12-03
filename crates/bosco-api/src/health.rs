//! `GET /api/health`: a port of `apps/api/src/health/`.

use std::time::Instant;

use axum::Json;
use axum::extract::State;
use serde::Serialize;
use utoipa::ToSchema;
use utoipa::openapi::{Object, ObjectBuilder, Type};

/// Process state the health route reports.
#[derive(Clone)]
pub struct HealthState {
    pub version: &'static str,
    pub started: Instant,
}

// Always `ok` while the process answers. Plain comments on the schema types: utoipa would
// turn doc comments into descriptions the Nest contract does not carry.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
#[schema(example = "ok")]
pub enum HealthStatus {
    Ok,
}

// Typed payload of the health route; the OpenAPI contract leans on it.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HealthResponse {
    #[schema(inline)]
    pub status: HealthStatus,
    // Version of the API package.
    #[schema(example = "0.0.1")]
    pub version: &'static str,
    // Seconds since the process started, floored.
    #[schema(schema_with = uptime_seconds_schema)]
    pub uptime_seconds: u64,
}

/// A plain `number`, without the `format` utoipa derives for Rust number types.
fn uptime_seconds_schema() -> Object {
    #[allow(deprecated)] // `example`: what the Nest contract carries, not 3.1's `examples`
    ObjectBuilder::new()
        .schema_type(Type::Number)
        .example(Some(42.into()))
        .build()
}

#[utoipa::path(
    get,
    path = "/api/health",
    operation_id = "HealthController_getHealth",
    tag = "Health",
    responses((status = 200, description = "", body = HealthResponse)),
)]
pub async fn get_health(State(state): State<HealthState>) -> Json<HealthResponse> {
    Json(HealthResponse {
        status: HealthStatus::Ok,
        version: state.version,
        uptime_seconds: state.started.elapsed().as_secs(),
    })
}
