//! Who reads archived notes (ONE_ON_ONE_SHARING), the audit of opened notes, a keyless author,
//! and the GDPR export section.

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::fixture::{add, call, hand_over, list, pat, person_of, seen, with_fixture};

#[tokio::test]
async fn notes_sharing_matrix_decides_who_reads_archived_notes() {
    with_fixture(|fixture| async move {
        let pat = pat(&fixture).await;
        let (previous, current) = (&fixture.previous, &fixture.current);
        let (other, keyless) = (&fixture.other, &fixture.keyless);
        // Readers of Pat's notes once Pat went previous -> current -> other.
        let a_mine = vec![("Note A from previous".to_owned(), true, true)];
        let b_mine = vec![("Note B from current".to_owned(), true, true)];
        let both_shared = vec![
            ("Note A from previous".to_owned(), false, true),
            ("Note B from current".to_owned(), false, true),
        ];
        let matrix = [
            (false, "previous", previous, a_mine.clone()),
            (false, "current", current, b_mine.clone()),
            (false, "other", other, vec![]),
            (false, "keyless", keyless, vec![]),
            (true, "previous", previous, a_mine),
            // A previous manager who did not write note A still does not read it.
            (true, "current", current, b_mine),
            (true, "other", other, both_shared),
            (true, "keyless", keyless, vec![]),
        ];
        for (sharing, name, token, expected) in matrix {
            let app = if sharing { &fixture.on } else { &fixture.off };
            let (status, body) = list(app, token, &pat.id).await;
            assert_eq!(status, StatusCode::OK, "sharing {sharing}: {name}");
            assert_eq!(seen(&body), expected, "sharing {sharing}: {name}");
        }
    })
    .await;
}

#[tokio::test]
async fn notes_list_audits_each_opened_note_and_no_refused_one() {
    with_fixture(|fixture| async move {
        let pat = pat(&fixture).await;
        let pool = &fixture.pool;
        // Each note it opens is audited: reader, person and author; a refused one is not.
        sqlx::query("delete from core.audit_log")
            .execute(pool)
            .await
            .unwrap();
        let (status, _) = list(&fixture.on, &fixture.other, &pat.id).await;
        assert_eq!(status, StatusCode::OK, "audited list");
        // Compared as a set: audit_log ids are random uuids, so no order holds.
        let mut entries: Vec<(String, String)> = sqlx::query_as(
            "select module, purpose from core.audit_log where subject_person_id = $1",
        )
        .bind(Uuid::parse_str(&pat.id).unwrap())
        .fetch_all(pool)
        .await
        .unwrap();
        entries.sort();
        let entry = |author: &str, note: &str| {
            (
                "example-notes".to_owned(),
                format!("one-on-one:author:{author}:note:{note}"),
            )
        };
        let mut expected = vec![
            entry(&fixture.previous_id, &pat.note_a),
            entry(&fixture.current_id, &pat.note_b),
        ];
        expected.sort();
        assert_eq!(entries, expected, "audit entries of the two opened notes");
        sqlx::query("delete from core.audit_log")
            .execute(pool)
            .await
            .unwrap();
        let (status, _) = list(&fixture.off, &fixture.other, &pat.id).await;
        assert_eq!(status, StatusCode::OK, "refused list");
        let left: i64 = sqlx::query_scalar("select count(*) from core.audit_log")
            .fetch_one(pool)
            .await
            .unwrap();
        assert_eq!(left, 0, "refused notes leave no entry");
    })
    .await;
}

#[tokio::test]
async fn notes_list_skips_keyless_author_and_asks_them_for_a_key() {
    with_fixture(|fixture| async move {
        let (off, on) = (&fixture.off, &fixture.on);
        let (previous, other) = (&fixture.previous, &fixture.other);
        // A shared note whose author has no key any more is skipped; its author is told to
        // create a key.
        let ray = person_of(off, previous, "Ray").await;
        add(off, previous, &ray, "Ray note").await;
        hand_over(off, previous, &ray, "other").await;
        add(on, other, &ray, "Other note").await;
        sqlx::query("delete from core.manager_key where manager_person_id = $1")
            .bind(Uuid::parse_str(&fixture.previous_id).unwrap())
            .execute(&fixture.pool)
            .await
            .unwrap();
        let (status, body) = list(on, other, &ray).await;
        assert_eq!(status, StatusCode::OK, "keyless author");
        assert_eq!(
            seen(&body),
            [("Other note".to_owned(), true, false)],
            "keyless author"
        );
        let (status, _) = list(off, previous, &ray).await;
        assert_eq!(status, StatusCode::CONFLICT, "own note without a key");
    })
    .await;
}

#[tokio::test]
async fn notes_gdpr_export_carries_readable_notes_or_fails_whole() {
    with_fixture(|fixture| async move {
        let (off, current, other) = (&fixture.off, &fixture.current, &fixture.other);
        let pool = &fixture.pool;
        // The GDPR export of Kim by current carries the notes they can read.
        let kim = person_of(off, current, "Kim").await;
        let (status, added) = add(off, current, &kim, "Kim wants a mentor").await;
        assert_eq!(status, StatusCode::CREATED, "added");
        let uri = format!("/api/people/{kim}/export");
        let (status, exported) = call(off, Method::GET, &uri, current, None).await;
        assert_eq!(status, StatusCode::OK, "export");
        assert_eq!(
            exported["modules"]["example-notes"]["notes"],
            json!([{
                "id": added["id"],
                "createdAt": added["createdAt"],
                "text": "Kim wants a mentor",
            }]),
            "export section"
        );
        // Pat by their manager other: the previous managers' notes only with sharing on.
        let pat = pat(&fixture).await;
        let uri = format!("/api/people/{}/export", pat.id);
        let texts = |exported: &Value| -> Vec<String> {
            exported["modules"]["example-notes"]["notes"]
                .as_array()
                .unwrap()
                .iter()
                .map(|note| note["text"].as_str().unwrap().to_owned())
                .collect()
        };
        let (_, exported) = call(off, Method::GET, &uri, other, None).await;
        assert!(texts(&exported).is_empty(), "export, sharing off");
        let (_, exported) = call(&fixture.on, Method::GET, &uri, other, None).await;
        assert_eq!(
            texts(&exported),
            ["Note A from previous", "Note B from current"],
            "export, sharing on"
        );
        // A module that fails stops the export: a plain 500, and no export audit entry.
        sqlx::query("alter table module_example_notes.note rename to note_away")
            .execute(pool)
            .await
            .unwrap();
        sqlx::query("delete from core.audit_log")
            .execute(pool)
            .await
            .unwrap();
        let (status, body) = call(off, Method::GET, &uri, other, None).await;
        assert_eq!(
            (status, body),
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                json!({"message": "Internal server error", "statusCode": 500})
            ),
            "failed module export"
        );
        let exports: i64 =
            sqlx::query_scalar("select count(*) from core.audit_log where action = 'export'")
                .fetch_one(pool)
                .await
                .unwrap();
        assert_eq!(exports, 0, "no audit entry for a failed export");
    })
    .await;
}
