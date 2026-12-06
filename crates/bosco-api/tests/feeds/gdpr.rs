//! The GDPR hooks through the core routes: a manager's export of themselves lists their feed
//! URLs and titles (not the items), nobody else's export has a feeds section, and erasing a
//! manager deletes their feeds and items, other managers' staying.

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};

use crate::fixture::{call, rss, with_fixture};

#[tokio::test]
async fn gdpr_export_of_a_manager_lists_their_feed_urls_and_titles() {
    with_fixture(|f| async move {
        f.serve("blog", &rss("Blog", &[("a", "A")]), None);
        f.serve("news", &rss("News", &[("n", "N")]), None);
        f.add(&f.owner, "blog").await;
        f.add(&f.other, "news").await;
        let uri = format!("/api/people/{}/export", f.owner_id);
        let (status, exported) = call(&f.app, Method::GET, &uri, &f.owner, None).await;
        assert_eq!(status, StatusCode::OK, "export: {exported}");
        assert_eq!(
            exported["modules"]["feeds"],
            json!({"feeds": [{"url": f.url("blog"), "title": "Blog"}]}),
            "the owner's feeds, no items"
        );
        // A report's export: no feeds section.
        let body = json!({"displayName": "Kim", "email": "kim@example.test"});
        let (status, kim) = call(&f.app, Method::POST, "/api/people", &f.owner, Some(body)).await;
        assert_eq!(status, StatusCode::CREATED);
        let uri = format!("/api/people/{}/export", kim["id"].as_str().unwrap());
        let (status, exported) = call(&f.app, Method::GET, &uri, &f.owner, None).await;
        assert_eq!(status, StatusCode::OK, "export: {exported}");
        assert_eq!(
            exported["modules"]["feeds"],
            Value::Null,
            "no section: {exported}"
        );
    })
    .await;
}

#[tokio::test]
async fn gdpr_erase_manager_deletes_their_feeds_and_items_only() {
    with_fixture(|f| async move {
        f.serve("blog", &rss("Blog", &[("a", "A"), ("b", "B")]), None);
        f.add(&f.owner, "blog").await;
        f.add(&f.other, "blog").await;
        assert_eq!(f.items_stored().await, 4, "two items each");
        let me = format!("/api/people/{}", f.owner_id);
        let (status, body) = call(&f.app, Method::DELETE, &me, &f.owner, None).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "owner erased: {body}");
        assert_eq!(f.items_stored().await, 2, "the other manager's items stay");
        let feeds: i64 = sqlx::query_scalar("select count(*) from module_feeds.feed")
            .fetch_one(&f.pool)
            .await
            .unwrap();
        assert_eq!(feeds, 1, "the other manager's feed stays");
        let (status, list) = f.get(&f.other, "/feeds").await;
        assert_eq!(
            (status, list.as_array().unwrap().len()),
            (StatusCode::OK, 1)
        );
        // The erased manager's queued refresh is gone with them.
        let jobs: i64 =
            sqlx::query_scalar("select count(*) from bosco_jobs.job where manager_id = $1::uuid")
                .bind(&f.owner_id)
                .fetch_one(&f.pool)
                .await
                .unwrap();
        assert_eq!(jobs, 0, "no job left for the erased manager");
    })
    .await;
}
