//! Public module routes (spec C3): a module whose manifest has the `public` right serves
//! `public_routes` under `/api/public/modules/<name>` with no session, behind a write limit per
//! client IP, with no `CoreContract`; tokens from `PublicToken` are looked up by hash and every
//! unknown, malformed, expired or used one answers the same 404. Against the compose Postgres.
//!
//! `DATABASE_URL=postgres://bosco:bosco@localhost:5432/bosco \
//!   cargo test -p bosco-api --test public_routes`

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
use axum::extract::{ConnectInfo, Path, Request, State};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::routing::get;
use bosco_api::app::{AppOptions, build_app};
use bosco_api::modules::EnabledModules;
use bosco_api::session::{AuthMode, AuthState, WRITE_LIMIT, WriteLimiter};
use bosco_contract::http::HttpError;
use bosco_contract::local_manager_identity;
use bosco_contract::{
    CoreContract, Module, ModuleDatabase, ModuleManifest, ModuleMigrations, ModuleRight, PgPool,
    PublicToken, PublicTokenHash, RightsService,
};
use bosco_core::accounts::upsert_account_from_oidc;
use bosco_core::local_rights;
use serde_json::{Value, json};
use tower::ServiceExt;

use common::with_migrated_database;

const ORIGIN: &str = "http://localhost:3000";
const BALLOTS: &str = "/api/public/modules/ballot/ballots";
/// Bytes 0..32 as a link: mixed case, so a lowercased path would miss it.
const MIXED_CASE_LINK: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8";

static BALLOT_MANIFEST: ModuleManifest = ModuleManifest {
    name: "ballot",
    version: "0.0.0",
    rights: &[ModuleRight::Public],
    migrations: ModuleMigrations {
        journal: r#"{"version":"7","dialect":"postgresql","entries":[
            {"idx":0,"version":"7","when":1,"tag":"0000_ballot","breakpoints":true}]}"#,
        files: &[(
            "0000_ballot",
            "CREATE TABLE \"ballot\" (\"token_hash\" bytea PRIMARY KEY, \"label\" text NOT NULL, \
             \"expires_at\" timestamptz NOT NULL, \"answered_at\" timestamptz);",
        )],
    },
    events: &[],
    jobs: &[],
    purge: false,
};

/// Same routes, no `public` right: the core must mount nothing.
static HIDDEN_MANIFEST: ModuleManifest = ModuleManifest {
    name: "hidden",
    rights: &[],
    migrations: ModuleMigrations::NONE,
    ..BALLOT_MANIFEST
};

/// A token-scoped form, as Surveys will serve it: read once, answer once.
struct Ballot(&'static ModuleManifest);

static BALLOT: Ballot = Ballot(&BALLOT_MANIFEST);
static HIDDEN: Ballot = Ballot(&HIDDEN_MANIFEST);

impl Module for Ballot {
    fn manifest(&self) -> &'static ModuleManifest {
        self.0
    }

    fn public_routes(&self, db: ModuleDatabase) -> Router {
        Router::new()
            .route("/ballots/{token}", get(read_ballot).post(answer_ballot))
            .route(
                "/contract",
                get(|_core: CoreContract| async { StatusCode::OK }),
            )
            .route(
                "/headers",
                get(|headers: HeaderMap| async move {
                    // What reached the handler: the core strips credentials, so no session leaks
                    // in; the cookie this handler tries to set must not leave either.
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
            .with_state(db)
    }
}

async fn read_ballot(
    State(db): State<ModuleDatabase>,
    Path(link): Path<String>,
) -> Result<String, HttpError> {
    let hash = PublicTokenHash::of_link(&link).ok_or(HttpError::NotFound)?;
    sqlx::query_scalar::<_, String>(
        "select label from ballot \
         where token_hash = $1 and answered_at is null and expires_at > now()",
    )
    .bind(hash.as_bytes().as_slice())
    .fetch_optional(db.pool())
    .await
    .map_err(|_| HttpError::Internal)?
    .ok_or(HttpError::NotFound)
}

async fn answer_ballot(
    State(db): State<ModuleDatabase>,
    Path(link): Path<String>,
    // Read, so the core's body cap applies (Surveys reads its answers).
    _body: Bytes,
) -> Result<StatusCode, HttpError> {
    let hash = PublicTokenHash::of_link(&link).ok_or(HttpError::NotFound)?;
    let answered = sqlx::query(
        "update ballot set answered_at = now() \
         where token_hash = $1 and answered_at is null and expires_at > now()",
    )
    .bind(hash.as_bytes().as_slice())
    .execute(db.pool())
    .await
    .map_err(|_| HttpError::Internal)?;
    match answered.rows_affected() {
        1 => Ok(StatusCode::NO_CONTENT),
        _ => Err(HttpError::NotFound),
    }
}

struct Install {
    pool: PgPool,
    enabled: EnabledModules,
}

impl Install {
    /// The app in Google mode, with `enabled` as `BOSCO_MODULES` (or nothing).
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
        }
    }

    fn ballot_db(&self) -> &PgPool {
        self.enabled.hosted[0].1.pool()
    }

    /// A ballot row for `hash`, open for `expires_in` (negative: already expired).
    async fn seed(&self, hash: PublicTokenHash, expires_in: &str) {
        sqlx::query(
            "insert into ballot (token_hash, label, expires_at) \
             values ($1, 'Q4 team health', now() + $2::interval)",
        )
        .bind(hash.as_bytes().as_slice())
        .bind(expires_in)
        .execute(self.ballot_db())
        .await
        .unwrap();
    }
}

async fn with_install<F, Fut>(body: F)
where
    F: FnOnce(Install) -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    with_migrated_database(|pool, url| async move {
        let registered: [&'static dyn Module; 2] = [&BALLOT, &HIDDEN];
        bosco_core::set_up_modules(&pool, &url, &registered, &registered)
            .await
            .unwrap();
        let names = vec!["ballot".into(), "hidden".into()];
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

/// `method` on `uri` with no session, sent by the app's own page, from `peer` when given.
async fn call(app: &Router, method: Method, uri: &str, peer: Option<&str>) -> Answer {
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .header("origin", ORIGIN)
        .body(Body::empty())
        .unwrap();
    if let Some(peer) = peer {
        let addr: SocketAddr = peer.parse().unwrap();
        request.extensions_mut().insert(ConnectInfo(addr));
    }
    send(app, request).await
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

#[tokio::test]
async fn a_valid_token_reads_and_answers_once_without_a_session() {
    with_install(|install| async move {
        let app = install.app(true);
        let token = PublicToken::generate().unwrap();
        install.seed(token.hash, "1 day").await;
        let uri = format!("{BALLOTS}/{}", token.link);

        let read = call(&app, Method::GET, &uri, None).await;
        assert_eq!(read.status, StatusCode::OK, "read without a session");
        assert_eq!(read.body, json!("Q4 team health"));
        assert_eq!(
            read.headers.get("cache-control").unwrap(),
            "no-store",
            "a token page is never cached"
        );
        assert_eq!(read.headers.get("referrer-policy").unwrap(), "no-referrer");

        let answered = call(&app, Method::POST, &uri, None).await;
        assert_eq!(answered.status, StatusCode::NO_CONTENT, "first answer");
        let again = call(&app, Method::POST, &uri, None).await;
        assert_eq!(again.status, StatusCode::NOT_FOUND, "a used token is gone");
        let reread = call(&app, Method::GET, &uri, None).await;
        assert_eq!(
            reread.status,
            StatusCode::NOT_FOUND,
            "a used token reads nothing"
        );
    })
    .await;
}

#[tokio::test]
async fn the_token_keeps_its_case_and_a_trailing_slash_is_ignored() {
    with_install(|install| async move {
        let app = install.app(true);
        install
            .seed(PublicTokenHash::of_link(MIXED_CASE_LINK).unwrap(), "1 day")
            .await;
        let uri = format!("{BALLOTS}/{MIXED_CASE_LINK}");
        assert_eq!(
            call(&app, Method::GET, &uri, None).await.status,
            StatusCode::OK
        );
        let slash = format!("{uri}/");
        assert_eq!(
            call(&app, Method::GET, &slash, None).await.status,
            StatusCode::OK,
            "Express-style trailing slash"
        );
        let lowered = format!("{BALLOTS}/{}", MIXED_CASE_LINK.to_ascii_lowercase());
        assert_eq!(
            call(&app, Method::GET, &lowered, None).await.status,
            StatusCode::NOT_FOUND,
            "another token"
        );
        let prefix_case = format!("/API/Public/Modules/Ballot/ballots/{MIXED_CASE_LINK}");
        assert_eq!(
            call(&app, Method::GET, &prefix_case, None).await.status,
            StatusCode::OK,
            "the prefix and module name ignore case, the token keeps it"
        );
        let route_case = format!("/api/public/modules/ballot/Ballots/{MIXED_CASE_LINK}");
        assert_eq!(
            call(&app, Method::GET, &route_case, None).await.status,
            StatusCode::NOT_FOUND,
            "below the module name the path is the module's, as sent"
        );
    })
    .await;
}

#[tokio::test]
async fn unknown_malformed_expired_and_used_tokens_answer_the_same_404() {
    with_install(|install| async move {
        let app = install.app(true);
        let expired = PublicToken::generate().unwrap();
        install.seed(expired.hash, "-1 second").await;
        let used = PublicToken::generate().unwrap();
        install.seed(used.hash, "1 day").await;
        let used_uri = format!("{BALLOTS}/{}", used.link);
        assert_eq!(
            call(&app, Method::POST, &used_uri, None).await.status,
            StatusCode::NO_CONTENT
        );
        let unknown = PublicToken::generate().unwrap().link;
        let cases = [
            ("unknown", unknown),
            ("malformed", "not-a-token".to_owned()),
            ("expired", expired.link),
            ("used", used.link),
        ];
        for method in [Method::GET, Method::POST] {
            for (case, link) in &cases {
                let answer = call(&app, method.clone(), &format!("{BALLOTS}/{link}"), None).await;
                assert_eq!(answer.status, StatusCode::NOT_FOUND, "{method} {case}");
                assert_eq!(
                    answer.body,
                    json!({"message": "Not Found", "statusCode": 404}),
                    "{method} {case}: one body for every refusal"
                );
            }
        }
    })
    .await;
}

#[tokio::test]
async fn only_an_enabled_module_with_the_public_right_is_mounted() {
    with_install(|install| async move {
        let token = PublicToken::generate().unwrap();
        install.seed(token.hash, "1 day").await;
        let enabled = install.app(true);
        let hidden = format!("/api/public/modules/hidden/ballots/{}", token.link);
        let answer = call(&enabled, Method::GET, &hidden, None).await;
        assert_eq!(answer.status, StatusCode::NOT_FOUND, "no public right");
        assert_eq!(
            answer.body,
            json!({"message": format!("Cannot GET {hidden}"), "error": "Not Found",
                   "statusCode": 404}),
            "a route that does not exist, not a module 404"
        );
        let disabled = install.app(false);
        let uri = format!("{BALLOTS}/{}", token.link);
        let answer = call(&disabled, Method::GET, &uri, None).await;
        assert_eq!(
            answer.status,
            StatusCode::NOT_FOUND,
            "module not in BOSCO_MODULES"
        );
        assert_eq!(answer.body["message"], json!(format!("Cannot GET {uri}")));
    })
    .await;
}

#[tokio::test]
async fn a_public_handler_gets_no_core_contract() {
    with_install(|install| async move {
        let app = install.app(true);
        let answer = call(
            &app,
            Method::GET,
            "/api/public/modules/ballot/contract",
            None,
        )
        .await;
        assert_eq!(answer.status, StatusCode::INTERNAL_SERVER_ERROR);
    })
    .await;
}

#[tokio::test]
async fn a_write_needs_the_app_origin_but_no_session() {
    with_install(|install| async move {
        let app = install.app(true);
        let token = PublicToken::generate().unwrap();
        install.seed(token.hash, "1 day").await;
        let uri = format!("{BALLOTS}/{}", token.link);
        let post = |origin: Option<&str>| {
            let mut request = Request::builder()
                .method(Method::POST)
                .uri(&uri)
                .header("cookie", "__Host-bosco_session=not-a-session");
            if let Some(origin) = origin {
                request = request.header("origin", origin);
            }
            request.body(Body::empty()).unwrap()
        };
        for (case, origin) in [
            ("another site", Some("https://elsewhere.example")),
            ("no Origin", None),
        ] {
            let answer = send(&app, post(origin)).await;
            assert_eq!(answer.status, StatusCode::FORBIDDEN, "{case}: CSRF check");
        }
        assert_eq!(
            send(&app, post(Some(ORIGIN))).await.status,
            StatusCode::NO_CONTENT,
            "the app's own page, with a bogus session cookie: no session check"
        );
        let read = Request::builder().uri(&uri).body(Body::empty()).unwrap();
        assert_eq!(
            send(&app, read).await.status,
            StatusCode::NOT_FOUND,
            "a read needs no Origin (the token is used, so 404)"
        );
    })
    .await;
}

#[tokio::test]
async fn local_mode_serves_only_the_app_own_loopback_origin() {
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
        let token = PublicToken::generate().unwrap();
        install.seed(token.hash, "1 day").await;
        let uri = format!("{BALLOTS}/{}", token.link);
        let get = |host: &str| {
            Request::builder()
                .uri(&uri)
                .header("host", host)
                .body(Body::empty())
                .unwrap()
        };
        assert_eq!(
            send(&app, get("rebound.example:3000")).await.status,
            StatusCode::FORBIDDEN,
            "DNS rebinding"
        );
        assert_eq!(
            send(&app, get("localhost:3000")).await.status,
            StatusCode::OK
        );
    })
    .await;
}

#[tokio::test]
async fn writes_are_limited_per_client_ip_and_reads_are_not() {
    with_install(|install| async move {
        let app = install.app(true);
        let uri = format!("{BALLOTS}/{}", PublicToken::generate().unwrap().link);
        let first = Some("192.0.2.10:40000");
        for _ in 0..WRITE_LIMIT {
            let answer = call(&app, Method::POST, &uri, first).await;
            assert_eq!(answer.status, StatusCode::NOT_FOUND, "under the limit");
        }
        let refused = call(&app, Method::POST, &uri, Some("192.0.2.10:40001")).await;
        assert_eq!(
            refused.status,
            StatusCode::TOO_MANY_REQUESTS,
            "same IP, other port"
        );
        assert!(refused.headers.contains_key("retry-after"));
        assert_eq!(
            call(&app, Method::GET, &uri, first).await.status,
            StatusCode::NOT_FOUND,
            "reads are not limited"
        );
        assert_eq!(
            call(&app, Method::POST, &uri, Some("192.0.2.11:40000"))
                .await
                .status,
            StatusCode::NOT_FOUND,
            "another IP has its own window"
        );
        // An IPv6 client holds a whole /64: rotating the interface id does not reset its window.
        for _ in 0..WRITE_LIMIT {
            call(&app, Method::POST, &uri, Some("[2001:db8:1:2::1]:1")).await;
        }
        assert_eq!(
            call(&app, Method::POST, &uri, Some("[2001:db8:1:2::ffff]:1"))
                .await
                .status,
            StatusCode::TOO_MANY_REQUESTS,
            "same /64"
        );
        assert_eq!(
            call(&app, Method::POST, &uri, Some("[2001:db8:1:3::1]:1"))
                .await
                .status,
            StatusCode::NOT_FOUND,
            "another /64"
        );
        // An IPv4 client reaching a dual-stack listener as ::ffff:a.b.c.d is that IPv4 client.
        assert_eq!(
            call(&app, Method::POST, &uri, Some("[::ffff:192.0.2.10]:1"))
                .await
                .status,
            StatusCode::TOO_MANY_REQUESTS,
            "IPv4-mapped address"
        );
    })
    .await;
}

#[tokio::test]
async fn a_public_handler_never_sees_or_sets_credentials() {
    with_install(|install| async move {
        let app = install.app(true);
        let request = Request::builder()
            .uri("/api/public/modules/ballot/headers")
            .header("cookie", "__Host-bosco_session=x")
            .header("authorization", "Bearer x")
            .body(Body::empty())
            .unwrap();
        let answer = send(&app, request).await;
        assert_eq!(
            answer.body,
            json!({"cookie": false, "authorization": false}),
            "credentials stripped on the way in"
        );
        assert!(
            !answer.headers.contains_key("set-cookie"),
            "no cookie set on the way out"
        );
    })
    .await;
}

#[tokio::test]
async fn a_body_over_the_cap_is_refused() {
    with_install(|install| async move {
        let app = install.app(true);
        let token = PublicToken::generate().unwrap();
        install.seed(token.hash, "1 day").await;
        let request = Request::builder()
            .method(Method::POST)
            .uri(format!("{BALLOTS}/{}", token.link))
            .header("origin", ORIGIN)
            .body(Body::from(vec![b' '; 100 * 1024 + 1]))
            .unwrap();
        assert_eq!(
            send(&app, request).await.status,
            StatusCode::PAYLOAD_TOO_LARGE
        );
    })
    .await;
}
