//! The training plan rights matrix (the training rows of the `it.each(ROWS)` table of the Nest
//! training plan test): only Pat's current manager reads or writes Pat's training items, and
//! only the team's manager its pool; previous, other, n+2 and keyless answer 404
//! (person_not_managed, or team_not_found for a pool), an account with no person 403, an
//! anonymous caller 401. Each row runs on a fresh app, with a fresh item of Pat's.

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};

use crate::fixture::{Fixture, with_fixture};
use crate::growth::about_pat;
use crate::growth_rights::actors;
use crate::training::{YEAR, add, budget, item, items, train};

const ROUTES: [(&str, StatusCode); 6] = [
    ("listItems", StatusCode::OK),
    ("createItem", StatusCode::CREATED),
    ("updateItem", StatusCode::OK),
    ("removeItem", StatusCode::NO_CONTENT),
    ("readBudget", StatusCode::OK),
    ("setBudget", StatusCode::OK),
];

fn request(f: &Fixture, route: &str, team: &str, id: &str) -> (Method, String, Option<Value>) {
    let one = about_pat(f, &format!("{}/{id}", items()));
    match route {
        "listItems" => (Method::GET, about_pat(f, items()), None),
        "createItem" => (Method::POST, about_pat(f, items()), Some(item(json!({})))),
        "updateItem" => (Method::PUT, one, Some(item(json!({ "status": "done" })))),
        "removeItem" => (Method::DELETE, one, None),
        "readBudget" => (Method::GET, budget(team, YEAR), None),
        _ => (
            Method::PUT,
            budget(team, YEAR),
            Some(json!({ "allocatedCents": 500_000 })),
        ),
    }
}

#[tokio::test]
async fn training_rights_answer_per_actor_and_route() {
    with_fixture(|f| async move {
        let trained = train(&f, &f.off).await;
        let mut failures = Vec::new();
        for (actor, token, refusal) in actors(&f) {
            for (route, allowed) in ROUTES {
                let app = f.app(true, false);
                let (status, created) = add(&f, &app, &f.current, item(json!({}))).await;
                assert_eq!(status, StatusCode::CREATED, "seed: {created}");
                let id = created["id"].as_str().unwrap();
                let (method, uri, body) = request(&f, route, &trained.team, id);
                let (status, answer) = f.career(&app, &token, method, &uri, body).await;
                let expected = refusal.unwrap_or(allowed);
                let missing = if route.ends_with("Budget") {
                    "team_not_found"
                } else {
                    "person_not_managed"
                };
                let coded = expected != StatusCode::NOT_FOUND || answer["code"] == json!(missing);
                if status != expected || !coded {
                    failures.push(format!(
                        "{actor} x {route}: {status}, want {expected} {answer}"
                    ));
                }
            }
        }
        assert!(failures.is_empty(), "rows failed:\n{}", failures.join("\n"));
    })
    .await;
}
