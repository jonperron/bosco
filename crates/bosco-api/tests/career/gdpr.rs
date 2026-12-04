//! Career's GDPR hooks through the core routes, with career mounted in the test app: the export
//! section, the erasure of a person's objectives and 1:1s, and the handover of an erased
//! manager's 1:1s (sealed again for the person's current manager).

use std::collections::BTreeSet;

use axum::http::{Method, StatusCode};
use bosco_module_career::archive_handed_over;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::fixture::{Fixture, NOTES, call, hand_over, person_of, with_fixture};

/// Hands Pat over from current to other and applies the module's archive event, as Nest's
/// worker does until R6.
async fn hand_over_and_archive(f: &Fixture) {
    hand_over(&f.off, &f.current, &f.pat, "other").await;
    let (pat, author) = (
        Uuid::parse_str(&f.pat).unwrap(),
        Uuid::parse_str(&f.current_id).unwrap(),
    );
    archive_handed_over(f.module_pool(), pat, author)
        .await
        .unwrap();
}

async fn export(f: &Fixture, sharing: bool, token: &str) -> Value {
    let app = f.app(true, sharing);
    let uri = format!("/api/people/{}/export", f.pat);
    let (status, exported) = call(&app, Method::GET, &uri, token, None).await;
    assert_eq!(status, StatusCode::OK, "export: {exported}");
    exported["modules"]["career"].clone()
}

async fn count(f: &Fixture, sql: &'static str) -> i64 {
    sqlx::query_scalar(sql)
        .bind(Uuid::parse_str(&f.pat).unwrap())
        .fetch_one(&f.pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn gdpr_export_archived_one_on_one_reaches_the_successor_only_under_sharing() {
    with_fixture(|f| async move {
        let (id, _, _) = f.seed(&f.current).await;
        hand_over_and_archive(&f).await;
        let shared = export(&f, true, &f.other).await;
        let ones = shared["oneOnOnes"].as_array().unwrap();
        assert_eq!(ones.len(), 1, "sharing on: one 1:1");
        assert_eq!(
            (&ones[0]["id"], &ones[0]["privateNotes"]),
            (&json!(id), &json!(NOTES)),
            "decrypted"
        );
        assert_eq!(ones[0]["agenda"].as_array().unwrap().len(), 2, "agenda");
        let hidden = export(&f, false, &f.other).await;
        assert_eq!(hidden["oneOnOnes"], json!([]), "sharing off: none");
    })
    .await;
}

#[tokio::test]
async fn gdpr_export_objectives_of_every_year_are_listed() {
    with_fixture(|f| async move {
        let route = format!("/people/{}/objectives", f.pat);
        for (year, title) in [(2025, "Old one"), (2026, "Lead the rewrite")] {
            let body = Some(json!({ "year": year, "title": title }));
            let (status, _) = f
                .career(&f.off, &f.current, Method::POST, &route, body)
                .await;
            assert_eq!(status, StatusCode::CREATED, "{title}");
        }
        let career = export(&f, false, &f.current).await;
        let years: BTreeSet<i64> = career["objectives"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["year"].as_i64().unwrap())
            .collect();
        assert_eq!(years, BTreeSet::from([2025, 2026]), "both years");
    })
    .await;
}

/// An objective with a key result, linked to a 1:1 with an agenda item, about `person`, by
/// current.
async fn seed_objective_and_one(f: &Fixture, person: &str) {
    let route = format!("/people/{person}/objectives");
    let body = Some(json!({ "year": 2026, "title": "Goes" }));
    let (_, objective) = f
        .career(&f.off, &f.current, Method::POST, &route, body)
        .await;
    let id = objective["id"].as_str().unwrap();
    let route = format!("/people/{person}/one-on-ones");
    let at = Some(json!({ "scheduledAt": "2026-11-30T09:00:00.000Z" }));
    let (_, one) = f.career(&f.off, &f.current, Method::POST, &route, at).await;
    let one = one["id"].as_str().unwrap();
    for (method, route, body) in [
        (
            Method::POST,
            format!("/objectives/{id}/key-results"),
            Some(json!({ "text": "Gone" })),
        ),
        (
            Method::PUT,
            format!("/objectives/{id}/one-on-ones/{one}"),
            None,
        ),
        (
            Method::POST,
            format!("/one-on-ones/{one}/agenda"),
            Some(json!({ "text": "Growth" })),
        ),
    ] {
        let (status, _) = f.career(&f.off, &f.current, method, &route, body).await;
        assert!(status.is_success(), "{route}: {status}");
    }
}

/// The rows about `person`: objectives, 1:1s and the items under them.
async fn rows_about(f: &Fixture, person: &str) -> i64 {
    sqlx::query_scalar(
        "select (select count(*) from module_career.objective where person_id = $1) \
         + (select count(*) from module_career.one_on_one where person_id = $1) \
         + (select count(*) from module_career.objective_key_result k \
            join module_career.objective o on o.id = k.objective_id where o.person_id = $1) \
         + (select count(*) from module_career.objective_one_on_one l \
            join module_career.objective o on o.id = l.objective_id where o.person_id = $1) \
         + (select count(*) from module_career.one_on_one_agenda_item a \
            join module_career.one_on_one m on m.id = a.one_on_one_id where m.person_id = $1)",
    )
    .bind(Uuid::parse_str(person).unwrap())
    .fetch_one(&f.pool)
    .await
    .unwrap()
}

#[tokio::test]
async fn gdpr_erase_person_removes_objectives_one_on_ones_and_their_items() {
    with_fixture(|f| async move {
        seed_objective_and_one(&f, &f.pat).await;
        let sam = person_of(&f.off, &f.current, "Sam").await;
        seed_objective_and_one(&f, &sam).await;
        assert_eq!(rows_about(&f, &f.pat).await, 5, "Pat's rows seeded");
        let app = f.erasing_app();
        let uri = format!("/api/people/{}", f.pat);
        let (status, body) = call(&app, Method::DELETE, &uri, &f.current, None).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "erased: {body}");
        let own = "select (select count(*) from module_career.objective where person_id = $1) \
                   + (select count(*) from module_career.one_on_one where person_id = $1)";
        assert_eq!(count(&f, own).await, 0, "the person's rows");
        // Items follow their objective or 1:1 by cascade; Sam's stay.
        let items: i64 = sqlx::query_scalar(
            "select (select count(*) from module_career.objective_key_result) \
             + (select count(*) from module_career.objective_one_on_one) \
             + (select count(*) from module_career.one_on_one_agenda_item) \
             + (select count(*) from module_career.one_on_one_action_item)",
        )
        .fetch_one(&f.pool)
        .await
        .unwrap();
        assert_eq!(
            (items, rows_about(&f, &sam).await),
            (3, 5),
            "only Sam's rows and items left"
        );
    })
    .await;
}

#[tokio::test]
async fn gdpr_erase_manager_reseals_their_one_on_ones_for_the_current_manager() {
    with_fixture(|f| async move {
        let (id, _, _) = f.seed(&f.current).await;
        hand_over_and_archive(&f).await;
        let one_id = Uuid::parse_str(&id).unwrap();
        let stored = async |pool: &sqlx::PgPool| -> Vec<u8> {
            sqlx::query_scalar("select private_notes from module_career.one_on_one where id = $1")
                .bind(one_id)
                .fetch_one(pool)
                .await
                .unwrap()
        };
        let before = stored(&f.pool).await;
        let app = f.erasing_app();
        let uri = format!("/api/people/{}", f.current_id);
        let (status, body) = call(&app, Method::DELETE, &uri, &f.current, None).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "manager erased: {body}");
        assert_ne!(stored(&f.pool).await, before, "sealed again");
        // other is now the author: reads it with sharing off, still archived and read-only.
        let one = format!("/one-on-ones/{id}");
        let (status, read) = f.career(&app, &f.other, Method::GET, &one, None).await;
        assert_eq!(status, StatusCode::OK, "successor reads: {read}");
        assert_eq!(
            (
                &read["privateNotes"],
                &read["sharedSummary"],
                &read["readOnly"]
            ),
            (&json!(NOTES), &json!("Summary to send"), &json!(true)),
            "fields"
        );
        let texts: BTreeSet<&str> = read["agenda"]
            .as_array()
            .unwrap()
            .iter()
            .chain(read["actionItems"].as_array().unwrap())
            .map(|item| item["text"].as_str().unwrap())
            .collect();
        assert_eq!(
            texts,
            BTreeSet::from(["Growth", "Feedback", "Book a course"]),
            "items"
        );
        let modules: BTreeSet<Option<String>> =
            sqlx::query_scalar("select module from core.audit_log where action = 'reencrypt'")
                .fetch_all(&f.pool)
                .await
                .unwrap()
                .into_iter()
                .collect();
        assert_eq!(
            modules,
            BTreeSet::from([Some("career".to_owned())]),
            "audited"
        );
    })
    .await;
}
