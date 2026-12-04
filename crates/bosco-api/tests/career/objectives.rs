//! Objectives of a person the caller manages, their links to 1:1s, and the career profile that
//! counts them.

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};

use crate::fixture::{Fixture, hand_over, with_fixture};

async fn objective(f: &Fixture, body: Value) -> Value {
    let route = format!("/people/{}/objectives", f.pat);
    let (status, created) = f
        .career(&f.off, &f.current, Method::POST, &route, Some(body))
        .await;
    assert_eq!(status, StatusCode::CREATED, "created: {created}");
    created
}

#[tokio::test]
async fn objectives_year_lists_key_results_in_order_and_linked_one_on_ones() {
    with_fixture(|f| async move {
        let created = objective(
            &f,
            json!({ "year": 2026, "title": " Ship v1 ", "dueOn": "2026-06-30" }),
        )
        .await;
        assert_eq!(
            (&created["title"], &created["status"]),
            (&json!("Ship v1"), &json!("on_track"))
        );
        assert_eq!(
            (&created["progress"], &created["closedOn"]),
            (&json!(0), &Value::Null)
        );
        objective(&f, json!({ "year": 2025, "title": "Older" })).await;
        let id = created["id"].as_str().unwrap();
        for text in ["First", "Second"] {
            let route = format!("/objectives/{id}/key-results");
            let (status, _) = f
                .career(
                    &f.off,
                    &f.current,
                    Method::POST,
                    &route,
                    Some(json!({ "text": text })),
                )
                .await;
            assert_eq!(status, StatusCode::CREATED, "key result {text}");
        }
        let (one, _, _) = f.seed(&f.current).await;
        let link = format!("/objectives/{id}/one-on-ones/{one}");
        for run in ["linked", "linked again"] {
            let (status, _) = f.career(&f.off, &f.current, Method::PUT, &link, None).await;
            assert_eq!(status, StatusCode::NO_CONTENT, "{run}");
        }
        let route = format!("/people/{}/objectives?year=2026", f.pat);
        let (status, listed) = f
            .career(&f.off, &f.current, Method::GET, &route, None)
            .await;
        assert_eq!(status, StatusCode::OK, "listed");
        assert_eq!(listed.as_array().unwrap().len(), 1, "one year only");
        let texts: Vec<&Value> = listed[0]["keyResults"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| &r["text"])
            .collect();
        assert_eq!(texts, [&json!("First"), &json!("Second")], "positions");
        assert_eq!(listed[0]["oneOnOneIds"], json!([one]), "linked once");
        assert_eq!(listed[0]["dueOn"], "2026-06-30", "day as sent");
        let (status, _) = f
            .career(&f.off, &f.current, Method::DELETE, &link, None)
            .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "unlinked");
        let (status, body) = f
            .career(&f.off, &f.current, Method::DELETE, &link, None)
            .await;
        assert_eq!(
            (status, &body["code"]),
            (StatusCode::NOT_FOUND, &json!("item_not_found"))
        );
    })
    .await;
}

#[tokio::test]
async fn objectives_closed_keep_the_day_they_first_closed() {
    with_fixture(|f| async move {
        let created = objective(
            &f,
            json!({ "year": 2026, "title": "Close", "status": "done" }),
        )
        .await;
        let closed = created["closedOn"].as_str().unwrap().to_owned();
        let route = format!("/objectives/{}", created["id"].as_str().unwrap());
        sqlx::query("update objective set closed_on = '2026-01-02'")
            .execute(f.module_pool())
            .await
            .unwrap();
        let carried = Some(json!({ "status": "carried_over", "dueOn": null }));
        let (status, _) = f
            .career(&f.off, &f.current, Method::PATCH, &route, carried)
            .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "carried over");
        let list = format!("/people/{}/objectives?year=2026", f.pat);
        let (_, listed) = f.career(&f.off, &f.current, Method::GET, &list, None).await;
        assert_eq!(listed[0]["closedOn"], "2026-01-02", "kept, not {closed}");
        let reopened = Some(json!({ "status": "at_risk", "progress": 40 }));
        f.career(&f.off, &f.current, Method::PATCH, &route, reopened)
            .await;
        let (_, listed) = f.career(&f.off, &f.current, Method::GET, &list, None).await;
        assert_eq!(
            (&listed[0]["closedOn"], &listed[0]["progress"]),
            (&Value::Null, &json!(40))
        );
    })
    .await;
}

#[tokio::test]
async fn objectives_invalid_bodies_ids_and_year_answer_bad_request() {
    with_fixture(|f| async move {
        let created = objective(&f, json!({ "year": 2026, "title": "Valid" })).await;
        let one = format!("/objectives/{}", created["id"].as_str().unwrap());
        let people = format!("/people/{}/objectives", f.pat);
        let cases = [
            (
                Method::POST,
                people.clone(),
                Some(json!({ "year": 1999, "title": "x" })),
            ),
            (
                Method::POST,
                people.clone(),
                Some(json!({ "year": 2026, "title": "  " })),
            ),
            (
                Method::POST,
                people.clone(),
                Some(json!({ "year": 2026, "title": "x", "dueOn": "30/06" })),
            ),
            (
                Method::PATCH,
                one.clone(),
                Some(json!({ "status": "late" })),
            ),
            (Method::PATCH, one.clone(), Some(json!({ "progress": 101 }))),
            (Method::PATCH, one.clone(), Some(json!({ "title": null }))),
            (Method::GET, format!("{people}?year=soon"), None),
            (Method::GET, format!("{people}?year=1999"), None),
            (Method::GET, people.clone(), None),
            (
                Method::GET,
                "/people/not-a-uuid/objectives?year=2026".to_owned(),
                None,
            ),
        ];
        for (method, route, body) in cases {
            let label = format!("{method} {route} {body:?}");
            let (status, _) = f.career(&f.off, &f.current, method, &route, body).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{label}");
        }
    })
    .await;
}

#[tokio::test]
async fn objectives_follow_the_person_to_the_new_manager() {
    with_fixture(|f| async move {
        let created = objective(&f, json!({ "year": 2026, "title": "Moves" })).await;
        let (one, _, _) = f.seed(&f.current).await;
        let id = created["id"].as_str().unwrap();
        hand_over(&f.off, &f.current, &f.pat, "other").await;
        let list = format!("/people/{}/objectives?year=2026", f.pat);
        let (status, listed) = f.career(&f.off, &f.other, Method::GET, &list, None).await;
        assert_eq!(
            (status, &listed[0]["id"]),
            (StatusCode::OK, &json!(id)),
            "new manager"
        );
        let (status, body) = f.career(&f.off, &f.current, Method::GET, &list, None).await;
        assert_eq!(
            (status, &body["code"]),
            (StatusCode::NOT_FOUND, &json!("person_not_managed"))
        );
        // The previous manager's 1:1 is archived for the new one: not theirs to link.
        let link = format!("/objectives/{id}/one-on-ones/{one}");
        let (status, body) = f.career(&f.off, &f.other, Method::PUT, &link, None).await;
        assert_eq!(
            (status, &body["code"]),
            (StatusCode::NOT_FOUND, &json!("one_on_one_not_found"))
        );
        let (status, body) = f.career(&f.off, &f.current, Method::PUT, &link, None).await;
        assert_eq!(
            (status, &body["code"]),
            (StatusCode::NOT_FOUND, &json!("objective_not_found"))
        );
    })
    .await;
}

#[tokio::test]
async fn profile_counts_records_and_lists_objectives_done_newest_first() {
    with_fixture(|f| async move {
        let profile = format!("/people/{}/profile", f.pat);
        let (status, empty) = f
            .career(&f.off, &f.current, Method::GET, &profile, None)
            .await;
        let zeros = json!({
            "counts": { "oneOnOnes": 0, "objectives": 0, "trainingItems": 0 },
            "history": [],
        });
        assert_eq!((status, empty), (StatusCode::OK, zeros), "no career data");
        f.seed(&f.current).await;
        for (title, year) in [("Beta", 2025), ("Alpha", 2026)] {
            objective(
                &f,
                json!({ "year": year, "title": title, "status": "done" }),
            )
            .await;
        }
        objective(&f, json!({ "year": 2026, "title": "Open" })).await;
        let (_, read) = f
            .career(&f.off, &f.current, Method::GET, &profile, None)
            .await;
        assert_eq!(
            read["counts"],
            json!({ "oneOnOnes": 1, "objectives": 3, "trainingItems": 0 })
        );
        let titles: Vec<&Value> = read["history"]
            .as_array()
            .unwrap()
            .iter()
            .map(|line| &line["title"])
            .collect();
        assert_eq!(
            titles,
            [&json!("Alpha"), &json!("Beta")],
            "same day: by title"
        );
        assert_eq!(read["history"][0]["kind"], "objective_done", "kind");
        let invalid = "/people/not-a-uuid/profile";
        let (status, _) = f
            .career(&f.off, &f.current, Method::GET, invalid, None)
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "invalid id");
        let (status, _) = f
            .career(&f.off, &f.other, Method::GET, &profile, None)
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "not managed");
    })
    .await;
}
