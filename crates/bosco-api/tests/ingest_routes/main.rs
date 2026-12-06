//! Ingest module routes (DORA spec, subtask A): a module whose manifest has the `ingest` right
//! serves `ingest_routes` under `/api/ingest/modules/<name>` to machine clients: no session, no
//! origin check, the `Authorization` header kept for the module's bearer token, cookies
//! stripped both ways, `no-store`, a body cap and a write limit per client IP apart from the
//! public routes'. Against the compose Postgres.
//!
//! `DATABASE_URL=postgres://bosco:bosco@localhost:5432/bosco \
//!   cargo test -p bosco-api --test ingest_routes`

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

#[path = "../common/mod.rs"]
mod common;

use std::future::Future;
use std::net::SocketAddr;
use std::sync::Arc;

use axum::Router;
use axum::body::{Body, Bytes, to_bytes};
use axum::extract::{ConnectInfo, Extension, Request};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::routing::{get, post};
use bosco_api::app::{AppOptions, build_app};
use bosco_api::modules::EnabledModules;
use bosco_api::session::{AuthMode, AuthState, WRITE_LIMIT, WriteLimiter};
use bosco_contract::http::HttpError;
use bosco_contract::local_manager_identity;
use bosco_contract::{
    CoreContract, IngestBearer, Module, ModuleDatabase, ModuleManifest, ModuleMigrations,
    ModuleRight, PgPool, PublicTokenHash, RightsService,
};
use bosco_core::accounts::upsert_account_from_oidc;
use bosco_core::local_rights;
use serde_json::{Value, json};
use tower::ServiceExt;

use common::with_migrated_database;

const ORIGIN: &str = "http://localhost:3000";
const RUNS: &str = "/api/ingest/modules/pipeline/runs";
/// Bytes 0..32 as a token: the one the pipeline module knows.
const KNOWN: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8";
/// Another well-formed token, unknown to the module.
const UNKNOWN: &str = "BBECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8";

static PIPELINE_MANIFEST: ModuleManifest = ModuleManifest {
    name: "pipeline",
    version: "0.0.0",
    rights: &[ModuleRight::Ingest, ModuleRight::Public],
    migrations: ModuleMigrations::NONE,
    events: &[],
    jobs: &[],
    purge: false,
};

/// Same routes, no `ingest` right: the core must mount nothing.
static QUIET_MANIFEST: ModuleManifest = ModuleManifest {
    name: "quiet",
    rights: &[],
    ..PIPELINE_MANIFEST
};

/// A CI receiver, as DORA will serve it: a bearer token names the caller.
struct Pipeline(&'static ModuleManifest);

static PIPELINE: Pipeline = Pipeline(&PIPELINE_MANIFEST);
static QUIET: Pipeline = Pipeline(&QUIET_MANIFEST);

impl Module for Pipeline {
    fn manifest(&self) -> &'static ModuleManifest {
        self.0
    }

    fn ingest_routes(&self, _db: ModuleDatabase) -> Router {
        Router::new()
            .route("/runs", post(record_run))
            .route(
                "/contract",
                get(|_core: CoreContract| async { StatusCode::OK }),
            )
            .route(
                "/headers",
                get(|headers: HeaderMap| async move {
                    let seen = json!({
                        "cookie": headers.contains_key("cookie"),
                        "authorization": headers.contains_key("authorization"),
                    });
                    (
                        [("set-cookie", "__Host-bosco_session=forged")],
                        seen.to_string(),
                    )
                }),
            )
    }

    fn public_routes(&self, _db: ModuleDatabase) -> Router {
        Router::new().route("/ping", post(|| async { StatusCode::NO_CONTENT }))
    }
}

/// Reads the body, so the core's cap applies; the core hands over the bearer token's hash, and
/// only the known token is accepted.
async fn record_run(
    Extension(IngestBearer(hash)): Extension<IngestBearer>,
    _body: Bytes,
) -> Result<StatusCode, HttpError> {
    match PublicTokenHash::of_link(KNOWN) {
        Some(known) if known == hash => Ok(StatusCode::NO_CONTENT),
        _ => Err(HttpError::Unauthorized),
    }
}

struct Install {
    pool: PgPool,
    enabled: EnabledModules,
}

impl Install {
    fn app(&self, enabled: bool) -> Router {
        build_app(self.options(enabled))
    }

    fn options(&self, enabled: bool) -> AppOptions {
        AppOptions {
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
            modules: if enabled {
                self.enabled.clone()
            } else {
                EnabledModules::names_only(Vec::new())
            },
            currency: "EUR".to_owned(),
            master_key: None,
            mailer: None,
            trusted_proxies: Default::default(),
            public_url: ORIGIN.to_owned(),
        }
    }
}

async fn with_install<F, Fut>(body: F)
where
    F: FnOnce(Install) -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    with_migrated_database(|pool, url| async move {
        let registered: [&'static dyn Module; 2] = [&PIPELINE, &QUIET];
        bosco_core::set_up_modules(&pool, &url, &registered, &registered)
            .await
            .unwrap();
        let names = vec!["pipeline".into(), "quiet".into()];
        let enabled = EnabledModules::new(names, &registered, &registered, &url).unwrap();
        let module_pools: Vec<PgPool> = enabled
            .hosted
            .iter()
            .map(|(_, db)| db.pool().clone())
            .collect();
        let run = tokio::spawn(body(Install { pool, enabled })).await;
        for module_pool in module_pools {
            module_pool.close().await;
        }
        if let Err(error) = run {
            std::panic::resume_unwind(error.into_panic());
        }
    })
    .await;
}

struct Answer {
    status: StatusCode,
    headers: HeaderMap,
    body: Value,
}

/// A request as a CI step sends it: no origin, no cookie, `authorization` when given, from
/// `peer` when given.
fn request(method: Method, uri: &str, authorization: Option<&str>, peer: Option<&str>) -> Request {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(authorization) = authorization {
        builder = builder.header("authorization", authorization);
    }
    let mut request = builder.body(Body::from("{}")).unwrap();
    if let Some(peer) = peer {
        let addr: SocketAddr = peer.parse().unwrap();
        request.extensions_mut().insert(ConnectInfo(addr));
    }
    request
}

async fn send(app: &Router, request: Request) -> Answer {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    let body = serde_json::from_slice(&bytes)
        .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()));
    Answer {
        status,
        headers,
        body,
    }
}

async fn post_run(app: &Router, uri: &str, authorization: Option<&str>) -> Answer {
    send(app, request(Method::POST, uri, authorization, None)).await
}

fn bearer(token: &str) -> String {
    format!("Bearer {token}")
}

#[tokio::test]
async fn a_known_bearer_token_posts_without_origin_or_session() {
    with_install(|install| async move {
        let app = install.app(true);
        let answer = post_run(&app, RUNS, Some(&bearer(KNOWN))).await;
        assert_eq!(answer.status, StatusCode::NO_CONTENT, "no origin needed");
        let mut foreign = request(Method::POST, RUNS, Some(&bearer(KNOWN)), None);
        foreign
            .headers_mut()
            .insert("origin", "https://elsewhere.example".parse().unwrap());
        assert_eq!(
            send(&app, foreign).await.status,
            StatusCode::NO_CONTENT,
            "a machine's origin is not checked: the bearer token is the credential"
        );
        assert_eq!(
            answer.headers.get("cache-control").unwrap(),
            "no-store",
            "never cached"
        );
        assert_eq!(
            post_run(
                &app,
                "/API/Ingest/Modules/Pipeline/runs/",
                Some(&bearer(KNOWN))
            )
            .await
            .status,
            StatusCode::NO_CONTENT,
            "the prefix and module name ignore case, a trailing slash is dropped"
        );
        assert_eq!(
            post_run(
                &app,
                "/api/ingest/modules/pipeline/Runs",
                Some(&bearer(KNOWN))
            )
            .await
            .status,
            StatusCode::NOT_FOUND,
            "below the module name the path is the module's, as sent"
        );
    })
    .await;
}

#[tokio::test]
async fn missing_malformed_and_unknown_tokens_answer_the_same_401() {
    with_install(|install| async move {
        let app = install.app(true);
        let cases = [
            ("missing", None),
            ("malformed", Some(bearer("not-a-token"))),
            ("other scheme", Some(format!("Basic {KNOWN}"))),
            ("unknown", Some(bearer(UNKNOWN))),
        ];
        for (case, authorization) in cases {
            let answer = post_run(&app, RUNS, authorization.as_deref()).await;
            assert_eq!(answer.status, StatusCode::UNAUTHORIZED, "{case}");
            assert_eq!(
                answer.body,
                json!({"message": "Unauthorized", "statusCode": 401}),
                "{case}: one body for every refusal"
            );
            assert_eq!(
                answer.headers.get("www-authenticate").unwrap(),
                "Bearer",
                "{case}"
            );
        }
    })
    .await;
}

#[tokio::test]
async fn a_route_that_never_checks_the_token_still_needs_one() {
    with_install(|install| async move {
        let app = install.app(true);
        for uri in [
            "/api/ingest/modules/pipeline/headers",
            "/api/ingest/modules/pipeline/contract",
        ] {
            let answer = send(&app, request(Method::GET, uri, None, None)).await;
            assert_eq!(
                answer.status,
                StatusCode::UNAUTHORIZED,
                "{uri}: deny by default"
            );
            assert_eq!(
                answer.headers.get("cache-control").unwrap(),
                "no-store",
                "{uri}"
            );
        }
    })
    .await;
}

#[tokio::test]
async fn local_mode_serves_only_a_loopback_host() {
    with_install(|install| async move {
        let account = upsert_account_from_oidc(&install.pool, &local_manager_identity())
            .await
            .unwrap();
        let mut options = install.options(true);
        options.auth = Some(AuthState {
            mode: AuthMode::Local { account },
            rights: local_rights(install.pool.clone(), false),
            pool: install.pool.clone(),
            write_limiter: Arc::new(WriteLimiter::default()),
        });
        let app = build_app(options);
        let run = |host: &str| {
            let mut request = request(Method::POST, RUNS, Some(&bearer(KNOWN)), None);
            request.headers_mut().insert("host", host.parse().unwrap());
            request
        };
        assert_eq!(
            send(&app, run("rebound.example:3000")).await.status,
            StatusCode::FORBIDDEN,
            "DNS rebinding"
        );
        assert_eq!(
            send(&app, run("localhost:3000")).await.status,
            StatusCode::NO_CONTENT,
            "a CI step on the same machine"
        );
    })
    .await;
}

#[tokio::test]
async fn only_an_enabled_module_with_the_ingest_right_is_mounted() {
    with_install(|install| async move {
        let enabled = install.app(true);
        let quiet = "/api/ingest/modules/quiet/runs";
        let answer = post_run(&enabled, quiet, Some(&bearer(KNOWN))).await;
        assert_eq!(answer.status, StatusCode::NOT_FOUND, "no ingest right");
        assert_eq!(
            answer.body["message"],
            json!(format!("Cannot POST {quiet}")),
            "a route that does not exist, not a module 404"
        );
        let disabled = install.app(false);
        assert_eq!(
            post_run(&disabled, RUNS, Some(&bearer(KNOWN))).await.status,
            StatusCode::NOT_FOUND,
            "module not in BOSCO_MODULES"
        );
    })
    .await;
}

#[tokio::test]
async fn an_ingest_handler_gets_no_core_contract() {
    with_install(|install| async move {
        let app = install.app(true);
        let request = request(
            Method::GET,
            "/api/ingest/modules/pipeline/contract",
            Some(&bearer(KNOWN)),
            None,
        );
        assert_eq!(
            send(&app, request).await.status,
            StatusCode::INTERNAL_SERVER_ERROR
        );
    })
    .await;
}

#[tokio::test]
async fn the_handler_never_sees_a_cookie_or_the_raw_token() {
    with_install(|install| async move {
        let app = install.app(true);
        let mut request = request(
            Method::GET,
            "/api/ingest/modules/pipeline/headers",
            Some(&bearer(UNKNOWN)),
            None,
        );
        request
            .headers_mut()
            .insert("cookie", "__Host-bosco_session=x".parse().unwrap());
        let answer = send(&app, request).await;
        assert_eq!(
            answer.body,
            json!({"cookie": false, "authorization": false}),
            "cookie and the raw token stripped: the handler gets the hash only"
        );
        assert!(
            !answer.headers.contains_key("set-cookie"),
            "no cookie set on the way out"
        );
        assert_eq!(answer.headers.get("cache-control").unwrap(), "no-store");
    })
    .await;
}

#[tokio::test]
async fn writes_are_limited_per_client_ip_apart_from_the_public_routes() {
    with_install(|install| async move {
        let app = install.app(true);
        let ci = Some("192.0.2.20:40000");
        let token = bearer(KNOWN);
        for _ in 0..WRITE_LIMIT {
            let answer = send(&app, request(Method::POST, RUNS, Some(&token), ci)).await;
            assert_eq!(answer.status, StatusCode::NO_CONTENT, "under the limit");
        }
        let refused = send(&app, request(Method::POST, RUNS, Some(&token), ci)).await;
        assert_eq!(
            refused.status,
            StatusCode::TOO_MANY_REQUESTS,
            "over the limit"
        );
        assert!(refused.headers.contains_key("retry-after"));
        let other = Some("192.0.2.21:40000");
        assert_eq!(
            send(&app, request(Method::POST, RUNS, Some(&token), other))
                .await
                .status,
            StatusCode::NO_CONTENT,
            "another IP has its own window"
        );
        let mut public = request(Method::POST, "/api/public/modules/pipeline/ping", None, ci);
        public
            .headers_mut()
            .insert("origin", ORIGIN.parse().unwrap());
        assert_eq!(
            send(&app, public).await.status,
            StatusCode::NO_CONTENT,
            "a CI flood does not block the public routes"
        );
    })
    .await;
}

#[tokio::test]
async fn a_body_over_the_cap_is_refused() {
    with_install(|install| async move {
        let app = install.app(true);
        let mut request = request(Method::POST, RUNS, Some(&bearer(KNOWN)), None);
        *request.body_mut() = Body::from(vec![b' '; 100 * 1024 + 1]);
        assert_eq!(
            send(&app, request).await.status,
            StatusCode::PAYLOAD_TOO_LARGE
        );
    })
    .await;
}
