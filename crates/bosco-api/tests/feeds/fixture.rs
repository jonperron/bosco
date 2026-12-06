//! Shared setup of the feeds scenarios: a throwaway compose database with the module set up as
//! its own role, two signed-in managers (`owner`, `other`), a local feed server on loopback and
//! one app with feeds enabled, its fetcher allowed to reach that server.

use std::collections::HashMap;
use std::future::Future;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::{Path, Request, State};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use bosco_api::app::{AppOptions, build_app_with_fetcher};
use bosco_api::modules::EnabledModules;
use bosco_api::session::{AuthMode, AuthState, WriteLimiter};
use bosco_contract::jobs::{JobRunner, RunnerConfig};
use bosco_contract::{FeedFetcher, Module, ModuleDatabase, ModuleServices, PgPool, RightsService};
use bosco_core::accounts::{OidcIdentity, upsert_account_from_oidc};
use bosco_core::sessions::create_session;
use bosco_module_feeds::FEEDS;
use serde_json::{Value, json};
use time::OffsetDateTime;
use tower::ServiceExt;

use crate::common::with_migrated_database;

pub const ORIGIN: &str = "http://localhost:3000";
pub const BASE: &str = "/api/modules/feeds";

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

/// What the feed server answers at a path.
#[derive(Clone)]
pub struct Served {
    pub status: u16,
    pub body: String,
    pub etag: Option<String>,
}

/// The feed server's state: what each path serves, and what it was asked.
#[derive(Default)]
pub struct FeedServer {
    pub served: HashMap<String, Served>,
    pub hits: HashMap<String, usize>,
    /// The `If-None-Match` of each path's last request.
    pub if_none_match: HashMap<String, Option<String>>,
}

type Shared = Arc<Mutex<FeedServer>>;

async fn serve(
    State(server): State<Shared>,
    Path(name): Path<String>,
    headers: HeaderMap,
) -> Response {
    let mut server = server.lock().unwrap();
    *server.hits.entry(name.clone()).or_default() += 1;
    let asked = headers
        .get("if-none-match")
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    server.if_none_match.insert(name.clone(), asked.clone());
    let Some(served) = server.served.get(&name).cloned() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if served.etag.is_some() && asked == served.etag {
        return StatusCode::NOT_MODIFIED.into_response();
    }
    let mut response = (
        StatusCode::from_u16(served.status).unwrap(),
        served.body.clone(),
    )
        .into_response();
    if let Some(etag) = served.etag {
        response.headers_mut().insert("etag", etag.parse().unwrap());
    }
    response
}

async fn start_feed_server() -> (SocketAddr, Shared) {
    let shared: Shared = Arc::default();
    let app = Router::new()
        .route("/{name}", get(serve))
        .with_state(Arc::clone(&shared));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (address, shared)
}

/// An RSS body with one item per `(guid, title)`, newest first, an hour apart.
pub fn rss(title: &str, items: &[(&str, &str)]) -> String {
    let dated: Vec<(&str, &str, i64)> = items
        .iter()
        .zip(1..)
        .map(|((guid, item), hours)| (*guid, *item, hours))
        .collect();
    rss_dated(title, &dated)
}

/// An RSS body with one item per `(guid, title, hours ago)`.
pub fn rss_dated(title: &str, items: &[(&str, &str, i64)]) -> String {
    let items: String = items
        .iter()
        .map(|(guid, item, hours)| {
            let at = OffsetDateTime::now_utc() - time::Duration::hours(*hours);
            format!(
                "<item><guid>{guid}</guid><title>{item}</title>\
                 <link>https://example.test/{guid}</link>\
                 <pubDate>{:04}-{:02}-{:02}T{:02}:{:02}:00Z</pubDate>\
                 <description>&lt;p&gt;About &lt;b&gt;{item}&lt;/b&gt;&lt;/p&gt;</description></item>",
                at.year(),
                u8::from(at.month()),
                at.day(),
                at.hour(),
                at.minute(),
            )
        })
        .collect();
    format!(
        "<?xml version=\"1.0\"?><rss version=\"2.0\"><channel><title>{title}</title>\
         {items}</channel></rss>"
    )
}

pub fn test_fetcher() -> FeedFetcher {
    FeedFetcher::allowing_loopback_for_tests(Duration::from_secs(5))
}

pub struct Fixture {
    pub pool: PgPool,
    pub module: ModuleDatabase,
    pub app: Router,
    pub server: Shared,
    pub address: SocketAddr,
    pub owner: String,
    pub owner_id: String,
    pub other: String,
    #[allow(dead_code)] // not every scenario needs it
    pub other_id: String,
}

impl Fixture {
    /// The feed server's URL for `name`.
    pub fn url(&self, name: &str) -> String {
        format!("http://{}/{name}", self.address)
    }

    /// Serves `body` (200) at `name`, with `etag` if given.
    pub fn serve(&self, name: &str, body: &str, etag: Option<&str>) {
        self.serve_status(name, 200, body, etag);
    }

    pub fn serve_status(&self, name: &str, status: u16, body: &str, etag: Option<&str>) {
        let served = Served {
            status,
            body: body.to_owned(),
            etag: etag.map(str::to_owned),
        };
        self.server
            .lock()
            .unwrap()
            .served
            .insert(name.to_owned(), served);
    }

    pub fn hits(&self, name: &str) -> usize {
        self.server
            .lock()
            .unwrap()
            .hits
            .get(name)
            .copied()
            .unwrap_or(0)
    }

    pub fn if_none_match(&self, name: &str) -> Option<String> {
        self.server
            .lock()
            .unwrap()
            .if_none_match
            .get(name)
            .cloned()
            .flatten()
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

    /// Follows the served feed `name` as `token`; panics unless 201.
    pub async fn add(&self, token: &str, name: &str) -> Value {
        let body = json!({ "url": self.url(name) });
        let (status, feed) = self.send(Method::POST, token, "/feeds", body).await;
        assert_eq!(status, StatusCode::CREATED, "feed {name} added: {feed}");
        feed
    }

    /// Makes every queued refresh due now (the hourly chain waits an hour).
    pub async fn make_due(&self) {
        sqlx::query(
            "update bosco_jobs.job set run_after = now() \
             where queue = 'bosco-module.feeds' and state = 'pending'",
        )
        .execute(&self.pool)
        .await
        .unwrap();
    }

    /// Pending feed jobs, due or not.
    pub async fn pending(&self) -> Vec<Value> {
        sqlx::query_scalar(
            "select data from bosco_jobs.job where queue = 'bosco-module.feeds' \
             and state = 'pending' order by created_at",
        )
        .fetch_all(&self.pool)
        .await
        .unwrap()
    }

    /// Runs the due feed jobs until none is left (later ones stay queued).
    pub async fn run_jobs(&self) {
        let services = Arc::new(
            ModuleServices::new(
                self.pool.clone(),
                Arc::new(bosco_core::manager_keys(self.pool.clone(), None)),
                RightsService::new(self.pool.clone(), false),
                "EUR".into(),
            )
            .with_fetcher(test_fetcher()),
        );
        let config = RunnerConfig {
            poll_interval: Duration::from_millis(20),
            ..RunnerConfig::default()
        };
        let hosted: [(&'static dyn Module, ModuleDatabase); 1] = [(&FEEDS, self.module.clone())];
        let runner = JobRunner::start(services, &hosted, config);
        let started = Instant::now();
        loop {
            let open: i64 = sqlx::query_scalar(
                "select count(*) from bosco_jobs.job where queue = 'bosco-module.feeds' \
                 and (state = 'active' or (state = 'pending' and run_after <= now()))",
            )
            .fetch_one(&self.pool)
            .await
            .unwrap();
            if open == 0 {
                break;
            }
            assert!(started.elapsed() < Duration::from_secs(30), "jobs drained");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        runner.stop().await;
    }

    /// One stored column of `feed` (as the routes answer it), through the core pool.
    pub async fn column<T>(&self, feed: &Value, column: &str) -> T
    where
        T: for<'r> sqlx::Decode<'r, sqlx::Postgres> + sqlx::Type<sqlx::Postgres> + Send + Unpin,
    {
        let query = format!("select {column} from module_feeds.feed where id = $1::uuid");
        sqlx::query_scalar(sqlx::AssertSqlSafe(query))
            .bind(feed["id"].as_str().unwrap())
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }

    /// Every stored item, through the core pool.
    pub async fn items_stored(&self) -> i64 {
        sqlx::query_scalar("select count(*) from module_feeds.item")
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
        let registered: [&'static dyn Module; 1] = [&FEEDS];
        bosco_core::set_up_modules(&pool, &url, &registered, &registered)
            .await
            .unwrap();
        let enabled =
            EnabledModules::new(vec!["feeds".into()], &registered, &registered, &url).unwrap();
        let module = enabled.hosted[0].1.clone();
        let app = build_app_with_fetcher(
            AppOptions {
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
                public_url: ORIGIN.to_owned(),
            },
            test_fetcher(),
        );
        let (address, server) = start_feed_server().await;
        let (owner, owner_id) = manager(&pool, "owner").await;
        let (other, other_id) = manager(&pool, "other").await;
        let fixture = Fixture {
            pool,
            module: module.clone(),
            app,
            server,
            address,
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
