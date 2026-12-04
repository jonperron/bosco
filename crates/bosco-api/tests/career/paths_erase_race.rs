//! A path write by a manager racing that manager's erasure: once the erasure commits, no row of
//! the career paths names them. Each race is held open by a lock the test owns, so the order of
//! the two requests is fixed, not left to the scheduler.

use std::time::Duration;

use axum::Router;
use axum::http::{Method, StatusCode};
use serde_json::{Value, json};
use sqlx::PgPool;
use tokio::task::JoinHandle;
use uuid::Uuid;

use crate::fixture::{BASE, Fixture, call, hand_over, with_fixture};
use crate::paths::{id_of, seed};

/// Backends of the test database waiting on a lock: the fixture's throwaway database, so only
/// this test's requests.
async fn lock_waits(pool: &PgPool) -> i64 {
    sqlx::query_scalar(
        "select count(*) from pg_stat_activity \
         where datname = current_database() and wait_event_type = 'Lock'",
    )
    .fetch_one(pool)
    .await
    .unwrap()
}

/// Until `waits` backends wait on a lock, or `task` is done (it did not wait at all).
pub async fn until_waiting(pool: &PgPool, waits: i64, task: &JoinHandle<(StatusCode, Value)>) {
    for _ in 0..1000 {
        if task.is_finished() || lock_waits(pool).await >= waits {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("no lock wait reached {waits}");
}

pub fn spawn_call(
    app: &Router,
    method: Method,
    uri: String,
    token: &str,
    body: Option<Value>,
) -> JoinHandle<(StatusCode, Value)> {
    let (app, token) = (app.clone(), token.to_owned());
    tokio::spawn(async move { call(&app, method, &uri, &token, body).await })
}

/// Rows of the career paths naming `person`.
async fn naming(pool: &PgPool, person: &str) -> i64 {
    sqlx::query_scalar(
        "select count(*) from ( \
         select edited_by from module_career.career_path \
         union all select edited_by from module_career.career_level \
         union all select edited_by from module_career.career_competency \
         union all select edited_by from module_career.career_expectation) traced \
         where edited_by = $1::uuid",
    )
    .bind(person)
    .fetch_one(pool)
    .await
    .unwrap()
}

fn rename(f: &Fixture, path: &str) -> JoinHandle<(StatusCode, Value)> {
    let uri = format!("{BASE}/career-paths/{path}");
    spawn_call(
        &f.off,
        Method::PATCH,
        uri,
        &f.current,
        Some(json!({ "name": "Renamed" })),
    )
}

fn erase_current(f: &Fixture, app: &Router) -> JoinHandle<(StatusCode, Value)> {
    let uri = format!("/api/people/{}", f.current_id);
    spawn_call(app, Method::DELETE, uri, &f.current, None)
}

#[tokio::test]
async fn erasure_after_a_path_write_started_clears_the_name_it_wrote() {
    with_fixture(|f| async move {
        let other = id_of(&f, "other").await;
        let seeded = seed(&f, &other).await;
        hand_over(&f.off, &f.current, &f.pat, "other").await;
        let erasing = f.erasing_app();
        // The write is held mid-flight on the path row, as if another write held the path.
        let mut held = f.pool.begin().await.unwrap();
        sqlx::query("select id from module_career.career_path where id = $1 for update")
            .bind(Uuid::parse_str(&seeded.path).unwrap())
            .execute(&mut *held)
            .await
            .unwrap();
        let write = rename(&f, &seeded.path);
        until_waiting(&f.pool, 1, &write).await;
        let erasure = erase_current(&f, &erasing);
        until_waiting(&f.pool, 2, &erasure).await;
        held.rollback().await.unwrap();
        let (erased, body) = erasure.await.unwrap();
        assert_eq!(erased, StatusCode::NO_CONTENT, "erased: {body}");
        let (written, body) = write.await.unwrap();
        assert_eq!(
            written,
            StatusCode::NO_CONTENT,
            "the write went first: {body}"
        );
        assert_eq!(
            naming(&f.pool, &f.current_id).await,
            0,
            "no row names the erased manager"
        );
    })
    .await;
}

#[tokio::test]
async fn path_write_during_the_erasure_is_refused_once_the_manager_is_gone() {
    with_fixture(|f| async move {
        let other = id_of(&f, "other").await;
        let theirs = seed(&f, &f.current_id).await;
        let shared = seed(&f, &other).await;
        hand_over(&f.off, &f.current, &f.pat, "other").await;
        let erasing = f.erasing_app();
        // The erasure is held in its career step, on a path row naming the manager.
        let mut held = f.pool.begin().await.unwrap();
        sqlx::query("select id from module_career.career_path where id = $1 for update")
            .bind(Uuid::parse_str(&theirs.path).unwrap())
            .execute(&mut *held)
            .await
            .unwrap();
        let erasure = erase_current(&f, &erasing);
        until_waiting(&f.pool, 1, &erasure).await;
        let write = rename(&f, &shared.path);
        until_waiting(&f.pool, 2, &write).await;
        held.rollback().await.unwrap();
        let (erased, body) = erasure.await.unwrap();
        assert_eq!(erased, StatusCode::NO_CONTENT, "erased: {body}");
        let (written, body) = write.await.unwrap();
        assert_eq!(
            (written, &body["code"]),
            (StatusCode::UNAUTHORIZED, &json!("manager_gone")),
            "the write came after the erasure: {body}"
        );
        assert_eq!(
            naming(&f.pool, &f.current_id).await,
            0,
            "no row names the erased manager"
        );
    })
    .await;
}

#[tokio::test]
async fn path_write_waiting_on_a_people_write_too_long_answers_path_busy() {
    with_fixture(|f| async move {
        let seeded = seed(&f, &f.current_id).await;
        // A people write (import, erasure) holding the people lock past the 5 s bound.
        let mut held = f.pool.begin().await.unwrap();
        sqlx::query("select pg_advisory_xact_lock(hashtext('bosco.people_import'))")
            .execute(&mut *held)
            .await
            .unwrap();
        let (status, body) = rename(&f, &seeded.path).await.unwrap();
        held.rollback().await.unwrap();
        assert_eq!(
            (status, &body["code"]),
            (StatusCode::SERVICE_UNAVAILABLE, &json!("path_busy")),
            "busy: {body}"
        );
        assert_eq!(naming(&f.pool, &f.current_id).await, 6, "nothing written");
    })
    .await;
}
