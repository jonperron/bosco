//! A 1:1 archived by a manager change: its author reads it and changes nothing; with
//! ONE_ON_ONE_SHARING the next manager reads it too, without it nobody else does. Ciphertexts
//! cross with the TypeScript reference both ways, and the GDPR hooks export and erase.

use axum::http::{Method, StatusCode};
use bosco_contract::{Module, PersonId};
use bosco_module_career::{CAREER, archive_handed_over};
use serde_json::json;
use uuid::Uuid;

use crate::fixture::{
    Fixture, MASTER_KEY, NOTES, from_hex, hand_over, person_of, run_typescript, to_hex,
    with_fixture, wrapped_key,
};

/// current writes a 1:1 on Pat, then hands Pat over to other; the module's archive event (run
/// by Nest's workers until R6) is applied as its handler does.
async fn archived(f: &Fixture) -> String {
    let (id, _, _) = f.seed(&f.current).await;
    hand_over(&f.off, &f.current, &f.pat, "other").await;
    let (pat, author) = (
        Uuid::parse_str(&f.pat).unwrap(),
        Uuid::parse_str(&f.current_id).unwrap(),
    );
    archive_handed_over(f.module_pool(), pat, author)
        .await
        .unwrap();
    id
}

#[tokio::test]
async fn one_on_ones_archived_author_reads_and_writes_nothing() {
    with_fixture(|f| async move {
        let id = archived(&f).await;
        let one = format!("/one-on-ones/{id}");
        let (status, read) = f.career(&f.off, &f.current, Method::GET, &one, None).await;
        assert_eq!(status, StatusCode::OK, "author reads");
        assert_eq!(
            (&read["privateNotes"], &read["readOnly"]),
            (&json!(NOTES), &json!(true))
        );
        assert!(read["archivedAt"].is_string(), "archived at");
        let writes = [
            (
                Method::PATCH,
                one.clone(),
                json!({ "privateNotes": "changed" }),
            ),
            (
                Method::POST,
                format!("{one}/agenda"),
                json!({ "text": "Next" }),
            ),
            (
                Method::POST,
                format!("{one}/action-items"),
                json!({ "text": "Send" }),
            ),
        ];
        for (method, route, body) in writes {
            let label = format!("{method} {route}");
            let (status, answer) = f
                .career(&f.off, &f.current, method, &route, Some(body))
                .await;
            assert_eq!(
                (status, &answer["code"]),
                (StatusCode::CONFLICT, &json!("one_on_one_read_only")),
                "{label}"
            );
        }
        let route = format!("/people/{}/one-on-ones", f.pat);
        let at = Some(json!({ "scheduledAt": "2026-12-01T09:00:00Z" }));
        let (status, _) = f.career(&f.off, &f.current, Method::POST, &route, at).await;
        assert_eq!(
            status,
            StatusCode::NOT_FOUND,
            "no new 1:1 on someone handed over"
        );
        let (status, list) = f
            .career(&f.off, &f.current, Method::GET, &route, None)
            .await;
        assert_eq!(
            (status, &list[0]["readOnly"]),
            (StatusCode::OK, &json!(true)),
            "listed"
        );
    })
    .await;
}

#[tokio::test]
async fn one_on_ones_archived_successor_reads_only_under_sharing() {
    with_fixture(|f| async move {
        let id = archived(&f).await;
        let one = format!("/one-on-ones/{id}");
        let list = format!("/people/{}/one-on-ones", f.pat);
        // Sharing off: not theirs to read, not listed.
        let (status, _) = f.career(&f.off, &f.other, Method::GET, &one, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "off: read");
        let (_, listed) = f.career(&f.off, &f.other, Method::GET, &list, None).await;
        assert_eq!(listed, json!([]), "off: not listed");
        // Sharing on: read with the author's key, read-only.
        let (status, read) = f.career(&f.on, &f.other, Method::GET, &one, None).await;
        assert_eq!(
            (status, &read["privateNotes"]),
            (StatusCode::OK, &json!(NOTES)),
            "on: read"
        );
        assert_eq!(read["readOnly"], true, "on: read-only");
        let notes = Some(json!({ "privateNotes": "x" }));
        let (status, _) = f.career(&f.on, &f.other, Method::PATCH, &one, notes).await;
        assert_eq!(status, StatusCode::CONFLICT, "on: no write");
        // previous never wrote it and does not manage Pat: nothing, either way.
        let (status, _) = f.career(&f.on, &f.previous, Method::GET, &one, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "previous");
    })
    .await;
}

#[tokio::test]
async fn one_on_ones_ciphertexts_cross_with_typescript() {
    with_fixture(|f| async move {
        let (id, _, _) = f.seed(&f.current).await;
        let module = f.module_pool();
        // TypeScript opens what Rust sealed, under PURPOSES.privateNotes and oneOnOnePurpose.
        let sealed: Vec<u8> =
            sqlx::query_scalar("select private_notes from one_on_one where id = $1::uuid")
                .bind(&id)
                .fetch_one(module)
                .await
                .unwrap();
        let opened = run_typescript(
            "const [ct, wk, mk, owner, person, id] = process.argv.slice(2);\n\
             const purpose = oneOnOnePurpose('career', person, `one_on_one.private_notes:${id}`);\n\
             const out = await crypto.decrypt(bytes(ct), bytes(wk), bytes(mk), \
               { ownerId: owner, purpose });\n\
             process.stdout.write(Buffer.from(out).toString());",
            &[
                &to_hex(&sealed),
                &to_hex(&wrapped_key(&f.pool, &f.current_id).await),
                &to_hex(&MASTER_KEY),
                &f.current_id,
                &f.pat,
                &id,
            ],
        );
        assert_eq!(opened, NOTES, "TypeScript opens a Rust 1:1");
        // Rust opens a 1:1 TypeScript sealed, as the TypeScript module stores it, and once archived
        // the successor reads it under sharing.
        let ts_id = Uuid::new_v4().to_string();
        let sealed = run_typescript(
            "const [wk, mk, owner, person, id] = process.argv.slice(2);\n\
             const field = `one_on_one.shared_summary:${id}`;\n\
             const purpose = oneOnOnePurpose('career', person, field);\n\
             const out = await crypto.encrypt('Sealed by TypeScript', bytes(wk), bytes(mk), \
               { ownerId: owner, purpose });\n\
             process.stdout.write(hex(out));",
            &[
                &to_hex(&wrapped_key(&f.pool, &f.current_id).await),
                &to_hex(&MASTER_KEY),
                &f.current_id,
                &f.pat,
                &ts_id,
            ],
        );
        sqlx::query(
            "insert into one_on_one (id, person_id, manager_id, scheduled_at, shared_summary) \
             values ($1::uuid, $2::uuid, $3::uuid, now(), $4)",
        )
        .bind(&ts_id)
        .bind(&f.pat)
        .bind(&f.current_id)
        .bind(from_hex(&sealed))
        .execute(module)
        .await
        .unwrap();
        let one = format!("/one-on-ones/{ts_id}");
        let (status, read) = f.career(&f.off, &f.current, Method::GET, &one, None).await;
        assert_eq!(
            (status, &read["sharedSummary"]),
            (StatusCode::OK, &json!("Sealed by TypeScript"))
        );
        hand_over(&f.off, &f.current, &f.pat, "other").await;
        let (status, read) = f.career(&f.on, &f.other, Method::GET, &one, None).await;
        assert_eq!(
            (status, &read["sharedSummary"]),
            (StatusCode::OK, &json!("Sealed by TypeScript"))
        );
        assert_eq!(read["readOnly"], true, "archived for the successor");
    })
    .await;
}

#[tokio::test]
async fn one_on_ones_gdpr_erase_deletes_every_one_naming_the_person() {
    with_fixture(|f| async move {
        // Sam's 1:1 by other names neither Pat nor current: it stays.
        let sam = person_of(&f.off, &f.other, "Sam").await;
        let route = format!("/people/{sam}/one-on-ones");
        let at = Some(json!({ "scheduledAt": "2026-11-30T09:00:00.000Z" }));
        let (status, _) = f.career(&f.off, &f.other, Method::POST, &route, at).await;
        assert_eq!(status, StatusCode::CREATED, "Sam's 1:1");
        archived(&f).await;
        let pat = PersonId(Uuid::parse_str(&f.pat).unwrap());
        let mut connection = f.module_pool().acquire().await.unwrap();
        // Twice: a retry after a partial failure runs it again.
        for run in ["first", "again"] {
            CAREER
                .erase(pat, &mut connection)
                .await
                .unwrap_or_else(|e| panic!("{run}: {e}"));
        }
        let left: (i64, i64) = sqlx::query_as(
            "select (select count(*) from one_on_one where person_id <> $1), \
             (select count(*) from one_on_one) + (select count(*) from one_on_one_agenda_item)",
        )
        .bind(Uuid::parse_str(&sam).unwrap())
        .fetch_one(f.module_pool())
        .await
        .unwrap();
        assert_eq!(left, (0, 1), "Pat's 1:1s and items erased, Sam's kept");
    })
    .await;
}
