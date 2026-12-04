//! The example-notes module on the Rust API, end to end (port of
//! `apps/api/test/modules/example-notes.integration.test.ts`): it reads people through the
//! contract only, stores 1:1 notes encrypted under Nest's purposes (a note Nest sealed opens
//! here and the other way round), derives archived from the core's attachment, and
//! ONE_ON_ONE_SHARING decides who reads archived ones. Its GDPR export and erase hooks too.
//! Against the compose Postgres; the cross-check runs tsx (needs `pnpm install`).
//!
//! `DATABASE_URL=postgres://bosco:bosco@localhost:5432/bosco \
//!   cargo test -p bosco-api --test example_notes`

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::Request;
use axum::http::{Method, StatusCode};
use bosco_api::app::{AppOptions, build_app};
use bosco_api::modules::{EnabledModules, REGISTERED_MODULES};
use bosco_api::session::{AuthMode, AuthState, WriteLimiter};
use bosco_contract::{Module, PersonId, PgPool, RightsService};
use bosco_core::MasterKey;
use bosco_core::accounts::{OidcIdentity, upsert_account_from_oidc};
use bosco_core::sessions::create_session;
use bosco_module_example_notes::EXAMPLE_NOTES;
use common::with_migrated_database;
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

const ORIGIN: &str = "http://localhost:3000";
const MASTER_KEY: [u8; 32] = [7; 32];

fn notes(person: &str) -> String {
    format!("/api/modules/example-notes/people/{person}/notes")
}

struct Install {
    pool: PgPool,
    /// One module pool for every app, closed at the end (the drop of the database waits).
    enabled: EnabledModules,
}

impl Install {
    fn app(&self, enabled: bool, sharing: bool) -> Router {
        let modules = if enabled {
            self.enabled.clone()
        } else {
            EnabledModules::names_only(Vec::new())
        };
        build_app(AppOptions {
            version: "0.0.0-test",
            web_dist: None,
            api_docs: false,
            auth: Some(AuthState {
                mode: AuthMode::Google {
                    public_url: ORIGIN.to_owned(),
                },
                rights: RightsService::new(self.pool.clone(), sharing),
                pool: self.pool.clone(),
                write_limiter: Arc::new(WriteLimiter::default()),
            }),
            google: None,
            modules,
            currency: "EUR".to_owned(),
            master_key: Some(MasterKey::from_bytes(&MASTER_KEY).unwrap()),
        })
    }
}

/// A signed-in manager, linked to their person: (session token, person id).
async fn manager(pool: &PgPool, name: &str) -> (String, String) {
    let identity = OidcIdentity {
        subject: format!("sub-{name}"),
        email: format!("{name}@example.test"),
        display_name: format!("Manager {name}"),
    };
    let account = upsert_account_from_oidc(pool, &identity).await.unwrap();
    let token = create_session(pool, account.id, 3600).await.unwrap().token;
    (token, account.person_id.unwrap().to_string())
}

async fn call(
    app: &Router,
    method: Method,
    uri: &str,
    token: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let body = body.map(|body| body.to_string()).unwrap_or_default();
    // A real client's framing: the handover route reads no body without a length.
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header("origin", ORIGIN)
        .header("content-type", "application/json")
        .header("content-length", body.len())
        .header("cookie", format!("__Host-bosco_session={token}"));
    let body = Body::from(body);
    let response = app
        .clone()
        .oneshot(request.body(body).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn add(app: &Router, token: &str, person: &str, text: &str) -> (StatusCode, Value) {
    call(
        app,
        Method::POST,
        &notes(person),
        token,
        Some(json!({ "text": text })),
    )
    .await
}

async fn list(app: &Router, token: &str, person: &str) -> (StatusCode, Value) {
    call(app, Method::GET, &notes(person), token, None).await
}

async fn person_of(app: &Router, token: &str, name: &str) -> String {
    let body =
        json!({"displayName": name, "email": format!("{}@example.test", name.to_lowercase())});
    let (status, person) = call(app, Method::POST, "/api/people", token, Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "person {name}");
    person["id"].as_str().unwrap().to_owned()
}

async fn hand_over(app: &Router, token: &str, person: &str, to: &str) {
    let uri = format!("/api/people/{person}/handover");
    let body = json!({ "toManagerEmail": format!("{to}@example.test") });
    let (status, answer) = call(app, Method::POST, &uri, token, Some(body)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "handover to {to}: {answer}");
}

async fn create_key(app: &Router, token: &str) {
    let (status, _) = call(app, Method::POST, "/api/manager-key", token, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "key created");
}

/// (text, mine, archived) of each listed note.
fn seen(body: &Value) -> Vec<(String, bool, bool)> {
    body.as_array()
        .unwrap()
        .iter()
        .map(|note| {
            (
                note["text"].as_str().unwrap().to_owned(),
                note["mine"].as_bool().unwrap(),
                note["archived"].as_bool().unwrap(),
            )
        })
        .collect()
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn from_hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap())
        .collect()
}

/// Runs `body` in Node with the TypeScript module's `purposeOf`, Nest's `oneOnOnePurpose` and
/// `@bosco/crypto` in scope (as `purposeOf`, `oneOnOnePurpose`, `crypto`); prints its stdout.
fn run_nest(body: &str, args: &[&str]) -> String {
    let root = repo_root();
    let packages = root.join("packages");
    let contract = root.join("apps/api/src/modules/core-contract.ts");
    let table = root.join("modules/example-notes/src/note.table.ts");
    let script = format!(
        "import {{ registerHooks }} from 'node:module';\n\
         import {{ pathToFileURL }} from 'node:url';\n\
         registerHooks({{ resolve(specifier, context, next) {{\n\
           const name = /^@bosco\\/(crypto|db|module-sdk)$/.exec(specifier)?.[1];\n\
           if (name === undefined) return next(specifier, context);\n\
           return next(pathToFileURL({packages:?} + '/' + name + '/src/index.ts').href, context);\n\
         }} }});\n\
         const crypto = await import({:?});\n\
         const {{ oneOnOnePurpose }} = await import({contract:?});\n\
         const {{ purposeOf }} = await import({table:?});\n\
         const bytes = (s) => Uint8Array.from(Buffer.from(s, 'hex'));\n\
         const hex = (b) => Buffer.from(b).toString('hex');\n\
         {body}\n",
        packages.join("crypto/src/index.ts")
    );
    let path = std::env::temp_dir().join(format!(
        "bosco-example-notes-{}-{}.mts",
        std::process::id(),
        Uuid::new_v4()
    ));
    std::fs::write(&path, script).unwrap();
    let output = Command::new("pnpm")
        .args(["--filter", "@bosco/db", "exec", "tsx"])
        .arg(&path)
        .args(args)
        .current_dir(&root)
        .output()
        .unwrap();
    std::fs::remove_file(&path).unwrap();
    assert!(
        output.status.success(),
        "tsx failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

/// The module's pg-boss queue, as Nest's `ModuleJobs.start` creates it: the handover publishes
/// `person.handed-over` into it (Nest's workers run the handler until R6).
fn create_handover_queue(url: &str) {
    const SCRIPT: &str = r"
import { PgBoss } from 'pg-boss';
const [url] = process.argv.slice(1);
const boss = new PgBoss({ connectionString: url, schema: 'pgboss', max: 2 });
boss.on('error', (error) => { console.error(error); process.exitCode = 1; });
await boss.start();
await boss.createQueue('bosco-module.example-notes');
await boss.stop({ graceful: false });
";
    let node = Command::new("node")
        .current_dir(repo_root().join("apps/api"))
        .args(["--input-type=module", "-e", SCRIPT, url])
        .output()
        .unwrap();
    assert!(
        node.status.success(),
        "pg-boss queue: {}",
        String::from_utf8_lossy(&node.stderr)
    );
}

async fn wrapped_key(pool: &PgPool, manager: &str) -> Vec<u8> {
    sqlx::query_scalar("select wrapped_key from core.manager_key where manager_person_id = $1")
        .bind(Uuid::parse_str(manager).unwrap())
        .fetch_one(pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn example_notes_runs_on_the_rust_api() {
    with_migrated_database(|pool, url| async move {
        let registered: [&'static dyn Module; 1] = [&EXAMPLE_NOTES];
        bosco_core::set_up_modules(&pool, &url, &registered, &registered)
            .await
            .unwrap();
        create_handover_queue(&url);
        assert!(
            REGISTERED_MODULES
                .iter()
                .any(|module| module.manifest().name == "example-notes"),
            "registered"
        );
        let install = Install {
            pool: pool.clone(),
            enabled: EnabledModules::new(vec!["example-notes".into()], &registered, &url).unwrap(),
        };
        let off = install.app(true, false);
        let on = install.app(true, true);
        let (previous, previous_id) = manager(&pool, "previous").await;
        let (current, current_id) = manager(&pool, "current").await;
        let (other, _) = manager(&pool, "other").await;
        let (keyless, _) = manager(&pool, "keyless").await;
        for token in [&previous, &current, &other] {
            create_key(&off, token).await;
        }

        // Pat: previous writes note A, hands Pat to current, who writes B and hands Pat to other.
        let pat = person_of(&off, &previous, "Pat").await;
        let (status, note_a) = add(&off, &previous, &pat, "Note A from previous").await;
        assert_eq!(status, StatusCode::CREATED, "note A");
        hand_over(&off, &previous, &pat, "current").await;
        let (status, _) = add(&off, &current, &pat, "Note B from current").await;
        assert_eq!(status, StatusCode::CREATED, "note B");
        hand_over(&off, &current, &pat, "other").await;
        let note_a = note_a["id"].as_str().unwrap().to_owned();

        // Adds a note for a managed person, found through the contract only.
        let kim = person_of(&off, &current, "Kim").await;
        let (status, added) = add(&off, &current, &kim, "Kim wants a mentor").await;
        assert_eq!(status, StatusCode::CREATED, "added");
        assert_eq!(
            (&added["text"], &added["archived"], &added["mine"]),
            (&json!("Kim wants a mentor"), &json!(false), &json!(true)),
            "added view"
        );
        let (status, listed) = list(&off, &current, &kim).await;
        assert_eq!((status, listed), (StatusCode::OK, json!([added])), "listed");
        // Not their manager: the core refuses to seal the note; the module answers 404.
        for (name, token) in [("other", &other), ("previous", &previous)] {
            let (status, body) = add(&off, token, &kim, "intrusion").await;
            assert_eq!(
                (status, body),
                (
                    StatusCode::NOT_FOUND,
                    json!({"message": "Not Found", "statusCode": 404})
                ),
                "{name} adds"
            );
            let (status, body) = list(&off, token, &kim).await;
            assert_eq!((status, body), (StatusCode::OK, json!([])), "{name} lists");
        }
        let (status, body) = add(&off, &current, &kim, "").await;
        assert_eq!(
            (status, body),
            (
                StatusCode::BAD_REQUEST,
                json!({"message": ["text should not be empty"], "error": "Bad Request", "statusCode": 400})
            ),
            "empty"
        );
        let (status, _) = add(&off, &current, &kim, &"x".repeat(10_001)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "too long");
        let (status, body) = list(&off, &current, "not-a-uuid").await;
        assert_eq!(
            (status, body["message"].clone()),
            (
                StatusCode::BAD_REQUEST,
                json!("Validation failed (uuid is expected)")
            ),
            "bad id"
        );
        let (status, _) = call(&off, Method::POST, &notes(&kim), "", Some(json!({"text": "x"}))).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "no session");

        // A manager without an encryption key is asked to create one first.
        let sam = person_of(&off, &keyless, "Sam").await;
        let (status, body) = add(&off, &keyless, &sam, "no key yet").await;
        assert_eq!(
            (status, body),
            (
                StatusCode::CONFLICT,
                json!({"message": "Create your encryption key before writing notes.", "error": "Conflict", "statusCode": 409})
            ),
            "no key"
        );

        // Stores ciphertext only, under Nest's purpose: TypeScript opens what Rust sealed.
        let row: (Vec<u8>, Uuid) = sqlx::query_as(
            "select ciphertext, author_manager_id from module_example_notes.note where id = $1",
        )
        .bind(Uuid::parse_str(&note_a).unwrap())
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(row.1.to_string(), previous_id, "author");
        assert!(
            !row.0.windows(4).any(|window| window == b"Note"),
            "no plaintext stored"
        );
        let opened = run_nest(
            "const [ct, wk, mk, owner, person, id] = process.argv.slice(2);\n\
             const purpose = oneOnOnePurpose('example-notes', person, purposeOf(id));\n\
             const out = await crypto.decrypt(bytes(ct), bytes(wk), bytes(mk), { ownerId: owner, purpose });\n\
             process.stdout.write(Buffer.from(out).toString());",
            &[
                &to_hex(&row.0),
                &to_hex(&wrapped_key(&pool, &previous_id).await),
                &to_hex(&MASTER_KEY),
                &previous_id,
                &pat,
                &note_a,
            ],
        );
        assert_eq!(opened, "Note A from previous", "Nest opens a Rust note");

        // And Rust lists a note Nest sealed, as the TypeScript module stores it.
        let lee = person_of(&off, &current, "Lee").await;
        let nest_note = Uuid::new_v4().to_string();
        let sealed = run_nest(
            "const [wk, mk, owner, person, id] = process.argv.slice(2);\n\
             const purpose = oneOnOnePurpose('example-notes', person, purposeOf(id));\n\
             const out = await crypto.encrypt('Sealed by Nest', bytes(wk), bytes(mk), { ownerId: owner, purpose });\n\
             process.stdout.write(hex(out));",
            &[
                &to_hex(&wrapped_key(&pool, &current_id).await),
                &to_hex(&MASTER_KEY),
                &current_id,
                &lee,
                &nest_note,
            ],
        );
        sqlx::query(
            "insert into module_example_notes.note (id, person_id, author_manager_id, ciphertext) \
             values ($1, $2, $3, $4)",
        )
        .bind(Uuid::parse_str(&nest_note).unwrap())
        .bind(Uuid::parse_str(&lee).unwrap())
        .bind(Uuid::parse_str(&current_id).unwrap())
        .bind(from_hex(&sealed))
        .execute(&pool)
        .await
        .unwrap();
        let (status, body) = list(&off, &current, &lee).await;
        assert_eq!(status, StatusCode::OK, "Nest note listed");
        assert_eq!(
            seen(&body),
            [("Sealed by Nest".to_owned(), true, false)],
            "Rust opens a Nest note"
        );

        // Readers of Pat's notes once Pat went previous -> current -> other.
        let a_mine = vec![("Note A from previous".to_owned(), true, true)];
        let b_mine = vec![("Note B from current".to_owned(), true, true)];
        let both_shared = vec![
            ("Note A from previous".to_owned(), false, true),
            ("Note B from current".to_owned(), false, true),
        ];
        let matrix = [
            (false, "previous", &previous, a_mine.clone()),
            (false, "current", &current, b_mine.clone()),
            (false, "other", &other, vec![]),
            (false, "keyless", &keyless, vec![]),
            (true, "previous", &previous, a_mine),
            // A previous manager who did not write note A still does not read it.
            (true, "current", &current, b_mine),
            (true, "other", &other, both_shared),
            (true, "keyless", &keyless, vec![]),
        ];
        for (sharing, name, token, expected) in matrix {
            let app = if sharing { &on } else { &off };
            let (status, body) = list(app, token, &pat).await;
            assert_eq!(status, StatusCode::OK, "sharing {sharing}: {name}");
            assert_eq!(seen(&body), expected, "sharing {sharing}: {name}");
        }

        // Each note it opens is audited: reader, person and author; a refused one is not.
        sqlx::query("delete from core.audit_log")
            .execute(&pool)
            .await
            .unwrap();
        list(&on, &other, &pat).await;
        let entries: Vec<(String, String)> = sqlx::query_as(
            "select module, purpose from core.audit_log where subject_person_id = $1 order by id",
        )
        .bind(Uuid::parse_str(&pat).unwrap())
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(entries.len(), 2, "two notes opened");
        assert_eq!(
            entries[0],
            (
                "example-notes".to_owned(),
                format!("one-on-one:author:{previous_id}:note:{note_a}")
            ),
            "audit entry"
        );
        sqlx::query("delete from core.audit_log")
            .execute(&pool)
            .await
            .unwrap();
        list(&off, &other, &pat).await;
        let left: i64 = sqlx::query_scalar("select count(*) from core.audit_log")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(left, 0, "refused notes leave no entry");

        // No route edits or deletes a note.
        for method in [Method::PATCH, Method::PUT, Method::DELETE] {
            let uri = format!("{}/{note_a}", notes(&pat));
            let (status, _) = call(&off, method.clone(), &uri, &previous, None).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{method}");
        }

        // The GDPR export of Kim by current carries the notes they can read.
        let uri = format!("/api/people/{kim}/export");
        let (status, exported) = call(&off, Method::GET, &uri, &current, None).await;
        assert_eq!(status, StatusCode::OK, "export");
        assert_eq!(
            exported["modules"]["example-notes"]["notes"],
            json!([{"id": added["id"], "createdAt": added["createdAt"], "text": "Kim wants a mentor"}]),
            "export section"
        );
        // Pat by their manager other: the previous managers' notes only with sharing on.
        let uri = format!("/api/people/{pat}/export");
        let texts = |exported: &Value| -> Vec<String> {
            exported["modules"]["example-notes"]["notes"]
                .as_array()
                .unwrap()
                .iter()
                .map(|note| note["text"].as_str().unwrap().to_owned())
                .collect()
        };
        let (_, exported) = call(&off, Method::GET, &uri, &other, None).await;
        assert!(texts(&exported).is_empty(), "export, sharing off");
        let (_, exported) = call(&on, Method::GET, &uri, &other, None).await;
        assert_eq!(
            texts(&exported),
            ["Note A from previous", "Note B from current"],
            "export, sharing on"
        );
        // A module that fails stops the export: a plain 500, and no export audit entry.
        sqlx::query("alter table module_example_notes.note rename to note_away")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("delete from core.audit_log")
            .execute(&pool)
            .await
            .unwrap();
        let (status, body) = call(&off, Method::GET, &uri, &other, None).await;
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
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(exports, 0, "no audit entry for a failed export");
        sqlx::query("alter table module_example_notes.note_away rename to note")
            .execute(&pool)
            .await
            .unwrap();

        // A return A to B to A archives a first-tenure note, whatever the events did.
        let ona = person_of(&off, &current, "Ona").await;
        add(&off, &current, &ona, "First tenure").await;
        hand_over(&off, &current, &ona, "other").await;
        hand_over(&off, &other, &ona, "current").await;
        let (status, second) = add(&off, &current, &ona, "Second tenure").await;
        assert_eq!((status, &second["archived"]), (StatusCode::CREATED, &json!(false)));
        let (_, body) = list(&off, &current, &ona).await;
        assert_eq!(
            seen(&body),
            [
                ("First tenure".to_owned(), true, true),
                ("Second tenure".to_owned(), true, false)
            ],
            "tenures"
        );

        // A shared note whose author has no key any more is skipped; its author is told to
        // create a key.
        let ray = person_of(&off, &previous, "Ray").await;
        add(&off, &previous, &ray, "Ray note").await;
        hand_over(&off, &previous, &ray, "other").await;
        add(&on, &other, &ray, "Other note").await;
        sqlx::query("delete from core.manager_key where manager_person_id = $1")
            .bind(Uuid::parse_str(&previous_id).unwrap())
            .execute(&pool)
            .await
            .unwrap();
        let (status, body) = list(&on, &other, &ray).await;
        assert_eq!(status, StatusCode::OK, "keyless author");
        assert_eq!(seen(&body), [("Other note".to_owned(), true, false)], "keyless author");
        let (status, _) = list(&off, &previous, &ray).await;
        assert_eq!(status, StatusCode::CONFLICT, "own note without a key");

        // Disabled: 404, notes kept; enabled again, they list as before.
        let disabled = install.app(false, false);
        let (status, _) = list(&disabled, &current, &kim).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "disabled list");
        let (status, _) = add(&disabled, &current, &kim, "refused").await;
        assert_eq!(status, StatusCode::NOT_FOUND, "disabled add");
        let (_, body) = list(&off, &current, &kim).await;
        assert_eq!(body.as_array().unwrap().len(), 1, "kept while disabled");

        // The erase hook, as the module's role: the person's notes and the ones they wrote go;
        // idempotent.
        let module_pool = install.enabled.hosted[0].1.pool().clone();
        for round in 0..2 {
            let mut tx = module_pool.begin().await.unwrap();
            let current_person = PersonId(Uuid::parse_str(&current_id).unwrap());
            EXAMPLE_NOTES.erase(current_person, &mut tx).await.unwrap();
            tx.commit().await.unwrap();
            let left: i64 = sqlx::query_scalar(
                "select count(*) from note where person_id = $1 or author_manager_id = $1",
            )
            .bind(current_person.0)
            .fetch_one(&module_pool)
            .await
            .unwrap();
            assert_eq!(left, 0, "erase round {round}");
        }
        let others: i64 = sqlx::query_scalar("select count(*) from note")
            .fetch_one(&module_pool)
            .await
            .unwrap();
        assert!(others > 0, "other managers' notes kept");
        module_pool.close().await;
        drop((off, on, disabled, install));
    })
    .await;
}
