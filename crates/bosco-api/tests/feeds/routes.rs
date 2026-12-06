//! The routes as the owner: adding a feed (fetched at once), its errors and limits, changing,
//! pausing and removing it, "refresh now", and the reading list.

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};

use crate::fixture::{rss, with_fixture};

#[tokio::test]
async fn adding_a_feed_fetches_it_once_and_lists_its_items_as_plain_text() {
    with_fixture(|f| async move {
        f.serve(
            "blog",
            &rss("Engineering &amp; Co", &[("a", "First"), ("b", "Second")]),
            None,
        );
        let feed = f.add(&f.owner, "blog").await;
        assert_eq!(f.hits("blog"), 1, "fetched once, synchronously");
        assert_eq!(
            feed["title"], "Engineering & Co",
            "title from the feed: {feed}"
        );
        assert_eq!(feed["url"], f.url("blog"));
        assert_eq!(feed["paused"], false);
        assert_eq!(feed["unreadCount"], 2);
        assert_eq!(feed["lastError"], Value::Null);
        assert!(feed["lastFetchedAt"].is_string(), "fetched: {feed}");
        let keys: Vec<&String> = feed.as_object().unwrap().keys().collect();
        assert_eq!(
            keys,
            [
                "createdAt",
                "id",
                "lastError",
                "lastErrorStatus",
                "lastFetchedAt",
                "paused",
                "title",
                "unreadCount",
                "url"
            ],
            "feed fields"
        );
        let (status, items) = f.get(&f.owner, "/items").await;
        assert_eq!(status, StatusCode::OK);
        let first = &items[0];
        assert_eq!(first["title"], "First", "newest first: {items}");
        assert_eq!(first["summary"], "About First", "html stripped");
        assert_eq!(first["link"], "https://example.test/a");
        assert_eq!(first["feedId"], feed["id"]);
        assert_eq!(first["feedTitle"], "Engineering & Co");
        assert_eq!(first["readAt"], Value::Null);
        assert!(first["publishedAt"].is_string());
        let (_, feeds) = f.get(&f.owner, "/feeds").await;
        assert_eq!(feeds, json!([feed]), "listed");
        // One refresh queued, an hour later.
        assert_eq!(
            f.pending().await,
            [json!({"feedId": feed["id"], "generation": 0})]
        );
    })
    .await;
}

#[tokio::test]
async fn a_wrong_address_fails_at_once_with_a_code_and_follows_nothing() {
    with_fixture(|f| async move {
        f.serve("page", "<html><body>Not a feed</body></html>", None);
        f.serve_status("broken", 500, "oops", None);
        for (url, status, code) in [
            (
                json!("ftp://example.test/feed"),
                StatusCode::BAD_REQUEST,
                Value::Null,
            ),
            (json!(5), StatusCode::BAD_REQUEST, Value::Null),
            (
                json!(f.url("page")),
                StatusCode::UNPROCESSABLE_ENTITY,
                json!("not_a_feed"),
            ),
            (
                json!(f.url("broken")),
                StatusCode::UNPROCESSABLE_ENTITY,
                json!("http_status"),
            ),
            (
                json!(f.url("missing")),
                StatusCode::UNPROCESSABLE_ENTITY,
                json!("http_status"),
            ),
        ] {
            let (answer, body) = f
                .send(Method::POST, &f.owner, "/feeds", json!({ "url": url }))
                .await;
            assert_eq!(answer, status, "{url}: {body}");
            if !code.is_null() {
                assert_eq!(body["code"], code, "{url}: {body}");
                assert!(body["message"].is_string(), "{url}: a fixed text");
            }
        }
        let (_, body) = f
            .send(
                Method::POST,
                &f.owner,
                "/feeds",
                json!({ "url": f.url("broken") }),
            )
            .await;
        assert_eq!(body["status"], 500, "the status of an http_status failure");
        let (_, body) = f
            .send(
                Method::POST,
                &f.owner,
                "/feeds",
                json!({ "url": "x", "title": "y" }),
            )
            .await;
        assert_eq!(body["statusCode"], 400, "unknown field: {body}");
        let (_, feeds) = f.get(&f.owner, "/feeds").await;
        assert_eq!(feeds, json!([]), "nothing followed");
        assert!(f.pending().await.is_empty(), "nothing queued");
    })
    .await;
}

#[tokio::test]
async fn a_manager_follows_a_feed_once_and_at_most_50() {
    with_fixture(|f| async move {
        f.serve("blog", &rss("Blog", &[("a", "A")]), None);
        f.add(&f.owner, "blog").await;
        let (status, body) = f
            .send(
                Method::POST,
                &f.owner,
                "/feeds",
                json!({ "url": f.url("blog") }),
            )
            .await;
        assert_eq!(
            (status, &body["code"]),
            (StatusCode::CONFLICT, &json!("feed_exists"))
        );
        // 49 more, seeded directly: 50 in all.
        sqlx::query(
            "insert into module_feeds.feed (id, manager_id, url, title) \
             select gen_random_uuid(), $1::uuid, 'https://example.test/' || n, 'Feed ' || n \
             from generate_series(1, 49) n",
        )
        .bind(&f.owner_id)
        .execute(&f.pool)
        .await
        .unwrap();
        f.serve("one-more", &rss("More", &[("m", "M")]), None);
        let (status, body) = f
            .send(
                Method::POST,
                &f.owner,
                "/feeds",
                json!({ "url": f.url("one-more") }),
            )
            .await;
        assert_eq!(
            (status, &body["code"]),
            (StatusCode::CONFLICT, &json!("too_many_feeds"))
        );
        assert_eq!(f.hits("one-more"), 0, "refused before any fetch");
        f.add(&f.other, "one-more").await;
    })
    .await;
}

#[tokio::test]
async fn a_feed_keeps_its_200_newest_items() {
    with_fixture(|f| async move {
        let guids: Vec<String> = (0..230).map(|n| format!("g{n:03}")).collect();
        let items: Vec<(&str, &str)> = guids.iter().map(|g| (g.as_str(), g.as_str())).collect();
        f.serve("big", &rss("Big", &items), None);
        let feed = f.add(&f.owner, "big").await;
        assert_eq!(feed["unreadCount"], 200, "capped");
        assert_eq!(f.items_stored().await, 200);
    })
    .await;
}

#[tokio::test]
async fn a_feed_is_renamed_paused_resumed_and_removed() {
    with_fixture(|f| async move {
        f.serve("blog", &rss("Blog", &[("a", "A")]), None);
        let feed = f.add(&f.owner, "blog").await;
        let path = format!("/feeds/{}", feed["id"].as_str().unwrap());
        let (status, changed) = f
            .send(
                Method::PATCH,
                &f.owner,
                &path,
                json!({ "title": "  Team blog " }),
            )
            .await;
        assert_eq!(
            (status, &changed["title"]),
            (StatusCode::OK, &json!("Team blog"))
        );
        for broken in [
            json!({"title": ""}),
            json!({"paused": "yes"}),
            json!({"url": "x"}),
        ] {
            let (status, _) = f.send(Method::PATCH, &f.owner, &path, broken.clone()).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{broken}");
        }
        let (_, paused) = f
            .send(Method::PATCH, &f.owner, &path, json!({ "paused": true }))
            .await;
        assert_eq!(paused["paused"], true);
        let (status, body) = f
            .send(
                Method::POST,
                &f.owner,
                &format!("{path}/refresh"),
                json!({}),
            )
            .await;
        assert_eq!(
            (status, &body["code"]),
            (StatusCode::CONFLICT, &json!("feed_paused"))
        );
        // The hourly job queued at add time is retired by the pause.
        f.make_due().await;
        f.run_jobs().await;
        assert_eq!(f.hits("blog"), 1, "a paused feed is not fetched");
        let (_, resumed) = f
            .send(Method::PATCH, &f.owner, &path, json!({ "paused": false }))
            .await;
        assert_eq!(resumed["paused"], false);
        f.run_jobs().await;
        assert_eq!(f.hits("blog"), 2, "resuming refreshes at once");
        let (status, _) = f.send(Method::DELETE, &f.owner, &path, json!({})).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        assert_eq!(f.items_stored().await, 0, "its items go with it");
        let (status, _) = f.send(Method::DELETE, &f.owner, &path, json!({})).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "gone");
        let (status, _) = f
            .send(Method::DELETE, &f.owner, "/feeds/not-a-uuid", json!({}))
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    })
    .await;
}

#[tokio::test]
async fn refresh_now_runs_at_once_and_at_most_once_a_minute() {
    with_fixture(|f| async move {
        f.serve("blog", &rss("Blog", &[("a", "A")]), None);
        let feed = f.add(&f.owner, "blog").await;
        let path = format!("/feeds/{}/refresh", feed["id"].as_str().unwrap());
        let (status, body) = f.send(Method::POST, &f.owner, &path, json!({})).await;
        assert_eq!(status, StatusCode::ACCEPTED, "{body}");
        f.serve("blog", &rss("Blog", &[("b", "B"), ("a", "A")]), None);
        f.run_jobs().await;
        assert_eq!(f.hits("blog"), 2, "refreshed at once");
        let (_, items) = f.get(&f.owner, "/items").await;
        assert_eq!(items.as_array().unwrap().len(), 2, "the new item came");
        let (status, body) = f.send(Method::POST, &f.owner, &path, json!({})).await;
        assert_eq!(
            (status, &body["code"]),
            (StatusCode::TOO_MANY_REQUESTS, &json!("refresh_too_soon"))
        );
        let job = |generation: i64| json!({"feedId": feed["id"], "generation": generation});
        assert_eq!(
            f.pending().await,
            [job(0), job(2)],
            "the add-time job and the next one"
        );
        f.make_due().await;
        f.run_jobs().await;
        assert_eq!(
            f.hits("blog"),
            3,
            "the retired add-time job fetches nothing"
        );
        assert_eq!(f.pending().await, [job(3)], "one live chain");
    })
    .await;
}

#[tokio::test]
async fn items_are_filtered_and_marked_read() {
    with_fixture(|f| async move {
        f.serve("one", &rss("One", &[("a", "A"), ("b", "B")]), None);
        f.serve("two", &rss("Two", &[("c", "C")]), None);
        let one = f.add(&f.owner, "one").await;
        let two = f.add(&f.owner, "two").await;
        let (_, items) = f
            .get(
                &f.owner,
                &format!("/items?feed={}", one["id"].as_str().unwrap()),
            )
            .await;
        assert_eq!(items.as_array().unwrap().len(), 2, "one feed");
        let first = items[0]["id"].clone();
        let (status, marked) = f
            .send(
                Method::POST,
                &f.owner,
                "/items/read",
                json!({ "ids": [first] }),
            )
            .await;
        assert_eq!((status, marked), (StatusCode::OK, json!({"marked": 1})));
        let (_, unread) = f.get(&f.owner, "/items?unread=true").await;
        assert_eq!(unread.as_array().unwrap().len(), 2, "two left unread");
        let (_, all) = f.get(&f.owner, "/items").await;
        assert_eq!(all.as_array().unwrap().len(), 3, "read ones still listed");
        let (_, marked) = f
            .send(
                Method::POST,
                &f.owner,
                "/items/read",
                json!({ "feed": two["id"] }),
            )
            .await;
        assert_eq!(marked, json!({"marked": 1}), "all of a feed");
        let (_, feeds) = f.get(&f.owner, "/feeds").await;
        let counts: Vec<&Value> = feeds
            .as_array()
            .unwrap()
            .iter()
            .map(|f| &f["unreadCount"])
            .collect();
        assert_eq!(counts, [&json!(1), &json!(0)], "unread counts per feed");
        for broken in [
            json!({}),
            json!({"ids": []}),
            json!({"ids": ["nope"]}),
            json!({"ids": [first], "feed": two["id"]}),
            json!({"feed": "nope"}),
        ] {
            let (status, _) = f
                .send(Method::POST, &f.owner, "/items/read", broken.clone())
                .await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{broken}");
        }
        for query in ["?unread=maybe", "?feed=nope"] {
            let (status, _) = f.get(&f.owner, &format!("/items{query}")).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{query}");
        }
    })
    .await;
}
