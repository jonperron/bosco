//! Shared setup of the budget scenarios: a throwaway compose database with the module set up as
//! its own role, two signed-in managers (`owner`, `other`) with a team each, and one app with
//! budget enabled and the erase route wired as production does.

use std::future::Future;
use std::sync::Arc;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::Request;
use axum::http::{Method, StatusCode};
use bosco_api::app::{AppOptions, build_app};
use bosco_api::modules::EnabledModules;
use bosco_api::session::{AuthMode, AuthState, WriteLimiter};
use bosco_contract::{Module, PgPool, RightsService};
use bosco_core::accounts::{OidcIdentity, upsert_account_from_oidc};
use bosco_core::sessions::create_session;
use bosco_module_budget::BUDGET;
use serde_json::{Value, json};
use tower::ServiceExt;

use crate::common::with_migrated_database;

pub const ORIGIN: &str = "http://localhost:3000";
pub const BASE: &str = "/api/modules/budget";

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
    pub app: Router,
    pub owner: String,
    pub owner_id: String,
    /// A team `owner` owns.
    pub team: String,
    pub other: String,
    pub other_id: String,
    /// A team `other` owns.
    pub other_team: String,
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

    /// Adds `person` to `team`, as its owner `token`.
    pub async fn join(&self, token: &str, team: &str, person: &str) {
        let uri = format!("/api/teams/{team}/members");
        let body = Some(json!({ "personId": person }));
        let (status, member) = call(&self.app, Method::POST, &uri, token, body).await;
        assert_eq!(status, StatusCode::CREATED, "member: {member}");
    }

    pub async fn get(&self, token: &str, path: &str) -> (StatusCode, Value) {
        call(
            &self.app,
            Method::GET,
            &format!("{BASE}{path}"),
            token,
            None,
        )
        .await
    }

    pub async fn send(
        &self,
        method: Method,
        token: &str,
        path: &str,
        body: Value,
    ) -> (StatusCode, Value) {
        call(
            &self.app,
            method,
            &format!("{BASE}{path}"),
            token,
            Some(body),
        )
        .await
    }

    /// Creates a row of `kind` (`positions`, `licences`, `expenses`) as `token`; panics unless
    /// 201.
    pub async fn create(&self, token: &str, kind: &str, body: Value) -> Value {
        let (status, row) = self
            .send(Method::POST, token, &format!("/{kind}"), body)
            .await;
        assert_eq!(status, StatusCode::CREATED, "{kind} created: {row}");
        row
    }

    pub async fn delete(&self, token: &str, kind: &str, id: &Value) -> (StatusCode, Value) {
        let uri = format!("{BASE}/{kind}/{}", id.as_str().unwrap());
        call(&self.app, Method::DELETE, &uri, token, None).await
    }

    /// Every stored row of the module, through the core pool.
    pub async fn stored(&self) -> i64 {
        sqlx::query_scalar(
            "select (select count(*) from module_budget.allocation) \
             + (select count(*) from module_budget.position) \
             + (select count(*) from module_budget.licence) \
             + (select count(*) from module_budget.expense)",
        )
        .fetch_one(&self.pool)
        .await
        .unwrap()
    }
}

async fn team(app: &Router, token: &str, name: &str) -> String {
    let body = Some(json!({ "name": name }));
    let (status, team) = call(app, Method::POST, "/api/teams", token, body).await;
    assert_eq!(status, StatusCode::CREATED, "team {name}: {team}");
    team["id"].as_str().unwrap().to_owned()
}

/// Runs `body` on a fresh [`Fixture`], then closes the module pool, also when `body` panics.
pub async fn with_fixture<F, Fut>(body: F)
where
    F: FnOnce(Fixture) -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    with_migrated_database(|pool, url| async move {
        let registered: [&'static dyn Module; 1] = [&BUDGET];
        bosco_core::set_up_modules(&pool, &url, &registered, &registered)
            .await
            .unwrap();
        let enabled =
            EnabledModules::new(vec!["budget".into()], &registered, &registered, &url).unwrap();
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
        let (owner, owner_id) = manager(&pool, "owner").await;
        let (other, other_id) = manager(&pool, "other").await;
        let fixture = Fixture {
            team: team(&app, &owner, "Platform").await,
            other_team: team(&app, &other, "Payments").await,
            pool,
            app,
            owner,
            owner_id,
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
