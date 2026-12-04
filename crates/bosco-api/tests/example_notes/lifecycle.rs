//! The module disabled and enabled again, tenures over handovers, and the erase hook.

use axum::http::StatusCode;
use bosco_contract::{Module, PersonId};
use bosco_module_example_notes::EXAMPLE_NOTES;
use serde_json::json;
use uuid::Uuid;

use crate::fixture::{add, hand_over, list, pat, person_of, seen, with_fixture};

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
