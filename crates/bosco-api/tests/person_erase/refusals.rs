//! The route's refusals, the core and every module erased, a failing or stuck module, and the
//! guard for modules Nest still serves.

use std::time::{Duration, Instant};

use axum::http::header::SET_COOKIE;
use axum::http::{Method, StatusCode};
use bosco_api::gdpr::erase::{ERASURE_INCOMPLETE, STILL_MANAGES};
use serde_json::json;

use crate::fixture::{add, call, create_key, manager, person_of};
use crate::setup::{
    add_probe_note, audit, erase, example_notes, people, probe_notes, refusal, send, uuid,
    with_install,
};

#[tokio::test]
async fn refuses_without_session_origin_valid_id_or_right() {
    with_install(false, |install| async move {
        let app = install.app(true);
        let (token, _) = manager(&install.pool, "alice").await;
        let (other, _) = manager(&install.pool, "bob").await;
        let sam = person_of(&app, &token, "Sam").await;
        let uri = format!("/api/people/{sam}");

        let (status, _, _) = send(&app, Method::DELETE, &uri, None, true, None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "no session");
        let (status, _, _) = send(&app, Method::DELETE, &uri, Some(&token), false, None).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "no Origin");
        assert_eq!(
            erase(&app, Some(&token), "nope").await.0,
            StatusCode::BAD_REQUEST,
            "bad id"
        );
        let unknown = "4b7c8f0e-0000-4000-8000-000000000000";
        let (status, body) = erase(&app, Some(&token), unknown).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "unknown person");
        assert_eq!(
            body["message"],
            "No such person among the people you manage."
        );
        assert_eq!(
            erase(&app, Some(&other), &sam).await.0,
            StatusCode::NOT_FOUND,
            "not theirs"
        );
        assert_eq!(people(&install.pool, &sam).await, 1, "nothing erased yet");

        // Nest's ParseUUIDPipe takes an uppercase uuid.
        let upper = sam.to_uppercase();
        assert_eq!(
            erase(&app, Some(&token), &upper).await.0,
            StatusCode::NO_CONTENT,
            "upper"
        );
        assert_eq!(people(&install.pool, &sam).await, 0, "erased");
    })
    .await;
}

#[tokio::test]
async fn erases_the_core_and_every_module_enabled_or_not() {
    with_install(false, |install| async move {
        let app = install.app(true);
        let pool = &install.pool;
        let (token, _) = manager(pool, "alice").await;
        create_key(&app, &token).await;
        let sam = person_of(&app, &token, "Sam").await;
        let kim = person_of(&app, &token, "Kim").await;
        for person in [&sam, &kim] {
            assert_eq!(
                add(&app, &token, person, "note").await.0,
                StatusCode::CREATED
            );
            add_probe_note(pool, person, "ok").await;
        }

        assert_eq!(
            erase(&app, Some(&token), &sam).await.0,
            StatusCode::NO_CONTENT
        );

        assert_eq!(people(pool, &sam).await, 0, "core");
        assert_eq!(example_notes(pool, &sam).await, 0, "enabled module");
        assert_eq!(probe_notes(pool, &sam).await, 0, "disabled module");
        assert_eq!(people(pool, &kim).await, 1, "other person kept");
        assert_eq!(
            example_notes(pool, &kim).await,
            1,
            "other person's note kept"
        );
        assert_eq!(
            probe_notes(pool, &kim).await,
            1,
            "other person's probe row kept"
        );
        let erased = audit(pool, "erase").await;
        assert_eq!(erased.len(), 1, "one erase entry");
        assert_eq!(erased[0].0, Some(uuid(&sam)), "about the person");
    })
    .await;
}

#[tokio::test]
async fn a_manager_erases_themselves_unless_they_still_manage_someone() {
    with_install(false, |install| async move {
        let app = install.app(true);
        let pool = &install.pool;
        let (busy, busy_id) = manager(pool, "busy").await;
        person_of(&app, &busy, "Sam").await;
        let (status, body) = erase(&app, Some(&busy), &busy_id).await;
        assert_eq!(
            (status, body),
            (
                StatusCode::CONFLICT,
                refusal("still_manages", 409, STILL_MANAGES)
            ),
            "still manages"
        );
        assert_eq!(people(pool, &busy_id).await, 1, "kept");

        let (free, free_id) = manager(pool, "free").await;
        let uri = format!("/api/people/{free_id}");
        let (status, headers, _) = send(&app, Method::DELETE, &uri, Some(&free), true, None).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "self erasure");
        let cookie = headers.get(SET_COOKIE).unwrap().to_str().unwrap();
        assert!(
            cookie.starts_with("__Host-bosco_session=;"),
            "cookie cleared: {cookie}"
        );
        assert_eq!(people(pool, &free_id).await, 0, "erased");
        let (status, _, _) = send(&app, Method::GET, "/api/auth/me", Some(&free), true, None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "signed out");
    })
    .await;
}

#[tokio::test]
async fn a_failing_module_rolls_back_and_a_retry_completes() {
    with_install(false, |install| async move {
        let app = install.app(true);
        let pool = &install.pool;
        let (token, _) = manager(pool, "alice").await;
        create_key(&app, &token).await;
        let sam = person_of(&app, &token, "Sam").await;
        add(&app, &token, &sam, "note").await;
        add_probe_note(pool, &sam, "fail").await;
        add_probe_note(pool, &sam, "ok").await;

        let (status, body) = erase(&app, Some(&token), &sam).await;
        assert_eq!(
            (status, body),
            (
                StatusCode::SERVICE_UNAVAILABLE,
                refusal("erasure_incomplete", 503, ERASURE_INCOMPLETE)
            ),
            "module failure"
        );
        assert_eq!(people(pool, &sam).await, 1, "core kept");
        assert_eq!(
            probe_notes(pool, &sam).await,
            2,
            "the module's own delete rolled back"
        );
        assert!(audit(pool, "erase").await.is_empty(), "no erase entry");

        sqlx::query("update module_erase_probe.note set purpose = 'ok'")
            .execute(pool)
            .await
            .unwrap();
        assert_eq!(
            erase(&app, Some(&token), &sam).await.0,
            StatusCode::NO_CONTENT,
            "retry"
        );
        assert_eq!(people(pool, &sam).await, 0, "core erased");
        assert_eq!(probe_notes(pool, &sam).await, 0, "probe erased");
        assert_eq!(example_notes(pool, &sam).await, 0, "notes erased");
    })
    .await;
}

#[tokio::test]
async fn postgres_cancels_a_stuck_module_statement_and_the_lock_goes() {
    with_install(false, |install| async move {
        let app = install.app(true);
        let pool = &install.pool;
        let (token, _) = manager(pool, "alice").await;
        let sam = person_of(&app, &token, "Sam").await;
        add_probe_note(pool, &sam, "sleep").await;

        let started = Instant::now();
        let (status, body) = erase(&app, Some(&token), &sam).await;
        let elapsed = started.elapsed();
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
        assert_eq!(body["code"], "erasure_incomplete");
        // The statement bound (5 s), not the step's 30 s timeout, ended it.
        assert!(elapsed >= Duration::from_millis(4500), "{elapsed:?}");
        assert!(elapsed < Duration::from_secs(20), "{elapsed:?}");
        let sleeping: i64 = sqlx::query_scalar(
            "select count(*) from pg_stat_activity where datname = current_database() \
             and state = 'active' and query like '%pg_sleep(60)%' and pid <> pg_backend_pid()",
        )
        .fetch_one(pool)
        .await
        .unwrap();
        assert_eq!(sleeping, 0, "no statement left running");
        assert_eq!(people(pool, &sam).await, 1, "core kept");
        assert_eq!(probe_notes(pool, &sam).await, 1, "probe rolled back");

        // The people lock went with the erasure: the next people write goes through.
        let uri = format!("/api/people/{sam}");
        let body = Some(json!({ "displayName": "Sam B" }));
        let (status, _) = call(&app, Method::PATCH, &uri, &token, body).await;
        assert_eq!(status, StatusCode::OK, "people write after");
    })
    .await;
}

#[tokio::test]
async fn refuses_while_a_module_nest_serves_is_set_up() {
    with_install(true, |install| async move {
        let app = install.app(true);
        let pool = &install.pool;
        let (token, _) = manager(pool, "alice").await;
        create_key(&app, &token).await;
        let sam = person_of(&app, &token, "Sam").await;
        add(&app, &token, &sam, "note").await;
        add_probe_note(pool, &sam, "ok").await;

        let (status, body) = erase(&app, Some(&token), &sam).await;
        assert_eq!(
            (status, body),
            (
                StatusCode::SERVICE_UNAVAILABLE,
                refusal("erasure_incomplete", 503, ERASURE_INCOMPLETE)
            )
        );
        assert_eq!(people(pool, &sam).await, 1, "core kept");
        assert_eq!(example_notes(pool, &sam).await, 1, "notes kept");
        assert_eq!(probe_notes(pool, &sam).await, 1, "probe kept");
    })
    .await;
}
