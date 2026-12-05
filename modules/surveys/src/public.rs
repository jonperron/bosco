//! The answer page's routes, relative to `/api/public/modules/surveys`: no session, no
//! [`bosco_contract::CoreContract`]. The token travels in the POST body, never in a path or a
//! query string; an unknown, malformed, used or closed token, and a body without one, all get
//! the same 404.

use bosco_contract::axum::Router;
use bosco_contract::axum::body::Bytes;
use bosco_contract::axum::extract::State;
use bosco_contract::axum::http::StatusCode;
use bosco_contract::axum::response::{IntoResponse, Json, Response};
use bosco_contract::axum::routing::post;
use bosco_contract::http::HttpError;
use bosco_contract::{ModuleDatabase, PublicTokenHash};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::Row;
use utoipa::{OpenApi, ToSchema};
use uuid::Uuid;

use crate::model::{Language, Question, check_answers};
use crate::routes::{RetryAfter, database};
use crate::store::{self, taking_answers};

/// The public part of the OpenAPI document, nested under `/api/public/modules/surveys`.
#[derive(OpenApi)]
#[openapi(paths(form, answer))]
pub struct SurveysPublicApi;

pub fn router(db: ModuleDatabase) -> Router {
    Router::new()
        .route("/form", post(form))
        .route("/answers", post(answer))
        .with_state(db)
}

/// The token from the link's fragment.
#[derive(Deserialize, ToSchema)]
pub struct TokenBody {
    #[schema(min_length = 43, max_length = 43)]
    token: String,
}

/// The token and one answer per question, in order: 1 to 5 for a scale, the option's index for
/// a choice, a text (up to 2000 characters), or null to leave a question out.
#[derive(Deserialize, ToSchema)]
pub struct AnswerBody {
    #[schema(min_length = 43, max_length = 43)]
    token: String,
    #[schema(value_type = Vec<AnswerValue>)]
    answers: Value,
}

/// One answer: an integer (a scale value or a choice index), a text, or null.
pub struct AnswerValue;

impl utoipa::PartialSchema for AnswerValue {
    fn schema() -> utoipa::openapi::RefOr<utoipa::openapi::Schema> {
        use utoipa::openapi::{ObjectBuilder, Type, schema::SchemaType};
        ObjectBuilder::new()
            .schema_type(SchemaType::from_iter([
                Type::Integer,
                Type::String,
                Type::Null,
            ]))
            .into()
    }
}

impl ToSchema for AnswerValue {}

/// What the answer page shows.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(rename_all = "camelCase")]
pub struct PublicForm {
    title: String,
    language: Language,
    questions: Vec<Question>,
    /// Last day answers are taken, `YYYY-MM-DD`.
    closes_on: Option<String>,
}

fn hash_of(token: &str) -> Result<PublicTokenHash, Response> {
    PublicTokenHash::of_link(token).ok_or_else(|| HttpError::NotFound.into_response())
}

#[utoipa::path(
    post,
    path = "/form",
    operation_id = "SurveysPublic_form",
    tag = "module: surveys (public)",
    request_body(content = TokenBody, content_type = "application/json"),
    responses(
        (status = 200, description = "The survey to answer.", body = PublicForm),
        (status = 403, description = "Not sent by the app's own page."),
        (status = 404, description = "No survey to answer with this link."),
        (status = 429, description = "Too many requests from your address.",
            headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
    ),
)]
async fn form(State(db): State<ModuleDatabase>, body: Bytes) -> Result<Json<PublicForm>, Response> {
    let TokenBody { token } =
        serde_json::from_slice(&body).map_err(|_| HttpError::NotFound.into_response())?;
    let hash = hash_of(&token)?;
    let row = sqlx::query(concat!(
        "select s.title, s.language, s.questions::text as questions, \
         s.closes_on::text as closes_on \
         from recipient r join survey s on s.id = r.survey_id \
         where r.token_hash = $1 and r.answered_at is null and ",
        taking_answers!()
    ))
    .bind(hash.as_bytes().as_slice())
    .fetch_optional(db.pool())
    .await
    .map_err(database)?
    .ok_or_else(|| HttpError::NotFound.into_response())?;
    let read = || -> Result<PublicForm, sqlx::Error> {
        let language: String = row.try_get("language")?;
        Ok(PublicForm {
            title: row.try_get("title")?,
            language: Language::parse(&language).unwrap_or(Language::En),
            questions: store::decode(row.try_get::<&str, _>("questions")?)?,
            closes_on: row.try_get("closes_on")?,
        })
    };
    read().map(Json).map_err(database)
}

#[utoipa::path(
    post,
    path = "/answers",
    operation_id = "SurveysPublic_answer",
    tag = "module: surveys (public)",
    request_body(content = AnswerBody, content_type = "application/json"),
    responses(
        (status = 204, description = "Answered; the link no longer works."),
        (status = 400, description = "An answer does not fit its question."),
        (status = 403, description = "Not sent by the app's own page."),
        (status = 404, description = "No survey to answer with this link."),
        (status = 429, description = "Too many requests from your address.",
            headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
        (status = 503, description = "The survey is busy; retry.",
            headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
    ),
)]
async fn answer(State(db): State<ModuleDatabase>, body: Bytes) -> Result<StatusCode, Response> {
    let AnswerBody { token, answers } =
        serde_json::from_slice(&body).map_err(|_| HttpError::NotFound.into_response())?;
    let hash = hash_of(&token)?;
    let mut tx = db.pool().begin().await.map_err(database)?;
    // Bounded: a mail job holds these rows while it talks to the mail server.
    for bound in [
        "set local lock_timeout = '5s'",
        "set local statement_timeout = '10s'",
    ] {
        sqlx::query(bound)
            .execute(&mut *tx)
            .await
            .map_err(database)?;
    }
    // The survey row first, share-locked, as the routes and jobs lock it before its recipients:
    // no deadlock with a deletion or a close, which then wait for this answer (or it for them).
    sqlx::query(
        "select 1 from survey s join recipient r on r.survey_id = s.id where r.token_hash = $1 \
         for share of s",
    )
    .bind(hash.as_bytes().as_slice())
    .fetch_optional(&mut *tx)
    .await
    .map_err(database)?;
    // Locked: a concurrent answer with the same token waits, then finds it used (404).
    let row = sqlx::query(concat!(
        "select r.id, s.id as survey_id, s.questions::text as questions \
         from recipient r join survey s on s.id = r.survey_id \
         where r.token_hash = $1 and r.answered_at is null and ",
        taking_answers!(),
        " for update of r"
    ))
    .bind(hash.as_bytes().as_slice())
    .fetch_optional(&mut *tx)
    .await
    .map_err(database)?
    .ok_or_else(|| HttpError::NotFound.into_response())?;
    let recipient: Uuid = row.try_get("id").map_err(database)?;
    let survey: Uuid = row.try_get("survey_id").map_err(database)?;
    let questions: Vec<Question> = row
        .try_get::<&str, _>("questions")
        .map_err(database)
        .and_then(|text| store::decode(text).map_err(database))?;
    let answers = check_answers(&questions, &answers)
        .map_err(|messages| HttpError::InvalidBody(messages).into_response())?;
    // The token is spent and forgotten; the answer row keeps no link back to this row.
    sqlx::query("update recipient set answered_at = now(), token_hash = null where id = $1")
        .bind(recipient)
        .execute(&mut *tx)
        .await
        .map_err(database)?;
    store::insert_answer(&mut tx, survey, &answers)
        .await
        .map_err(database)?;
    tx.commit().await.map_err(database)?;
    Ok(StatusCode::NO_CONTENT)
}
