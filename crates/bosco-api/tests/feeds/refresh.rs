//! The hourly refresh on the job queue: new items by guid, the conditional GET, the failures
//! that pause a feed, and the purge of read items.

use axum::http::{Method, StatusCode};
use bosco_contract::Module;
use bosco_module_feeds::FEEDS;
use serde_json::{Value, json};
use time::OffsetDateTime;

use crate::fixture::{rss, rss_dated, with_fixture};

#[tokio::test]
async fn a_refresh_adds_new_items_once_by_guid_and_queues_the_next_hour() {
    with_fixture(|f| async move {
        f.serve(
            "blog",
            &rss_dated("Blog", &[("a", "A", 2), ("b", "B", 3)]),
            None,
        );
        let feed = f.add(&f.owner, "blog").await;
        let (_, items) = f.get(&f.owner, "/items").await;
        let read = items[0]["id"].clone();
        f.send(
            Method::POST,
            &f.owner,
            "/items/read",
            json!({ "ids": [read] }),
        )
        .await;
        // The same two items, one retitled, and a new one.
        f.serve(
            "blog",
            &rss_dated("Blog", &[("c", "C", 1), ("a", "A again", 2), ("b", "B", 3)]),
            None,
        );
        f.make_due().await;
        f.run_jobs().await;
        assert_eq!(f.hits("blog"), 2, "refreshed");
        let (_, items) = f.get(&f.owner, "/items").await;
        let titles: Vec<&Value> = items
            .as_array()
            .unwrap()
            .iter()
            .map(|i| &i["title"])
            .collect();
        assert_eq!(
            titles,
            [&json!("C"), &json!("A"), &json!("B")],
            "deduplicated by guid"
        );
        assert!(items[1]["readAt"].is_string(), "read state kept");
        assert_eq!(
            f.pending().await,
            [json!({"feedId": feed["id"], "generation": 1})]
        );
        let due: bool = sqlx::query_scalar(
            "select run_after > now() + interval '59 minutes' from bosco_jobs.job \
             where queue = 'bosco-module.feeds' and state = 'pending'",
        )
        .fetch_one(&f.pool)
        .await
        .unwrap();
        assert!(due, "the next refresh waits an hour");
    })
    .await;
}

#[tokio::test]
async fn a_retried_or_twin_refresh_queues_one_successor_per_generation() {
    with_fixture(|f| async move {
        f.serve("blog", &rss("Blog", &[("a", "A")]), None);
        let feed = f.add(&f.owner, "blog").await;
        f.make_due().await;
        f.run_jobs().await;
        let next = |generation: i64| json!({"feedId": feed["id"], "generation": generation});
        assert_eq!(f.pending().await, [next(1)], "the chain moved on");
        // A crash after the run of generation 0 queued its successor, before it stored: the
        // feed still at 0, and the same job queued again for its retry.
        let id = feed["id"].as_str().unwrap();
        sqlx::query("update module_feeds.feed set generation = 0 where id = $1::uuid")
            .bind(id)
            .execute(&f.pool)
            .await
            .unwrap();
        let copy = |generation: i64| {
            sqlx::query(
                "insert into bosco_jobs.job (queue, kind, name, manager_id, data, max_attempts) \
                 select queue, kind, name, manager_id, \
                 jsonb_set(data, '{generation}', to_jsonb($1::bigint)), max_attempts \
                 from bosco_jobs.job where queue = 'bosco-module.feeds' and state = 'pending' \
                 limit 1",
            )
            .bind(generation)
        };
        copy(0).execute(&f.pool).await.unwrap();
        f.run_jobs().await;
        assert_eq!(f.pending().await, [next(1)], "the retry queued no twin");
        assert_eq!(
            f.column::<i64>(&feed, "generation").await,
            1,
            "the retry stored"
        );
        // Twins of one generation (queued before this fix) running together: one successor.
        copy(1).execute(&f.pool).await.unwrap();
        f.make_due().await;
        f.run_jobs().await;
        assert_eq!(
            f.pending().await,
            [next(2)],
            "the twins queued one successor"
        );
    })
    .await;
}

#[tokio::test]
async fn a_refresh_sends_the_etag_and_a_304_changes_nothing() {
    with_fixture(|f| async move {
        f.serve("blog", &rss("Blog", &[("a", "A")]), Some("\"v1\""));
        let feed = f.add(&f.owner, "blog").await;
        assert_eq!(
            f.if_none_match("blog"),
            None,
            "the first fetch is unconditional"
        );
        assert_eq!(
            f.column::<Option<String>>(&feed, "etag").await.as_deref(),
            Some("\"v1\"")
        );
        f.make_due().await;
        f.run_jobs().await;
        assert_eq!(
            f.if_none_match("blog").as_deref(),
            Some("\"v1\""),
            "conditional GET"
        );
        assert_eq!(f.items_stored().await, 1, "304: nothing new");
        let (_, feeds) = f.get(&f.owner, "/feeds").await;
        assert_eq!(feeds[0]["lastError"], Value::Null, "a 304 is no failure");
    })
    .await;
}

#[tokio::test]
async fn a_feed_failing_24_times_in_a_row_pauses_and_a_success_resets_the_count() {
    with_fixture(|f| async move {
        f.serve("blog", &rss("Blog", &[("a", "A")]), None);
        let feed = f.add(&f.owner, "blog").await;
        f.serve_status("blog", 503, "down", None);
        f.make_due().await;
        f.run_jobs().await;
        let (_, feeds) = f.get(&f.owner, "/feeds").await;
        assert_eq!(
            (
                &feeds[0]["lastError"],
                &feeds[0]["lastErrorStatus"],
                &feeds[0]["paused"]
            ),
            (&json!("http_status"), &json!(503), &json!(false)),
            "the failure shown: {feeds}"
        );
        // A success resets the count.
        f.serve("blog", &rss("Blog", &[("a", "A")]), None);
        f.make_due().await;
        f.run_jobs().await;
        assert_eq!(f.column::<i32>(&feed, "failures").await, 0, "reset");
        f.serve_status("blog", 503, "down", None);
        for _ in 0..24 {
            f.make_due().await;
            f.run_jobs().await;
        }
        assert_eq!(f.hits("blog"), 27, "every refresh fetched");
        let (_, feeds) = f.get(&f.owner, "/feeds").await;
        assert_eq!(
            feeds[0]["paused"], true,
            "paused after 24 failures: {feeds}"
        );
        // The run queued before the 24th failure finds the feed paused and ends the chain.
        f.make_due().await;
        f.run_jobs().await;
        assert_eq!(f.hits("blog"), 27, "a paused feed is not fetched");
        assert!(f.pending().await.is_empty(), "the chain ended");
        let path = format!("/feeds/{}", feed["id"].as_str().unwrap());
        let (status, resumed) = f
            .send(Method::PATCH, &f.owner, &path, json!({ "paused": false }))
            .await;
        assert_eq!(
            (status, &resumed["paused"]),
            (StatusCode::OK, &json!(false))
        );
        assert_eq!(
            f.column::<i32>(&feed, "failures").await,
            0,
            "resume resets the count"
        );
        assert_eq!(f.pending().await.len(), 1, "resumed: refreshed at once");
    })
    .await;
}

#[tokio::test]
async fn read_items_go_after_90_days_at_refresh_and_at_the_purge() {
    with_fixture(|f| async move {
        let day = 24;
        f.serve(
            "blog",
            &rss_dated(
                "Blog",
                &[
                    ("c", "C", 1),
                    ("b", "B", 2),
                    ("e", "E", 10 * day),
                    ("a", "A", 91 * day),
                ],
            ),
            None,
        );
        f.add(&f.owner, "blog").await;
        let titles = || async {
            let (_, items) = f.get(&f.owner, "/items").await;
            let titles: Vec<String> = items
                .as_array()
                .unwrap()
                .iter()
                .map(|item| item["title"].as_str().unwrap().to_owned())
                .collect();
            titles
        };
        assert_eq!(
            titles().await,
            ["C", "B", "E"],
            "an entry past 90 days is not stored"
        );
        // b is read, and 100 days pass for it (in the table and in the feed).
        sqlx::query(
            "update module_feeds.item set read_at = now(), \
             published_at = now() - interval '100 days' where guid = 'b'",
        )
        .execute(&f.pool)
        .await
        .unwrap();
        f.serve(
            "blog",
            &rss_dated(
                "Blog",
                &[("c", "C", 1), ("b", "B", 100 * day), ("e", "E", 10 * day)],
            ),
            None,
        );
        f.make_due().await;
        f.run_jobs().await;
        assert_eq!(
            titles().await,
            ["C", "E"],
            "read past 90 days: gone, and not back unread"
        );
        // The purge hook, with a 5-day retention: read items past 90 days only.
        sqlx::query(
            "update module_feeds.item set read_at = now(), published_at = case guid \
             when 'c' then now() - interval '95 days' else published_at end",
        )
        .execute(&f.pool)
        .await
        .unwrap();
        let purged = FEEDS
            .purge(
                OffsetDateTime::now_utc() - time::Duration::days(5),
                &f.module,
            )
            .await
            .unwrap();
        assert_eq!(
            purged, 1,
            "c (95 days); e (10 days) stays under the 90-day floor"
        );
        assert_eq!(titles().await, ["E"]);
    })
    .await;
}
