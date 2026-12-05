//! Shared setup of the tasks scenarios: a throwaway compose database with the module set up as
//! its own role, two signed-in managers (`author`, `other`), and one app with tasks enabled and
//! the erase route wired as production does.

use std::future::Future;
use std::sync::Arc;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::Request;
use axum::http::{Method, StatusCode};
use bosco_api::app::{AppOptions, build_app};
use bosco_api::modules::EnabledModules;
use bosco_api::session::{AuthMode, AuthState, WriteLimiter};
use bosco_contract::{Module, ModuleDatabase, PgPool, RightsService};
use bosco_core::accounts::{OidcIdentity, upsert_account_from_oidc};
use bosco_core::sessions::create_session;
use bosco_module_tasks::TASKS;
use serde_json::{Value, json};
use tower::ServiceExt;

use crate::common::with_migrated_database;

pub const ORIGIN: &str = "http://localhost:3000";
pub const TASKS_PATH: &str = "/api/modules/tasks/tasks";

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

/// `method` on `uri`; an empty `token` sends no session cookie.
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

pub struct Fixture {
    pub pool: PgPool,
    pub module: ModuleDatabase,
    pub app: Router,
    pub author: String,
    pub author_id: String,
    pub other: String,
    pub other_id: String,
}

impl Fixture {
    /// A person `token`'s manager now manages.
    pub async fn person(&self, token: &str, name: &str) -> String {
        let body =
            json!({"displayName": name, "email": format!("{}@example.test", name.to_lowercase())});
        let (status, person) =
            call(&self.app, Method::POST, "/api/people", token, Some(body)).await;
        assert_eq!(status, StatusCode::CREATED, "person {name}");
        person["id"].as_str().unwrap().to_owned()
    }

    /// Creates a task as `token`; panics unless 201.
    pub async fn create(&self, token: &str, body: Value) -> Value {
        let (status, task) = call(&self.app, Method::POST, TASKS_PATH, token, Some(body)).await;
        assert_eq!(status, StatusCode::CREATED, "created: {task}");
        task
    }

    pub async fn range(&self, token: &str, from: &str, to: &str) -> (StatusCode, Value) {
        let uri = format!("{TASKS_PATH}?from={from}&to={to}");
        call(&self.app, Method::GET, &uri, token, None).await
    }

    pub async fn undated(&self, token: &str) -> (StatusCode, Value) {
        let uri = format!("{TASKS_PATH}?undated=true");
        call(&self.app, Method::GET, &uri, token, None).await
    }

    pub async fn patch(&self, token: &str, id: &Value, body: Value) -> (StatusCode, Value) {
        let uri = format!("{TASKS_PATH}/{}", id.as_str().unwrap());
        call(&self.app, Method::PATCH, &uri, token, Some(body)).await
    }

    pub async fn delete(&self, token: &str, id: &Value) -> (StatusCode, Value) {
        let uri = format!("{TASKS_PATH}/{}", id.as_str().unwrap());
        call(&self.app, Method::DELETE, &uri, token, None).await
    }

    /// Every stored task, through the core pool.
    pub async fn stored(&self) -> i64 {
        sqlx::query_scalar("select count(*) from module_tasks.task")
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }
}

/// Runs `body` on a fresh [`Fixture`], then closes the module pool, also when `body` panics.
pub async fn with_fixture<F, Fut>(body: F)
where
    F: FnOnce(Fixture) -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    with_migrated_database(|pool, url| async move {
        let registered: [&'static dyn Module; 1] = [&TASKS];
        bosco_core::set_up_modules(&pool, &url, &registered, &registered)
            .await
            .unwrap();
        let enabled =
            EnabledModules::new(vec!["tasks".into()], &registered, &registered, &url).unwrap();
        let module = enabled.hosted[0].1.clone();
        let app = build_app(AppOptions {
            version: "0.0.0-test",
            web_dist: None,
            api_docs: false,
            auth: Some(AuthState {
                mode: AuthMode::Google {
                    public_url: ORIGIN.to_owned(),
                },
                rights: RightsService::new(pool.clone(), false),
                pool: pool.clone(),
                write_limiter: Arc::new(WriteLimiter::default()),
            }),
            google: None,
            modules: enabled,
            currency: "EUR".to_owned(),
            master_key: None,
            mailer: None,
            trusted_proxies: Default::default(),
            public_url: "http://localhost:3000".to_owned(),
        });
        let (author, author_id) = manager(&pool, "author").await;
        let (other, other_id) = manager(&pool, "other").await;
        let fixture = Fixture {
            pool,
            module: module.clone(),
            app,
            author,
            author_id,
            other,
            other_id,
        };
        let run = tokio::spawn(async move { body(fixture).await }).await;
        module.pool().close().await;
        if let Err(error) = run {
            std::panic::resume_unwind(error.into_panic());
        }
    })
    .await;
}
