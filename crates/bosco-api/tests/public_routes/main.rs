//! Public module routes (spec C3): a module whose manifest has the `public` right serves
//! `public_routes` under `/api/public/modules/<name>` with no session, behind a write limit per
//! client IP, with no `CoreContract`; tokens from `PublicToken` travel in the request body, are
//! looked up by hash, and every unknown, malformed, expired or used one answers the same 404.
//! Against the compose Postgres.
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
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::routing::{get, post};
use bosco_api::app::{AppOptions, build_app};
use bosco_api::modules::EnabledModules;
use bosco_api::session::{AuthMode, AuthState, WRITE_LIMIT, WriteLimiter};
use bosco_api::trusted_proxies::TrustedProxies;
use bosco_contract::http::HttpError;
use bosco_contract::local_manager_identity;
use bosco_contract::{
    CoreContract, Module, ModuleDatabase, ModuleManifest, ModuleMigrations, ModuleRight, PgPool,
    PublicToken, PublicTokenHash, RightsService,
};
use bosco_core::accounts::upsert_account_from_oidc;
use bosco_core::local_rights;
use serde::Deserialize;
use serde_json::{Value, json};
use tower::ServiceExt;

use common::with_migrated_database;

const ORIGIN: &str = "http://localhost:3000";
const BALLOT_READ: &str = "/api/public/modules/ballot/ballots/read";
const BALLOT_ANSWER: &str = "/api/public/modules/ballot/ballots/answer";
/// Bytes 0..32 as a link: mixed case, so a lowercased token would miss it.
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
            // The token travels in the body, never in a path or query a proxy logs.
            .route("/ballots/read", post(read_ballot))
            .route("/ballots/answer", post(answer_ballot))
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

#[derive(Deserialize)]
struct TokenBody {
    token: String,
}

/// The token of a `{"token": ...}` body; a body that is not one counts as an unknown token.
fn token_hash(body: &Bytes) -> Result<PublicTokenHash, HttpError> {
    let TokenBody { token } = serde_json::from_slice(body).map_err(|_| HttpError::NotFound)?;
    PublicTokenHash::of_link(&token).ok_or(HttpError::NotFound)
}

async fn read_ballot(State(db): State<ModuleDatabase>, body: Bytes) -> Result<String, HttpError> {
    let hash = token_hash(&body)?;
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
    // Read, so the core's body cap applies (Surveys reads its answers).
    body: Bytes,
) -> Result<StatusCode, HttpError> {
    let hash = token_hash(&body)?;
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

    /// The enabled app with `TRUSTED_PROXIES` set to `trusted`.
    fn app_trusting(&self, trusted: &str) -> Router {
        build_app(AppOptions {
            trusted_proxies: TrustedProxies::parse(trusted).unwrap(),
            public_url: "http://localhost:3000".to_owned(),
            ..self.options(true)
        })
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
            public_url: "http://localhost:3000".to_owned(),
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

/// A POST of `{"token": token}` to `uri` with no session, sent by the app's own page, from
/// `peer` when given.
async fn call(app: &Router, uri: &str, token: &str, peer: Option<&str>) -> Answer {
    let mut request = Request::builder()
        .method(Method::POST)
        .uri(uri)
        .header("origin", ORIGIN)
        .body(Body::from(token_body(token)))
        .unwrap();
    if let Some(peer) = peer {
        let addr: SocketAddr = peer.parse().unwrap();
        request.extensions_mut().insert(ConnectInfo(addr));
    }
    send(app, request).await
}

fn token_body(token: &str) -> String {
    json!({ "token": token }).to_string()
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

        let read = call(&app, BALLOT_READ, &token.link, None).await;
        assert_eq!(read.status, StatusCode::OK, "read without a session");
        assert_eq!(read.body, json!("Q4 team health"));
        assert_eq!(
            read.headers.get("cache-control").unwrap(),
            "no-store",
            "a token page is never cached"
        );
        assert_eq!(read.headers.get("referrer-policy").unwrap(), "no-referrer");

        let answered = call(&app, BALLOT_ANSWER, &token.link, None).await;
        assert_eq!(answered.status, StatusCode::NO_CONTENT, "first answer");
        let again = call(&app, BALLOT_ANSWER, &token.link, None).await;
        assert_eq!(again.status, StatusCode::NOT_FOUND, "a used token is gone");
        let reread = call(&app, BALLOT_READ, &token.link, None).await;
        assert_eq!(
            reread.status,
            StatusCode::NOT_FOUND,
            "a used token reads nothing"
        );
    })
    .await;
}

#[tokio::test]
async fn the_token_keeps_its_case_and_the_prefix_ignores_it() {
    with_install(|install| async move {
        let app = install.app(true);
        install
            .seed(PublicTokenHash::of_link(MIXED_CASE_LINK).unwrap(), "1 day")
            .await;
        assert_eq!(
            call(&app, BALLOT_READ, MIXED_CASE_LINK, None).await.status,
            StatusCode::OK
        );
        let lowered = MIXED_CASE_LINK.to_ascii_lowercase();
        assert_eq!(
            call(&app, BALLOT_READ, &lowered, None).await.status,
            StatusCode::NOT_FOUND,
            "another token"
        );
        let slash = format!("{BALLOT_READ}/");
        assert_eq!(
            call(&app, &slash, MIXED_CASE_LINK, None).await.status,
            StatusCode::OK,
            "Express-style trailing slash"
        );
        assert_eq!(
            call(
                &app,
                "/API/Public/Modules/Ballot/ballots/read",
                MIXED_CASE_LINK,
                None
            )
            .await
            .status,
            StatusCode::OK,
            "the prefix and module name ignore case"
        );
        assert_eq!(
            call(
                &app,
                "/api/public/modules/ballot/ballots/Read",
                MIXED_CASE_LINK,
                None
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
async fn unknown_malformed_expired_and_used_tokens_answer_the_same_404() {
    with_install(|install| async move {
        let app = install.app(true);
        let expired = PublicToken::generate().unwrap();
        install.seed(expired.hash, "-1 second").await;
        let used = PublicToken::generate().unwrap();
        install.seed(used.hash, "1 day").await;
        assert_eq!(
            call(&app, BALLOT_ANSWER, &used.link, None).await.status,
            StatusCode::NO_CONTENT
        );
        let unknown = PublicToken::generate().unwrap().link;
        let cases = [
            ("unknown", token_body(&unknown)),
            ("malformed", token_body("not-a-token")),
            ("expired", token_body(&expired.link)),
            ("used", token_body(&used.link)),
            ("no token", "{}".to_owned()),
            ("not JSON", "token".to_owned()),
        ];
        for uri in [BALLOT_READ, BALLOT_ANSWER] {
            for (case, body) in &cases {
                let request = Request::builder()
                    .method(Method::POST)
                    .uri(uri)
                    .header("origin", ORIGIN)
                    .body(Body::from(body.clone()))
                    .unwrap();
                let answer = send(&app, request).await;
                assert_eq!(answer.status, StatusCode::NOT_FOUND, "{uri} {case}");
                assert_eq!(
                    answer.body,
                    json!({"message": "Not Found", "statusCode": 404}),
                    "{uri} {case}: one body for every refusal"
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
        let hidden = "/api/public/modules/hidden/ballots/read";
        let answer = call(&enabled, hidden, &token.link, None).await;
        assert_eq!(answer.status, StatusCode::NOT_FOUND, "no public right");
        assert_eq!(
            answer.body,
            json!({"message": format!("Cannot POST {hidden}"), "error": "Not Found",
                   "statusCode": 404}),
            "a route that does not exist, not a module 404"
        );
        let disabled = install.app(false);
        let answer = call(&disabled, BALLOT_READ, &token.link, None).await;
        assert_eq!(
            answer.status,
            StatusCode::NOT_FOUND,
            "module not in BOSCO_MODULES"
        );
        assert_eq!(
            answer.body["message"],
            json!(format!("Cannot POST {BALLOT_READ}"))
        );
    })
    .await;
}

#[tokio::test]
async fn a_public_handler_gets_no_core_contract() {
    with_install(|install| async move {
        let app = install.app(true);
        let request = Request::builder()
            .uri("/api/public/modules/ballot/contract")
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            send(&app, request).await.status,
            StatusCode::INTERNAL_SERVER_ERROR
        );
    })
    .await;
}

#[tokio::test]
async fn reading_and_answering_need_the_app_origin_but_no_session() {
    with_install(|install| async move {
        let app = install.app(true);
        let token = PublicToken::generate().unwrap();
        install.seed(token.hash, "1 day").await;
        let post = |uri: &str, origin: Option<&str>| {
            let mut request = Request::builder()
                .method(Method::POST)
                .uri(uri)
                .header("cookie", "__Host-bosco_session=not-a-session");
            if let Some(origin) = origin {
                request = request.header("origin", origin);
            }
            request.body(Body::from(token_body(&token.link))).unwrap()
        };
        for uri in [BALLOT_READ, BALLOT_ANSWER] {
            for (case, origin) in [
                ("another site", Some("https://elsewhere.example")),
                ("no Origin", None),
            ] {
                let answer = send(&app, post(uri, origin)).await;
                assert_eq!(
                    answer.status,
                    StatusCode::FORBIDDEN,
                    "{uri} {case}: CSRF check"
                );
            }
        }
        assert_eq!(
            send(&app, post(BALLOT_READ, Some(ORIGIN))).await.status,
            StatusCode::OK,
            "the app's own page reads, with a bogus session cookie: no session check"
        );
        assert_eq!(
            send(&app, post(BALLOT_ANSWER, Some(ORIGIN))).await.status,
            StatusCode::NO_CONTENT,
            "and answers"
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
        let read = |host: &str| {
            Request::builder()
                .method(Method::POST)
                .uri(BALLOT_READ)
                .header("host", host)
                .body(Body::from(token_body(&token.link)))
                .unwrap()
        };
        assert_eq!(
            send(&app, read("rebound.example:3000")).await.status,
            StatusCode::FORBIDDEN,
            "DNS rebinding"
        );
        assert_eq!(
            send(&app, read("localhost:3000")).await.status,
            StatusCode::OK
        );
    })
    .await;
}

#[tokio::test]
async fn reads_and_answers_are_limited_per_client_ip() {
    with_install(|install| async move {
        let app = install.app(true);
        let link = PublicToken::generate().unwrap().link;
        let first = Some("192.0.2.10:40000");
        for _ in 0..WRITE_LIMIT / 2 {
            let read = call(&app, BALLOT_READ, &link, first).await;
            assert_eq!(read.status, StatusCode::NOT_FOUND, "under the limit");
            let answer = call(&app, BALLOT_ANSWER, &link, first).await;
            assert_eq!(answer.status, StatusCode::NOT_FOUND, "under the limit");
        }
        let refused = call(&app, BALLOT_READ, &link, Some("192.0.2.10:40001")).await;
        assert_eq!(
            refused.status,
            StatusCode::TOO_MANY_REQUESTS,
            "same IP, other port: a read is a POST and counts"
        );
        assert!(refused.headers.contains_key("retry-after"));
        assert_eq!(
            call(&app, BALLOT_ANSWER, &link, Some("192.0.2.11:40000"))
                .await
                .status,
            StatusCode::NOT_FOUND,
            "another IP has its own window"
        );
        // An IPv6 client holds a whole /64: rotating the interface id does not reset its window.
        for _ in 0..WRITE_LIMIT {
            call(&app, BALLOT_ANSWER, &link, Some("[2001:db8:1:2::1]:1")).await;
        }
        assert_eq!(
            call(&app, BALLOT_ANSWER, &link, Some("[2001:db8:1:2::ffff]:1"))
                .await
                .status,
            StatusCode::TOO_MANY_REQUESTS,
            "same /64"
        );
        assert_eq!(
            call(&app, BALLOT_ANSWER, &link, Some("[2001:db8:1:3::1]:1"))
                .await
                .status,
            StatusCode::NOT_FOUND,
            "another /64"
        );
        // An IPv4 client reaching a dual-stack listener as ::ffff:a.b.c.d is that IPv4 client.
        assert_eq!(
            call(&app, BALLOT_ANSWER, &link, Some("[::ffff:192.0.2.10]:1"))
                .await
                .status,
            StatusCode::TOO_MANY_REQUESTS,
            "IPv4-mapped address"
        );
    })
    .await;
}

/// A write from `peer` carrying `forwarded` as its `X-Forwarded-For` lines.
async fn forwarded_write(app: &Router, peer: &str, forwarded: &[&str]) -> StatusCode {
    let mut request = Request::builder()
        .method(Method::POST)
        .uri(BALLOT_ANSWER)
        .header("origin", ORIGIN);
    for line in forwarded {
        request = request.header("x-forwarded-for", *line);
    }
    let mut request = request.body(Body::from(token_body("not-a-token"))).unwrap();
    request
        .extensions_mut()
        .insert(ConnectInfo(peer.parse::<SocketAddr>().unwrap()));
    send(app, request).await.status
}

#[tokio::test]
async fn behind_a_trusted_proxy_the_forwarded_client_is_counted() {
    with_install(|install| async move {
        // A host proxy reaches the compose container from its network's gateway.
        let app = install.app_trusting("172.17.0.1/32, fd00::/8");
        // The trusted proxy appends the client it saw as the right-most hop.
        for _ in 0..WRITE_LIMIT {
            let status =
                forwarded_write(&app, "172.17.0.1:50000", &["198.51.100.1, 192.0.2.20"]).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "under the limit");
        }
        assert_eq!(
            forwarded_write(&app, "172.17.0.1:50001", &["192.0.2.20"]).await,
            StatusCode::TOO_MANY_REQUESTS,
            "same forwarded client, whatever it claims to the left"
        );
        assert_eq!(
            forwarded_write(&app, "172.17.0.1:50002", &["192.0.2.20", "192.0.2.21"]).await,
            StatusCode::NOT_FOUND,
            "another forwarded client has its own window (right-most hop of the last line)"
        );
        assert_eq!(
            forwarded_write(&app, "[fd00::2]:50003", &["[2001:db8:5::1]"]).await,
            StatusCode::NOT_FOUND,
            "a malformed hop falls back to the peer, which has its own window"
        );
        for _ in 1..WRITE_LIMIT {
            forwarded_write(&app, "[fd00::2]:50003", &["2001:db8:5::1, garbage"]).await;
        }
        assert_eq!(
            forwarded_write(&app, "[fd00::2]:50004", &[]).await,
            StatusCode::TOO_MANY_REQUESTS,
            "malformed hops and no header all count as the proxy peer"
        );
        // IPv6 forwarded clients still count per /64.
        for _ in 0..WRITE_LIMIT {
            forwarded_write(&app, "172.17.0.1:50005", &["2001:db8:6:7::1"]).await;
        }
        assert_eq!(
            forwarded_write(&app, "172.17.0.1:50006", &["2001:db8:6:7::2"]).await,
            StatusCode::TOO_MANY_REQUESTS,
            "same forwarded /64"
        );
    })
    .await;
}

#[tokio::test]
async fn without_trusted_proxies_the_header_is_ignored_even_from_loopback() {
    with_install(|install| async move {
        let app = install.app(true);
        for hop in 0..WRITE_LIMIT {
            let spoofed = format!("192.0.2.{hop}");
            let status = forwarded_write(&app, "127.0.0.1:40000", &[&spoofed]).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "under the limit");
        }
        assert_eq!(
            forwarded_write(&app, "127.0.0.1:40001", &["192.0.2.250"]).await,
            StatusCode::TOO_MANY_REQUESTS,
            "TRUSTED_PROXIES unset: the loopback peer is counted, not its header"
        );
    })
    .await;
}

#[tokio::test]
async fn a_forwarded_header_from_a_peer_outside_the_ranges_is_ignored() {
    with_install(|install| async move {
        let app = install.app_trusting("172.17.0.1/32");
        // Loopback has no special case: outside the ranges, it is a client like any other.
        for peer in ["203.0.113.5", "127.0.0.1"] {
            for hop in 0..WRITE_LIMIT {
                // A client rotating a spoofed header to dodge its own window.
                let spoofed = format!("192.0.2.{hop}");
                let status = forwarded_write(&app, &format!("{peer}:40000"), &[&spoofed]).await;
                assert_eq!(status, StatusCode::NOT_FOUND, "{peer}: under the limit");
            }
            assert_eq!(
                forwarded_write(&app, &format!("{peer}:40001"), &["192.0.2.250"]).await,
                StatusCode::TOO_MANY_REQUESTS,
                "{peer}: the peer is counted, not the header it sent"
            );
        }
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
            .uri(BALLOT_ANSWER)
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
