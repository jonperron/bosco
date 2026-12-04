//! Active 1:1s of the current manager: what is written reads back decrypted, the agenda rules,
//! body validation, the keyless answer, and stored data that is sealed and bound to its row.

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::fixture::{NOTES, with_fixture};

#[tokio::test]
async fn one_on_ones_seeded_read_back_decrypted_in_agenda_order() {
    with_fixture(|f| async move {
        let (id, agenda, action) = f.seed(&f.current).await;
        let one = format!("/one-on-ones/{id}");
        let order = json!({ "itemIds": [agenda[1], agenda[0]] });
        let route = format!("{one}/agenda/order");
        let (status, _) = f
            .career(&f.off, &f.current, Method::PUT, &route, Some(order))
            .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "reordered");
        let route = format!("{one}/action-items/{action}");
        let done = Some(json!({ "done": true }));
        let (status, _) = f
            .career(&f.off, &f.current, Method::PATCH, &route, done)
            .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "ticked");
        let (status, read) = f.career(&f.off, &f.current, Method::GET, &one, None).await;
        assert_eq!(status, StatusCode::OK, "read");
        assert_eq!(read["privateNotes"], NOTES, "notes");
        assert_eq!(read["sharedSummary"], "Summary to send", "summary");
        assert_eq!(read["scheduledAt"], "2026-11-30T09:00:00.000Z", "scheduled");
        assert_eq!(
            (&read["readOnly"], &read["archivedAt"]),
            (&json!(false), &Value::Null)
        );
        let texts: Vec<&Value> = read["agenda"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| &i["text"])
            .collect();
        assert_eq!(
            texts,
            [&json!("Feedback"), &json!("Growth")],
            "agenda order"
        );
        assert_eq!(read["agenda"][0]["source"], "manual", "source");
        assert_eq!(read["actionItems"][0]["text"], "Book a course", "action");
        assert!(read["actionItems"][0]["doneAt"].is_string(), "done at");
        let route = format!("/people/{}/one-on-ones", f.pat);
        let (status, list) = f
            .career(&f.off, &f.current, Method::GET, &route, None)
            .await;
        let expected = json!([{
            "id": id, "personId": f.pat, "scheduledAt": "2026-11-30T09:00:00.000Z",
            "archivedAt": null, "readOnly": false, "actionItemCount": 1,
        }]);
        assert_eq!((status, list), (StatusCode::OK, expected), "listed");
    })
    .await;
}

#[tokio::test]
async fn one_on_ones_agenda_reorder_missing_an_item_answers_agenda_changed() {
    with_fixture(|f| async move {
        let (id, agenda, _) = f.seed(&f.current).await;
        let item = format!("/one-on-ones/{id}/agenda/{}", agenda[0]);
        let (status, _) = f
            .career(&f.off, &f.current, Method::DELETE, &item, None)
            .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "removed");
        let stale = Some(json!({ "itemIds": agenda }));
        let route = format!("/one-on-ones/{id}/agenda/order");
        let (status, body) = f
            .career(&f.off, &f.current, Method::PUT, &route, stale)
            .await;
        assert_eq!(
            (status, &body["code"]),
            (StatusCode::CONFLICT, &json!("agenda_changed"))
        );
        let (status, body) = f
            .career(&f.off, &f.current, Method::DELETE, &item, None)
            .await;
        assert_eq!(
            (status, &body["code"]),
            (StatusCode::NOT_FOUND, &json!("item_not_found"))
        );
    })
    .await;
}

#[tokio::test]
async fn one_on_ones_invalid_bodies_and_ids_answer_bad_request() {
    with_fixture(|f| async move {
        let (id, _, action) = f.seed(&f.current).await;
        let one = format!("/one-on-ones/{id}");
        let people = format!("/people/{}/one-on-ones", f.pat);
        let cases = [
            (
                Method::POST,
                people.clone(),
                json!({ "scheduledAt": "soon" }),
            ),
            (
                Method::PATCH,
                one.clone(),
                json!({ "privateNotes": "x".repeat(20_001) }),
            ),
            (Method::PATCH, one.clone(), json!({ "privateNotes": null })),
            (
                Method::PATCH,
                one.clone(),
                json!({ "managerId": Uuid::new_v4() }),
            ),
            (
                Method::POST,
                format!("{one}/agenda"),
                json!({ "text": "   " }),
            ),
            (
                Method::PUT,
                format!("{one}/agenda/order"),
                json!({ "itemIds": ["not-a-uuid"] }),
            ),
            (
                Method::PATCH,
                format!("{one}/action-items/{action}"),
                json!({ "done": "yes" }),
            ),
            (
                Method::GET,
                "/one-on-ones/not-a-uuid".to_owned(),
                Value::Null,
            ),
        ];
        for (method, route, body) in cases {
            let label = format!("{method} {route} {body}");
            let body = (!body.is_null()).then_some(body);
            let (status, _) = f.career(&f.off, &f.current, method, &route, body).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{label}");
        }
        let body = Some(json!({ "managerId": "x" }));
        let (_, answer) = f
            .career(&f.off, &f.current, Method::PATCH, &one, body)
            .await;
        assert_eq!(
            answer["message"],
            json!(["property managerId should not exist"])
        );
    })
    .await;
}

#[tokio::test]
async fn one_on_ones_keyless_manager_write_answers_no_manager_key() {
    with_fixture(|f| async move {
        let kim = crate::fixture::person_of(&f.off, &f.keyless, "Kim").await;
        let route = format!("/people/{kim}/one-on-ones");
        let at = Some(json!({ "scheduledAt": "2026-12-01T09:00:00.000Z" }));
        let (status, created) = f.career(&f.off, &f.keyless, Method::POST, &route, at).await;
        assert_eq!(status, StatusCode::CREATED, "created without a key");
        let one = format!("/one-on-ones/{}", created["id"].as_str().unwrap());
        let notes = Some(json!({ "privateNotes": "x" }));
        let (status, body) = f
            .career(&f.off, &f.keyless, Method::PATCH, &one, notes)
            .await;
        assert_eq!(
            (status, &body["code"]),
            (StatusCode::CONFLICT, &json!("no_manager_key"))
        );
    })
    .await;
}

#[tokio::test]
async fn one_on_ones_moved_ciphertext_answers_unreadable() {
    with_fixture(|f| async move {
        let (id, _, _) = f.seed(&f.current).await;
        let module = f.module_pool();
        let stored: (Vec<u8>, Vec<u8>) = sqlx::query_as(
            "select private_notes, shared_summary from one_on_one where id = $1::uuid",
        )
        .bind(&id)
        .fetch_one(module)
        .await
        .unwrap();
        assert!(
            !stored.0.windows(6).any(|w| w == b"health"),
            "no plaintext stored"
        );
        // Same author, same key: only the purpose (field) tells them apart.
        sqlx::query("update one_on_one set shared_summary = private_notes where id = $1::uuid")
            .bind(&id)
            .execute(module)
            .await
            .unwrap();
        let one = format!("/one-on-ones/{id}");
        let (status, body) = f.career(&f.off, &f.current, Method::GET, &one, None).await;
        assert_eq!(
            (status, &body["code"]),
            (StatusCode::CONFLICT, &json!("one_on_one_unreadable"))
        );
        assert!(
            !body.to_string().contains("health"),
            "nothing decrypted in the answer"
        );
        // Another person on the same row: the core bound the person into the ciphertext.
        sqlx::query(
            "update one_on_one set shared_summary = $2, person_id = gen_random_uuid() \
             where id = $1::uuid",
        )
        .bind(&id)
        .bind(&stored.1)
        .execute(module)
        .await
        .unwrap();
        let (status, body) = f.career(&f.off, &f.current, Method::GET, &one, None).await;
        assert_eq!(
            (status, &body["code"]),
            (StatusCode::CONFLICT, &json!("one_on_one_unreadable")),
            "the core bound the person into the ciphertext"
        );
    })
    .await;
}

#[tokio::test]
async fn one_on_ones_career_role_reading_core_is_refused() {
    with_fixture(|f| async move {
        let refused = sqlx::query("select * from core.person")
            .fetch_all(f.module_pool())
            .await;
        let code = refused.err().and_then(|e| {
            e.as_database_error()
                .and_then(|d| d.code().map(|c| c.into_owned()))
        });
        assert_eq!(code.as_deref(), Some("42501"), "insufficient privilege");
    })
    .await;
}

#[tokio::test]
async fn one_on_ones_disabled_module_answers_not_found_and_keeps_rows() {
    with_fixture(|f| async move {
        let (id, _, _) = f.seed(&f.current).await;
        let one = format!("/one-on-ones/{id}");
        let disabled = f.app(false, false);
        let (status, _) = f
            .career(&disabled, &f.current, Method::GET, &one, None)
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "disabled");
        let (status, read) = f.career(&f.off, &f.current, Method::GET, &one, None).await;
        assert_eq!(
            (status, &read["privateNotes"]),
            (StatusCode::OK, &json!(NOTES)),
            "kept"
        );
    })
    .await;
}
