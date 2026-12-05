//! The module framework through the fixture's routes (Nest's `modules` and `module-jobs`
//! integration tests): the contract answers for the current manager only, the module's data
//! lives in its own schema and outlives a disable, `BOSCO_MODULES` decides whether its routes
//! exist, the OpenAPI document nests its routes, and its jobs are queued for the queuing manager.

use axum::http::{Method, StatusCode};
use bosco_api::modules::resolve_enabled_modules;
use bosco_api::openapi::document_with;
use bosco_contract::Module;
use bosco_module_fixture::{FIXTURE, FixtureApi};
use serde_json::{Value, json};
use utoipa::OpenApi;

use crate::{BASE, Install, call, sqlstate, with_install};

/// What a row expects: the target listed or not, or a status (with its body for 200).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Outcome {
    Listed,
    NotListed,
    Status(u16),
}

/// Nest's `MATRIX`: actor × route (`list`: GET people, `read`: GET people/:id).
fn rows(install: &Install) -> Vec<(&'static str, String, &'static str, Outcome)> {
    use Outcome::{Listed, NotListed, Status};
    let mut rows = vec![
        ("current", install.current.clone(), "list", Listed),
        ("current", install.current.clone(), "read", Status(200)),
        ("unlinked", install.unlinked.clone(), "list", Status(403)),
        ("unlinked", install.unlinked.clone(), "read", Status(403)),
    ];
    for (actor, token) in [
        ("previous", &install.previous),
        ("other", &install.other),
        ("nPlus2", &install.n_plus_2),
    ] {
        rows.push((actor, token.clone(), "list", NotListed));
        rows.push((actor, token.clone(), "read", Status(404)));
    }
    rows
}

#[tokio::test]
async fn the_contract_answers_for_the_current_manager_only() {
    with_install(|install| async move {
        let app = install.app(true);
        let mut failures = Vec::new();
        for (actor, token, route, expected) in rows(&install) {
            let path = match route {
                "list" => format!("{BASE}/people"),
                _ => format!("{BASE}/people/{}", install.target),
            };
            let (status, body) = call(&app, Method::GET, &path, &token, None).await;
            let listed = body
                .as_array()
                .is_some_and(|people| people.iter().any(|p| p["id"] == install.target.as_str()));
            let outcome = match (status, expected) {
                (StatusCode::OK, Outcome::Listed | Outcome::NotListed) if listed => Outcome::Listed,
                (StatusCode::OK, Outcome::Listed | Outcome::NotListed) => Outcome::NotListed,
                (status, _) => Outcome::Status(status.as_u16()),
            };
            if outcome != expected {
                failures.push(format!(
                    "{actor} × {route}: {outcome:?}, expected {expected:?}"
                ));
            }
            if expected == Outcome::Status(200) {
                // No email, no attachment history: only what the contract promises.
                let keys: Vec<&String> = body.as_object().unwrap().keys().collect();
                let fields = (body["id"].as_str(), body["displayName"].as_str());
                if keys != ["displayName", "id", "managedSince"]
                    || fields != (Some(install.target.as_str()), Some("Target"))
                    || !body["managedSince"].is_string()
                {
                    failures.push(format!("{actor} × {route}: body {body}"));
                }
            }
        }
        assert!(failures.is_empty(), "rows failed:\n{}", failures.join("\n"));
    })
    .await;
}

#[tokio::test]
async fn answers_401_without_a_session_and_finds_no_one_for_a_non_uuid() {
    with_install(|install| async move {
        let app = install.app(true);
        let (status, _) = call(&app, Method::GET, &format!("{BASE}/people"), "", None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "no session");
        let path = format!("{BASE}/people/not-a-uuid");
        let (status, _) = call(&app, Method::GET, &path, &install.current, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "not a uuid");
    })
    .await;
}

#[tokio::test]
async fn reads_its_own_table_and_serves_its_kept_rows_again_once_re_enabled() {
    with_install(|install| async move {
        // Unqualified: the role's search path resolves it to module_fixture.item.
        sqlx::query("insert into item (label) values ('kept')")
            .execute(install.module_pool())
            .await
            .unwrap();
        let items = format!("{BASE}/items");
        let token = install.current.as_str();
        let (status, body) = call(&install.app(true), Method::GET, &items, token, None).await;
        assert_eq!(
            (status, body),
            (StatusCode::OK, json!([{ "label": "kept" }])),
            "enabled"
        );
        let disabled = install.app(false);
        for path in [format!("{BASE}/people"), items.clone()] {
            let (status, _) = call(&disabled, Method::GET, &path, token, None).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "disabled: {path}");
        }
        let (status, body) = call(&install.app(true), Method::GET, &items, token, None).await;
        assert_eq!(
            (status, body),
            (StatusCode::OK, json!([{ "label": "kept" }])),
            "re-enabled"
        );
    })
    .await;
}

#[test]
fn refuses_to_start_with_a_module_name_nobody_registered() {
    let registered: [&'static dyn Module; 1] = [&FIXTURE];
    let resolved = resolve_enabled_modules(&registered, &["nope".to_owned()]);
    assert!(resolved.is_err(), "unknown module name");
    let resolved = resolve_enabled_modules(&registered, &["fixture".to_owned()]).unwrap();
    assert_eq!(resolved.len(), 1, "fixture resolves");
}

#[test]
fn declares_an_enabled_module_route_under_its_mount_behind_the_session() {
    let document = document_with(vec![("/api/modules/fixture", FixtureApi::openapi())]).unwrap();
    let route = &document["paths"]["/api/modules/fixture/people"]["get"];
    assert_eq!(route["tags"], json!(["module: fixture"]), "tag");
    assert_eq!(route["security"], json!([{ "cookie": [] }]), "security");
    let responses = route["responses"].as_object().unwrap();
    assert!(
        responses.contains_key("401") && responses.contains_key("403"),
        "401 and 403: {responses:?}"
    );
}

#[tokio::test]
async fn queues_a_job_for_the_queuing_manager_whatever_its_data_claims() {
    with_install(|install| async move {
        let app = install.app(true);
        let path = format!(
            "{BASE}/jobs/{}?claim={}",
            install.target, install.current_id
        );
        let (status, _) = call(&app, Method::POST, &path, &install.previous, None).await;
        assert_eq!(status, StatusCode::CREATED, "queued");
        let queued: Vec<(String, String, Value, i32)> = sqlx::query_as(
            "select name, manager_id::text, data, max_attempts from bosco_jobs.job \
             where queue = 'bosco-module.fixture' and kind = 'job'",
        )
        .fetch_all(&install.pool)
        .await
        .unwrap();
        assert_eq!(
            queued,
            [(
                "record".to_owned(),
                install.previous_id.clone(),
                json!({ "personId": install.target, "managerId": install.current_id }),
                4,
            )],
            "the job carries the queuing manager, the claim stays data"
        );
        let jobs = sqlx::query("select * from bosco_jobs.job")
            .fetch_all(install.module_pool())
            .await;
        assert_eq!(
            sqlstate(jobs),
            "42501",
            "job tables out of the module role reach"
        );
    })
    .await;
}

#[tokio::test]
async fn refuses_job_data_with_text_and_the_erasure_deletes_the_jobs_naming_the_person() {
    with_install(|install| async move {
        let app = install.app(true);
        // Text with no person id in it: an erasure's id match could never find this job.
        let (status, _) = call(
            &app,
            Method::POST,
            &format!("{BASE}/jobs/Target%20Person"),
            &install.current,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "text refused");
        let path = format!(
            "{BASE}/jobs/{}?claim={}",
            install.target, install.current_id
        );
        let (status, _) = call(&app, Method::POST, &path, &install.current, None).await;
        assert_eq!(status, StatusCode::CREATED, "ids queued");

        let erase = format!("/api/people/{}", install.target);
        let (status, _) = call(&app, Method::DELETE, &erase, &install.current, None).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "erased");
        let left: Vec<Value> = sqlx::query_scalar(
            "select data from bosco_jobs.job where queue = 'bosco-module.fixture'",
        )
        .fetch_all(&install.pool)
        .await
        .unwrap();
        assert_eq!(
            left,
            Vec::<Value>::new(),
            "no job left that names the person"
        );
    })
    .await;
}
