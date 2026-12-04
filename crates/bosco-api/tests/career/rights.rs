//! The rights matrices of the 1:1, objective and profile routes (the `it.each(ROWS)` tables of
//! the Nest integration tests): one row per actor and route, each named in the failure report.
//! Every row runs on a fresh app (its own write limiter) and, where the route writes, fresh
//! data, as Nest's `beforeEach` does.

use axum::Router;
use axum::http::{Method, StatusCode};
use bosco_module_career::archive_handed_over;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::fixture::{Fixture, NOTES, hand_over, with_fixture};

const ONE_ON_ONE_ROUTES: [&str; 9] = [
    "list",
    "create",
    "read",
    "update",
    "addAgenda",
    "reorder",
    "removeAgenda",
    "addAction",
    "setAction",
];

const OBJECTIVE_ROUTES: [&str; 8] = [
    "list",
    "create",
    "update",
    "addKeyResult",
    "updateKeyResult",
    "removeKeyResult",
    "link",
    "unlink",
];

/// Every caller of the matrices; anonymous sends no cookie.
fn actors(f: &Fixture) -> [(&'static str, String); 6] {
    [
        ("current", f.current.clone()),
        ("previous", f.previous.clone()),
        ("other", f.other.clone()),
        ("nPlus2", f.n_plus_2.clone()),
        ("unlinked", f.unlinked.clone()),
        ("anonymous", String::new()),
    ]
}

/// Asserts no row failed, naming every one that did.
fn assert_rows(failures: &[String]) {
    assert!(failures.is_empty(), "rows failed:\n{}", failures.join("\n"));
}

/// A seeded 1:1: (id, agenda ids, action id).
type Seeded = (String, Vec<String>, String);

async fn one_on_one_call(
    f: &Fixture,
    app: &Router,
    token: &str,
    route: &str,
    (id, agenda, action): &Seeded,
) -> (StatusCode, Value) {
    let one = format!("/one-on-ones/{id}");
    let people = format!("/people/{}/one-on-ones", f.pat);
    let reversed: Vec<&String> = agenda.iter().rev().collect();
    let (method, path, body) = match route {
        "list" => (Method::GET, people, None),
        "create" => (
            Method::POST,
            people,
            Some(json!({ "scheduledAt": "2026-12-01T09:00:00.000Z" })),
        ),
        "read" => (Method::GET, one, None),
        "update" => (
            Method::PATCH,
            one,
            Some(json!({ "privateNotes": "changed" })),
        ),
        "addAgenda" => (
            Method::POST,
            format!("{one}/agenda"),
            Some(json!({ "text": "Next topic" })),
        ),
        "reorder" => (
            Method::PUT,
            format!("{one}/agenda/order"),
            Some(json!({ "itemIds": reversed })),
        ),
        "removeAgenda" => (Method::DELETE, format!("{one}/agenda/{}", agenda[0]), None),
        "addAction" => (
            Method::POST,
            format!("{one}/action-items"),
            Some(json!({ "text": "Send the link" })),
        ),
        _ => (
            Method::PATCH,
            format!("{one}/action-items/{action}"),
            Some(json!({ "done": true })),
        ),
    };
    f.career(app, token, method, &path, body).await
}

#[tokio::test]
async fn rights_active_one_on_one_answers_per_actor_and_route() {
    with_fixture(|f| async move {
        let allowed = |route: &str| match route {
            "list" | "read" => StatusCode::OK,
            "create" | "addAgenda" | "addAction" => StatusCode::CREATED,
            _ => StatusCode::NO_CONTENT,
        };
        let mut failures = Vec::new();
        for (actor, token) in actors(&f) {
            for route in ONE_ON_ONE_ROUTES {
                // Sharing on: previous managed Pat before current, and still reads nothing.
                let app = f.app(true, true);
                let seeded = f.seed_in(&app, &f.current).await;
                let expected = match actor {
                    "current" => allowed(route),
                    "unlinked" => StatusCode::FORBIDDEN,
                    "anonymous" => StatusCode::UNAUTHORIZED,
                    _ => StatusCode::NOT_FOUND,
                };
                let (status, _) = one_on_one_call(&f, &app, &token, route, &seeded).await;
                if status != expected {
                    failures.push(format!("{actor} x {route}: {status}, expected {expected}"));
                }
            }
        }
        assert_rows(&failures);
    })
    .await;
}

/// The outcome of a row on a 1:1 current wrote before handing Pat over to other.
#[derive(Debug, PartialEq)]
enum Archived {
    Status(StatusCode),
    Listed,
    NotListed,
}

fn archived_outcome(actor: &str, route: &str, sharing: bool) -> Archived {
    use Archived::{Listed, NotListed, Status};
    match (actor, route) {
        // The author reads and lists it, changes nothing, no longer manages Pat.
        ("current", "list") => Listed,
        ("current", "read") => Status(StatusCode::OK),
        ("current", "create") => Status(StatusCode::NOT_FOUND),
        ("current", _) => Status(StatusCode::CONFLICT),
        ("other", "create") => Status(StatusCode::CREATED),
        ("other", "list") if sharing => Listed,
        ("other", "list") => NotListed,
        ("other", "read") if sharing => Status(StatusCode::OK),
        ("other", _) if sharing => Status(StatusCode::CONFLICT),
        _ => Status(StatusCode::NOT_FOUND),
    }
}

async fn archived_matrix(sharing: bool) {
    with_fixture(move |f| async move {
        let seeded = f.seed(&f.current).await;
        hand_over(&f.off, &f.current, &f.pat, "other").await;
        let (pat, author) = (
            Uuid::parse_str(&f.pat).unwrap(),
            Uuid::parse_str(&f.current_id).unwrap(),
        );
        archive_handed_over(f.module_pool(), pat, author)
            .await
            .unwrap();
        let mut failures = Vec::new();
        for (actor, token) in actors(&f).into_iter().take(4) {
            for route in ONE_ON_ONE_ROUTES {
                let app = f.app(true, sharing);
                let (status, body) = one_on_one_call(&f, &app, &token, route, &seeded).await;
                let row = |seen: &str| format!("{actor} x {route}: {seen}");
                let expected = archived_outcome(actor, route, sharing);
                let seen = match &expected {
                    Archived::Listed | Archived::NotListed if status == StatusCode::OK => {
                        let found = body
                            .as_array()
                            .unwrap()
                            .iter()
                            .find(|one| one["id"] == json!(seeded.0));
                        match found {
                            Some(one) if one["readOnly"] == true => Archived::Listed,
                            Some(_) => Archived::Status(StatusCode::IM_A_TEAPOT),
                            None => Archived::NotListed,
                        }
                    }
                    _ => Archived::Status(status),
                };
                if seen != expected {
                    failures.push(row(&format!("{seen:?}, expected {expected:?}")));
                    continue;
                }
                if status == StatusCode::CONFLICT && body["code"] != "one_on_one_read_only" {
                    failures.push(row(&format!("code {}", body["code"])));
                }
                // Decrypted with the author's key, whoever reads it.
                let read = (&body["privateNotes"], &body["readOnly"]);
                if route == "read"
                    && status == StatusCode::OK
                    && (read != (&json!(NOTES), &json!(true)) || !body["archivedAt"].is_string())
                {
                    failures.push(row(&format!("read {body}")));
                }
            }
        }
        assert_rows(&failures);
    })
    .await;
}

#[tokio::test]
async fn rights_archived_one_on_one_with_sharing_reads_for_the_successor() {
    archived_matrix(true).await;
}

#[tokio::test]
async fn rights_archived_one_on_one_without_sharing_hides_it_from_the_successor() {
    archived_matrix(false).await;
}

/// An objective by current about Pat, with a key result, a linked 1:1 and a free one:
/// (id, key result id, linked id, free id).
pub async fn seed_objective(f: &Fixture, app: &Router) -> [String; 4] {
    let token = &f.current;
    let route = format!("/people/{}/objectives", f.pat);
    let body = json!({ "year": 2026, "title": "Lead the search rewrite", "dueOn": "2026-12-15" });
    let (status, created) = f.career(app, token, Method::POST, &route, Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "objective");
    let id = created["id"].as_str().unwrap().to_owned();
    let route = format!("/objectives/{id}/key-results");
    let body = json!({ "text": "Index rebuilt under ten minutes" });
    let (status, key_result) = f.career(app, token, Method::POST, &route, Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "key result");
    let mut ones = Vec::new();
    for _ in 0..2 {
        let route = format!("/people/{}/one-on-ones", f.pat);
        let at = json!({ "scheduledAt": "2026-11-30T09:00:00.000Z" });
        let (status, one) = f.career(app, token, Method::POST, &route, Some(at)).await;
        assert_eq!(status, StatusCode::CREATED, "1:1");
        ones.push(one["id"].as_str().unwrap().to_owned());
    }
    let link = format!("/objectives/{id}/one-on-ones/{}", ones[0]);
    let (status, _) = f.career(app, token, Method::PUT, &link, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "linked");
    let key_result = key_result["id"].as_str().unwrap().to_owned();
    [id, key_result, ones[0].clone(), ones[1].clone()]
}

async fn objective_call(
    f: &Fixture,
    app: &Router,
    token: &str,
    route: &str,
    [id, key_result, linked, free]: &[String; 4],
) -> StatusCode {
    let objective = format!("/objectives/{id}");
    let people = format!("/people/{}/objectives", f.pat);
    let (method, path, body) = match route {
        "list" => (Method::GET, format!("{people}?year=2026"), None),
        "create" => (
            Method::POST,
            people,
            Some(json!({ "year": 2026, "title": "Mentor a new joiner" })),
        ),
        "update" => (
            Method::PATCH,
            objective,
            Some(json!({ "progress": 60, "status": "at_risk" })),
        ),
        "addKeyResult" => (
            Method::POST,
            format!("{objective}/key-results"),
            Some(json!({ "text": "Two pairing sessions a week" })),
        ),
        "updateKeyResult" => (
            Method::PATCH,
            format!("{objective}/key-results/{key_result}"),
            Some(json!({ "text": "Changed" })),
        ),
        "removeKeyResult" => (
            Method::DELETE,
            format!("{objective}/key-results/{key_result}"),
            None,
        ),
        "link" => (Method::PUT, format!("{objective}/one-on-ones/{free}"), None),
        _ => (
            Method::DELETE,
            format!("{objective}/one-on-ones/{linked}"),
            None,
        ),
    };
    f.career(app, token, method, &path, body).await.0
}

#[tokio::test]
async fn rights_objectives_answer_per_actor_and_route() {
    with_fixture(|f| async move {
        let allowed = |route: &str| match route {
            "list" => StatusCode::OK,
            "create" | "addKeyResult" => StatusCode::CREATED,
            _ => StatusCode::NO_CONTENT,
        };
        let mut failures = Vec::new();
        for (actor, token) in actors(&f) {
            for route in OBJECTIVE_ROUTES {
                let app = f.app(true, false);
                let seeded = seed_objective(&f, &app).await;
                // previous managed Pat before current: the objectives moved with Pat.
                let expected = match actor {
                    "current" => allowed(route),
                    "unlinked" => StatusCode::FORBIDDEN,
                    "anonymous" => StatusCode::UNAUTHORIZED,
                    _ => StatusCode::NOT_FOUND,
                };
                let status = objective_call(&f, &app, &token, route, &seeded).await;
                if status != expected {
                    failures.push(format!("{actor} x {route}: {status}, expected {expected}"));
                }
            }
        }
        assert_rows(&failures);
    })
    .await;
}

#[tokio::test]
async fn rights_objectives_after_a_handover_answer_the_new_manager_only() {
    with_fixture(|f| async move {
        let seeded = seed_objective(&f, &f.off).await;
        hand_over(&f.off, &f.current, &f.pat, "other").await;
        let outcome = |route: &str| match route {
            "list" => StatusCode::OK,
            "create" | "addKeyResult" => StatusCode::CREATED,
            // The previous manager's 1:1: not the new manager's to link.
            "link" => StatusCode::NOT_FOUND,
            // A link to an archived 1:1 can still be removed.
            _ => StatusCode::NO_CONTENT,
        };
        let mut failures = Vec::new();
        for (actor, token) in [("other", &f.other), ("current", &f.current)] {
            for route in OBJECTIVE_ROUTES {
                let expected = if actor == "other" {
                    outcome(route)
                } else {
                    StatusCode::NOT_FOUND
                };
                let status = objective_call(&f, &f.off, token, route, &seeded).await;
                if status != expected {
                    failures.push(format!("{actor} x {route}: {status}, expected {expected}"));
                }
            }
        }
        assert_rows(&failures);
    })
    .await;
}

#[tokio::test]
async fn rights_profile_answers_per_actor() {
    with_fixture(|f| async move {
        let profile = format!("/people/{}/profile", f.pat);
        let mut failures = Vec::new();
        for (actor, token) in actors(&f) {
            // previous managed Pat before current: the profile follows the person.
            let expected = match actor {
                "current" => StatusCode::OK,
                "unlinked" => StatusCode::FORBIDDEN,
                "anonymous" => StatusCode::UNAUTHORIZED,
                _ => StatusCode::NOT_FOUND,
            };
            let (status, _) = f.career(&f.off, &token, Method::GET, &profile, None).await;
            if status != expected {
                failures.push(format!("{actor}: {status}, expected {expected}"));
            }
        }
        assert_rows(&failures);
    })
    .await;
}

#[tokio::test]
async fn rights_disabled_module_answers_not_found_on_every_route_and_keeps_rows() {
    with_fixture(|f| async move {
        let one_on_one = f.seed(&f.current).await;
        let objective = seed_objective(&f, &f.off).await;
        let disabled = f.app(false, false);
        let mut failures = Vec::new();
        for route in ONE_ON_ONE_ROUTES {
            let (status, _) = one_on_one_call(&f, &disabled, &f.current, route, &one_on_one).await;
            if status != StatusCode::NOT_FOUND {
                failures.push(format!("1:1 {route}: {status}"));
            }
        }
        for route in OBJECTIVE_ROUTES {
            let status = objective_call(&f, &disabled, &f.current, route, &objective).await;
            if status != StatusCode::NOT_FOUND {
                failures.push(format!("objective {route}: {status}"));
            }
        }
        let profile = format!("/people/{}/profile", f.pat);
        let (status, _) = f
            .career(&disabled, &f.current, Method::GET, &profile, None)
            .await;
        if status != StatusCode::NOT_FOUND {
            failures.push(format!("profile: {status}"));
        }
        assert_rows(&failures);
        let list = format!("/people/{}/objectives?year=2026", f.pat);
        let (status, listed) = f.career(&f.off, &f.current, Method::GET, &list, None).await;
        assert_eq!(
            (status, &listed[0]["id"]),
            (StatusCode::OK, &json!(objective[0])),
            "kept for when it is enabled again"
        );
    })
    .await;
}
