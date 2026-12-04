//! Objective links to 1:1s and key results refused where Nest refuses them, and the profile's
//! history ordering and cap.

use axum::http::{Method, StatusCode};
use bosco_module_career::archive_handed_over;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::fixture::{Fixture, hand_over, person_of, with_fixture};
use crate::rights::seed_objective;

/// A 1:1 by `token` about `person`.
async fn one_on_one(f: &Fixture, token: &str, person: &str) -> String {
    let route = format!("/people/{person}/one-on-ones");
    let at = Some(json!({ "scheduledAt": "2026-11-30T09:00:00.000Z" }));
    let (status, created) = f.career(&f.off, token, Method::POST, &route, at).await;
    assert_eq!(status, StatusCode::CREATED, "1:1 about {person}: {created}");
    created["id"].as_str().unwrap().to_owned()
}

async fn link(f: &Fixture, token: &str, objective: &str, one: &str) -> (StatusCode, Value) {
    let route = format!("/objectives/{objective}/one-on-ones/{one}");
    let (status, body) = f.career(&f.off, token, Method::PUT, &route, None).await;
    (status, body["code"].clone())
}

#[tokio::test]
async fn objectives_link_of_another_persons_or_unknown_one_on_one_is_refused() {
    with_fixture(|f| async move {
        let [id, ..] = seed_objective(&f, &f.off).await;
        let second = person_of(&f.off, &f.current, "Second").await;
        let elsewhere = one_on_one(&f, &f.current, &second).await;
        assert_eq!(
            link(&f, &f.current, &id, &elsewhere).await,
            (StatusCode::CONFLICT, json!("one_on_one_not_linkable")),
            "another person's 1:1"
        );
        let unknown = "00000000-0000-4000-8000-000000000000";
        assert_eq!(
            link(&f, &f.current, &id, unknown).await,
            (StatusCode::NOT_FOUND, json!("one_on_one_not_found")),
            "unknown"
        );
        // n_plus_2's active 1:1 about current: not current's, so not even said to exist.
        let theirs = one_on_one(&f, &f.n_plus_2, &f.current_id).await;
        assert_eq!(
            link(&f, &f.current, &id, &theirs).await,
            (StatusCode::NOT_FOUND, json!("one_on_one_not_found")),
            "n_plus_2's"
        );
    })
    .await;
}

#[tokio::test]
async fn objectives_link_of_a_one_on_one_archived_by_a_handover_answers_not_linkable() {
    with_fixture(|f| async move {
        let [id, _, _, free] = seed_objective(&f, &f.off).await;
        hand_over(&f.off, &f.current, &f.pat, "other").await;
        let (pat, author) = (
            Uuid::parse_str(&f.pat).unwrap(),
            Uuid::parse_str(&f.current_id).unwrap(),
        );
        archive_handed_over(f.module_pool(), pat, author)
            .await
            .unwrap();
        hand_over(&f.off, &f.other, &f.pat, "current").await;
        // current manages Pat again; their old 1:1 stays archived.
        assert_eq!(
            link(&f, &f.current, &id, &free).await,
            (StatusCode::CONFLICT, json!("one_on_one_not_linkable"))
        );
    })
    .await;
}

#[tokio::test]
async fn objectives_key_result_removed_or_crossed_answers_not_found() {
    with_fixture(|f| async move {
        let [id, key_result, ..] = seed_objective(&f, &f.off).await;
        let route = format!("/people/{}/objectives", f.pat);
        let body = Some(json!({ "year": 2026, "title": "Second" }));
        let (_, second) = f
            .career(&f.off, &f.current, Method::POST, &route, body)
            .await;
        let crossed = format!(
            "/objectives/{}/key-results/{key_result}",
            second["id"].as_str().unwrap()
        );
        let text = || Some(json!({ "text": "Through the wrong objective" }));
        let (status, _) = f
            .career(&f.off, &f.current, Method::PATCH, &crossed, text())
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "through another objective");
        let own = format!("/objectives/{id}/key-results/{key_result}");
        let (status, _) = f
            .career(&f.off, &f.current, Method::DELETE, &own, None)
            .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "removed");
        let (status, body) = f
            .career(&f.off, &f.current, Method::PATCH, &own, text())
            .await;
        assert_eq!(
            (status, &body["code"]),
            (StatusCode::NOT_FOUND, &json!("item_not_found")),
            "gone"
        );
    })
    .await;
}

#[tokio::test]
async fn profile_history_orders_newest_first_then_by_title_and_caps_at_fifty() {
    with_fixture(|f| async move {
        let route = format!("/people/{}/objectives", f.pat);
        for (year, title) in [
            (2026, "Mentor a joiner"),
            (2025, "Older one"),
            (2025, "Another older one"),
        ] {
            let body = Some(json!({ "year": year, "title": title, "status": "done" }));
            let (status, _) = f
                .career(&f.off, &f.current, Method::POST, &route, body)
                .await;
            assert_eq!(status, StatusCode::CREATED, "{title}");
        }
        let pat = Uuid::parse_str(&f.pat).unwrap();
        sqlx::query(
            "update module_career.objective set closed_on = '2025-06-01' \
             where person_id = $1 and year = 2025",
        )
        .bind(pat)
        .execute(&f.pool)
        .await
        .unwrap();
        let profile = format!("/people/{}/profile", f.pat);
        let (_, read) = f
            .career(&f.off, &f.current, Method::GET, &profile, None)
            .await;
        let titles: Vec<&str> = read["history"]
            .as_array()
            .unwrap()
            .iter()
            .map(|line| line["title"].as_str().unwrap())
            .collect();
        assert_eq!(
            titles,
            ["Mentor a joiner", "Another older one", "Older one"],
            "order"
        );
        sqlx::query(
            "insert into module_career.objective (id, person_id, year, title, status, closed_on) \
             select gen_random_uuid(), $1, 2024, 'Bulk ' || n, 'done', '2024-01-01' \
             from generate_series(1, 60) as n",
        )
        .bind(pat)
        .execute(&f.pool)
        .await
        .unwrap();
        let (_, capped) = f
            .career(&f.off, &f.current, Method::GET, &profile, None)
            .await;
        assert_eq!(capped["history"].as_array().unwrap().len(), 50, "capped");
        assert_eq!(capped["counts"]["objectives"], 63, "counts every objective");
    })
    .await;
}

#[tokio::test]
async fn objectives_key_results_past_twenty_answer_too_many_items() {
    with_fixture(|f| async move {
        let [id, ..] = seed_objective(&f, &f.off).await;
        // The seed added one key result: 19 more fill the objective.
        sqlx::query(
            "insert into module_career.objective_key_result (id, objective_id, position, text) \
             select gen_random_uuid(), $1, 10 + n, 'Filler' from generate_series(1, 19) n",
        )
        .bind(Uuid::parse_str(&id).unwrap())
        .execute(&f.pool)
        .await
        .unwrap();
        let route = format!("/objectives/{id}/key-results");
        let body = Some(json!({ "text": "One too many" }));
        let (status, answer) = f
            .career(&f.off, &f.current, Method::POST, &route, body)
            .await;
        assert_eq!(
            (status, &answer["code"]),
            (StatusCode::CONFLICT, &json!("too_many_items"))
        );
    })
    .await;
}
