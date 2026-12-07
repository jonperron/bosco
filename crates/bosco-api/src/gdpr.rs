//! `GET /api/people/{id}/export`: the GDPR export of one person (Nest's
//! `PersonExportController`), with each enabled Rust module's section; and
//! `DELETE /api/people/{id}`, the erasure ([`erase`]).

pub mod erase;
pub(crate) mod schema;

use std::sync::Arc;

use axum::extract::rejection::PathRejection;
use axum::extract::{Extension, Path, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_DISPOSITION};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get};
use axum::{Json, Router};

use crate::body::path_uuid;
use crate::error::ApiError;
use crate::session::routes::RetryAfterSeconds;
use crate::session::{AuthState, Manager};
use bosco_contract::people::PeopleError;
use bosco_contract::{
    GdprError, GdprService, GdprSubject, ManagerContext, Module, ModuleDatabase, ModuleError,
    ModuleServices, PersonId, RightsError,
};
use serde_json::{Map, Value};

pub use erase::EraseModules;
pub use schema::PersonExportResponse;

/// The enabled Rust modules, whose export hooks add their sections.
#[derive(Clone)]
pub struct ExportModules {
    services: Arc<ModuleServices>,
    hosted: Arc<Vec<(&'static dyn Module, ModuleDatabase)>>,
}

/// The export route, and the erase route when the modules' erasure is known, on their state.
pub fn router(
    state: AuthState,
    services: Arc<ModuleServices>,
    hosted: Vec<(&'static dyn Module, ModuleDatabase)>,
    erasure: Option<EraseModules>,
) -> Router {
    let modules = ExportModules {
        services,
        hosted: Arc::new(hosted),
    };
    let mut router = Router::new()
        .route("/api/people/{id}/export", get(export))
        .layer(Extension(modules));
    if let Some(erasure) = erasure {
        router = router.route(
            "/api/people/{id}",
            delete(erase::erase).layer(Extension(erasure)),
        );
    }
    router.with_state(state)
}

/// Each enabled module's section, through the contract of the manager exporting (a note they
/// cannot decrypt stays out), in `BOSCO_MODULES` order, as Nest's `PersonExportService`.
async fn module_sections(
    modules: &ExportModules,
    manager: &ManagerContext,
    person: PersonId,
) -> Result<Map<String, Value>, ModuleError> {
    let mut sections = Map::new();
    for (module, db) in modules.hosted.iter() {
        let manifest = module.manifest();
        let core = modules.services.contract(manifest, manager.clone());
        if let Some(section) = module.export(person, &core, db).await? {
            sections.insert(manifest.name.to_owned(), section);
        }
    }
    Ok(sections)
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
        (
            status = 503,
            description = "An erasure of this person, of one of their managers past or \
                present, or of yourself is in progress (code people_writes_busy), or two \
                exports already run (code exports_busy). Retry after Retry-After seconds.",
            headers(("Retry-After" = inline(RetryAfterSeconds), description = "Seconds to wait before retrying.")),
        ),
    ),
)]
pub async fn export(
    // Nest's guards run before its pipes: 401 and 403 come before a 400 for the id.
    Manager(manager): Manager,
    State(state): State<AuthState>,
    Extension(modules): Extension<ExportModules>,
    id: Result<Path<String>, PathRejection>,
) -> Result<impl IntoResponse, Response> {
    let person = match id {
        Ok(Path(id)) => path_uuid(&id).map_err(IntoResponse::into_response)?,
        Err(_) => return Err(ApiError::InvalidId.into_response()),
    };
    let subject = GdprSubject::resolve(&state.rights, &manager, PersonId(person))
        .await
        .map_err(|error| match error {
            RightsError::NotFound => ApiError::from(PeopleError::NotManaged),
            other => other.into(),
        })
        .map_err(|error: ApiError| error.into_response())?;
    // A module's failure stops the export before its audit entry; its answer is the contract's
    // (a plain 500 for most, never the error's text). `ErasureIncomplete` only carries it out of
    // the closure: `module_failure` is read first.
    let mut module_failure = None;
    let failure = &mut module_failure;
    let exported = GdprService::new(state.pool.clone())
        .export(&subject, |call| async move {
            module_sections(&modules, &manager, call.person)
                .await
                .map_err(|error| {
                    *failure = Some(error);
                    GdprError::ErasureIncomplete
                })
        })
        .await;
    if let Some(error) = module_failure {
        return Err(error.into_response());
    }
    let document = exported.map_err(|error| gdpr_error(error).into_response())?;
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
        GdprError::PeopleWritesBusy => ApiError::from(PeopleError::Busy),
        GdprError::ExportsBusy => ApiError::PeopleBusy {
            code: "exports_busy",
            message: error.to_string(),
        },
        GdprError::StillManages
        | GdprError::LocalSelfErasure
        | GdprError::SubjectUnmanaged
        | GdprError::OwnerNoKey
        | GdprError::NoMasterKey
        | GdprError::ErasureIncomplete
        | GdprError::NotDeparted => {
            tracing::error!("gdpr export: unexpected erase-only error {}", error.code());
            ApiError::Internal
        }
        GdprError::ModuleExportTimeout
        | GdprError::Access(_)
        | GdprError::Database(_)
        | GdprError::Key(_) => {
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
        assert_eq!(
            gdpr_error(GdprError::PeopleWritesBusy),
            ApiError::from(PeopleError::Busy),
            "an erasure in progress: 503 people_writes_busy"
        );
        assert!(
            matches!(
                gdpr_error(GdprError::ExportsBusy),
                ApiError::PeopleBusy {
                    code: "exports_busy",
                    ..
                }
            ),
            "export slots full: 503 exports_busy"
        );
        for error in [
            GdprError::StillManages,
            GdprError::NotDeparted,
            GdprError::ModuleExportTimeout,
        ] {
            let name = format!("{error:?}");
            assert_eq!(gdpr_error(error), ApiError::Internal, "{name}");
        }
    }
}
