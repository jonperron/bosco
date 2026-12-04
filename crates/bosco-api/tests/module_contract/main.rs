//! The module framework end to end, through the test-only fixture module
//! (`bosco-module-fixture`, Nest's `modules/fixture`): its routes mounted under
//! `/api/modules/fixture` behind the manager check, the contract answering for the current
//! manager only, its export, erase and purge hooks, its purpose-bound encryption, its jobs, and
//! its own Postgres role, which cannot read or write a core table. Ports the fixture scenarios of
//! Nest's `modules`, `module-jobs`, `person-export` and `retention` integration tests. Against
//! the compose Postgres.
//!
//! `DATABASE_URL=postgres://bosco:bosco@localhost:5432/bosco \
//!   cargo test -p bosco-api --test module_contract`

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

#[path = "../common/mod.rs"]
mod common;
mod contract;
mod framework;
mod gdpr;

use std::future::Future;
use std::path::PathBuf;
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
use bosco_module_fixture::FIXTURE;
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

use common::with_migrated_database;

pub const ORIGIN: &str = "http://localhost:3000";
pub const MASTER_KEY: [u8; 32] = [7; 32];
pub const BASE: &str = "/api/modules/fixture";

/// A signed-in manager: (session token, person id).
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

/// `method` on `uri` as `token` (empty: no cookie): the status and the JSON body.
pub async fn call(
    app: &Router,
    method: Method,
    uri: &str,
    token: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let body = body.map(|body| body.to_string()).unwrap_or_default();
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .header("origin", ORIGIN)
        .header("content-type", "application/json")
        .header("content-length", body.len());
    if !token.is_empty() {
        request = request.header("cookie", format!("__Host-bosco_session={token}"));
    }
    let response = app
        .clone()
        .oneshot(request.body(Body::from(body)).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

/// The Postgres code of a refused statement.
pub fn sqlstate(result: Result<impl Sized, sqlx::Error>) -> String {
    let error = result
        .err()
        .expect("the statement should have been refused");
    error
        .as_database_error()
        .unwrap()
        .code()
        .unwrap()
        .into_owned()
}

/// The install every scenario starts from (Nest's rights fixture): `previous` handed Target over
/// to `current`; `n_plus_2` manages `current`; `other` manages no one; `unlinked` is an account
/// with no person. The fixture module is compiled in, set up, and enabled in [`Self::app`].
pub struct Install {
    pub pool: PgPool,
    pub url: String,
    enabled: EnabledModules,
    pub current: String,
    pub current_id: String,
    pub previous: String,
    pub previous_id: String,
    pub other: String,
    pub n_plus_2: String,
    pub unlinked: String,
    pub target: String,
}

impl Install {
    async fn new(pool: PgPool, url: String, enabled: EnabledModules) -> Self {
        let (previous, previous_id) = manager(&pool, "previous").await;
        let (current, current_id) = manager(&pool, "current").await;
        let (other, _) = manager(&pool, "other").await;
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
        let mut install = Self {
            pool,
            url,
            enabled,
            current,
            current_id,
            previous,
            previous_id,
            other,
            n_plus_2,
            unlinked,
            target: String::new(),
        };
        let app = install.app(true);
        let body = json!({"displayName": "Target", "email": "target@example.test"});
        let (status, person) = call(
            &app,
            Method::POST,
            "/api/people",
            &install.previous,
            Some(body),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "target created");
        install.target = person["id"].as_str().unwrap().to_owned();
        let handover = format!("/api/people/{}/handover", install.target);
        let body = json!({ "toManagerEmail": "current@example.test" });
        let (status, _) = call(&app, Method::POST, &handover, &install.previous, Some(body)).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "handover to current");
        install
    }

    /// The app in Google mode, with the fixture enabled or not (`BOSCO_MODULES`).
    pub fn app(&self, enabled: bool) -> Router {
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
                rights: RightsService::new(self.pool.clone(), false),
                pool: self.pool.clone(),
                write_limiter: Arc::new(WriteLimiter::default()),
            }),
            google: None,
            modules,
            currency: "EUR".to_owned(),
            master_key: Some(MasterKey::from_bytes(&MASTER_KEY).unwrap()),
        })
    }

    /// The fixture's own pool, connected as its role.
    pub fn module_pool(&self) -> &PgPool {
        self.enabled.hosted[0].1.pool()
    }

    pub fn enabled(&self) -> &EnabledModules {
        &self.enabled
    }
}

/// The fixture's pg-boss queue, as Nest's `ModuleJobs.start` creates it, so the contract's
/// enqueue has a partition to write into (Nest's workers run the job until R6).
fn create_fixture_queue(url: &str) {
    const SCRIPT: &str = r"
import { PgBoss } from 'pg-boss';
const [url] = process.argv.slice(1);
const boss = new PgBoss({ connectionString: url, schema: 'pgboss', max: 2 });
boss.on('error', (error) => { console.error(error); process.exitCode = 1; });
await boss.start();
await boss.createQueue('bosco-module.fixture');
await boss.stop({ graceful: false });
";
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../apps/api");
    let node = Command::new("node")
        .current_dir(root)
        .args(["--input-type=module", "-e", SCRIPT, url])
        .output()
        .unwrap();
    assert!(
        node.status.success(),
        "pg-boss queue: {}",
        String::from_utf8_lossy(&node.stderr)
    );
}

/// Runs `body` on a fresh [`Install`], then closes the module pool, also when `body` panics.
pub async fn with_install<F, Fut>(body: F)
where
    F: FnOnce(Install) -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    with_migrated_database(|pool, url| async move {
        let registered: [&'static dyn Module; 1] = [&FIXTURE];
        bosco_core::set_up_modules(&pool, &url, &registered, &registered)
            .await
            .unwrap();
        create_fixture_queue(&url);
        let enabled =
            EnabledModules::new(vec!["fixture".into()], &registered, &registered, &url).unwrap();
        let module_pool = enabled.hosted[0].1.pool().clone();
        let run = tokio::spawn(async move { body(Install::new(pool, url, enabled).await).await });
        let run = run.await;
        module_pool.close().await;
        if let Err(error) = run {
            std::panic::resume_unwind(error.into_panic());
        }
    })
    .await;
}
