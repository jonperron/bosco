//! `GET /api/people/{id}/export`: the GDPR export of one person (Nest's
//! `PersonExportController`). The erase route comes with R5's module handover.

pub(crate) mod schema;

use axum::extract::rejection::PathRejection;
use axum::extract::{Path, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_DISPOSITION};
use axum::response::IntoResponse;
use axum::routing::get;
use axum::{Json, Router};

use crate::body::path_uuid;
use crate::error::ApiError;
use crate::session::{AuthState, Manager};
use bosco_contract::people::PeopleError;
use bosco_contract::{GdprError, GdprService, GdprSubject, PersonId, RightsError};
use serde_json::Map;

pub use schema::PersonExportResponse;

/// The export route, on its state.
pub fn router(state: AuthState) -> Router {
    Router::new()
        .route("/api/people/{id}/export", get(export))
        .with_state(state)
}

#[utoipa::path(
    get,
    path = "/api/people/{id}/export",
    operation_id = "PersonExportController_export",
    tag = "PersonExport",
    security(("cookie" = [])),
    params(("id" = String, Path, format = "uuid")),
    responses(
        (
            status = 200,
            description = "GDPR export of a person you manage now, or of yourself, as a JSON \
                file. Encrypted records you cannot decrypt are left out. Each export is written \
                to the audit log.",
            body = PersonExportResponse,
        ),
        (status = 400, description = "Invalid id."),
        (status = 401, description = "No valid session."),
        (
            status = 403,
            description = "Not sent by the app itself, or the account is linked to no person."
        ),
        (status = 404, description = "No such person among the people you manage."),
    ),
)]
pub async fn export(
    // Nest's guards run before its pipes: 401 and 403 come before a 400 for the id.
    Manager(manager): Manager,
    State(state): State<AuthState>,
    id: Result<Path<String>, PathRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let person = match id {
        Ok(Path(id)) => path_uuid(&id)?,
        Err(_) => return Err(ApiError::InvalidId),
    };
    let subject = GdprSubject::resolve(&state.rights, &manager, PersonId(person))
        .await
        .map_err(|error| match error {
            RightsError::NotFound => ApiError::from(PeopleError::NotManaged),
            other => other.into(),
        })?;
    // Module seam: modules are not ported until R5, so no module adds a section yet.
    let document = GdprService::new(state.pool.clone())
        .export(&subject, |_| async { Ok(Map::new()) })
        .await
        .map_err(gdpr_error)?;
    Ok((
        [
            (
                CONTENT_DISPOSITION,
                "attachment; filename=\"bosco-person-export.json\"",
            ),
            (CACHE_CONTROL, "no-store"),
        ],
        Json(document),
    ))
}

/// The export's errors; the erase-only variants cannot come from an export and are logged as
/// unexpected. Only [`GdprError::code`] is logged, never the error, which may quote personal data.
fn gdpr_error(error: GdprError) -> ApiError {
    match error {
        GdprError::NotManaged => ApiError::from(PeopleError::NotManaged),
        GdprError::StillManages
        | GdprError::LocalSelfErasure
        | GdprError::SubjectUnmanaged
        | GdprError::ErasureIncomplete
        | GdprError::PeopleWritesBusy
        | GdprError::NotDeparted => {
            tracing::error!("gdpr export: unexpected erase-only error {}", error.code());
            ApiError::Internal
        }
        GdprError::Access(_) | GdprError::Database(_) => {
            tracing::error!("gdpr export failed: {}", error.code());
            ApiError::Internal
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_gdpr_errors_to_nest_statuses() {
        assert_eq!(
            gdpr_error(GdprError::NotManaged),
            ApiError::NotFoundWith("No such person among the people you manage.".to_owned())
        );
        for error in [
            GdprError::StillManages,
            GdprError::PeopleWritesBusy,
            GdprError::NotDeparted,
        ] {
            let name = format!("{error:?}");
            assert_eq!(gdpr_error(error), ApiError::Internal, "{name}");
        }
    }
}
