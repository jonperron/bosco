//! The session layer against a real Postgres: the session routes and extractors in Google and
//! local mode, ported from `apps/api/test/auth/auth.integration.test.ts` (the rows that need no
//! sign-in) and `local-mode.integration.test.ts`.
//!
//! `DATABASE_URL=postgres://bosco:bosco@localhost:5432/bosco cargo test -p bosco-api --test session`

// Helpers outside the #[test] functions: clippy.toml's in-tests allowances do not reach them.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

mod common;

use std::sync::Arc;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::Request;
use axum::http::{Method, StatusCode};
use axum::response::Response;
use axum::routing::post;
use bosco_api::app::{AppOptions, build_app};
use bosco_api::modules::EnabledModules;
use bosco_api::session::{AuthMode, AuthState, Manager, WRITE_LIMIT, WriteLimiter};
use bosco_contract::{PgPool, RightsError, RightsService, local_manager_identity};
use bosco_core::accounts::{Account, OidcIdentity, upsert_account_from_oidc};
use bosco_core::local_rights;
use bosco_core::sessions::create_session;
use common::with_migrated_pool;
use serde_json::{Value, json};
use tower::ServiceExt;

const ORIGIN: &str = "http://localhost:3000";
const CLEARED: &str = "__Host-bosco_session=; Path=/; Expires=Thu, 01 Jan 1970 00:00:00 GMT; \
                       HttpOnly; Secure; SameSite=Lax";

fn google_state(pool: &PgPool) -> AuthState {
    AuthState {
        mode: AuthMode::Google {
            public_url: ORIGIN.to_owned(),
        },
        rights: RightsService::new(pool.clone(), false),
        pool: pool.clone(),
        write_limiter: Arc::new(WriteLimiter::default()),
    }
}

async fn local_state(pool: &PgPool) -> (AuthState, Account) {
    let account = upsert_account_from_oidc(pool, &local_manager_identity())
        .await
        .unwrap();
    let state = AuthState {
        mode: AuthMode::Local {
            account: account.clone(),
        },
        rights: local_rights(pool.clone(), false),
        pool: pool.clone(),
        write_limiter: Arc::new(WriteLimiter::default()),
    };
    (state, account)
}

/// The app as `main` builds it, plus `POST /api/test/manager`, a write behind [`Manager`] that
/// answers the manager's person id.
fn app(state: AuthState) -> Router {
    let probe = Router::new()
        .route(
            "/api/test/manager",
            post(|Manager(manager): Manager| async move { manager.person_id().0.to_string() }),
        )
        .with_state(state.clone());
    build_app(AppOptions {
        version: "0.0.0-test",
        web_dist: None,
        api_docs: false,
        auth: Some(state),
        google: None,
        modules: EnabledModules::names_only(Vec::new()),
        currency: "EUR".to_owned(),
        master_key: None,
        mailer: None,
        trusted_proxies: Default::default(),
        public_url: "http://localhost:3000".to_owned(),
    })
    .merge(probe)
}

async fn manager(pool: &PgPool, subject: &str) -> Account {
    let identity = OidcIdentity {
        subject: subject.to_owned(),
        email: format!("{subject}@example.test"),
        display_name: format!("Manager {subject}"),
    };
    upsert_account_from_oidc(pool, &identity).await.unwrap()
}

async fn session_cookie(pool: &PgPool, account: &Account) -> String {
    let session = create_session(pool, account.id, 3600).await.unwrap();
    format!("__Host-bosco_session={}", session.token)
}

async fn session_count(pool: &PgPool) -> i64 {
    sqlx::query_scalar("select count(*) from core.session")
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn send(app: &Router, method: Method, uri: &str, headers: &[(&str, &str)]) -> Response {
    let mut request = Request::builder().method(method).uri(uri);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    app.clone()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap()
}

async fn json_body(response: Response) -> Value {
    let bytes = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

fn set_cookie(response: &Response) -> Option<&str> {
    response
        .headers()
        .get("set-cookie")
        .map(|value| value.to_str().unwrap())
}

#[tokio::test]
async fn me_answers_the_signed_in_account() {
    with_migrated_pool(|pool| async move {
        let account = manager(&pool, "one").await;
        let cookie = session_cookie(&pool, &account).await;
        let app = app(google_state(&pool));

        let me = send(&app, Method::GET, "/api/auth/me", &[("cookie", &cookie)]).await;

        assert_eq!(me.status(), StatusCode::OK);
        assert_eq!(
            json_body(me).await,
            json!({
                "id": account.id.to_string(),
                "email": "one@example.test",
                "displayName": "Manager one",
                "mode": "google",
                "personId": account.person_id.unwrap().to_string(),
            })
        );

        sqlx::query("update core.account set person_id = null")
            .execute(&pool)
            .await
            .unwrap();
        let unlinked = send(&app, Method::GET, "/api/auth/me", &[("cookie", &cookie)]).await;
        assert_eq!(unlinked.status(), StatusCode::OK);
        assert_eq!(json_body(unlinked).await["personId"], Value::Null);
    })
    .await;
}

#[tokio::test]
async fn me_refuses_without_a_valid_session() {
    with_migrated_pool(|pool| async move {
        let account = manager(&pool, "one").await;
        let aged = session_cookie(&pool, &account).await;
        // Created 2 hours ago with a far expiry: past the 1-hour lifetime all the same.
        sqlx::query(
            "update core.session set created_at = now() - interval '2 hours', \
             expires_at = now() + interval '5 days'",
        )
        .execute(&pool)
        .await
        .unwrap();
        let app = app(google_state(&pool));
        let cases = [
            ("no cookie", String::new()),
            (
                "an unknown token",
                "__Host-bosco_session=not-a-session".to_owned(),
            ),
            (
                "a malformed cookie",
                "__Host-bosco_session=%E0%A4%A".to_owned(),
            ),
            ("a session past the lifetime", aged),
        ];
        for (case, cookie) in cases {
            let me = send(&app, Method::GET, "/api/auth/me", &[("cookie", &cookie)]).await;
            assert_eq!(me.status(), StatusCode::UNAUTHORIZED, "{case}");
            assert_eq!(
                json_body(me).await,
                json!({"message": "Unauthorized", "statusCode": 401}),
                "{case}"
            );
        }
    })
    .await;
}

#[tokio::test]
async fn logout_ends_the_session_and_clears_the_cookie() {
    with_migrated_pool(|pool| async move {
        let account = manager(&pool, "one").await;
        let cookie = session_cookie(&pool, &account).await;
        let app = app(google_state(&pool));

        for (case, origin) in [
            ("no Origin", None),
            ("a cross-site Origin", Some("https://evil.example")),
            ("an opaque Origin", Some("null")),
        ] {
            let mut headers = vec![("cookie", cookie.as_str())];
            headers.extend(origin.map(|origin| ("origin", origin)));
            let refused = send(&app, Method::POST, "/api/auth/logout", &headers).await;
            assert_eq!(refused.status(), StatusCode::FORBIDDEN, "{case}");
            assert_eq!(set_cookie(&refused), None, "{case}");
            assert_eq!(session_count(&pool).await, 1, "{case} keeps the session");
        }

        let headers = [("cookie", cookie.as_str()), ("origin", ORIGIN)];
        let logout = send(&app, Method::POST, "/api/auth/logout", &headers).await;
        assert_eq!(logout.status(), StatusCode::NO_CONTENT);
        assert_eq!(set_cookie(&logout), Some(CLEARED));
        assert_eq!(session_count(&pool).await, 0);
        let me = send(&app, Method::GET, "/api/auth/me", &[("cookie", &cookie)]).await;
        assert_eq!(me.status(), StatusCode::UNAUTHORIZED);

        let without = send(
            &app,
            Method::POST,
            "/api/auth/logout",
            &[("origin", ORIGIN)],
        )
        .await;
        assert_eq!(
            without.status(),
            StatusCode::NO_CONTENT,
            "no session is fine"
        );
    })
    .await;
}

#[tokio::test]
async fn logout_everywhere_ends_only_the_managers_sessions() {
    with_migrated_pool(|pool| async move {
        let one = manager(&pool, "one").await;
        let laptop = session_cookie(&pool, &one).await;
        let phone = session_cookie(&pool, &one).await;
        let other = session_cookie(&pool, &manager(&pool, "two").await).await;
        let app = app(google_state(&pool));
        let path = "/api/auth/logout-everywhere";

        for (case, headers) in [
            ("no cookie", vec![("origin", ORIGIN)]),
            (
                "an unknown token",
                vec![("origin", ORIGIN), ("cookie", "__Host-bosco_session=x")],
            ),
            ("no Origin", vec![("cookie", laptop.as_str())]),
            (
                "an opaque Origin",
                vec![("cookie", laptop.as_str()), ("origin", "null")],
            ),
        ] {
            let refused = send(&app, Method::POST, path, &headers).await;
            let expected = if case.contains("Origin") { 403 } else { 401 };
            assert_eq!(refused.status().as_u16(), expected, "{case}");
            assert_eq!(session_count(&pool).await, 3, "{case} ends nothing");
        }

        let headers = [("cookie", laptop.as_str()), ("origin", ORIGIN)];
        let logout = send(&app, Method::POST, path, &headers).await;
        assert_eq!(logout.status(), StatusCode::NO_CONTENT);
        assert_eq!(set_cookie(&logout), Some(CLEARED));
        for (cookie, status) in [(&laptop, 401), (&phone, 401), (&other, 200)] {
            let me = send(&app, Method::GET, "/api/auth/me", &[("cookie", cookie)]).await;
            assert_eq!(me.status().as_u16(), status, "{cookie}");
        }
    })
    .await;
}

#[tokio::test]
async fn manager_extractor_needs_a_linked_account() {
    with_migrated_pool(|pool| async move {
        let account = manager(&pool, "one").await;
        let cookie = session_cookie(&pool, &account).await;
        let app = app(google_state(&pool));
        let path = "/api/test/manager";
        let headers = [("cookie", cookie.as_str()), ("origin", ORIGIN)];

        let linked = send(&app, Method::POST, path, &headers).await;
        assert_eq!(linked.status(), StatusCode::OK);
        let body = to_bytes(linked.into_body(), 1024).await.unwrap();
        assert_eq!(body, account.person_id.unwrap().to_string().as_bytes());

        let anonymous = send(&app, Method::POST, path, &[("origin", ORIGIN)]).await;
        assert_eq!(anonymous.status(), StatusCode::UNAUTHORIZED);

        sqlx::query("update core.account set person_id = null")
            .execute(&pool)
            .await
            .unwrap();
        let unlinked = send(&app, Method::POST, path, &headers).await;
        assert_eq!(unlinked.status(), StatusCode::FORBIDDEN);
        assert_eq!(
            json_body(unlinked).await,
            json!({"message": "This account is linked to no person.", "error": "Forbidden",
                   "statusCode": 403})
        );
    })
    .await;
}

#[tokio::test]
async fn writes_past_the_limit_get_429_with_retry_after() {
    with_migrated_pool(|pool| async move {
        let account = manager(&pool, "one").await;
        let cookie = session_cookie(&pool, &account).await;
        let app = app(google_state(&pool));
        let headers = [("cookie", cookie.as_str()), ("origin", ORIGIN)];

        for write in 0..WRITE_LIMIT {
            let allowed = send(&app, Method::POST, "/api/test/manager", &headers).await;
            assert_eq!(allowed.status(), StatusCode::OK, "write {write}");
        }
        let refused = send(&app, Method::POST, "/api/test/manager", &headers).await;

        assert_eq!(refused.status(), StatusCode::TOO_MANY_REQUESTS);
        let retry_after: u64 = refused.headers()["retry-after"]
            .to_str()
            .unwrap()
            .parse()
            .unwrap();
        assert!((1..=60).contains(&retry_after), "{retry_after}");
        let me = send(&app, Method::GET, "/api/auth/me", &headers).await;
        assert_eq!(me.status(), StatusCode::OK, "reads are never counted");
    })
    .await;
}

#[tokio::test]
async fn local_mode_resolves_every_own_origin_request_to_the_local_manager() {
    with_migrated_pool(|pool| async move {
        let (state, account) = local_state(&pool).await;
        let app = app(state);
        let host = [("host", "localhost:3000")];

        for cookie in ["", "__Host-bosco_session=not-a-session"] {
            let headers = [("host", "localhost:3000"), ("cookie", cookie)];
            let me = send(&app, Method::GET, "/api/auth/me", &headers).await;
            assert_eq!(me.status(), StatusCode::OK, "{cookie}");
            assert_eq!(
                json_body(me).await,
                json!({
                    "id": account.id.to_string(),
                    "email": "manager@localhost",
                    "displayName": "Local manager",
                    "mode": "local",
                    "personId": account.person_id.unwrap().to_string(),
                })
            );
        }
        assert_eq!(session_count(&pool).await, 0);

        let probe = send(&app, Method::POST, "/api/test/manager", &host).await;
        assert_eq!(probe.status(), StatusCode::OK);
        let body = to_bytes(probe.into_body(), 1024).await.unwrap();
        assert_eq!(body, account.person_id.unwrap().to_string().as_bytes());

        let rebound = [("host", "evil.example:3000")];
        let refused = send(&app, Method::GET, "/api/auth/me", &rebound).await;
        assert_eq!(refused.status(), StatusCode::FORBIDDEN);
        assert_eq!(
            json_body(refused).await,
            json!({"message": "Forbidden", "statusCode": 403})
        );

        for path in ["/api/auth/logout", "/api/auth/logout-everywhere"] {
            let response = send(&app, Method::POST, path, &host).await;
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
            assert_eq!(set_cookie(&response), None, "{path}");
            assert_eq!(
                json_body(response).await,
                json!({"message": "Not Found", "statusCode": 404})
            );
        }
        let rows: i64 = sqlx::query_scalar("select count(*) from core.account")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(rows, 1, "one local manager, created once");
    })
    .await;
}

#[tokio::test]
async fn local_mode_limits_writes_and_still_serves_reads() {
    with_migrated_pool(|pool| async move {
        let (state, _) = local_state(&pool).await;
        let app = app(state);
        let host = [("host", "127.0.0.1:3000")];
        for write in 0..WRITE_LIMIT {
            let allowed = send(&app, Method::POST, "/api/test/manager", &host).await;
            assert_eq!(allowed.status(), StatusCode::OK, "write {write}");
        }
        let refused = send(&app, Method::POST, "/api/test/manager", &host).await;
        assert_eq!(refused.status(), StatusCode::TOO_MANY_REQUESTS);
        assert!(refused.headers().contains_key("retry-after"));
        let me = send(&app, Method::GET, "/api/auth/me", &host).await;
        assert_eq!(me.status(), StatusCode::OK);
    })
    .await;
}

#[tokio::test]
async fn only_a_local_rights_service_has_a_local_manager() {
    with_migrated_pool(|pool| async move {
        let google = RightsService::new(pool.clone(), false);
        assert!(matches!(
            google.local_manager().await,
            Err(RightsError::NoSession)
        ));
        let local = local_rights(pool.clone(), false);
        let first = local.local_manager().await.unwrap();
        let cached = local.local_manager().await.unwrap();
        assert_eq!(first.person_id(), cached.person_id());
        let account = upsert_account_from_oidc(&pool, &local_manager_identity())
            .await
            .unwrap();
        assert_eq!(Some(first.person_id().0), account.person_id);
    })
    .await;
}
