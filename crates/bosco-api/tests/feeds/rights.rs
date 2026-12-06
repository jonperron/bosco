//! The rights rows: every route as the owner, as another manager (404, as a missing feed) and
//! with no session (401).

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};

use crate::fixture::{call, rss, with_fixture};

#[tokio::test]
async fn every_route_answers_by_who_asks() {
    with_fixture(|f| async move {
        f.serve("blog", &rss("Blog", &[("a", "A")]), None);
        let feed = f.add(&f.owner, "blog").await;
        let id = feed["id"].as_str().unwrap().to_owned();
        let (_, items) = f.get(&f.owner, "/items").await;
        let item = items[0]["id"].clone();
        // (method, path, body, owner's status, other manager's status)
        let rows: Vec<(Method, String, Option<Value>, StatusCode, StatusCode)> = vec![
            // Another manager's ids are skipped: 200, nothing marked.
            (
                Method::POST,
                "/items/read".into(),
                Some(json!({ "ids": [item] })),
                StatusCode::OK,
                StatusCode::OK,
            ),
            (
                Method::GET,
                format!("/items?feed={id}"),
                None,
                StatusCode::OK,
                StatusCode::NOT_FOUND,
            ),
            (
                Method::POST,
                "/items/read".into(),
                Some(json!({ "feed": id })),
                StatusCode::OK,
                StatusCode::NOT_FOUND,
            ),
            (
                Method::PATCH,
                format!("/feeds/{id}"),
                Some(json!({ "title": "Mine" })),
                StatusCode::OK,
                StatusCode::NOT_FOUND,
            ),
            (
                Method::POST,
                format!("/feeds/{id}/refresh"),
                None,
                StatusCode::ACCEPTED,
                StatusCode::NOT_FOUND,
            ),
            (
                Method::DELETE,
                format!("/feeds/{id}"),
                None,
                StatusCode::NO_CONTENT,
                StatusCode::NOT_FOUND,
            ),
        ];
        for (method, path, body, owner_status, other_status) in rows {
            let uri = format!("{}{path}", crate::fixture::BASE);
            let (status, answer) = call(&f.app, method.clone(), &uri, "", body.clone()).await;
            assert_eq!(
                status,
                StatusCode::UNAUTHORIZED,
                "anonymous {method} {path}: {answer}"
            );
            let (status, answer) = call(&f.app, method.clone(), &uri, &f.other, body.clone()).await;
            assert_eq!(
                status, other_status,
                "other manager {method} {path}: {answer}"
            );
            if other_status == StatusCode::NOT_FOUND {
                assert_eq!(answer["code"], "feed_not_found", "{method} {path}");
            }
            let (status, answer) = call(&f.app, method.clone(), &uri, &f.owner, body).await;
            assert_eq!(status, owner_status, "owner {method} {path}: {answer}");
        }
        for path in ["/feeds", "/items"] {
            let uri = format!("{}{path}", crate::fixture::BASE);
            let (status, _) = call(&f.app, Method::GET, &uri, "", None).await;
            assert_eq!(status, StatusCode::UNAUTHORIZED, "anonymous GET {path}");
        }
        let (status, _) = call(
            &f.app,
            Method::POST,
            &format!("{}/feeds", crate::fixture::BASE),
            "",
            Some(json!({ "url": f.url("blog") })),
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "anonymous POST /feeds");
        assert_eq!(f.hits("blog"), 1, "nobody but the owner fetched");
    })
    .await;
}

#[tokio::test]
async fn another_managers_feeds_and_items_stay_out_of_sight() {
    with_fixture(|f| async move {
        f.serve("blog", &rss("Blog", &[("a", "A"), ("b", "B")]), None);
        let feed = f.add(&f.owner, "blog").await;
        let (_, items) = f.get(&f.owner, "/items").await;
        let ids: Vec<Value> = items
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["id"].clone())
            .collect();
        for (path, token) in [("/feeds", &f.other), ("/items", &f.other)] {
            let (status, list) = f.get(token, path).await;
            assert_eq!(
                (status, list),
                (StatusCode::OK, json!([])),
                "other's {path}"
            );
        }
        // Marking another manager's item ids marks nothing.
        let (status, marked) = f
            .send(Method::POST, &f.other, "/items/read", json!({ "ids": ids }))
            .await;
        assert_eq!(
            (status, &marked["marked"]),
            (StatusCode::OK, &json!(0)),
            "{marked}"
        );
        // The other manager may follow the same URL: feeds are personal.
        let theirs = f.add(&f.other, "blog").await;
        assert_ne!(theirs["id"], feed["id"], "a feed each");
        let (_, list) = f.get(&f.owner, "/items?unread=true").await;
        assert_eq!(list.as_array().unwrap().len(), 2, "owner's items unread");
    })
    .await;
}
