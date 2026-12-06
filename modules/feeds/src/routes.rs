//! The feed routes, relative to `/api/modules/feeds`; the core mounts them behind its session,
//! origin, write-limit and manager checks and hands each request its [`CoreContract`]. Feeds
//! are personal: another manager's feed answers 404, like a missing one.

use bosco_contract::axum::extract::{DefaultBodyLimit, Path, State};
use bosco_contract::axum::http::StatusCode;
use bosco_contract::axum::http::header::RETRY_AFTER;
use bosco_contract::axum::response::{IntoResponse, Response};
use bosco_contract::axum::routing::{get, patch, post};
use bosco_contract::axum::{Json, Router};
use bosco_contract::http::{HttpError, JSON_BODY_LIMIT, JsonFields, path_uuid};
use bosco_contract::{
    CoreContract, FeedValidators, JsTime, ManagerHold, ModuleDatabase, ModuleError,
};
use serde::Serialize;
use serde_json::{Value, json};
use sqlx::postgres::PgRow;
use sqlx::{PgExecutor, Postgres, Row, Transaction};
use utoipa::{OpenApi, ToSchema};
use uuid::Uuid;

use crate::items;
use crate::jobs::{self, REFRESH, REFRESH_EVERY};
use crate::parse::TITLE_MAX;
use crate::store::{self, FeedFailure, Fetched};

/// The module's part of the OpenAPI document, nested under `/api/modules/feeds` by `bosco-api`.
#[derive(OpenApi)]
#[openapi(paths(list, create, change, remove, refresh, items::list, items::mark_read))]
pub struct FeedsApi;

pub fn router(db: ModuleDatabase) -> Router {
    Router::new()
        .route("/feeds", get(list).post(create))
        .route("/feeds/{id}", patch(change).delete(remove))
        .route("/feeds/{id}/refresh", post(refresh))
        .route("/items", get(items::list))
        .route("/items/read", post(items::mark_read))
        .layer(DefaultBodyLimit::max(JSON_BODY_LIMIT))
        .with_state(db)
}

/// Feeds a manager may follow.
pub const FEEDS_MAX: i64 = 50;
const URL_MAX: usize = 2000;
/// The wait between two "refresh now" of a feed, in seconds.
const REFRESH_NOW_SECONDS: i64 = 60;

/// A feed you follow.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(rename_all = "camelCase")]
pub struct FeedResponse {
    #[schema(format = "uuid")]
    id: String,
    url: String,
    /// From the feed when added; you may change it (1 to 200 characters).
    title: String,
    /// Paused feeds are not refreshed: by you, or after 24 failed fetches in a row.
    paused: bool,
    #[schema(value_type = Option<String>, format = DateTime)]
    last_fetched_at: Option<JsTime>,
    /// Why the last fetch failed, a fixed code; null when it worked.
    #[schema(
        pattern = "^(invalid_url|forbidden_address|insecure_redirect|too_many_redirects\
        |too_large|timeout|http_status|network|not_a_feed)$"
    )]
    last_error: Option<String>,
    /// The HTTP status of an `http_status` error.
    last_error_status: Option<i32>,
    unread_count: i64,
    #[schema(value_type = String, format = DateTime)]
    created_at: JsTime,
}

/// The manager's feeds (`$1`), or the one `$2` names.
const FEEDS_QUERY: &str = "select f.id, f.url, f.title, f.paused, f.last_fetched_at, \
    f.last_error, f.last_error_status, f.created_at, \
    (select count(*) from item i where i.feed_id = f.id and i.read_at is null) as unread_count \
    from feed f where f.manager_id = $1 and ($2::uuid is null or f.id = $2) \
    order by lower(f.title), f.id";

fn view(row: &PgRow) -> Result<FeedResponse, sqlx::Error> {
    Ok(FeedResponse {
        id: row.try_get::<Uuid, _>("id")?.to_string(),
        url: row.try_get("url")?,
        title: row.try_get("title")?,
        paused: row.try_get("paused")?,
        last_fetched_at: row.try_get::<Option<_>, _>("last_fetched_at")?.map(JsTime),
        last_error: row.try_get("last_error")?,
        last_error_status: row.try_get("last_error_status")?,
        unread_count: row.try_get("unread_count")?,
        created_at: JsTime(row.try_get("created_at")?),
    })
}

/// The manager's feed `id`, or 404.
async fn feed_view(
    executor: impl PgExecutor<'_>,
    manager: Uuid,
    id: Uuid,
) -> Result<FeedResponse, Response> {
    let row = sqlx::query(FEEDS_QUERY)
        .bind(manager)
        .bind(Some(id))
        .fetch_optional(executor)
        .await
        .map_err(database)?
        .ok_or_else(feed_not_found)?;
    view(&row).map_err(database)
}

pub fn coded(status: StatusCode, code: &str, message: &str) -> Response {
    let body = json!({ "statusCode": status.as_u16(), "code": code, "message": message });
    (status, Json(body)).into_response()
}

pub fn feed_not_found() -> Response {
    coded(
        StatusCode::NOT_FOUND,
        "feed_not_found",
        "No such feed of yours.",
    )
}

pub fn database(error: sqlx::Error) -> Response {
    ModuleError::from(error).into_response()
}

pub fn invalid(message: &str) -> Response {
    HttpError::InvalidBody(vec![message.to_owned()]).into_response()
}

pub fn contract(error: impl IntoResponse) -> Response {
    error.into_response()
}

/// A write transaction no erasure can outlive (the core's people lock, held shared): 401 once
/// the manager is erased, 503 while a people write holds the lock.
async fn begin_write(
    core: &CoreContract,
    db: &ModuleDatabase,
) -> Result<Transaction<'static, Postgres>, Response> {
    let mut tx = jobs::begin(db).await.map_err(database)?;
    match core.hold_manager(&mut tx).await.map_err(contract)? {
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
            Err((
                StatusCode::SERVICE_UNAVAILABLE,
                [(RETRY_AFTER, "5")],
                Json(body),
            )
                .into_response())
        }
    }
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

/// The body of `POST feeds`.
#[derive(ToSchema)]
#[allow(dead_code)] // the schema only; the route reads [`JsonFields`]
pub struct FeedBody {
    /// An http or https address of an RSS, Atom or JSON feed, at most 2000 characters.
    #[schema(max_length = 2000)]
    url: String,
}

/// The body of `PATCH feeds/{id}`; give either field or both.
#[derive(ToSchema)]
#[schema(rename_all = "camelCase")]
#[allow(dead_code)] // the schema only; the route reads [`JsonFields`]
pub struct FeedChangeBody {
    #[schema(min_length = 1, max_length = 200)]
    title: Option<String>,
    /// false resumes a paused feed and refreshes it at once.
    paused: Option<bool>,
}

/// The URL as stored: trimmed, parsed and written back by the URL parser.
fn feed_url(value: Option<&Value>) -> Result<String, Response> {
    let message = "url must be an http or https address of at most 2000 characters";
    let text = value.and_then(Value::as_str).map(str::trim).unwrap_or("");
    let url = url::Url::parse(text).map_err(|_| invalid(message))?;
    let fits = matches!(url.scheme(), "http" | "https")
        && url.host_str().is_some()
        && url.username().is_empty()
        && url.password().is_none()
        && url.as_str().chars().count() <= URL_MAX;
    match fits {
        true => Ok(url.to_string()),
        false => Err(invalid(message)),
    }
}

fn title_field(value: &Value) -> Result<String, Response> {
    let message = "title must be a string of 1 to 200 characters";
    let title = value
        .as_str()
        .map(str::trim)
        .ok_or_else(|| invalid(message))?;
    let length = title.chars().count();
    match (1..=TITLE_MAX).contains(&length) && !title.contains('\u{0}') {
        true => Ok(title.to_owned()),
        false => Err(invalid(message)),
    }
}

/// 422 with the failure's code and fixed text.
fn unusable(failure: FeedFailure) -> Response {
    let body = json!({
        "statusCode": 422,
        "code": failure.code,
        "message": failure.message(),
        "status": failure.status,
    });
    (StatusCode::UNPROCESSABLE_ENTITY, Json(body)).into_response()
}

fn feed_exists() -> Response {
    coded(
        StatusCode::CONFLICT,
        "feed_exists",
        "You already follow this feed.",
    )
}

/// 409 unless the manager has room for one more feed and does not follow `url` yet.
async fn check_room(
    executor: impl PgExecutor<'_>,
    manager: Uuid,
    url: &str,
) -> Result<(), Response> {
    let row = sqlx::query(
        "select count(*) as feeds, coalesce(bool_or(url = $2), false) as followed \
         from feed where manager_id = $1",
    )
    .bind(manager)
    .bind(url)
    .fetch_one(executor)
    .await
    .map_err(database)?;
    if row.try_get::<bool, _>("followed").map_err(database)? {
        return Err(feed_exists());
    }
    match row.try_get::<i64, _>("feeds").map_err(database)? < FEEDS_MAX {
        true => Ok(()),
        false => Err(coded(
            StatusCode::CONFLICT,
            "too_many_feeds",
            "You follow 50 feeds already; remove one first.",
        )),
    }
}

#[utoipa::path(
    get,
    path = "/feeds",
    operation_id = "FeedsController_list",
    tag = "module: feeds",
    security(("cookie" = [])),
    responses(
        (status = 200, description = "Your feeds, by title.", body = [FeedResponse]),
        (status = 401, description = "No valid session."),
        (status = 403, description = "Not sent by the app itself, or the account is linked \
            to no person."),
    ),
)]
async fn list(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
) -> Result<Json<Vec<FeedResponse>>, Response> {
    let rows = sqlx::query(FEEDS_QUERY)
        .bind(core.manager_id().0)
        .bind(None::<Uuid>)
        .fetch_all(db.pool())
        .await
        .map_err(database)?;
    let feeds = rows.iter().map(view).collect::<Result<_, _>>();
    Ok(Json(feeds.map_err(database)?))
}

#[utoipa::path(
    post,
    path = "/feeds",
    operation_id = "FeedsController_create",
    tag = "module: feeds",
    security(("cookie" = [])),
    request_body(content = FeedBody, content_type = "application/json"),
    responses(
        (status = 201, description = "Fetched once and followed; refreshed every hour.",
            body = FeedResponse),
        (status = 400, description = "url is not an http or https address."),
        (status = 401, description = "No valid session."),
        (status = 403, description = "Not sent by the app itself, or the account is linked \
            to no person."),
        (status = 409, description = "feed_exists: you follow it already; too_many_feeds: \
            you follow 50."),
        (status = 422, description = "The fetch failed or found no feed: code is one of \
            invalid_url, forbidden_address, insecure_redirect, too_many_redirects, too_large, \
            timeout, http_status (with status), network, not_a_feed."),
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
    fields: JsonFields,
) -> Result<(StatusCode, Json<FeedResponse>), Response> {
    let unknown = fields.unknown(&["url"]);
    if !unknown.is_empty() {
        return Err(HttpError::InvalidBody(unknown).into_response());
    }
    let url = feed_url(fields.get("url"))?;
    let manager = core.manager_id().0;
    // Cheap refusals first, so a full list or a repeat costs no fetch.
    check_room(db.pool(), manager, &url).await?;
    let fetched = store::fetch(&core, &url, &FeedValidators::default())
        .await
        .map_err(contract)?;
    let parsed = match &fetched {
        Ok(Fetched::Feed { feed, .. }) => feed,
        // A 304 to an unconditional GET: nothing to read.
        Ok(Fetched::NotModified) => {
            return Err(unusable(FeedFailure {
                code: "not_a_feed",
                status: None,
            }));
        }
        Err(failure) => return Err(unusable(*failure)),
    };
    let title = parsed.title.clone().unwrap_or_else(|| {
        let host = url::Url::parse(&url)
            .ok()
            .and_then(|url| url.host_str().map(str::to_owned));
        host.unwrap_or_else(|| url.clone())
            .chars()
            .take(TITLE_MAX)
            .collect()
    });
    let id = Uuid::new_v4();
    let mut tx = begin_write(&core, &db).await?;
    // Again under the write: shortcut: two adds racing past the count can reach 51 feeds; a
    // lock per manager would close it if that ever matters.
    check_room(&mut *tx, manager, &url).await?;
    let inserted =
        sqlx::query("insert into feed (id, manager_id, url, title) values ($1, $2, $3, $4)")
            .bind(id)
            .bind(manager)
            .bind(&url)
            .bind(&title)
            .execute(&mut *tx)
            .await;
    if let Err(sqlx::Error::Database(error)) = &inserted
        && error.is_unique_violation()
    {
        return Err(feed_exists());
    }
    inserted.map_err(database)?;
    if let Ok(fetched) = &fetched {
        store::store_fetched(&mut tx, id, fetched)
            .await
            .map_err(database)?;
    }
    core.enqueue_in_after(&mut tx, REFRESH, jobs::data(id, 0), REFRESH_EVERY)
        .await
        .map_err(contract)?;
    let feed = feed_view(&mut *tx, manager, id).await?;
    tx.commit().await.map_err(database)?;
    Ok((StatusCode::CREATED, Json(feed)))
}

#[utoipa::path(
    patch,
    path = "/feeds/{id}",
    operation_id = "FeedsController_change",
    tag = "module: feeds",
    security(("cookie" = [])),
    params(("id" = String, Path)),
    request_body(content = FeedChangeBody, content_type = "application/json"),
    responses(
        (status = 200, description = "The changed feed.", body = FeedResponse),
        (status = 400, description = "A field breaks its rule."),
        (status = 401, description = "No valid session."),
        (status = 403, description = "Not sent by the app itself, or the account is linked \
            to no person."),
        (status = 404, description = "feed_not_found: no such feed of yours."),
        (status = 429, description = "Too many writes from your account.",
            headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
        (status = 503, description = "Another people write is in progress; retry.",
            headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
    ),
)]
async fn change(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path(id): Path<String>,
    fields: JsonFields,
) -> Result<Json<FeedResponse>, Response> {
    let id = path_uuid(&id).map_err(contract)?;
    let unknown = fields.unknown(&["title", "paused"]);
    if !unknown.is_empty() {
        return Err(HttpError::InvalidBody(unknown).into_response());
    }
    let title = fields.get("title").map(title_field).transpose()?;
    let paused = match fields.get("paused") {
        None => None,
        Some(Value::Bool(paused)) => Some(*paused),
        Some(_) => return Err(invalid("paused must be a boolean")),
    };
    let manager = core.manager_id().0;
    let mut tx = begin_write(&core, &db).await?;
    let was_paused: bool =
        sqlx::query_scalar("select paused from feed where id = $1 and manager_id = $2 for update")
            .bind(id)
            .bind(manager)
            .fetch_optional(&mut *tx)
            .await
            .map_err(database)?
            .ok_or_else(feed_not_found)?;
    if let Some(title) = title {
        sqlx::query("update feed set title = $2 where id = $1")
            .bind(id)
            .bind(title)
            .execute(&mut *tx)
            .await
            .map_err(database)?;
    }
    match paused {
        Some(true) if !was_paused => {
            sqlx::query("update feed set paused = true, generation = generation + 1 where id = $1")
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(database)?;
        }
        Some(false) if was_paused => {
            let generation: i64 = sqlx::query_scalar(
                "update feed set paused = false, failures = 0, generation = generation + 1 \
                 where id = $1 returning generation",
            )
            .bind(id)
            .fetch_one(&mut *tx)
            .await
            .map_err(database)?;
            core.enqueue_in(&mut tx, REFRESH, jobs::data(id, generation))
                .await
                .map_err(contract)?;
        }
        _ => {}
    }
    let feed = feed_view(&mut *tx, manager, id).await?;
    tx.commit().await.map_err(database)?;
    Ok(Json(feed))
}

#[utoipa::path(
    delete,
    path = "/feeds/{id}",
    operation_id = "FeedsController_remove",
    tag = "module: feeds",
    security(("cookie" = [])),
    params(("id" = String, Path)),
    responses(
        (status = 204, description = "Unfollowed, with its items."),
        (status = 400, description = "The id is not a UUID."),
        (status = 401, description = "No valid session."),
        (status = 403, description = "Not sent by the app itself, or the account is linked \
            to no person."),
        (status = 404, description = "feed_not_found: no such feed of yours."),
        (status = 429, description = "Too many writes from your account.",
            headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
    ),
)]
async fn remove(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path(id): Path<String>,
) -> Result<StatusCode, Response> {
    let id = path_uuid(&id).map_err(contract)?;
    let deleted = sqlx::query("delete from feed where id = $1 and manager_id = $2")
        .bind(id)
        .bind(core.manager_id().0)
        .execute(db.pool())
        .await
        .map_err(database)?;
    match deleted.rows_affected() {
        0 => Err(feed_not_found()),
        _ => Ok(StatusCode::NO_CONTENT),
    }
}

#[utoipa::path(
    post,
    path = "/feeds/{id}/refresh",
    operation_id = "FeedsController_refresh",
    tag = "module: feeds",
    security(("cookie" = [])),
    params(("id" = String, Path)),
    responses(
        (status = 202, description = "Queued; the feed refreshes within moments.",
            body = FeedResponse),
        (status = 400, description = "The id is not a UUID."),
        (status = 401, description = "No valid session."),
        (status = 403, description = "Not sent by the app itself, or the account is linked \
            to no person."),
        (status = 404, description = "feed_not_found: no such feed of yours."),
        (status = 409, description = "feed_paused: resume it instead."),
        (status = 429, description = "refresh_too_soon: once a minute per feed; or too many \
            writes from your account.",
            headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
        (status = 503, description = "Another people write is in progress; retry.",
            headers(("Retry-After" = inline(RetryAfter),
            description = "Seconds to wait before retrying."))),
    ),
)]
async fn refresh(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Path(id): Path<String>,
) -> Result<(StatusCode, Json<FeedResponse>), Response> {
    let id = path_uuid(&id).map_err(contract)?;
    let manager = core.manager_id().0;
    let mut tx = begin_write(&core, &db).await?;
    let row = sqlx::query(
        "select paused, ceil(extract(epoch from refresh_requested_at \
           + make_interval(secs => $3) - now()))::bigint as wait \
         from feed where id = $1 and manager_id = $2 for update",
    )
    .bind(id)
    .bind(manager)
    .bind(REFRESH_NOW_SECONDS)
    .fetch_optional(&mut *tx)
    .await
    .map_err(database)?
    .ok_or_else(feed_not_found)?;
    if row.try_get::<bool, _>("paused").map_err(database)? {
        return Err(coded(
            StatusCode::CONFLICT,
            "feed_paused",
            "The feed is paused; resume it to refresh it.",
        ));
    }
    if let Some(wait) = row
        .try_get::<Option<i64>, _>("wait")
        .map_err(database)?
        .filter(|wait| *wait > 0)
    {
        let body = json!({
            "statusCode": 429,
            "code": "refresh_too_soon",
            "message": "This feed was refreshed less than a minute ago.",
        });
        let retry = [(RETRY_AFTER, wait.to_string())];
        return Err((StatusCode::TOO_MANY_REQUESTS, retry, Json(body)).into_response());
    }
    let generation: i64 = sqlx::query_scalar(
        "update feed set refresh_requested_at = now(), generation = generation + 1 \
         where id = $1 returning generation",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await
    .map_err(database)?;
    core.enqueue_in(&mut tx, REFRESH, jobs::data(id, generation))
        .await
        .map_err(contract)?;
    let feed = feed_view(&mut *tx, manager, id).await?;
    tx.commit().await.map_err(database)?;
    Ok((StatusCode::ACCEPTED, Json(feed)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_feed_url_is_an_absolute_web_address_without_credentials() {
        assert_eq!(
            feed_url(Some(&json!(" https://example.test/feed "))).unwrap(),
            "https://example.test/feed",
            "trimmed"
        );
        for broken in [
            json!("ftp://example.test/feed"),
            json!("/feed"),
            json!("https://user:pass@example.test/"),
            json!(format!("https://example.test/{}", "a".repeat(2000))),
            json!(5),
        ] {
            assert!(feed_url(Some(&broken)).is_err(), "{broken}");
        }
        assert!(feed_url(None).is_err(), "missing");
    }

    #[test]
    fn a_title_has_1_to_200_characters() {
        assert_eq!(title_field(&json!(" Blog ")).unwrap(), "Blog");
        for broken in [json!(""), json!("  "), json!("t".repeat(201)), json!(null)] {
            assert!(title_field(&broken).is_err(), "{broken}");
        }
    }
}
