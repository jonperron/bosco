//! `DELETE /api/people/{id}`: the GDPR erasure of one person (Nest's `PersonEraseController`
//! and `PersonEraseService.erase`): the 1:1 note handover, every module's erase hook, then the
//! core rows, under the people lock.

use std::sync::Arc;

use axum::extract::rejection::PathRejection;
use axum::extract::{Extension, Path, State};
use axum::http::StatusCode;
use axum::http::header::SET_COOKIE;
use axum::response::{IntoResponse, Response};

use crate::body::path_uuid;
use crate::error::ApiError;
use crate::session::routes::{CLEARED_SESSION_COOKIE, RetryAfterSeconds};
use crate::session::{AuthState, Manager};
use bosco_contract::people::PeopleError;
use bosco_contract::{
    ErasureModules, GdprError, GdprService, GdprSubject, ManagerKeys, NO_MASTER_KEY, PersonId,
    RightsError,
};

pub const STILL_MANAGES: &str = "This person still manages someone: hand them over first.";
pub const ERASURE_INCOMPLETE: &str =
    "A module could not erase its data; nothing of the core was deleted. Retry the erasure.";
pub const SUBJECT_UNMANAGED: &str =
    "A person this manager wrote 1:1 notes about has no manager: attach or erase them first.";
pub const OWNER_NO_KEY: &str =
    "A manager who would receive these 1:1 notes has no encryption key yet: they create it first.";
pub const LOCAL_SELF_ERASURE: &str =
    "Local mode: the implicit manager cannot erase themselves; nothing was deleted.";

/// What the erase route runs: the modules' erasure and the keys of the note handover.
#[derive(Clone)]
pub struct EraseModules {
    pub modules: Arc<ErasureModules>,
    pub keys: Arc<ManagerKeys>,
}

#[utoipa::path(
    delete,
    path = "/api/people/{id}",
    operation_id = "PersonEraseController_erase",
    tag = "PersonErase",
    security(("cookie" = [])),
    params(("id" = String, Path, format = "uuid")),
    responses(
        (
            status = 204,
            description = "GDPR erasure of a person you manage now, or of yourself (Google mode \
                only): every row about them, in the core and in every module, enabled or not, is \
                deleted; the audit log keeps an erase entry. The 1:1 notes they wrote as a \
                manager are not deleted: re-encrypted for the current manager of each person \
                they are about, and kept archived. Erasing yourself ends all your sessions and \
                signs you out.",
        ),
        (status = 400, description = "Invalid id."),
        (status = 401, description = "No valid session."),
        (
            status = 403,
            description = "Not sent by the app itself, or the account is linked to no person."
        ),
        (status = 404, description = "No such person among the people you manage."),
        (
            status = 409,
            description = "This person still manages someone: hand them over first. Code \
                still_manages. Or A person this manager wrote 1:1 notes about has no manager: \
                attach or erase them first. Code notes_subject_unmanaged. Or A manager who would \
                receive these 1:1 notes has no encryption key yet: they create it first. Code \
                notes_owner_no_key. Or Local mode: the implicit manager cannot erase \
                themselves; nothing was deleted. Code local_self_erasure.",
        ),
        (
            status = 429,
            description = "Too many writes from your account; retry after Retry-After seconds.",
            headers(("Retry-After" = inline(RetryAfterSeconds), description = "Seconds to wait before retrying.")),
        ),
        (status = 501, description = "Encryption is not configured: set BOSCO_MASTER_KEY_FILE."),
        (
            status = 503,
            description = "A module could not erase its data; nothing of the core was deleted. \
                Retry the erasure. Code erasure_incomplete. Or another people write, or a \
                GDPR export showing this person, is in progress: code people_writes_busy, retry \
                after Retry-After seconds.",
            headers(("Retry-After" = inline(RetryAfterSeconds), description = "Seconds to wait before retrying.")),
        ),
    ),
)]
pub async fn erase(
    // Nest's guards run before its pipes: 401, 403 and 429 come before a 400 for the id.
    Manager(manager): Manager,
    State(state): State<AuthState>,
    Extension(erasure): Extension<EraseModules>,
    id: Result<Path<String>, PathRejection>,
) -> Result<Response, Response> {
    let person = match id {
        Ok(Path(id)) => PersonId(path_uuid(&id).map_err(IntoResponse::into_response)?),
        Err(_) => return Err(ApiError::InvalidId.into_response()),
    };
    let myself = person == manager.person_id();
    let subject = GdprSubject::resolve(&state.rights, &manager, person)
        .await
        .map_err(|error| match error {
            RightsError::NotFound => ApiError::from(PeopleError::NotManaged),
            other => other.into(),
        })
        .map_err(IntoResponse::into_response)?;
    // The app's own rights service: in local mode it refuses the local manager (#100).
    let EraseModules { modules, keys } = erasure;
    bosco_core::erase_person(
        &GdprService::new(state.pool.clone()),
        &state.rights,
        subject,
        |step| async move { modules.erase(step, &keys).await },
    )
    .await
    .map_err(|error| erase_error(error).into_response())?;
    // The account and its sessions are gone: drop the dead cookie too.
    if myself {
        return Ok((
            StatusCode::NO_CONTENT,
            [(SET_COOKIE, CLEARED_SESSION_COOKIE)],
        )
            .into_response());
    }
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// Nest's answer for each erasure error. Only [`GdprError::code`] is logged, never the error,
/// which may quote personal data.
fn erase_error(error: GdprError) -> ApiError {
    let refused = |status, code, message| ApiError::Refused {
        status,
        code,
        message,
    };
    match error {
        GdprError::NotManaged => ApiError::from(PeopleError::NotManaged),
        GdprError::StillManages => refused(StatusCode::CONFLICT, "still_manages", STILL_MANAGES),
        GdprError::LocalSelfErasure => refused(
            StatusCode::CONFLICT,
            "local_self_erasure",
            LOCAL_SELF_ERASURE,
        ),
        GdprError::SubjectUnmanaged => refused(
            StatusCode::CONFLICT,
            "notes_subject_unmanaged",
            SUBJECT_UNMANAGED,
        ),
        GdprError::OwnerNoKey => refused(StatusCode::CONFLICT, "notes_owner_no_key", OWNER_NO_KEY),
        GdprError::NoMasterKey => ApiError::NotImplemented(NO_MASTER_KEY.to_owned()),
        GdprError::ErasureIncomplete => refused(
            StatusCode::SERVICE_UNAVAILABLE,
            "erasure_incomplete",
            ERASURE_INCOMPLETE,
        ),
        GdprError::PeopleWritesBusy => ApiError::from(PeopleError::Busy),
        GdprError::NotDeparted | GdprError::ModuleExportTimeout | GdprError::ExportsBusy => {
            tracing::error!(
                "gdpr erase: unexpected retention- or export-only error {}",
                error.code()
            );
            ApiError::Internal
        }
        GdprError::Access(_) | GdprError::Database(_) | GdprError::Key(_) => {
            tracing::error!("gdpr erase failed: {}", error.code());
            ApiError::Internal
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_erasure_errors_to_nest_statuses() {
        let cases = [
            (
                GdprError::StillManages,
                StatusCode::CONFLICT,
                "still_manages",
            ),
            (
                GdprError::LocalSelfErasure,
                StatusCode::CONFLICT,
                "local_self_erasure",
            ),
            (
                GdprError::SubjectUnmanaged,
                StatusCode::CONFLICT,
                "notes_subject_unmanaged",
            ),
            (
                GdprError::OwnerNoKey,
                StatusCode::CONFLICT,
                "notes_owner_no_key",
            ),
            (
                GdprError::ErasureIncomplete,
                StatusCode::SERVICE_UNAVAILABLE,
                "erasure_incomplete",
            ),
        ];
        for (error, status, code) in cases {
            match erase_error(error) {
                ApiError::Refused {
                    status: got,
                    code: got_code,
                    ..
                } => assert_eq!((got, got_code), (status, code), "{code}"),
                other => panic!("{code}: {other:?}"),
            }
        }
        assert_eq!(
            erase_error(GdprError::NoMasterKey),
            ApiError::NotImplemented(NO_MASTER_KEY.to_owned())
        );
        assert_eq!(
            erase_error(GdprError::NotManaged),
            ApiError::NotFoundWith("No such person among the people you manage.".to_owned())
        );
        assert_eq!(erase_error(GdprError::NotDeparted), ApiError::Internal);
    }
}
