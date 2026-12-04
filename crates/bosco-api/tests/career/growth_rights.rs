//! The growth rights matrix (the growth rows of the `it.each(ROWS)` table of the Nest training
//! plan test): only Pat's current manager reads or writes Pat's placement, assessments and
//! skills; previous, other, n+2 and keyless answer 404 person_not_managed, an account with no
//! person 403, an anonymous caller 401. Each row runs on a fresh app, Pat's rows re-seeded.

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};

use crate::fixture::{Fixture, with_fixture};
use crate::growth::{about_pat, grow};
use crate::paths::{Seeded, seed};

const ROUTES: [(&str, StatusCode); 9] = [
    ("readPlacement", StatusCode::OK),
    ("setPlacement", StatusCode::OK),
    ("removePlacement", StatusCode::NO_CONTENT),
    ("listAssessments", StatusCode::OK),
    ("setAssessment", StatusCode::OK),
    ("removeAssessment", StatusCode::NO_CONTENT),
    ("listSkills", StatusCode::OK),
    ("setSkill", StatusCode::OK),
    ("removeSkill", StatusCode::NO_CONTENT),
];

fn request(f: &Fixture, route: &str, path: &Seeded) -> (Method, String, Option<Value>) {
    let competency = &path.competencies[0];
    let assessment = about_pat(f, &format!("/assessments/{competency}"));
    let skill = about_pat(f, &format!("/skills/{competency}"));
    match route {
        "readPlacement" => (Method::GET, about_pat(f, "/placement"), None),
        "setPlacement" => (
            Method::PUT,
            about_pat(f, "/placement"),
            Some(json!({ "pathId": path.path, "currentLevelId": path.levels[1] })),
        ),
        "removePlacement" => (Method::DELETE, about_pat(f, "/placement"), None),
        "listAssessments" => (Method::GET, about_pat(f, "/assessments"), None),
        "setAssessment" => (
            Method::PUT,
            assessment,
            Some(json!({ "selfLevel": 4, "managerLevel": 3, "assessedOn": "2026-11-30" })),
        ),
        "removeAssessment" => (Method::DELETE, assessment, None),
        "listSkills" => (Method::GET, about_pat(f, "/skills"), None),
        "setSkill" => (
            Method::PUT,
            skill,
            Some(json!({ "nowLevel": 3, "targetLevel": 4 })),
        ),
        _ => (Method::DELETE, skill, None),
    }
}

/// Actor, token, and the refusal every route answers them (None: the route's success).
pub fn actors(f: &Fixture) -> [(&'static str, String, Option<StatusCode>); 7] {
    [
        ("current", f.current.clone(), None),
        ("previous", f.previous.clone(), Some(StatusCode::NOT_FOUND)),
        ("other", f.other.clone(), Some(StatusCode::NOT_FOUND)),
        ("nPlus2", f.n_plus_2.clone(), Some(StatusCode::NOT_FOUND)),
        ("keyless", f.keyless.clone(), Some(StatusCode::NOT_FOUND)),
        ("unlinked", f.unlinked.clone(), Some(StatusCode::FORBIDDEN)),
        ("anonymous", String::new(), Some(StatusCode::UNAUTHORIZED)),
    ]
}

#[tokio::test]
async fn growth_rights_answer_per_actor_and_route() {
    with_fixture(|f| async move {
        let path = seed(&f, &f.current_id).await;
        let mut failures = Vec::new();
        for (actor, token, refusal) in actors(&f) {
            for (route, allowed) in ROUTES {
                let app = f.app(true, false);
                grow(&f, &app, &f.current, &path).await;
                let (method, uri, body) = request(&f, route, &path);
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
