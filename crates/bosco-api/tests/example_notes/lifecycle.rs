//! The module disabled and enabled again, tenures over handovers, the handover event, and the
//! erase hook.

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use bosco_contract::jobs::{JobRunner, RunnerConfig};
use bosco_contract::{Module, ModuleServices, PersonId, RightsService};
use bosco_core::MasterKey;
use bosco_module_example_notes::EXAMPLE_NOTES;
use serde_json::json;
use uuid::Uuid;

use crate::fixture::{MASTER_KEY, add, hand_over, list, pat, person_of, seen, with_fixture};

/// The `person.handed-over` handler (Nest's `ArchiveOnHandover`), run by the job runner: the
/// handover queued the event in its transaction, and the runner archives the previous
/// manager's active notes on the person, no one else's.
#[tokio::test]
async fn notes_the_handover_event_archives_the_previous_managers_notes() {
    with_fixture(|fixture| async move {
        let (off, current, other) = (&fixture.off, &fixture.current, &fixture.other);
        let ona = person_of(off, current, "Ona").await;
        let kept = person_of(off, current, "Kept").await;
        add(off, current, &ona, "Before").await;
        add(off, current, &kept, "Not handed over").await;
        hand_over(off, current, &ona, "other").await;
        add(off, other, &ona, "After").await;

        let keys = bosco_core::manager_keys(
            fixture.pool.clone(),
            Some(MasterKey::from_bytes(&MASTER_KEY).unwrap()),
        );
        let services = Arc::new(ModuleServices::new(
            fixture.pool.clone(),
            Arc::new(keys),
            RightsService::new(fixture.pool.clone(), false),
            "EUR".into(),
        ));
        let config = RunnerConfig {
            poll_interval: Duration::from_millis(50),
            ..RunnerConfig::default()
        };
        let runner = JobRunner::start(services, &fixture.enabled.hosted, config);
        let started = Instant::now();
        let pending = "select count(*) from bosco_jobs.job where state <> 'done'";
        while sqlx::query_scalar::<_, i64>(pending)
            .fetch_one(&fixture.pool)
            .await
            .unwrap()
            > 0
        {
            assert!(started.elapsed() < Duration::from_secs(30), "event ran");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        runner.stop().await;

        let archived: Vec<(String, bool)> = sqlx::query_as(
            "select person_id::text, archived_at is not null from note order by created_at",
        )
        .fetch_all(fixture.module_pool())
        .await
        .unwrap();
        assert_eq!(
            archived,
            [(ona.clone(), true), (kept, false), (ona, false)],
            "only the previous manager's note on the person"
        );
    })
    .await;
}

#[tokio::test]
async fn notes_disabled_module_answers_404_and_keeps_notes() {
    with_fixture(|fixture| async move {
        let (off, current) = (&fixture.off, &fixture.current);
        let kim = person_of(off, current, "Kim").await;
        let (status, _) = add(off, current, &kim, "Kim wants a mentor").await;
        assert_eq!(status, StatusCode::CREATED, "added");
        // Disabled: 404, notes kept; enabled again, they list as before.
        let disabled = fixture.app(false, false);
        let (status, _) = list(&disabled, current, &kim).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "disabled list");
        let (status, _) = add(&disabled, current, &kim, "refused").await;
        assert_eq!(status, StatusCode::NOT_FOUND, "disabled add");
        let (_, body) = list(off, current, &kim).await;
        assert_eq!(body.as_array().unwrap().len(), 1, "kept while disabled");
    })
    .await;
}

#[tokio::test]
async fn notes_tenures_a_b_a_archive_the_first_tenure_note() {
    with_fixture(|fixture| async move {
        let (off, current, other) = (&fixture.off, &fixture.current, &fixture.other);
        // A return A to B to A archives a first-tenure note, whatever the events did.
        let ona = person_of(off, current, "Ona").await;
        add(off, current, &ona, "First tenure").await;
        hand_over(off, current, &ona, "other").await;
        hand_over(off, other, &ona, "current").await;
        let (status, second) = add(off, current, &ona, "Second tenure").await;
        assert_eq!(
            (status, &second["archived"]),
            (StatusCode::CREATED, &json!(false)),
            "second tenure note"
        );
        let (_, body) = list(off, current, &ona).await;
        assert_eq!(
            seen(&body),
            [
                ("First tenure".to_owned(), true, true),
                ("Second tenure".to_owned(), true, false)
            ],
            "tenures"
        );
    })
    .await;
}

#[tokio::test]
async fn notes_handover_twice_while_disabled_archives_the_note() {
    with_fixture(|fixture| async move {
        let (off, current, other) = (&fixture.off, &fixture.current, &fixture.other);
        let ben = person_of(off, current, "Ben").await;
        let (status, _) = add(off, current, &ben, "Before").await;
        assert_eq!(status, StatusCode::CREATED, "added");
        // No module saw these handovers: archived comes from the core's tenure all the same.
        let disabled = fixture.app(false, false);
        hand_over(&disabled, current, &ben, "other").await;
        hand_over(&disabled, other, &ben, "current").await;
        let (status, body) = list(off, current, &ben).await;
        assert_eq!(status, StatusCode::OK, "listed again");
        assert_eq!(
            seen(&body),
            [("Before".to_owned(), true, true)],
            "archived after two handovers while disabled"
        );
    })
    .await;
}

#[tokio::test]
async fn notes_erase_removes_the_person_and_author_notes_idempotently() {
    with_fixture(|fixture| async move {
        // Note A by previous and note B by current on Pat, and a note by current on Kim.
        pat(&fixture).await;
        let kim = person_of(&fixture.off, &fixture.current, "Kim").await;
        add(&fixture.off, &fixture.current, &kim, "Kim wants a mentor").await;
        // The erase hook, as the module's role: the person's notes and the ones they wrote go;
        // idempotent.
        let module_pool = fixture.module_pool();
        let current_person = PersonId(Uuid::parse_str(&fixture.current_id).unwrap());
        for round in 0..2 {
            let mut tx = module_pool.begin().await.unwrap();
            EXAMPLE_NOTES.erase(current_person, &mut tx).await.unwrap();
            tx.commit().await.unwrap();
            let left: i64 = sqlx::query_scalar(
                "select count(*) from note where person_id = $1 or author_manager_id = $1",
            )
            .bind(current_person.0)
            .fetch_one(module_pool)
            .await
            .unwrap();
            assert_eq!(left, 0, "erase round {round}");
        }
        let others: i64 = sqlx::query_scalar("select count(*) from note")
            .fetch_one(module_pool)
            .await
            .unwrap();
        assert!(others > 0, "other managers' notes kept");
    })
    .await;
}
