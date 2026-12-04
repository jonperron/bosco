//! The plan builder rights matrix (the `plan builder rights` table of the Nest plan builder
//! test): only Pat's current manager reads the gap or saves a plan; previous, other, n+2 and
//! keyless answer 404 person_not_managed, an account with no person 403, an anonymous caller
//! 401. Each row runs on a fresh app.

use axum::http::{Method, StatusCode};
use serde_json::json;

use crate::fixture::with_fixture;
use crate::growth::about_pat;
use crate::growth_rights::actors;
use crate::plan_builder::{create_path, gap_route, plan};

const ROUTES: [(&str, StatusCode); 2] = [("gap", StatusCode::OK), ("save", StatusCode::CREATED)];

#[tokio::test]
async fn plan_builder_rights_answer_per_actor_and_route() {
    with_fixture(|f| async move {
        let career = create_path(&f).await;
        let mut failures = Vec::new();
        for (actor, token, refusal) in actors(&f) {
            for (route, allowed) in ROUTES {
                let app = f.app(true, false);
                let (method, uri, body) = match route {
                    "gap" => (Method::GET, gap_route(&f, &career, &career.path), None),
                    _ => (
                        Method::POST,
                        about_pat(&f, "/plan-builder"),
                        Some(plan(&career, json!({}))),
                    ),
                };
                let (status, answer) = f.career(&app, &token, method, &uri, body).await;
                let expected = refusal.unwrap_or(allowed);
                let coded = expected != StatusCode::NOT_FOUND
                    || answer["code"] == json!("person_not_managed");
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
