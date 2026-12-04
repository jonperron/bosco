//! The career path rights matrix (the `it.each(ROWS)` table of the Nest test): shared by the
//! install, so every manager reads and edits, whoever they manage; an account with no person is
//! refused, an anonymous caller asked to sign in. Each row runs on a fresh app and fresh path.

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};

use crate::fixture::{Fixture, with_fixture};
use crate::paths::{Seeded, seed};

const ROUTES: [(&str, StatusCode); 15] = [
    ("list", StatusCode::OK),
    ("create", StatusCode::CREATED),
    ("read", StatusCode::OK),
    ("rename", StatusCode::NO_CONTENT),
    ("remove", StatusCode::NO_CONTENT),
    ("addLevel", StatusCode::CREATED),
    ("reorderLevels", StatusCode::NO_CONTENT),
    ("renameLevel", StatusCode::NO_CONTENT),
    ("removeLevel", StatusCode::NO_CONTENT),
    ("addCompetency", StatusCode::CREATED),
    ("reorderCompetencies", StatusCode::NO_CONTENT),
    ("renameCompetency", StatusCode::NO_CONTENT),
    ("removeCompetency", StatusCode::NO_CONTENT),
    ("readCell", StatusCode::OK),
    ("updateCell", StatusCode::OK),
];

fn request(route: &str, seeded: &Seeded) -> (Method, String, Option<Value>) {
    let path = format!("/career-paths/{}", seeded.path);
    let ([level, next_level], [competency, next_competency]) =
        (&seeded.levels, &seeded.competencies);
    let name = Some(json!({ "name": "Renamed" }));
    match route {
        "list" => (Method::GET, "/career-paths".into(), None),
        "create" => (Method::POST, "/career-paths".into(), name),
        "read" => (Method::GET, path, None),
        "rename" => (Method::PATCH, path, name),
        "remove" => (Method::DELETE, path, None),
        "addLevel" => (Method::POST, format!("{path}/levels"), name),
        "reorderLevels" => (
            Method::PUT,
            format!("{path}/levels/order"),
            Some(json!({ "levelIds": [next_level, level] })),
        ),
        "renameLevel" => (Method::PATCH, format!("{path}/levels/{level}"), name),
        "removeLevel" => (Method::DELETE, format!("{path}/levels/{level}"), None),
        "addCompetency" => (Method::POST, format!("{path}/competencies"), name),
        "reorderCompetencies" => (
            Method::PUT,
            format!("{path}/competencies/order"),
            Some(json!({ "competencyIds": [next_competency, competency] })),
        ),
        "renameCompetency" => (
            Method::PATCH,
            format!("{path}/competencies/{competency}"),
            name,
        ),
        "removeCompetency" => (
            Method::DELETE,
            format!("{path}/competencies/{competency}"),
            None,
        ),
        "readCell" => (
            Method::GET,
            format!("{path}/cells/{level}/{competency}"),
            None,
        ),
        _ => (
            Method::PUT,
            format!("{path}/cells/{level}/{competency}"),
            Some(json!({ "expectedLevel": 3, "description": "Owns a feature end to end." })),
        ),
    }
}

fn actors(f: &Fixture) -> [(&'static str, String, Option<StatusCode>); 6] {
    [
        ("current", f.current.clone(), None),
        ("previous", f.previous.clone(), None),
        ("other", f.other.clone(), None),
        ("nPlus2", f.n_plus_2.clone(), None),
        ("unlinked", f.unlinked.clone(), Some(StatusCode::FORBIDDEN)),
        ("anonymous", String::new(), Some(StatusCode::UNAUTHORIZED)),
    ]
}

#[tokio::test]
async fn paths_rights_answer_per_actor_and_route() {
    with_fixture(|f| async move {
        let mut failures = Vec::new();
        for (actor, token, refusal) in actors(&f) {
            for (route, allowed) in ROUTES {
                let seeded = seed(&f, &f.current_id).await;
                let app = f.app(true, false);
                let (method, path, body) = request(route, &seeded);
                let (status, answer) = f.career(&app, &token, method, &path, body).await;
                let expected = refusal.unwrap_or(allowed);
                if status != expected {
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
