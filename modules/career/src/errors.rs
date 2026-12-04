//! The module's answers (`*.errors.ts`): stable, untranslated
//! codes the web app translates, in Nest's `{ statusCode, code, message }` body; the contract's
//! crypto errors as `CareerCryptoFilter` answers them; anything else the contract's plain 500.

use bosco_contract::axum::Json;
use bosco_contract::axum::http::StatusCode;
use bosco_contract::axum::http::header::RETRY_AFTER;
use bosco_contract::axum::response::{IntoResponse, Response};
use bosco_contract::http::HttpError;
use bosco_contract::{ContractError, ModuleError};
use serde_json::json;

/// Why a career request is refused.
#[derive(Debug)]
pub enum CareerError {
    /// A coded answer: status, code, message.
    Coded(StatusCode, &'static str, &'static str),
    /// Nest's `BadRequestException(message)`: a query that breaks a rule.
    BadRequest(String),
    Http(HttpError),
    Contract(ContractError),
    Module(ModuleError),
    /// `PathBusyError`: another change held the career path past [`PATH_LOCK_SECONDS`].
    PathBusy,
    /// A people write (import, handover, erasure) held the people lock past
    /// [`PATH_LOCK_SECONDS`]; the core's `people_writes_busy` answer.
    PeopleBusy,
}

/// Seconds to wait for a path lock, and to tell a client to wait before it retries.
pub const PATH_LOCK_SECONDS: u64 = 5;

pub const PERSON_NOT_MANAGED: CareerError = CareerError::Coded(
    StatusCode::NOT_FOUND,
    "person_not_managed",
    "No such person among the people you manage.",
);
pub const ONE_ON_ONE_NOT_FOUND: CareerError = CareerError::Coded(
    StatusCode::NOT_FOUND,
    "one_on_one_not_found",
    "No such 1:1 that you can read.",
);
pub const ITEM_NOT_FOUND: CareerError =
    CareerError::Coded(StatusCode::NOT_FOUND, "item_not_found", "No such item.");
pub const READ_ONLY: CareerError = CareerError::Coded(
    StatusCode::CONFLICT,
    "one_on_one_read_only",
    "This 1:1 is archived, or not yours to change: it can only be read.",
);
pub const AGENDA_CHANGED: CareerError = CareerError::Coded(
    StatusCode::CONFLICT,
    "agenda_changed",
    "The order must list every agenda item of the 1:1 once; reload it.",
);
pub const TOO_MANY_ITEMS: CareerError = CareerError::Coded(
    StatusCode::CONFLICT,
    "too_many_items",
    "This list of the 1:1 is full.",
);
pub const OBJECTIVE_NOT_FOUND: CareerError = CareerError::Coded(
    StatusCode::NOT_FOUND,
    "objective_not_found",
    "No such objective of a person you manage.",
);
pub const ONE_ON_ONE_NOT_LINKABLE: CareerError = CareerError::Coded(
    StatusCode::CONFLICT,
    "one_on_one_not_linkable",
    "Only an active 1:1 of yours with the same person can be linked.",
);
pub const TOO_MANY_KEY_RESULTS: CareerError = CareerError::Coded(
    StatusCode::CONFLICT,
    "too_many_items",
    "This objective has as many key results as it can hold.",
);

const fn not_found(code: &'static str, message: &'static str) -> CareerError {
    CareerError::Coded(StatusCode::NOT_FOUND, code, message)
}

const fn conflict(code: &'static str, message: &'static str) -> CareerError {
    CareerError::Coded(StatusCode::CONFLICT, code, message)
}

// `career-paths.errors.ts`.
pub const PATH_NOT_FOUND: CareerError = not_found("path_not_found", "No such career path.");
pub const LEVEL_NOT_FOUND: CareerError =
    not_found("level_not_found", "No such level in this path.");
pub const COMPETENCY_NOT_FOUND: CareerError =
    not_found("competency_not_found", "No such competency in this path.");
pub const CELL_NOT_FOUND: CareerError = not_found(
    "cell_not_found",
    "This cell of the matrix is not filled in yet.",
);
pub const PATH_IN_USE: CareerError = conflict(
    "path_in_use",
    "People are placed on this path, assessed or training on it.",
);
pub const LEVEL_IN_USE: CareerError = conflict(
    "level_in_use",
    "People are placed at this level, or aim for it.",
);
pub const COMPETENCY_IN_USE: CareerError = conflict(
    "competency_in_use",
    "Assessments, skills to grow or training items name it.",
);
pub const ORDER_CHANGED: CareerError = conflict(
    "order_changed",
    "The order must list every item of the path once; reload it.",
);
pub const TOO_MANY_PATHS: CareerError =
    conflict("too_many_paths", "This install holds the most paths.");
pub const TOO_MANY_LEVELS: CareerError =
    conflict("too_many_levels", "This path holds the most levels.");
pub const TOO_MANY_COMPETENCIES: CareerError = conflict(
    "too_many_competencies",
    "This path holds the most competencies.",
);

// `training-plan.errors.ts`.
pub const PLACEMENT_NOT_FOUND: CareerError = not_found(
    "placement_not_found",
    "This person is not on a career path yet.",
);
pub const ASSESSMENT_NOT_FOUND: CareerError = not_found(
    "assessment_not_found",
    "No assessment of this competency for this person.",
);
pub const SKILL_NOT_FOUND: CareerError = not_found(
    "skill_not_found",
    "This competency is not a skill to grow for this person.",
);
pub const TRAINING_ITEM_NOT_FOUND: CareerError = not_found(
    "training_item_not_found",
    "No such training item for this person.",
);
pub const TEAM_NOT_FOUND: CareerError = not_found("team_not_found", "No such team of yours.");
pub const BUDGET_TEAM_REQUIRED: CareerError = CareerError::Coded(
    StatusCode::BAD_REQUEST,
    "budget_team_required",
    "A cost needs the team pool it is charged to: name one of your teams.",
);
pub const INVALID_YEAR: CareerError = CareerError::Coded(
    StatusCode::BAD_REQUEST,
    "invalid_year",
    "The year is out of range.",
);
pub const TOO_MANY_TRAINING_ITEMS: CareerError = conflict(
    "too_many_training_items",
    "This person's training plan holds the most items.",
);
pub const TRAINING_CHARGE_LOCKED: CareerError = conflict(
    "training_charge_locked",
    "This item is charged to a team pool that is not yours: its cost, status, year and draft \
     stay as they are. A planned item can move to one of your teams; spent money stays.",
);

pub const SKILL_NOT_PICKABLE: CareerError = conflict(
    "skill_not_pickable",
    "Pick only competencies of the path with a positive gap.",
);

/// The manager was erased while their write was in flight: their session is gone too.
pub const MANAGER_GONE: CareerError = CareerError::Coded(
    StatusCode::UNAUTHORIZED,
    "manager_gone",
    "Your account no longer exists.",
);

/// Postgres' SQLSTATE of a database error, if it is one.
pub fn sql_state(error: &sqlx::Error) -> Option<String> {
    match error {
        sqlx::Error::Database(database) => database.code().map(|code| code.into_owned()),
        _ => None,
    }
}

impl IntoResponse for CareerError {
    fn into_response(self) -> Response {
        match self {
            Self::Coded(status, code, message) => coded(status, code, message),
            Self::BadRequest(message) => {
                let body = json!({ "message": message, "error": "Bad Request", "statusCode": 400 });
                (StatusCode::BAD_REQUEST, Json(body)).into_response()
            }
            Self::Http(error) => error.into_response(),
            // The messages are Nest's error classes' (`@bosco/module-sdk`).
            Self::Contract(ContractError::EncryptionNotConfigured) => coded(
                StatusCode::NOT_IMPLEMENTED,
                "encryption_not_configured",
                "Encryption is not configured on this install.",
            ),
            Self::Contract(ContractError::NoManagerKey) => coded(
                StatusCode::CONFLICT,
                "no_manager_key",
                "This manager has no encryption key yet.",
            ),
            // Stored data that does not open with its author's key: moved or tampered.
            Self::Contract(ContractError::NotDecryptable) => coded(
                StatusCode::CONFLICT,
                "one_on_one_unreadable",
                "This 1:1 holds data that does not open: it was moved or altered.",
            ),
            Self::Contract(other) => other.into_response(),
            Self::Module(error) => error.into_response(),
            Self::PathBusy => {
                let body = json!({
                    "statusCode": 503,
                    "code": "path_busy",
                    "message": "Another change to this path is in progress; try again shortly.",
                });
                let retry = [(RETRY_AFTER, PATH_LOCK_SECONDS.to_string())];
                (StatusCode::SERVICE_UNAVAILABLE, retry, Json(body)).into_response()
            }
            Self::PeopleBusy => {
                let body = json!({
                    "statusCode": 503,
                    "code": "people_writes_busy",
                    "message": "Another people write is in progress; try again shortly.",
                });
                let retry = [(RETRY_AFTER, PATH_LOCK_SECONDS.to_string())];
                (StatusCode::SERVICE_UNAVAILABLE, retry, Json(body)).into_response()
            }
        }
    }
}

fn coded(status: StatusCode, code: &str, message: &str) -> Response {
    let body = json!({ "statusCode": status.as_u16(), "code": code, "message": message });
    (status, Json(body)).into_response()
}

impl From<HttpError> for CareerError {
    fn from(error: HttpError) -> Self {
        Self::Http(error)
    }
}

impl From<ContractError> for CareerError {
    fn from(error: ContractError) -> Self {
        Self::Contract(error)
    }
}

impl From<sqlx::Error> for CareerError {
    fn from(error: sqlx::Error) -> Self {
        Self::Module(ModuleError::from(error))
    }
}
