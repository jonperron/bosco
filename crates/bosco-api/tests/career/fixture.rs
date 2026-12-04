//! Shared setup of the career scenarios: a throwaway compose database with the module set up as
//! its own role, signed-in managers with keys (keyless has none), the target Pat managed by
//! current, apps with ONE_ON_ONE_SHARING off and on, and the Node cross-check (`@bosco/crypto`
//! and Nest's `oneOnOnePurpose`). Fictitious records on example.test.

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
use bosco_contract::{ErasureModules, Module, PgPool, RightsService};
use bosco_core::MasterKey;
use bosco_core::accounts::{OidcIdentity, upsert_account_from_oidc};
use bosco_core::sessions::create_session;
use bosco_module_career::CAREER;
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

use crate::common::with_migrated_database;

pub const ORIGIN: &str = "http://localhost:3000";
pub const MASTER_KEY: [u8; 32] = [7; 32];
pub const BASE: &str = "/api/modules/career";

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
/// `method` on `uri` as `token`: the status, the Retry-After header and the JSON body.
pub async fn call_with_headers(
    app: &Router,
    method: Method,
    uri: &str,
    token: &str,
    body: Option<Value>,
) -> (StatusCode, Option<String>, Value) {
    let body = body.map(|body| body.to_string()).unwrap_or_default();
    // A real client's framing: the handover route reads no body without a length.
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .header("origin", ORIGIN)
        .header("content-type", "application/json")
        .header("content-length", body.len());
    // An empty token is the anonymous caller: no cookie at all.
    if !token.is_empty() {
        request = request.header("cookie", format!("__Host-bosco_session={token}"));
    }
    let body = Body::from(body);
    let response = app
        .clone()
        .oneshot(request.body(body).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let retry_after = response
        .headers()
        .get("retry-after")
        .map(|value| value.to_str().unwrap().to_owned());
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, retry_after, body)
}

/// [`call_with_headers`] without the headers.
pub async fn call(
    app: &Router,
    method: Method,
    uri: &str,
    token: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let (status, _, body) = call_with_headers(app, method, uri, token, body).await;
    (status, body)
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
pub async fn wrapped_key(pool: &PgPool, manager: &str) -> Vec<u8> {
    sqlx::query_scalar("select wrapped_key from core.manager_key where manager_person_id = $1")
        .bind(Uuid::parse_str(manager).unwrap())
        .fetch_one(pool)
        .await
        .unwrap()
}

/// Runs `body` in Node with `@bosco/crypto` (as `crypto`) and Nest's `oneOnOnePurpose` in scope;
/// prints its stdout.
pub fn run_nest(body: &str, args: &[&str]) -> String {
    let root = repo_root();
    let packages = root.join("packages");
    let contract = root.join("apps/api/src/modules/core-contract.ts");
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
         const bytes = (s) => Uint8Array.from(Buffer.from(s, 'hex'));\n\
         const hex = (b) => Buffer.from(b).toString('hex');\n\
         {body}\n",
        packages.join("crypto/src/index.ts")
    );
    let path = std::env::temp_dir().join(format!("bosco-career-{}.mts", Uuid::new_v4()));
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

/// The install every scenario starts from: previous handed Pat over to current; n_plus_2
/// manages current; other and keyless manage no one; unlinked is an account with no person;
/// `off` and `on` serve career with sharing off and on.
pub struct Fixture {
    pub pool: PgPool,
    url: String,
    enabled: EnabledModules,
    pub off: Router,
    pub on: Router,
    pub previous: String,
    pub current: String,
    pub current_id: String,
    pub other: String,
    pub keyless: String,
    pub n_plus_2: String,
    pub unlinked: String,
    pub pat: String,
}

impl Fixture {
    async fn new(pool: PgPool, url: String, enabled: EnabledModules) -> Self {
        let (previous, _) = manager(&pool, "previous").await;
        let (current, current_id) = manager(&pool, "current").await;
        let (other, _) = manager(&pool, "other").await;
        let (keyless, _) = manager(&pool, "keyless").await;
        let (n_plus_2, n_plus_2_id) = manager(&pool, "nplus2").await;
        sqlx::query(
            "insert into core.manager_attachment (person_id, manager_id) \
             values ($1::uuid, $2::uuid)",
        )
        .bind(&current_id)
        .bind(&n_plus_2_id)
        .execute(&pool)
        .await
        .unwrap();
        let unlinked: Uuid = sqlx::query_scalar(
            "insert into core.account (oidc_subject, email, display_name) \
             values ('sub-unlinked', 'unlinked@example.test', 'U') returning id",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        let unlinked = create_session(&pool, unlinked, 3600).await.unwrap().token;
        let mut fixture = Self {
            off: Router::new(),
            on: Router::new(),
            pool,
            url,
            enabled,
            previous,
            current,
            current_id,
            other,
            keyless,
            n_plus_2,
            unlinked,
            pat: String::new(),
        };
        fixture.off = fixture.app(true, false);
        fixture.on = fixture.app(true, true);
        for token in [&fixture.previous, &fixture.current, &fixture.other] {
            create_key(&fixture.off, token).await;
        }
        fixture.pat = person_of(&fixture.off, &fixture.previous, "Pat").await;
        hand_over(&fixture.off, &fixture.previous, &fixture.pat, "current").await;
        fixture
    }

    pub fn app(&self, enabled: bool, sharing: bool) -> Router {
        let modules = if enabled {
            self.enabled.clone()
        } else {
            EnabledModules::names_only(Vec::new())
        };
        self.app_with(modules, sharing)
    }

    /// Career enabled, sharing off, and the erase route running career's hooks: in production
    /// it refuses while Nest serves career (NEST_MODULES, until step 4c).
    pub fn erasing_app(&self) -> Router {
        let hosted = self.enabled.hosted.clone();
        let erasure = ErasureModules::new(&self.url, hosted, &[]).unwrap();
        let modules = EnabledModules {
            erasure: Some(Arc::new(erasure)),
            ..self.enabled.clone()
        };
        self.app_with(modules, false)
    }

    fn app_with(&self, modules: EnabledModules, sharing: bool) -> Router {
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

    /// `method` on `/api/modules/career{route}` as `token`.
    pub async fn career(
        &self,
        app: &Router,
        token: &str,
        method: Method,
        route: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        call(app, method, &format!("{BASE}{route}"), token, body).await
    }

    /// A 1:1 by `token` about Pat, with notes, a summary, two agenda items and an action:
    /// (id, agenda ids, action id).
    pub async fn seed(&self, token: &str) -> (String, Vec<String>, String) {
        self.seed_in(&self.off, token).await
    }

    /// [`Self::seed`] through `app`.
    pub async fn seed_in(&self, app: &Router, token: &str) -> (String, Vec<String>, String) {
        let route = format!("/people/{}/one-on-ones", self.pat);
        let at = json!({ "scheduledAt": "2026-11-30T09:00:00.000Z" });
        let (status, created) = self
            .career(app, token, Method::POST, &route, Some(at))
            .await;
        assert_eq!(status, StatusCode::CREATED, "created: {created}");
        let id = created["id"].as_str().unwrap().to_owned();
        let one = format!("/one-on-ones/{id}");
        let fields = json!({ "privateNotes": NOTES, "sharedSummary": "Summary to send" });
        let (status, _) = self
            .career(app, token, Method::PATCH, &one, Some(fields))
            .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "updated");
        let mut agenda = Vec::new();
        for text in ["Growth", "Feedback"] {
            let route = format!("{one}/agenda");
            let body = Some(json!({ "text": text }));
            let (status, added) = self.career(app, token, Method::POST, &route, body).await;
            assert_eq!(status, StatusCode::CREATED, "agenda {text}");
            agenda.push(added["id"].as_str().unwrap().to_owned());
        }
        let route = format!("{one}/action-items");
        let body = Some(json!({ "text": "Book a course" }));
        let (status, action) = self.career(app, token, Method::POST, &route, body).await;
        assert_eq!(status, StatusCode::CREATED, "action");
        (id, agenda, action["id"].as_str().unwrap().to_owned())
    }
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
await boss.createQueue('bosco-module.career');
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

pub const NOTES: &str = "Private: talked about a health matter";

/// Runs `body` on a fresh [`Fixture`], then closes the module pool, also when `body` panics.
pub async fn with_fixture<F, Fut>(body: F)
where
    F: FnOnce(Fixture) -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    with_migrated_database(|pool, url| async move {
        let registered: [&'static dyn Module; 1] = [&CAREER];
        bosco_core::set_up_modules(&pool, &url, &registered, &registered)
            .await
            .unwrap();
        create_handover_queue(&url);
        let enabled =
            EnabledModules::new(vec!["career".into()], &registered, &registered, &url).unwrap();
        let module_pool = enabled.hosted[0].1.pool().clone();
        let run =
            tokio::spawn(async move { body(Fixture::new(pool, url, enabled).await).await }).await;
        module_pool.close().await;
        if let Err(error) = run {
            std::panic::resume_unwind(error.into_panic());
        }
    })
    .await;
}
