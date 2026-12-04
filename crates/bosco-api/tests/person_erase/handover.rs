//! Erasing a manager hands their 1:1 notes over (port of
//! `apps/api/test/gdpr/person-erase-reencrypt.integration.test.ts`, on example-notes): sealed
//! again for each person's current manager, or refused before anything moves.

use axum::Router;
use axum::http::StatusCode;
use bosco_api::gdpr::erase::{ERASURE_INCOMPLETE, OWNER_NO_KEY, SUBJECT_UNMANAGED};
use bosco_contract::NO_MASTER_KEY;
use serde_json::json;
use uuid::Uuid;

use crate::fixture::{add, create_key, hand_over, list, manager, person_of, seen};
use crate::setup::{Install, audit, erase, example_notes, people, refusal, uuid, with_install};

/// Sam: other's report with a note by other, then handed over to current; both have a key.
struct Scenario {
    app: Router,
    other: String,
    other_id: String,
    current: String,
    current_id: String,
    sam: String,
    note: String,
}

async fn scenario(install: &Install) -> Scenario {
    let app = install.app(true);
    let (other, other_id) = manager(&install.pool, "other").await;
    let (current, current_id) = manager(&install.pool, "current").await;
    create_key(&app, &other).await;
    create_key(&app, &current).await;
    let sam = person_of(&app, &other, "Sam").await;
    let (status, note) = add(&app, &other, &sam, "note by other").await;
    assert_eq!(status, StatusCode::CREATED, "note");
    hand_over(&app, &other, &sam, "current").await;
    let note = note["id"].as_str().unwrap().to_owned();
    Scenario {
        app,
        other,
        other_id,
        current,
        current_id,
        sam,
        note,
    }
}

/// (author, ciphertext, archived) of the stored note, if any.
async fn stored(install: &Install, note: &str) -> Option<(Uuid, Vec<u8>, bool)> {
    sqlx::query_as(
        "select author_manager_id, ciphertext, archived_at is not null \
         from module_example_notes.note where id = $1",
    )
    .bind(uuid(note))
    .fetch_optional(&install.pool)
    .await
    .unwrap()
}

async fn set_ciphertext(install: &Install, note: &str, ciphertext: &[u8]) {
    sqlx::query("update module_example_notes.note set ciphertext = $2 where id = $1")
        .bind(uuid(note))
        .bind(ciphertext)
        .execute(&install.pool)
        .await
        .unwrap();
}

#[tokio::test]
async fn moves_the_notes_to_the_current_manager_still_archived() {
    with_install(false, |install| async move {
        let s = scenario(&install).await;
        let (_, before, _) = stored(&install, &s.note).await.unwrap();

        let (status, body) = erase(&s.app, Some(&s.other), &s.other_id).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{body}");

        let (author, after, archived) = stored(&install, &s.note).await.unwrap();
        assert_eq!(author, uuid(&s.current_id), "new author");
        assert!(archived, "archived");
        assert_ne!(after, before, "sealed again");
        let (status, listed) = list(&s.app, &s.current, &s.sam).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            seen(&listed),
            [("note by other".to_owned(), true, true)],
            "the current manager reads it"
        );
        let purpose = format!(
            "one-on-one:author:{}:owner:{}:note:{}",
            s.other_id, s.current_id, s.note
        );
        assert_eq!(
            audit(&install.pool, "reencrypt").await,
            [(
                Some(uuid(&s.sam)),
                Some("example-notes".to_owned()),
                Some(purpose)
            )],
            "one reencrypt entry"
        );
        let actor: Option<Uuid> = sqlx::query_scalar(
            "select actor_person_id from core.audit_log where action = 'reencrypt'",
        )
        .fetch_one(&install.pool)
        .await
        .unwrap();
        assert_eq!(actor, Some(uuid(&s.other_id)), "actor");
        assert_eq!(people(&install.pool, &s.other_id).await, 0, "erased");
    })
    .await;
}

/// The erasure was refused before anything moved: the manager, their note and the trail.
async fn nothing_moved(install: &Install, s: &Scenario, before: &(Uuid, Vec<u8>, bool)) {
    assert_eq!(people(&install.pool, &s.other_id).await, 1, "manager kept");
    assert_eq!(
        stored(install, &s.note).await.as_ref(),
        Some(before),
        "note unchanged"
    );
    assert!(
        audit(&install.pool, "reencrypt").await.is_empty(),
        "no reencrypt"
    );
    assert!(
        audit(&install.pool, "discard").await.is_empty(),
        "no discard"
    );
}

#[tokio::test]
async fn refuses_when_a_person_the_notes_are_about_has_no_manager() {
    with_install(false, |install| async move {
        let s = scenario(&install).await;
        sqlx::query(
            "update core.manager_attachment set ended_at = started_at + interval '1 second' \
             where person_id = $1 and ended_at is null",
        )
        .bind(uuid(&s.sam))
        .execute(&install.pool)
        .await
        .unwrap();
        let before = stored(&install, &s.note).await.unwrap();

        let (status, body) = erase(&s.app, Some(&s.other), &s.other_id).await;
        assert_eq!(
            (status, body),
            (
                StatusCode::CONFLICT,
                refusal("notes_subject_unmanaged", 409, SUBJECT_UNMANAGED)
            )
        );
        nothing_moved(&install, &s, &before).await;
    })
    .await;
}

#[tokio::test]
async fn refuses_when_the_current_manager_has_no_key() {
    with_install(false, |install| async move {
        let s = scenario(&install).await;
        sqlx::query("delete from core.manager_key where manager_person_id = $1")
            .bind(uuid(&s.current_id))
            .execute(&install.pool)
            .await
            .unwrap();
        let before = stored(&install, &s.note).await.unwrap();

        let (status, body) = erase(&s.app, Some(&s.other), &s.other_id).await;
        assert_eq!(
            (status, body),
            (
                StatusCode::CONFLICT,
                refusal("notes_owner_no_key", 409, OWNER_NO_KEY)
            )
        );
        nothing_moved(&install, &s, &before).await;
    })
    .await;
}

#[tokio::test]
async fn refuses_with_501_without_a_master_key() {
    with_install(false, |install| async move {
        let s = scenario(&install).await;
        let before = stored(&install, &s.note).await.unwrap();

        let keyless = install.app(false);
        let (status, body) = erase(&keyless, Some(&s.other), &s.other_id).await;
        assert_eq!(
            (status, body),
            (
                StatusCode::NOT_IMPLEMENTED,
                json!({ "message": NO_MASTER_KEY, "error": "Not Implemented", "statusCode": 501 })
            )
        );
        nothing_moved(&install, &s, &before).await;
    })
    .await;
}

#[tokio::test]
async fn drops_a_field_that_no_longer_opens_with_a_content_free_trace() {
    with_install(false, |install| async move {
        let s = scenario(&install).await;
        let (_, mut ciphertext, _) = stored(&install, &s.note).await.unwrap();
        *ciphertext.last_mut().unwrap() ^= 0xff;
        set_ciphertext(&install, &s.note, &ciphertext).await;

        let (status, body) = erase(&s.app, Some(&s.other), &s.other_id).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{body}");

        assert_eq!(stored(&install, &s.note).await, None, "note dropped");
        assert_eq!(
            example_notes(&install.pool, &s.sam).await,
            0,
            "no note left"
        );
        let purpose = format!("one-on-one:author:{}:note:{}", s.other_id, s.note);
        assert_eq!(
            audit(&install.pool, "discard").await,
            [(
                Some(uuid(&s.sam)),
                Some("example-notes".to_owned()),
                Some(purpose)
            )],
            "one discard entry"
        );
        assert!(
            audit(&install.pool, "reencrypt").await.is_empty(),
            "nothing sealed"
        );
    })
    .await;
}

#[tokio::test]
async fn fails_on_a_format_this_code_cannot_read_and_drops_nothing() {
    with_install(false, |install| async move {
        let s = scenario(&install).await;
        let (_, mut ciphertext, _) = stored(&install, &s.note).await.unwrap();
        ciphertext[0] = 0x7f;
        set_ciphertext(&install, &s.note, &ciphertext).await;
        let before = stored(&install, &s.note).await.unwrap();

        let (status, body) = erase(&s.app, Some(&s.other), &s.other_id).await;
        assert_eq!(
            (status, body),
            (
                StatusCode::SERVICE_UNAVAILABLE,
                refusal("erasure_incomplete", 503, ERASURE_INCOMPLETE)
            )
        );
        nothing_moved(&install, &s, &before).await;
    })
    .await;
}
