//! The survey routes, relative to `/api/modules/surveys`; the core mounts them behind its
//! session, origin, write-limit and manager checks. Only the author sees a survey: another
//! manager's answers 404, like a missing one. The author sees counts, never who answered.

use std::collections::HashSet;

use bosco_contract::axum::body::Bytes;
use bosco_contract::axum::extract::{DefaultBodyLimit, Path, State};
use bosco_contract::axum::http::StatusCode;
use bosco_contract::axum::http::header::RETRY_AFTER;
use bosco_contract::axum::response::{IntoResponse, Response};
use bosco_contract::axum::routing::{get, post};
use bosco_contract::axum::{Json, Router};
use bosco_contract::http::{HttpError, JSON_BODY_LIMIT, path_uuid};
use bosco_contract::{CoreContract, JsTime, ManagerHold, ModuleDatabase, ModuleError};
use serde::Serialize;
use serde_json::json;
use sqlx::{PgPool, Postgres, Transaction};
use time::{Duration, OffsetDateTime};
use utoipa::{OpenApi, ToSchema};
use uuid::Uuid;

use crate::jobs;
use crate::model::{Language, MAX_RECIPIENTS, MIN_RECIPIENTS, Question, SurveyBody};
use crate::results::{QuestionResult, results};
use crate::store::{self, SurveyRow};

/// The module's part of the OpenAPI document, nested under `/api/modules/surveys`.
#[derive(OpenApi)]
#[openapi(paths(list, create, read, replace, remove, open, close, remind))]
pub struct SurveysApi;

pub fn router(db: ModuleDatabase) -> Router {
    Router::new()
        .route("/surveys", get(list).post(create))
        .route("/surveys/{id}", get(read).put(replace).delete(remove))
        .route("/surveys/{id}/open", post(open))
        .route("/surveys/{id}/close", post(close))
        .route("/surveys/{id}/reminders", post(remind))
        .layer(DefaultBodyLimit::max(JSON_BODY_LIMIT))
        .with_state(db)
}

/// How many were asked, sent the link, answered; never who.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(rename_all = "camelCase")]
pub struct Counts {
    recipients: i64,
    sent: i64,
    answered: i64,
    missing: i64,
}

/// A survey as its author sees it.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(rename_all = "camelCase")]
pub struct SurveyResponse {
    #[schema(format = "uuid")]
    id: String,
    title: String,
    language: Language,
    questions: Vec<Question>,
    /// Last day answers are taken, `YYYY-MM-DD`, included.
    closes_on: Option<String>,
    /// `draft`, `open` or `closed` (by hand or once the closing day has passed).
    state: String,
    #[schema(value_type = Option<String>, format = DateTime)]
    opened_at: Option<JsTime>,
    #[schema(value_type = Option<String>, format = DateTime)]
    closed_at: Option<JsTime>,
    #[schema(value_type = Option<String>, format = DateTime)]
    reminded_at: Option<JsTime>,
    /// Open, someone has not answered, and no reminder in the last 24 hours.
    can_remind: bool,
    #[schema(value_type = String, format = DateTime)]
    created_at: JsTime,
    counts: Counts,
    /// The people asked (the read of one survey only; empty in the list).
    #[schema(value_type = Vec<String>)]
    person_ids: Vec<String>,
    /// Per question, in order; null in the list, until the survey is closed, and below 5
    /// answers.
    results: Option<Vec<QuestionResult>>,
}

fn view(
    row: SurveyRow,
    person_ids: Vec<Uuid>,
    results: Option<Vec<QuestionResult>>,
) -> SurveyResponse {
    let missing = row.recipients - row.answered;
    let quiet = row
        .reminded_at
        .is_none_or(|at| at + Duration::hours(24) <= OffsetDateTime::now_utc());
    SurveyResponse {
        id: row.id.to_string(),
        can_remind: row.state == "open" && missing > 0 && quiet,
        title: row.title,
        language: row.language,
        questions: row.questions,
        closes_on: row.closes_on,
        state: row.state,
        opened_at: row.opened_at.map(JsTime),
        closed_at: row.closed_at.map(JsTime),
        reminded_at: row.reminded_at.map(JsTime),
        created_at: JsTime(row.created_at),
        counts: Counts {
            recipients: row.recipients,
            sent: row.sent,
            answered: row.answered,
            missing,
        },
        person_ids: person_ids.iter().map(Uuid::to_string).collect(),
        results,
    }
}

fn coded(status: StatusCode, code: &str, message: &str) -> Response {
    let body = json!({ "statusCode": status.as_u16(), "code": code, "message": message });
    (status, Json(body)).into_response()
}

fn survey_not_found() -> Response {
    coded(
        StatusCode::NOT_FOUND,
        "survey_not_found",
        "No such survey of yours.",
    )
}

/// A lock or statement bound that ran out answers 503 with `Retry-After`, not a 500.
pub(crate) fn database(error: sqlx::Error) -> Response {
    let timed_out = error
        .as_database_error()
        .and_then(|error| error.code())
        .is_some_and(|code| code == "55P03" || code == "57014");
    if timed_out {
        let body = json!({
            "statusCode": 503,
            "code": "survey_busy",
            "message": "The survey is busy; try again shortly.",
        });
        let retry = [(RETRY_AFTER, PEOPLE_LOCK_SECONDS.to_string())];
        return (StatusCode::SERVICE_UNAVAILABLE, retry, Json(body)).into_response();
    }
    ModuleError::from(error).into_response()
}

fn parse_body(bytes: &Bytes) -> Result<SurveyBody, Response> {
    let body: SurveyBody = serde_json::from_slice(bytes)
        .map_err(|error| HttpError::InvalidBody(vec![error.to_string()]).into_response())?;
    let messages = body.check();
    if messages.is_empty() {
        Ok(body)
    } else {
        Err(HttpError::InvalidBody(messages).into_response())
    }
}

/// 422 above [`MAX_RECIPIENTS`] people, each counted once.
fn check_recipient_cap(body: &SurveyBody) -> Result<(), Response> {
    if body.recipients().len() > MAX_RECIPIENTS {
        return Err(coded(
            StatusCode::UNPROCESSABLE_ENTITY,
            "too_many_recipients",
            "Pick at most 100 people to ask.",
        ));
    }
    Ok(())
}

/// Seconds a write waits for the people lock, and tells a client to wait before it retries.
const PEOPLE_LOCK_SECONDS: u64 = 5;

/// A write transaction no erasure can outlive: it holds the core's people lock shared, so
/// neither the author's nor a recipient's erasure commits while it runs. 401 once the manager
/// is erased, 503 while a people write holds the lock.
async fn begin_write(
    core: &CoreContract,
    db: &PgPool,
) -> Result<Transaction<'static, Postgres>, Response> {
    let mut tx = db.begin().await.map_err(database)?;
    // The lock wait answers 503 first; the statement bound stays above it.
    for bound in [
        "set local lock_timeout = '5s'",
        "set local statement_timeout = '10s'",
    ] {
        sqlx::query(bound)
            .execute(&mut *tx)
            .await
            .map_err(database)?;
    }
    match core
        .hold_manager(&mut tx)
        .await
        .map_err(IntoResponse::into_response)?
    {
        ManagerHold::Held => Ok(tx),
        ManagerHold::Gone => Err(coded(
            StatusCode::UNAUTHORIZED,
            "manager_gone",
            "Your account no longer exists.",
        )),
        ManagerHold::Busy => {
            let body = json!({
                "statusCode": 503,
                "code": "people_writes_busy",
                "message": "Another people write is in progress; try again shortly.",
            });
            let retry = [(RETRY_AFTER, PEOPLE_LOCK_SECONDS.to_string())];
            Err((StatusCode::SERVICE_UNAVAILABLE, retry, Json(body)).into_response())
        }
    }
}

/// Every person must be one the author manages now; checked under the people lock.
async fn check_people(core: &CoreContract, people: &[Uuid]) -> Result<(), Response> {
    let managed: HashSet<Uuid> = core
        .people()
        .await
        .map_err(IntoResponse::into_response)?
        .into_iter()
        .map(|person| person.id.0)
        .collect();
    if people.iter().all(|person| managed.contains(person)) {
        Ok(())
    } else {
        Err(coded(
            StatusCode::NOT_FOUND,
            "person_not_managed",
            "Someone in personIds is not a person you manage.",
        ))
    }
}

/// Locks the author's survey and checks it is in `state`.
async fn lock_in(
    tx: &mut Transaction<'static, Postgres>,
    core: &CoreContract,
    id: Uuid,
    state: &str,
) -> Result<store::LockedSurvey, Response> {
    let locked = store::lock(tx, core.manager_id().0, id)
        .await
        .map_err(database)?
        .ok_or_else(survey_not_found)?;
    if locked.state == state {
        return Ok(locked);
    }
    Err(match state {
        "draft" => coded(
            StatusCode::CONFLICT,
            "survey_not_draft",
            "The survey is no longer a draft.",
        ),
        _ => coded(
            StatusCode::CONFLICT,
            "survey_not_open",
            "The survey is not open.",
        ),
    })
}

/// The survey with its recipients and results (once closed with 5 answers), read after a
/// commit. A closed survey is locked first: an answer that passed the closing-day check holds
/// the row share-locked, so the read waits for it and no answer lands after the first read.
async fn detail(db: &PgPool, author: Uuid, id: Uuid) -> Result<SurveyResponse, Response> {
    let mut tx = db.begin().await.map_err(database)?;
    for bound in [
        "set local lock_timeout = '5s'",
        "set local statement_timeout = '10s'",
    ] {
        sqlx::query(bound)
            .execute(&mut *tx)
            .await
            .map_err(database)?;
    }
    let mut row = store::find(&mut *tx, author, id)
        .await
        .map_err(database)?
        .ok_or_else(survey_not_found)?;
    let closed = row.state == "closed";
    if closed {
        // Closed never reopens, and the lock keeps new answers out: the reads below agree.
        store::lock(&mut tx, author, id)
            .await
            .map_err(database)?
            .ok_or_else(survey_not_found)?;
        row = store::find(&mut *tx, author, id)
            .await
            .map_err(database)?
            .ok_or_else(survey_not_found)?;
    }
    let people = store::recipients(&mut *tx, id).await.map_err(database)?;
    // Closed only: live results would show one answer as the change between two reads.
    let answers = if closed {
        store::answers(&mut *tx, id).await.map_err(database)?
    } else {
        Vec::new()
    };
    tx.commit().await.map_err(database)?;
    let results = results(&row.questions, &answers);
    Ok(view(row, people, results))
}

#[utoipa::path(
    get,
    path = "/surveys",
    operation_id = "SurveysController_list",
    tag = "module: surveys",
    security(("cookie" = [])),
    responses(
        (status = 200, description = "Your surveys, newest first.", body = [SurveyResponse]),
        (status = 401, description = "No valid session."),
        (status = 403, description = "Not sent by the app itself, or the account is linked \
            to no person."),
    ),
)]
async fn list(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
) -> Result<Json<Vec<SurveyResponse>>, Response> {
    let rows = store::list(db.pool(), core.manager_id().0)
        .await
        .map_err(database)?;
    Ok(Json(
        rows.into_iter()
            .map(|row| view(row, Vec::new(), None))
            .collect(),
    ))
}

#[utoipa::path(
    post,
    path = "/surveys",
    operation_id = "SurveysController_create",
    tag = "module: surveys",
    security(("cookie" = [])),
    request_body(content = SurveyBody, content_type = "application/json"),
    responses(
        (status = 201, description = "The new draft.", body = SurveyResponse),
        (status = 400, description = "A field breaks its rule."),
        (status = 422, description = "More than 100 recipients (`too_many_recipients`)."),
        (status = 401, description = "No valid session."),
        (status = 403, description = "Not sent by the app itself, or the account is linked \
            to no person."),
        (status = 404, description = "Someone in personIds is not a person you manage."),
        (status = 429, description = "Too many writes from your account.",
            headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
        (status = 503, description = "Another people write is in progress; retry.",
            headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
    ),
)]
async fn create(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    bytes: Bytes,
) -> Result<(StatusCode, Json<SurveyResponse>), Response> {
    let body = parse_body(&bytes)?;
    check_recipient_cap(&body)?;
    let mut tx = begin_write(&core, db.pool()).await?;
    check_people(&core, &body.recipients()).await?;
    let author = core.manager_id().0;
    let id = store::insert(&mut tx, author, &body)
        .await
        .map_err(database)?;
    tx.commit().await.map_err(database)?;
    Ok((
        StatusCode::CREATED,
        Json(detail(db.pool(), author, id).await?),
    ))
}

#[utoipa::path(
    get,
    path = "/surveys/{id}",
    operation_id = "SurveysController_read",
    tag = "module: surveys",
    security(("cookie" = [])),
    params(("id" = String, Path)),
    responses(
        (status = 200, description = "The survey, its counts, and its results once \
            closed with 5 answers or more.", body = SurveyResponse),
        (status = 401, description = "No valid session."),
        (status = 403, description = "Not sent by the app itself, or the account is linked \
            to no person."),
        (status = 404, description = "No such survey of yours."),
    ),
)]
async fn read(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path(id): Path<String>,
) -> Result<Json<SurveyResponse>, Response> {
    let id = path_uuid(&id).map_err(IntoResponse::into_response)?;
    Ok(Json(detail(db.pool(), core.manager_id().0, id).await?))
}

#[utoipa::path(
    put,
    path = "/surveys/{id}",
    operation_id = "SurveysController_replace",
    tag = "module: surveys",
    security(("cookie" = [])),
    params(("id" = String, Path)),
    request_body(content = SurveyBody, content_type = "application/json"),
    responses(
        (status = 200, description = "The changed draft.", body = SurveyResponse),
        (status = 400, description = "A field breaks its rule."),
        (status = 401, description = "No valid session."),
        (status = 403, description = "Not sent by the app itself, or the account is linked \
            to no person."),
        (status = 404, description = "No such survey of yours, or someone in personIds is \
            not a person you manage."),
        (status = 409, description = "The survey is no longer a draft: its questions are \
            frozen."),
        (status = 422, description = "More than 100 recipients (`too_many_recipients`)."),
        (status = 429, description = "Too many writes from your account.",
            headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
        (status = 503, description = "Another people write is in progress; retry.",
            headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
    ),
)]
async fn replace(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path(id): Path<String>,
    bytes: Bytes,
) -> Result<Json<SurveyResponse>, Response> {
    let id = path_uuid(&id).map_err(IntoResponse::into_response)?;
    let body = parse_body(&bytes)?;
    check_recipient_cap(&body)?;
    let mut tx = begin_write(&core, db.pool()).await?;
    lock_in(&mut tx, &core, id, "draft").await?;
    check_people(&core, &body.recipients()).await?;
    store::replace(&mut tx, id, &body).await.map_err(database)?;
    tx.commit().await.map_err(database)?;
    Ok(Json(detail(db.pool(), core.manager_id().0, id).await?))
}

#[utoipa::path(
    delete,
    path = "/surveys/{id}",
    operation_id = "SurveysController_remove",
    tag = "module: surveys",
    security(("cookie" = [])),
    params(("id" = String, Path)),
    responses(
        (status = 204, description = "Deleted, with its answers."),
        (status = 401, description = "No valid session."),
        (status = 403, description = "Not sent by the app itself, or the account is linked \
            to no person."),
        (status = 404, description = "No such survey of yours."),
        (status = 429, description = "Too many writes from your account.",
            headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
        (status = 503, description = "Another write holds the survey; retry.",
            headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
    ),
)]
async fn remove(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path(id): Path<String>,
) -> Result<StatusCode, Response> {
    let id = path_uuid(&id).map_err(IntoResponse::into_response)?;
    // Bounded: it waits behind an answer or a mail job holding the survey row.
    let mut tx = begin_write(&core, db.pool()).await?;
    let deleted = store::delete(&mut *tx, core.manager_id().0, id)
        .await
        .map_err(database)?;
    if !deleted {
        return Err(survey_not_found());
    }
    tx.commit().await.map_err(database)?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    post,
    path = "/surveys/{id}/open",
    operation_id = "SurveysController_open",
    tag = "module: surveys",
    security(("cookie" = [])),
    params(("id" = String, Path)),
    responses(
        (status = 200, description = "Open: each recipient will get their link by mail.",
            body = SurveyResponse),
        (status = 400, description = "The closing day has passed."),
        (status = 401, description = "No valid session."),
        (status = 403, description = "Not sent by the app itself, or the account is linked \
            to no person."),
        (status = 404, description = "No such survey of yours, or a recipient is no longer \
            a person you manage."),
        (status = 409, description = "The survey is no longer a draft."),
        (status = 422, description = "Fewer than 3 recipients (`too_few_recipients`)."),
        (status = 429, description = "Too many writes from your account.",
            headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
        (status = 503, description = "Another people write is in progress; retry.",
            headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
    ),
)]
async fn open(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path(id): Path<String>,
) -> Result<Json<SurveyResponse>, Response> {
    let id = path_uuid(&id).map_err(IntoResponse::into_response)?;
    let mut tx = begin_write(&core, db.pool()).await?;
    let locked = lock_in(&mut tx, &core, id, "draft").await?;
    if locked.past_close {
        return Err(coded(
            StatusCode::BAD_REQUEST,
            "closes_on_past",
            "The closing day has passed.",
        ));
    }
    let recipients = store::recipient_rows(&mut tx, id, false)
        .await
        .map_err(database)?;
    // Fewer recipients and the results, were they shown, would name everyone.
    if recipients.len() < MIN_RECIPIENTS {
        return Err(coded(
            StatusCode::UNPROCESSABLE_ENTITY,
            "too_few_recipients",
            "Pick at least 3 people to ask.",
        ));
    }
    let people: Vec<Uuid> = recipients.iter().map(|(_, person)| *person).collect();
    check_people(&core, &people).await?;
    store::open(&mut tx, id).await.map_err(database)?;
    // Queued before the commit: a job taken early waits on the survey row, then sees it open;
    // a failure here rolls the opening back and the queued jobs find a draft.
    for (recipient, person) in recipients {
        core.enqueue_in(&mut tx, jobs::SEND, jobs::data(id, recipient, person))
            .await
            .map_err(IntoResponse::into_response)?;
    }
    tx.commit().await.map_err(database)?;
    Ok(Json(detail(db.pool(), core.manager_id().0, id).await?))
}

#[utoipa::path(
    post,
    path = "/surveys/{id}/close",
    operation_id = "SurveysController_close",
    tag = "module: surveys",
    security(("cookie" = [])),
    params(("id" = String, Path)),
    responses(
        (status = 200, description = "Closed: the links no longer work.", body = SurveyResponse),
        (status = 401, description = "No valid session."),
        (status = 403, description = "Not sent by the app itself, or the account is linked \
            to no person."),
        (status = 404, description = "No such survey of yours."),
        (status = 409, description = "The survey is not open."),
        (status = 503, description = "Another people write is in progress; retry.",
            headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
        (status = 429, description = "Too many writes from your account.",
            headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
    ),
)]
async fn close(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path(id): Path<String>,
) -> Result<Json<SurveyResponse>, Response> {
    let id = path_uuid(&id).map_err(IntoResponse::into_response)?;
    let mut tx = begin_write(&core, db.pool()).await?;
    lock_in(&mut tx, &core, id, "open").await?;
    store::close(&mut tx, id).await.map_err(database)?;
    tx.commit().await.map_err(database)?;
    Ok(Json(detail(db.pool(), core.manager_id().0, id).await?))
}

#[utoipa::path(
    post,
    path = "/surveys/{id}/reminders",
    operation_id = "SurveysController_remind",
    tag = "module: surveys",
    security(("cookie" = [])),
    params(("id" = String, Path)),
    responses(
        (status = 200, description = "Every recipient, answered or not, will get a reminder \
            by mail: a new link, which does not work for someone who already answered.",
            body = SurveyResponse),
        (status = 401, description = "No valid session."),
        (status = 403, description = "Not sent by the app itself, or the account is linked \
            to no person."),
        (status = 404, description = "No such survey of yours."),
        (status = 409, description = "The survey is not open, or everyone answered."),
        (status = 429, description = "A reminder went less than 24 hours ago, or too many \
            writes from your account.",
            headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
        (status = 503, description = "Another people write is in progress; retry.",
            headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
    ),
)]
async fn remind(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path(id): Path<String>,
) -> Result<Json<SurveyResponse>, Response> {
    let id = path_uuid(&id).map_err(IntoResponse::into_response)?;
    let mut tx = begin_write(&core, db.pool()).await?;
    let locked = lock_in(&mut tx, &core, id, "open").await?;
    if let Some(wait) = locked.remind_wait {
        let body = json!({
            "statusCode": 429,
            "code": "reminder_too_soon",
            "message": "A reminder went less than 24 hours ago.",
        });
        let retry = [(RETRY_AFTER, wait.to_string())];
        return Err((StatusCode::TOO_MANY_REQUESTS, retry, Json(body)).into_response());
    }
    let unanswered = store::recipient_rows(&mut tx, id, true)
        .await
        .map_err(database)?;
    if unanswered.is_empty() {
        return Err(coded(
            StatusCode::CONFLICT,
            "nobody_to_remind",
            "Everyone answered.",
        ));
    }
    store::mark_reminded(&mut tx, id).await.map_err(database)?;
    // Everyone, answered or not: each mail is a per-person audit row the manager sees in that
    // person's export, so mailing only the others would tell who answered.
    let everyone = store::recipient_rows(&mut tx, id, false)
        .await
        .map_err(database)?;
    for (recipient, person) in everyone {
        core.enqueue_in(&mut tx, jobs::REMIND, jobs::data(id, recipient, person))
            .await
            .map_err(IntoResponse::into_response)?;
    }
    tx.commit().await.map_err(database)?;
    Ok(Json(detail(db.pool(), core.manager_id().0, id).await?))
}

/// The `Retry-After` header: whole seconds, a plain `integer`, as the other modules declare it.
pub struct RetryAfter;

impl utoipa::PartialSchema for RetryAfter {
    fn schema() -> utoipa::openapi::RefOr<utoipa::openapi::Schema> {
        utoipa::openapi::ObjectBuilder::new()
            .schema_type(utoipa::openapi::Type::Integer)
            .into()
    }
}

impl ToSchema for RetryAfter {}
