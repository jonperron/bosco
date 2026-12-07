//! Ingest tokens on the session routes, and the rights rows over every dora session route: only
//! the team's owner reads or writes; another manager gets 404, as for a missing team; no
//! session gets 401.

use axum::http::{Method, StatusCode};
use serde_json::json;

use crate::fixture::{BASE, call, with_fixture};

#[tokio::test]
async fn a_token_is_shown_once_listed_without_it_and_revoked() {
    with_fixture(|f| async move {
        let (id, bearer) = f.token(&f.owner, &f.team).await;
        assert_eq!(bearer.len(), 43, "a 256-bit base64url token");
        let (status, listed) = f.get(&f.owner, &format!("/tokens?team={}", f.team)).await;
        assert_eq!(status, StatusCode::OK, "list: {listed}");
        let rows = listed.as_array().unwrap();
        assert_eq!(rows.len(), 1, "one token");
        assert_eq!(rows[0]["id"], json!(id), "its id");
        assert_eq!(rows[0]["label"], json!("GitHub Actions"), "its label");
        assert_eq!(rows[0]["lastUsedAt"], json!(null), "never used");
        assert!(rows[0].get("token").is_none(), "never the token again");
        assert!(!listed.to_string().contains(&bearer), "nowhere in the list");
        let stored: Vec<u8> = sqlx::query_scalar("select token_hash from module_dora.ingest_token")
            .fetch_one(&f.pool)
            .await
            .unwrap();
        assert_eq!(stored.len(), 32, "only the SHA-256 is stored");
        let uri = format!("{BASE}/tokens/{id}");
        let (status, _) = call(&f.app, Method::DELETE, &uri, &f.owner, None).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "revoked");
        let (status, _) = call(&f.app, Method::DELETE, &uri, &f.owner, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "revoked twice");
        let (_, listed) = f.get(&f.owner, &format!("/tokens?team={}", f.team)).await;
        assert_eq!(listed, json!([]), "gone from the list");
    })
    .await;
}

#[tokio::test]
async fn a_token_body_breaking_its_rules_is_refused() {
    with_fixture(|f| async move {
        for (case, body) in [
            ("empty label", json!({"teamId": f.team, "label": ""})),
            (
                "long label",
                json!({"teamId": f.team, "label": "x".repeat(101)}),
            ),
            (
                "nul in label",
                json!({"teamId": f.team, "label": "C\u{0}I"}),
            ),
            (
                "bidi in label",
                json!({"teamId": f.team, "label": "C\u{202e}I"}),
            ),
            ("no team", json!({"label": "CI"})),
            ("bad team", json!({"teamId": "nope", "label": "CI"})),
            (
                "unknown field",
                json!({"teamId": f.team, "label": "CI", "author": "kim"}),
            ),
        ] {
            let (status, body) = f.send(Method::POST, &f.owner, "/tokens", body).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{case}: {body}");
        }
        assert_eq!(f.stored().await, 0, "nothing stored");
    })
    .await;
}

#[tokio::test]
async fn dora_rights_rows_owner_other_manager_anonymous() {
    with_fixture(|f| async move {
        let team = f.team.clone();
        let rows: [(&str, String, u16, u16, u16); 3] = [
            ("anonymous", String::new(), 401, 401, 401),
            ("other manager", f.other.clone(), 404, 404, 404),
            ("owner", f.owner.clone(), 200, 201, 204),
        ];
        let reads = [
            format!("/tokens?team={team}"),
            format!("/overview?team={team}"),
            format!("/deployments?team={team}"),
            format!("/incidents?team={team}"),
        ];
        for (who, session, read, create, delete) in rows {
            for path in &reads {
                let (status, body) = f.get(&session, path).await;
                assert_eq!(status.as_u16(), read, "{who} GET {path}: {body}");
            }
            let (status, body) = f
                .send(
                    Method::POST,
                    &session,
                    "/tokens",
                    json!({"teamId": team, "label": "CI"}),
                )
                .await;
            assert_eq!(status.as_u16(), create, "{who} POST tokens: {body}");
            let (id, _) = f.token(&f.owner, &team).await;
            let uri = format!("{BASE}/tokens/{id}");
            let (status, body) = call(&f.app, Method::DELETE, &uri, &session, None).await;
            assert_eq!(status.as_u16(), delete, "{who} DELETE token: {body}");
        }
    })
    .await;
}

#[tokio::test]
async fn reads_need_a_team_and_a_valid_period() {
    with_fixture(|f| async move {
        let team = &f.team;
        for path in [
            "/overview".to_owned(),
            format!("/overview?team={team}&from=2024-01-01&to=2025-01-01"),
            format!("/overview?team={team}&from=2026-02-02&to=2026-02-01"),
            format!("/deployments?team={team}&from=yesterday"),
            "/tokens".to_owned(),
        ] {
            let (status, body) = f.get(&f.owner, &path).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{path}: {body}");
        }
    })
    .await;
}
