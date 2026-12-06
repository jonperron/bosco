//! The item routes: the reading list across the manager's feeds, and marking items read.

use bosco_contract::axum::Json;
use bosco_contract::axum::extract::{Query, State};
use bosco_contract::axum::response::{IntoResponse, Response};
use bosco_contract::http::{HttpError, JsonFields, hyphenated_uuid};
use bosco_contract::{CoreContract, JsTime, ModuleDatabase};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{PgExecutor, Row};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

#[allow(unused_imports)] // utoipa's path macro names it
use crate::reply::{RetryAfter, begin_write, database, feed_not_found, invalid};

/// The most items one list answers, newest first.
const LIST_MAX: i64 = 500;
/// The most ids one `POST items/read` takes.
const MARK_MAX: usize = 500;

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ItemsParams {
    /// One of your feeds; all of them when absent.
    #[param(format = "uuid")]
    pub feed: Option<String>,
    /// true: unread items only.
    #[param(value_type = Option<bool>)]
    pub unread: Option<String>,
}

/// A copy of a feed entry. Plain text: show it as text, never as HTML.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(rename_all = "camelCase")]
pub struct ItemResponse {
    #[schema(format = "uuid")]
    id: String,
    #[schema(format = "uuid")]
    feed_id: String,
    feed_title: String,
    title: String,
    /// An absolute http or https address of the entry on its site.
    link: Option<String>,
    #[schema(value_type = Option<String>, format = DateTime)]
    published_at: Option<JsTime>,
    /// At most 2000 characters, HTML removed.
    summary: String,
    #[schema(value_type = Option<String>, format = DateTime)]
    read_at: Option<JsTime>,
}

/// Give `ids` or `feed`, not both.
#[derive(ToSchema)]
#[serde(untagged)]
#[allow(dead_code)] // the schema only; the route reads [`JsonFields`]
pub enum MarkReadBody {
    Items {
        /// 1 to 500 items of yours; others are skipped.
        #[schema(value_type = Vec<String>, format = "uuid", min_items = 1, max_items = 500)]
        ids: Vec<Uuid>,
    },
    Feed {
        /// Every unread item of this feed of yours.
        #[schema(format = "uuid")]
        feed: String,
    },
}

#[derive(Serialize, ToSchema)]
pub struct MarkReadResponse {
    /// Items that were unread and are now read.
    marked: u64,
}

fn uuid_param(raw: &str, field: &str) -> Result<Uuid, Response> {
    hyphenated_uuid(raw).ok_or_else(|| invalid(&format!("{field} must be a UUID")))
}

/// 404 unless `feed` is the manager's.
async fn owned_feed(
    executor: impl PgExecutor<'_>,
    manager: Uuid,
    feed: Uuid,
) -> Result<(), Response> {
    let found = sqlx::query("select 1 from feed where id = $1 and manager_id = $2")
        .bind(feed)
        .bind(manager)
        .fetch_optional(executor)
        .await
        .map_err(database)?;
    found.map(|_| ()).ok_or_else(feed_not_found)
}

#[utoipa::path(
    get,
    path = "/items",
    operation_id = "FeedsController_items",
    tag = "module: feeds",
    security(("cookie" = [])),
    params(ItemsParams),
    responses(
        (status = 200, description = "Up to 500 items, newest first (undated by arrival).",
            body = [ItemResponse]),
        (status = 400, description = "feed is not a UUID, or unread not true or false."),
        (status = 401, description = "No valid session."),
        (status = 403, description = "Not sent by the app itself, or the account is linked \
            to no person."),
        (status = 404, description = "feed_not_found: no such feed of yours."),
    ),
)]
pub async fn list(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    Query(params): Query<ItemsParams>,
) -> Result<Json<Vec<ItemResponse>>, Response> {
    let manager = core.manager_id().0;
    let feed = params
        .feed
        .as_deref()
        .map(|raw| uuid_param(raw, "feed"))
        .transpose()?;
    let unread = match params.unread.as_deref() {
        None | Some("false") => false,
        Some("true") => true,
        Some(_) => return Err(invalid("unread must be true or false")),
    };
    if let Some(feed) = feed {
        owned_feed(db.pool(), manager, feed).await?;
    }
    let rows = sqlx::query(
        "select i.id, i.feed_id, f.title as feed_title, i.title, i.link, i.published_at, \
           i.summary, i.read_at \
         from item i join feed f on f.id = i.feed_id \
         where f.manager_id = $1 and ($2::uuid is null or i.feed_id = $2) \
           and (not $3 or i.read_at is null) \
         order by coalesce(i.published_at, i.fetched_at) desc, i.id limit $4",
    )
    .bind(manager)
    .bind(feed)
    .bind(unread)
    .bind(LIST_MAX)
    .fetch_all(db.pool())
    .await
    .map_err(database)?;
    let items = rows
        .iter()
        .map(|row| {
            Ok(ItemResponse {
                id: row.try_get::<Uuid, _>("id")?.to_string(),
                feed_id: row.try_get::<Uuid, _>("feed_id")?.to_string(),
                feed_title: row.try_get("feed_title")?,
                title: row.try_get("title")?,
                link: row.try_get("link")?,
                published_at: row.try_get::<Option<_>, _>("published_at")?.map(JsTime),
                summary: row.try_get("summary")?,
                read_at: row.try_get::<Option<_>, _>("read_at")?.map(JsTime),
            })
        })
        .collect::<Result<_, sqlx::Error>>();
    Ok(Json(items.map_err(database)?))
}

enum Marked {
    Ids(Vec<Uuid>),
    Feed(Uuid),
}

fn mark_body(fields: &JsonFields) -> Result<Marked, Response> {
    let unknown = fields.unknown(&["ids", "feed"]);
    if !unknown.is_empty() {
        return Err(HttpError::InvalidBody(unknown).into_response());
    }
    match (fields.get("ids"), fields.get("feed")) {
        (Some(Value::Array(ids)), None) if (1..=MARK_MAX).contains(&ids.len()) => ids
            .iter()
            .map(|id| id.as_str().and_then(hyphenated_uuid))
            .collect::<Option<Vec<_>>>()
            .map(Marked::Ids)
            .ok_or_else(|| invalid("ids must be UUIDs")),
        (None, Some(Value::String(feed))) => uuid_param(feed, "feed").map(Marked::Feed),
        _ => Err(invalid(
            "give ids (1 to 500 UUIDs) or feed (a UUID), not both",
        )),
    }
}

#[utoipa::path(
    post,
    path = "/items/read",
    operation_id = "FeedsController_markRead",
    tag = "module: feeds",
    security(("cookie" = [])),
    request_body(content = MarkReadBody, content_type = "application/json"),
    responses(
        (status = 200, description = "Marked read.", body = MarkReadResponse),
        (status = 400, description = "Give ids (1 to 500 UUIDs) or feed (a UUID), not both."),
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
pub async fn mark_read(
    core: CoreContract,
    State(db): State<ModuleDatabase>,
    fields: JsonFields,
) -> Result<Json<MarkReadResponse>, Response> {
    let manager = core.manager_id().0;
    let marked = mark_body(&fields)?;
    // Under the people lock, like every write about a manager, so an erasure cannot overlap.
    let mut tx = begin_write(&core, &db).await?;
    let (ids, feed) = match marked {
        Marked::Ids(ids) => (Some(ids), None),
        Marked::Feed(feed) => {
            owned_feed(&mut *tx, manager, feed).await?;
            (None, Some(feed))
        }
    };
    let marked = sqlx::query(
        "update item i set read_at = now() from feed f \
         where f.id = i.feed_id and f.manager_id = $1 and i.read_at is null \
           and (i.id = any($2) or i.feed_id = $3)",
    )
    .bind(manager)
    .bind(ids)
    .bind(feed)
    .execute(&mut *tx)
    .await
    .map_err(database)?;
    tx.commit().await.map_err(database)?;
    Ok(Json(MarkReadResponse {
        marked: marked.rows_affected(),
    }))
}
