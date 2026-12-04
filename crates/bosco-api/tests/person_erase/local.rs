//! Local mode (port of `apps/api/test/gdpr/local-self-erasure.integration.test.ts`): the
//! implicit manager is never erased (#100), and still erases the people they manage.

use std::sync::Arc;

use axum::http::{Method, StatusCode};
use bosco_api::gdpr::erase::LOCAL_SELF_ERASURE;
use bosco_api::session::{AuthMode, AuthState, WriteLimiter};
use bosco_contract::local_manager_identity;
use bosco_core::accounts::upsert_account_from_oidc;
use bosco_core::local_rights;
use serde_json::json;

use crate::setup::{erase, people, refusal, send, with_install};

#[tokio::test]
async fn the_local_manager_cannot_erase_themselves_but_erases_their_reports() {
    with_install(false, |install| async move {
        let pool = &install.pool;
        let account = upsert_account_from_oidc(pool, &local_manager_identity())
            .await
            .unwrap();
        let auth = AuthState {
            mode: AuthMode::Local {
                account: account.clone(),
            },
            rights: local_rights(pool.clone(), false),
            pool: pool.clone(),
            write_limiter: Arc::new(WriteLimiter::default()),
        };
        let app = install.app_with(auth, true);
        let me = account.person_id.unwrap().to_string();

        let (status, body) = erase(&app, None, &me).await;
        assert_eq!(
            (status, body),
            (
                StatusCode::CONFLICT,
                refusal("local_self_erasure", 409, LOCAL_SELF_ERASURE)
            ),
            "self erasure"
        );
        assert_eq!(people(pool, &me).await, 1, "local manager kept");

        let new_person = json!({ "displayName": "Sam", "email": "sam@example.test" });
        let (status, _, sam) = send(
            &app,
            Method::POST,
            "/api/people",
            None,
            true,
            Some(new_person),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "person created");
        let sam = sam["id"].as_str().unwrap().to_owned();
        assert_eq!(
            erase(&app, None, &sam).await.0,
            StatusCode::NO_CONTENT,
            "their report"
        );
        assert_eq!(people(pool, &sam).await, 0, "erased");
    })
    .await;
}
