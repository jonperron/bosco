//! The manager key routes against a real Postgres, Google mode: with and without a master key
//! (the black-box files run the server with a key file only).
//!
//! `DATABASE_URL=postgres://bosco:bosco@localhost:5432/bosco cargo test -p bosco-api --test manager_key_routes`

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

mod common;

use std::sync::Arc;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::Request;
use axum::http::{Method, StatusCode};
use bosco_api::app::{AppOptions, build_app};
use bosco_api::modules::EnabledModules;
use bosco_api::session::{AuthMode, AuthState, WriteLimiter};
use bosco_contract::{PgPool, RightsService};
use bosco_core::MasterKey;
use bosco_core::accounts::{OidcIdentity, upsert_account_from_oidc};
use bosco_core::sessions::create_session;
use common::with_migrated_pool;
use serde_json::{Value, json};
use tower::ServiceExt;

const ORIGIN: &str = "http://localhost:3000";

fn app(pool: &PgPool, master_key: Option<MasterKey>) -> Router {
    build_app(AppOptions {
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
        modules: EnabledModules::names_only(Vec::new()),
        currency: "EUR".to_owned(),
        master_key,
        mailer: None,
        trusted_proxies: Default::default(),
        public_url: "http://localhost:3000".to_owned(),
    })
}

async fn cookie(pool: &PgPool) -> String {
    let identity = OidcIdentity {
        subject: "keys".to_owned(),
        email: "keys@example.test".to_owned(),
        display_name: "Manager keys".to_owned(),
    };
    let account = upsert_account_from_oidc(pool, &identity).await.unwrap();
    let session = create_session(pool, account.id, 3600).await.unwrap();
    format!("__Host-bosco_session={}", session.token)
}

async fn call(app: &Router, method: Method, cookie: &str) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(method)
        .uri("/api/manager-key")
        .header("origin", ORIGIN)
        .header("cookie", cookie)
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
    let body = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    };
    (status, body)
}

#[tokio::test]
async fn without_a_master_key_status_says_so_and_creation_answers_501() {
    with_migrated_pool(|pool| async move {
        let app = app(&pool, None);
        let cookie = cookie(&pool).await;
        assert_eq!(
            call(&app, Method::GET, &cookie).await,
            (
                StatusCode::OK,
                json!({"hasKey": false, "encryptionAvailable": false})
            ),
            "status without a key file"
        );
        assert_eq!(
            call(&app, Method::POST, &cookie).await,
            (
                StatusCode::NOT_IMPLEMENTED,
                json!({"message": "Encryption is not configured: set BOSCO_MASTER_KEY_FILE.",
                       "error": "Not Implemented", "statusCode": 501})
            ),
            "creation without a key file"
        );
    })
    .await;
}

#[tokio::test]
async fn with_a_master_key_creation_runs_once() {
    with_migrated_pool(|pool| async move {
        let app = app(&pool, Some(MasterKey::from_bytes(&[7; 32]).unwrap()));
        let cookie = cookie(&pool).await;
        assert_eq!(
            call(&app, Method::POST, &cookie).await,
            (StatusCode::NO_CONTENT, Value::Null),
            "first creation"
        );
        assert_eq!(
            call(&app, Method::GET, &cookie).await,
            (
                StatusCode::OK,
                json!({"hasKey": true, "encryptionAvailable": true})
            ),
            "status after creation"
        );
        assert_eq!(
            call(&app, Method::POST, &cookie).await,
            (
                StatusCode::CONFLICT,
                json!({"message": "You already have an encryption key.", "error": "Conflict",
                       "statusCode": 409})
            ),
            "second creation"
        );
    })
    .await;
}
