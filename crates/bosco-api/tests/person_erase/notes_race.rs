//! A note create about a person racing that person's erasure: once the erasure commits, no note
//! is about them. The erasure is held after its module step (on the person row its core step
//! deletes), so the create comes in the window where the notes are already erased but the person
//! still exists.

use std::time::Duration;

use axum::http::StatusCode;
use serde_json::Value;
use sqlx::PgPool;
use tokio::task::JoinHandle;
use uuid::Uuid;

use crate::fixture::{add, create_key, manager, person_of};
use crate::setup::{erase, example_notes, with_install};

/// Backends of the test database waiting on a lock: only this test's requests.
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
async fn until_waiting(pool: &PgPool, waits: i64, task: &JoinHandle<(StatusCode, Value)>) {
    for _ in 0..1000 {
        if task.is_finished() || lock_waits(pool).await >= waits {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("no lock wait reached {waits}");
}

#[tokio::test]
async fn note_create_during_the_erasure_of_its_person_is_refused() {
    with_install(false, |install| async move {
        let app = install.app(true);
        let (current, _) = manager(&install.pool, "current").await;
        create_key(&app, &current).await;
        let sam = person_of(&app, &current, "Sam").await;
        let mut held = install.pool.begin().await.unwrap();
        sqlx::query("select id from core.person where id = $1 for update")
            .bind(Uuid::parse_str(&sam).unwrap())
            .execute(&mut *held)
            .await
            .unwrap();
        let (erasing, token, id) = (app.clone(), current.clone(), sam.clone());
        let erasure = tokio::spawn(async move { erase(&erasing, Some(&token), &id).await });
        until_waiting(&install.pool, 1, &erasure).await;
        let (adding, token, id) = (app.clone(), current.clone(), sam.clone());
        let write = tokio::spawn(async move { add(&adding, &token, &id, "late note").await });
        until_waiting(&install.pool, 2, &write).await;
        held.rollback().await.unwrap();
        let (erased, body) = erasure.await.unwrap();
        assert_eq!(erased, StatusCode::NO_CONTENT, "erased: {body}");
        let (written, body) = write.await.unwrap();
        assert_eq!(
            written,
            StatusCode::NOT_FOUND,
            "the create came after the erasure: {body}"
        );
        assert_eq!(
            example_notes(&install.pool, &sam).await,
            0,
            "no note about Sam"
        );
    })
    .await;
}
