//! Adding and listing notes, the keyless manager, ciphertext interop with TypeScript, no edit
//! route.

use axum::http::{Method, StatusCode};
use serde_json::json;
use uuid::Uuid;

use crate::fixture::{
    MASTER_KEY, add, call, from_hex, list, notes, pat, person_of, run_typescript, seen, to_hex,
    with_fixture, wrapped_key,
};

#[tokio::test]
async fn notes_add_for_managed_person_lists_it_and_refuses_the_rest() {
    with_fixture(|fixture| async move {
        let (off, current) = (&fixture.off, &fixture.current);
        // Adds a note for a managed person, found through the contract only.
        let kim = person_of(off, current, "Kim").await;
        let (status, added) = add(off, current, &kim, "Kim wants a mentor").await;
        assert_eq!(status, StatusCode::CREATED, "added");
        assert_eq!(
            (&added["text"], &added["archived"], &added["mine"]),
            (&json!("Kim wants a mentor"), &json!(false), &json!(true)),
            "added view"
        );
        let (status, listed) = list(off, current, &kim).await;
        assert_eq!((status, listed), (StatusCode::OK, json!([added])), "listed");
        // Not their manager: the core refuses to seal the note; the module answers 404.
        for (name, token) in [("other", &fixture.other), ("previous", &fixture.previous)] {
            let (status, body) = add(off, token, &kim, "intrusion").await;
            assert_eq!(
                (status, body),
                (
                    StatusCode::NOT_FOUND,
                    json!({"message": "Not Found", "statusCode": 404})
                ),
                "{name} adds"
            );
            let (status, body) = list(off, token, &kim).await;
            assert_eq!((status, body), (StatusCode::OK, json!([])), "{name} lists");
        }
        let (status, body) = add(off, current, &kim, "").await;
        assert_eq!(
            (status, body),
            (
                StatusCode::BAD_REQUEST,
                json!({
                    "message": ["text should not be empty"],
                    "error": "Bad Request",
                    "statusCode": 400,
                })
            ),
            "empty"
        );
        let (status, _) = add(off, current, &kim, &"x".repeat(10_001)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "too long");
        let (status, body) = list(off, current, "not-a-uuid").await;
        assert_eq!(
            (status, body["message"].clone()),
            (
                StatusCode::BAD_REQUEST,
                json!("Validation failed (uuid is expected)")
            ),
            "bad id"
        );
        let text = Some(json!({"text": "x"}));
        let (status, _) = call(off, Method::POST, &notes(&kim), "", text).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "no session");
    })
    .await;
}

#[tokio::test]
async fn notes_add_without_key_asks_to_create_one() {
    with_fixture(|fixture| async move {
        // A manager without an encryption key is asked to create one first.
        let sam = person_of(&fixture.off, &fixture.keyless, "Sam").await;
        let (status, body) = add(&fixture.off, &fixture.keyless, &sam, "no key yet").await;
        assert_eq!(
            (status, body),
            (
                StatusCode::CONFLICT,
                json!({
                    "message": "Create your encryption key before writing notes.",
                    "error": "Conflict",
                    "statusCode": 409,
                })
            ),
            "no key"
        );
    })
    .await;
}

#[tokio::test]
async fn notes_ciphertext_opens_in_typescript_and_back() {
    with_fixture(|fixture| async move {
        let pat = pat(&fixture).await;
        let (pool, previous_id, current_id) =
            (&fixture.pool, &fixture.previous_id, &fixture.current_id);
        // Stores ciphertext only, under the frozen purpose: TypeScript opens what Rust sealed.
        let row: (Vec<u8>, Uuid) = sqlx::query_as(
            "select ciphertext, author_manager_id from module_example_notes.note where id = $1",
        )
        .bind(Uuid::parse_str(&pat.note_a).unwrap())
        .fetch_one(pool)
        .await
        .unwrap();
        assert_eq!(&row.1.to_string(), previous_id, "author");
        assert!(
            !row.0.windows(4).any(|window| window == b"Note"),
            "no plaintext stored"
        );
        let opened = run_typescript(
            "const [ct, wk, mk, owner, person, id] = process.argv.slice(2);\n\
             const purpose = oneOnOnePurpose('example-notes', person, purposeOf(id));\n\
             const out = await crypto.decrypt(bytes(ct), bytes(wk), bytes(mk), \
               { ownerId: owner, purpose });\n\
             process.stdout.write(Buffer.from(out).toString());",
            &[
                &to_hex(&row.0),
                &to_hex(&wrapped_key(pool, previous_id).await),
                &to_hex(&MASTER_KEY),
                previous_id,
                &pat.id,
                &pat.note_a,
            ],
        );
        assert_eq!(
            opened, "Note A from previous",
            "TypeScript opens a Rust note"
        );

        // And Rust lists a note TypeScript sealed, as the old TypeScript module stored it.
        let lee = person_of(&fixture.off, &fixture.current, "Lee").await;
        let ts_note = Uuid::new_v4().to_string();
        let sealed = run_typescript(
            "const [wk, mk, owner, person, id] = process.argv.slice(2);\n\
             const purpose = oneOnOnePurpose('example-notes', person, purposeOf(id));\n\
             const out = await crypto.encrypt('Sealed by TypeScript', bytes(wk), bytes(mk), \
               { ownerId: owner, purpose });\n\
             process.stdout.write(hex(out));",
            &[
                &to_hex(&wrapped_key(pool, current_id).await),
                &to_hex(&MASTER_KEY),
                current_id,
                &lee,
                &ts_note,
            ],
        );
        sqlx::query(
            "insert into module_example_notes.note (id, person_id, author_manager_id, ciphertext) \
             values ($1, $2, $3, $4)",
        )
        .bind(Uuid::parse_str(&ts_note).unwrap())
        .bind(Uuid::parse_str(&lee).unwrap())
        .bind(Uuid::parse_str(current_id).unwrap())
        .bind(from_hex(&sealed))
        .execute(pool)
        .await
        .unwrap();
        let (status, body) = list(&fixture.off, &fixture.current, &lee).await;
        assert_eq!(status, StatusCode::OK, "TypeScript note listed");
        assert_eq!(
            seen(&body),
            [("Sealed by TypeScript".to_owned(), true, false)],
            "Rust opens a TypeScript note"
        );
    })
    .await;
}

#[tokio::test]
async fn notes_archive_has_no_edit_or_delete_route() {
    with_fixture(|fixture| async move {
        let pat = pat(&fixture).await;
        // No route edits or deletes a note.
        for method in [Method::PATCH, Method::PUT, Method::DELETE] {
            let uri = format!("{}/{}", notes(&pat.id), pat.note_a);
            let (status, _) =
                call(&fixture.off, method.clone(), &uri, &fixture.previous, None).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{method}");
        }
    })
    .await;
}
