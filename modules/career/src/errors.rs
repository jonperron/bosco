//! The module's answers (`one-on-ones.errors.ts`, `objectives.errors.ts`): stable, untranslated
//! codes the web app translates, in Nest's `{ statusCode, code, message }` body; the contract's
//! crypto errors as `CareerCryptoFilter` answers them; anything else the contract's plain 500.

use bosco_contract::axum::Json;
use bosco_contract::axum::http::StatusCode;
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
}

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
