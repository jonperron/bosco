//! Shared setup of the example-notes scenarios: a throwaway compose database with the module
//! set up as its own role, four signed-in managers, apps with ONE_ON_ONE_SHARING off and on,
//! and the Node cross-checks (tsx for `@bosco/crypto`, pg-boss for the module's queue).

use std::future::Future;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::Request;
use axum::http::{Method, StatusCode};
use bosco_api::app::{AppOptions, build_app};
use bosco_api::modules::EnabledModules;
use bosco_api::session::{AuthMode, AuthState, WriteLimiter};
use bosco_contract::{Module, PgPool, RightsService};
use bosco_core::MasterKey;
use bosco_core::accounts::{OidcIdentity, upsert_account_from_oidc};
use bosco_core::sessions::create_session;
use bosco_module_example_notes::EXAMPLE_NOTES;
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

use crate::common::with_migrated_database;

pub const ORIGIN: &str = "http://localhost:3000";
pub const MASTER_KEY: [u8; 32] = [7; 32];

pub fn notes(person: &str) -> String {
    format!("/api/modules/example-notes/people/{person}/notes")
}

/// A signed-in manager, linked to their person: (session token, person id).
pub async fn manager(pool: &PgPool, name: &str) -> (String, String) {
    let identity = OidcIdentity {
        subject: format!("sub-{name}"),
        email: format!("{name}@example.test"),
        display_name: format!("Manager {name}"),
    };
    let account = upsert_account_from_oidc(pool, &identity).await.unwrap();
    let token = create_session(pool, account.id, 3600).await.unwrap().token;
    (token, account.person_id.unwrap().to_string())
}

pub async fn call(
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

pub async fn add(app: &Router, token: &str, person: &str, text: &str) -> (StatusCode, Value) {
    call(
        app,
        Method::POST,
        &notes(person),
        token,
        Some(json!({ "text": text })),
    )
    .await
}

pub async fn list(app: &Router, token: &str, person: &str) -> (StatusCode, Value) {
    call(app, Method::GET, &notes(person), token, None).await
}

pub async fn person_of(app: &Router, token: &str, name: &str) -> String {
    let body =
        json!({"displayName": name, "email": format!("{}@example.test", name.to_lowercase())});
    let (status, person) = call(app, Method::POST, "/api/people", token, Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "person {name}");
    person["id"].as_str().unwrap().to_owned()
}

pub async fn hand_over(app: &Router, token: &str, person: &str, to: &str) {
    let uri = format!("/api/people/{person}/handover");
    let body = json!({ "toManagerEmail": format!("{to}@example.test") });
    let (status, answer) = call(app, Method::POST, &uri, token, Some(body)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "handover to {to}: {answer}");
}

pub async fn create_key(app: &Router, token: &str) {
    let (status, _) = call(app, Method::POST, "/api/manager-key", token, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "key created");
}

/// (text, mine, archived) of each listed note.
pub fn seen(body: &Value) -> Vec<(String, bool, bool)> {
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

pub fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

pub fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn from_hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap())
        .collect()
}

/// Runs `body` in Node with the TypeScript module's `purposeOf`, Nest's `oneOnOnePurpose` and
/// `@bosco/crypto` in scope (as `purposeOf`, `oneOnOnePurpose`, `crypto`); prints its stdout.
pub fn run_nest(body: &str, args: &[&str]) -> String {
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
           const url = pathToFileURL({packages:?} + '/' + name + '/src/index.ts');\n\
           return next(url.href, context);\n\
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
pub fn create_handover_queue(url: &str) {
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

pub async fn wrapped_key(pool: &PgPool, manager: &str) -> Vec<u8> {
    sqlx::query_scalar("select wrapped_key from core.manager_key where manager_person_id = $1")
        .bind(Uuid::parse_str(manager).unwrap())
        .fetch_one(pool)
        .await
        .unwrap()
}

/// The install every scenario starts from: previous, current and other have a key, keyless
/// has none; `off` and `on` are the enabled module with sharing off and on.
pub struct Fixture {
    pub pool: PgPool,
    enabled: EnabledModules,
    pub off: Router,
    pub on: Router,
    pub previous: String,
    pub previous_id: String,
    pub current: String,
    pub current_id: String,
    pub other: String,
    pub keyless: String,
}

impl Fixture {
    async fn new(pool: PgPool, enabled: EnabledModules) -> Self {
        let (previous, previous_id) = manager(&pool, "previous").await;
        let (current, current_id) = manager(&pool, "current").await;
        let (other, _) = manager(&pool, "other").await;
        let (keyless, _) = manager(&pool, "keyless").await;
        let mut fixture = Self {
            off: Router::new(),
            on: Router::new(),
            pool,
            enabled,
            previous,
            previous_id,
            current,
            current_id,
            other,
            keyless,
        };
        fixture.off = fixture.app(true, false);
        fixture.on = fixture.app(true, true);
        for token in [&fixture.previous, &fixture.current, &fixture.other] {
            create_key(&fixture.off, token).await;
        }
        fixture
    }

    pub fn app(&self, enabled: bool, sharing: bool) -> Router {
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

    /// The module's own pool, connected as its role.
    pub fn module_pool(&self) -> &PgPool {
        self.enabled.hosted[0].1.pool()
    }
}

/// Runs `body` on a fresh [`Fixture`], then closes the module pool, also when `body` panics
/// (the core pool and the throwaway database are `with_migrated_database`'s).
pub async fn with_fixture<F, Fut>(body: F)
where
    F: FnOnce(Fixture) -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    with_migrated_database(|pool, url| async move {
        let registered: [&'static dyn Module; 1] = [&EXAMPLE_NOTES];
        bosco_core::set_up_modules(&pool, &url, &registered, &registered)
            .await
            .unwrap();
        create_handover_queue(&url);
        let enabled =
            EnabledModules::new(vec!["example-notes".into()], &registered, &registered, &url)
                .unwrap();
        let module_pool = enabled.hosted[0].1.pool().clone();
        // A spawned task turns a panic into a JoinError, so the pool still closes.
        let run = tokio::spawn(async move { body(Fixture::new(pool, enabled).await).await }).await;
        module_pool.close().await;
        if let Err(error) = run {
            std::panic::resume_unwind(error.into_panic());
        }
    })
    .await;
}

/// Pat went previous -> current -> other: note A by previous, note B by current.
pub struct Pat {
    pub id: String,
    pub note_a: String,
    pub note_b: String,
}

pub async fn pat(fixture: &Fixture) -> Pat {
    let Fixture {
        off,
        previous,
        current,
        ..
    } = fixture;
    let id = person_of(off, previous, "Pat").await;
    let (status, note_a) = add(off, previous, &id, "Note A from previous").await;
    assert_eq!(status, StatusCode::CREATED, "note A");
    hand_over(off, previous, &id, "current").await;
    let (status, note_b) = add(off, current, &id, "Note B from current").await;
    assert_eq!(status, StatusCode::CREATED, "note B");
    hand_over(off, current, &id, "other").await;
    Pat {
        id,
        note_a: note_a["id"].as_str().unwrap().to_owned(),
        note_b: note_b["id"].as_str().unwrap().to_owned(),
    }
}
