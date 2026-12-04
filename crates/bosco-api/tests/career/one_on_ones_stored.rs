//! What the 1:1 routes leave behind: the per-account write limit, one audit entry per
//! decryption, and a first-tenure 1:1 read-only after the person comes back.

use std::collections::BTreeSet;

use axum::http::{Method, StatusCode};
use bosco_api::session::WRITE_LIMIT;
use bosco_module_career::PURPOSES;
use serde_json::json;
use uuid::Uuid;

use crate::fixture::{NOTES, hand_over, with_fixture};

/// (action, module, subject, purpose) of an audit entry.
type AuditRow = (String, Option<String>, Option<Uuid>, Option<String>);

#[tokio::test]
async fn one_on_ones_writes_past_the_limit_answer_too_many_requests() {
    with_fixture(|f| async move {
        let app = f.app(true, false);
        let (id, _, _) = f.seed_in(&app, &f.current).await;
        let one = format!("/one-on-ones/{id}");
        let mut last = StatusCode::OK;
        // seed_in already spent some of the window; one more than the limit is enough.
        for _ in 0..=WRITE_LIMIT {
            last = f
                .career(&app, &f.current, Method::PATCH, &one, Some(json!({})))
                .await
                .0;
            if last == StatusCode::TOO_MANY_REQUESTS {
                break;
            }
        }
        assert_eq!(last, StatusCode::TOO_MANY_REQUESTS, "limited");
    })
    .await;
}

#[tokio::test]
async fn one_on_ones_read_audits_every_decryption_under_career() {
    with_fixture(|f| async move {
        let (id, agenda, action) = f.seed(&f.current).await;
        sqlx::query("delete from core.audit_log")
            .execute(&f.pool)
            .await
            .unwrap();
        let one = format!("/one-on-ones/{id}");
        let (status, _) = f.career(&f.off, &f.current, Method::GET, &one, None).await;
        assert_eq!(status, StatusCode::OK, "read");
        let rows: Vec<AuditRow> =
            sqlx::query_as("select action, module, subject_person_id, purpose from core.audit_log")
                .fetch_all(&f.pool)
                .await
                .unwrap();
        let uuid = |text: &str| Uuid::parse_str(text).unwrap();
        let author = format!("one-on-one:author:{}:", f.current_id);
        let (one_id, pat) = (uuid(&id), Some(uuid(&f.pat)));
        let expected: BTreeSet<_> = [
            PURPOSES::private_notes(one_id),
            PURPOSES::shared_summary(one_id),
            PURPOSES::agenda_item(one_id, uuid(&agenda[0])),
            PURPOSES::agenda_item(one_id, uuid(&agenda[1])),
            PURPOSES::action_item(one_id, uuid(&action)),
        ]
        .into_iter()
        .map(|purpose| {
            let module = Some("career".to_owned());
            (
                "decrypt".to_owned(),
                module,
                pat,
                Some(format!("{author}{purpose}")),
            )
        })
        .collect();
        assert_eq!(rows.len(), 5, "one entry per field: {rows:?}");
        assert_eq!(
            rows.into_iter().collect::<BTreeSet<_>>(),
            expected,
            "entries"
        );
    })
    .await;
}

#[tokio::test]
async fn one_on_ones_first_tenure_stays_read_only_after_a_return() {
    with_fixture(|f| async move {
        let (id, _, _) = f.seed(&f.current).await;
        hand_over(&f.off, &f.current, &f.pat, "other").await;
        hand_over(&f.off, &f.other, &f.pat, "current").await;
        // The archive event never ran: only the core's attachment tells the tenures apart.
        let one = format!("/one-on-ones/{id}");
        let notes = Some(json!({ "privateNotes": "changed" }));
        let (status, body) = f
            .career(&f.off, &f.current, Method::PATCH, &one, notes)
            .await;
        assert_eq!(
            (status, &body["code"]),
            (StatusCode::CONFLICT, &json!("one_on_one_read_only")),
            "no write"
        );
        let (_, read) = f.career(&f.off, &f.current, Method::GET, &one, None).await;
        assert_eq!(
            (&read["readOnly"], &read["privateNotes"]),
            (&json!(true), &json!(NOTES)),
            "read"
        );
        let route = format!("/people/{}/one-on-ones", f.pat);
        let (_, list) = f
            .career(&f.off, &f.current, Method::GET, &route, None)
            .await;
        assert_eq!(
            (
                &list[0]["id"],
                &list[0]["readOnly"],
                list.as_array().unwrap().len()
            ),
            (&json!(id), &json!(true), 1),
            "listed"
        );
    })
    .await;
}

#[tokio::test]
async fn one_on_ones_full_lists_answer_too_many_items() {
    with_fixture(|f| async move {
        let (id, _, _) = f.seed(&f.current).await;
        // Fill both lists to 100 (the seed added two agenda items and one action).
        for sql in [
            "insert into module_career.one_on_one_agenda_item \
             (id, one_on_one_id, position, text, source) \
             select gen_random_uuid(), $1, 10 + n, '\\x00', 'manual' from generate_series(1, 98) n",
            "insert into module_career.one_on_one_action_item (id, one_on_one_id, text) \
             select gen_random_uuid(), $1, '\\x00' from generate_series(1, 99) n",
        ] {
            sqlx::query(sql)
                .bind(Uuid::parse_str(&id).unwrap())
                .execute(&f.pool)
                .await
                .unwrap();
        }
        for list in ["agenda", "action-items"] {
            let route = format!("/one-on-ones/{id}/{list}");
            let body = Some(json!({ "text": "One too many" }));
            let (status, answer) = f
                .career(&f.off, &f.current, Method::POST, &route, body)
                .await;
            assert_eq!(
                (status, &answer["code"]),
                (StatusCode::CONFLICT, &json!("too_many_items")),
                "{list}"
            );
        }
    })
    .await;
}
