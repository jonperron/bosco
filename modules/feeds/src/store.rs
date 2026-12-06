//! A feed's fetch and what it leaves in the tables: the new items (deduplicated by guid), the
//! validators for the next conditional GET, and the failure count that pauses a feed.

use bosco_contract::{
    ContractError, CoreContract, FeedValidators, FetchError, FetchOutcome, ModuleError,
};
use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::parse::{self, ITEMS_MAX, ParsedFeed};

/// Failures in a row that pause a feed: a day of hourly refreshes.
pub const PAUSE_AFTER_FAILURES: i32 = 24;
/// Read items older than this (by date, else arrival) go at every refresh, and entries older
/// than this are not stored: a purged item still in its feed does not come back unread.
const READ_ITEMS_KEPT_DAYS: i32 = 90;

/// Why a fetch gave no feed, as stored in `last_error` and answered by `POST feeds`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FeedFailure {
    pub code: &'static str,
    /// The HTTP status of an `http_status` failure.
    pub status: Option<u16>,
}

impl FeedFailure {
    /// The fixed English text of the failure; the page shows its own for the code.
    pub fn message(self) -> String {
        match self.code {
            "not_a_feed" => "The address did not answer with an RSS, Atom or JSON feed.".into(),
            _ => fetch_error(self).map_or_else(String::new, |error| error.to_string()),
        }
    }
}

fn failure(error: FetchError) -> FeedFailure {
    let (code, status) = match error {
        FetchError::InvalidUrl => ("invalid_url", None),
        FetchError::ForbiddenAddress => ("forbidden_address", None),
        FetchError::InsecureRedirect => ("insecure_redirect", None),
        FetchError::TooManyRedirects => ("too_many_redirects", None),
        FetchError::TooLarge => ("too_large", None),
        FetchError::Timeout => ("timeout", None),
        FetchError::Status(status) => ("http_status", Some(status)),
        FetchError::Network => ("network", None),
    };
    FeedFailure { code, status }
}

fn fetch_error(failure: FeedFailure) -> Option<FetchError> {
    Some(match failure.code {
        "invalid_url" => FetchError::InvalidUrl,
        "forbidden_address" => FetchError::ForbiddenAddress,
        "insecure_redirect" => FetchError::InsecureRedirect,
        "too_many_redirects" => FetchError::TooManyRedirects,
        "too_large" => FetchError::TooLarge,
        "timeout" => FetchError::Timeout,
        "http_status" => FetchError::Status(failure.status?),
        "network" => FetchError::Network,
        _ => return None,
    })
}

/// The codes `last_error` may hold, as the OpenAPI pattern of `FeedResponse` lists them.
#[cfg(test)]
pub const FAILURE_CODES: &str = "^(invalid_url|forbidden_address|insecure_redirect|\
    too_many_redirects|too_large|timeout|http_status|network|not_a_feed)$";

pub enum Fetched {
    NotModified,
    Feed {
        feed: ParsedFeed,
        validators: FeedValidators,
    },
}

/// Fetches and parses `url` through the core; a fetch or parse failure is the inner `Err`.
pub async fn fetch(
    core: &CoreContract,
    url: &str,
    validators: &FeedValidators,
) -> Result<Result<Fetched, FeedFailure>, ModuleError> {
    let outcome = match core.fetch_feed(url, validators).await {
        Ok(outcome) => outcome,
        Err(ContractError::Fetch(error)) => return Ok(Err(failure(error))),
        Err(other) => return Err(other.into()),
    };
    Ok(match outcome {
        FetchOutcome::NotModified => Ok(Fetched::NotModified),
        FetchOutcome::Body {
            bytes,
            etag,
            last_modified,
            final_url,
        } => match parse::parse(&bytes, &final_url) {
            Ok(feed) => Ok(Fetched::Feed {
                feed,
                // The validators belong to the final address; the next fetch asks the original
                // one, so after a redirect keep none rather than send the wrong ones.
                validators: if final_url == url {
                    FeedValidators {
                        etag,
                        last_modified,
                    }
                } else {
                    FeedValidators::default()
                },
            }),
            Err(parse::NotAFeed) => Err(FeedFailure {
                code: "not_a_feed",
                status: None,
            }),
        },
    })
}

/// Stores a successful fetch of `feed`: new items in, the cap and the 90-day rule applied, the
/// validators and the failure count reset.
pub async fn store_fetched(
    connection: &mut PgConnection,
    feed: Uuid,
    fetched: &Fetched,
) -> Result<(), sqlx::Error> {
    if let Fetched::Feed {
        feed: parsed,
        validators,
    } = fetched
    {
        insert_items(&mut *connection, feed, parsed).await?;
        sqlx::query("update feed set etag = $2, last_modified = $3 where id = $1")
            .bind(feed)
            .bind(validators.etag.as_deref())
            .bind(validators.last_modified.as_deref())
            .execute(&mut *connection)
            .await?;
    }
    trim(&mut *connection, feed).await?;
    sqlx::query(
        "update feed set last_fetched_at = now(), last_error = null, last_error_status = null, \
         failures = 0 where id = $1",
    )
    .bind(feed)
    .execute(&mut *connection)
    .await?;
    Ok(())
}

/// Records a failed fetch; answers whether the feed is now paused.
pub async fn store_failure(
    connection: &mut PgConnection,
    feed: Uuid,
    failure: FeedFailure,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(
        "update feed set last_fetched_at = now(), last_error = $2, last_error_status = $3, \
         failures = failures + 1, paused = paused or failures + 1 >= $4 \
         where id = $1 returning paused",
    )
    .bind(feed)
    .bind(failure.code)
    .bind(failure.status.map(i32::from))
    .bind(PAUSE_AFTER_FAILURES)
    .fetch_optional(connection)
    .await
    .map(|paused| paused.unwrap_or(true))
}

async fn insert_items(
    connection: &mut PgConnection,
    feed: Uuid,
    parsed: &ParsedFeed,
) -> Result<(), sqlx::Error> {
    let items = &parsed.items;
    let ids: Vec<Uuid> = items.iter().map(|_| Uuid::new_v4()).collect();
    let guids: Vec<&str> = items.iter().map(|item| item.guid.as_str()).collect();
    let titles: Vec<&str> = items.iter().map(|item| item.title.as_str()).collect();
    let links: Vec<Option<&str>> = items.iter().map(|item| item.link.as_deref()).collect();
    let published: Vec<Option<OffsetDateTime>> =
        items.iter().map(|item| item.published_at).collect();
    let summaries: Vec<&str> = items.iter().map(|item| item.summary.as_str()).collect();
    sqlx::query(
        "insert into item (id, feed_id, guid, title, link, published_at, summary) \
         select id, $1, guid, title, link, published_at, summary \
         from unnest($2::uuid[], $3::text[], $4::text[], $5::text[], $6::timestamptz[], \
           $7::text[]) as new (id, guid, title, link, published_at, summary) \
         where new.published_at is null \
           or new.published_at >= now() - make_interval(days => $8) \
         on conflict (feed_id, guid) do nothing",
    )
    .bind(feed)
    .bind(&ids)
    .bind(&guids)
    .bind(&titles)
    .bind(&links)
    .bind(&published)
    .bind(&summaries)
    .bind(READ_ITEMS_KEPT_DAYS)
    .execute(connection)
    .await?;
    Ok(())
}

/// Keeps the newest [`ITEMS_MAX`] items of `feed`, and no read item older than the rule.
async fn trim(connection: &mut PgConnection, feed: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query(
        "delete from item where feed_id = $1 and (\
           (read_at is not null \
             and coalesce(published_at, fetched_at) < now() - make_interval(days => $3)) \
           or id in (select id from item where feed_id = $1 \
             order by coalesce(published_at, fetched_at) desc, id offset $2))",
    )
    .bind(feed)
    .bind(i64::try_from(ITEMS_MAX).unwrap_or(i64::MAX))
    .bind(READ_ITEMS_KEPT_DAYS)
    .execute(connection)
    .await?;
    Ok(())
}

/// The retention purge: read items dated before `older_than`, never younger than the 90 days
/// under which a purged entry still in its feed would be stored again, unread.
pub async fn purge_read(pool: &PgPool, older_than: OffsetDateTime) -> Result<u64, sqlx::Error> {
    let deleted = sqlx::query(
        "delete from item where read_at is not null and coalesce(published_at, fetched_at) \
         < least($1, now() - make_interval(days => $2))",
    )
    .bind(older_than)
    .bind(READ_ITEMS_KEPT_DAYS)
    .execute(pool)
    .await?;
    Ok(deleted.rows_affected())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_fetch_error_has_a_code_and_its_text() {
        for error in [
            FetchError::InvalidUrl,
            FetchError::ForbiddenAddress,
            FetchError::InsecureRedirect,
            FetchError::TooManyRedirects,
            FetchError::TooLarge,
            FetchError::Timeout,
            FetchError::Status(503),
            FetchError::Network,
        ] {
            let failure = failure(error);
            assert_eq!(fetch_error(failure), Some(error), "{error:?} round trip");
            assert_eq!(failure.message(), error.to_string(), "{error:?} text");
            assert!(
                FAILURE_CODES.contains(failure.code),
                "{error:?} in the pattern"
            );
        }
        let not_a_feed = FeedFailure {
            code: "not_a_feed",
            status: None,
        };
        assert!(not_a_feed.message().contains("RSS"), "not a feed");
    }
}
