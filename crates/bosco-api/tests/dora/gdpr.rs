//! The GDPR hooks through the core routes: a manager's export of themselves holds their ingest
//! tokens' labels and dates (never a token), and erasing a manager deletes every dora row of
//! their teams, the other manager's staying.

use axum::http::{Method, StatusCode};
use serde_json::json;

use crate::fixture::{Fixture, call, with_fixture};
use crate::ingest::deployment;

/// A token, a deployment with one change and an incident on the session's team.
async fn seed(f: &Fixture, session: &str, team: &str) -> String {
    let (_, bearer) = f.token(session, team).await;
    let body = deployment("run-1", "2026-03-02T10:00:00Z", "success");
    assert_eq!(
        f.ingest(&bearer, "/deployments", body).await.0,
        StatusCode::NO_CONTENT
    );
    let incident = json!({"externalId": "inc-1", "service": "api",
        "startedAt": "2026-03-03T10:00:00Z"});
    assert_eq!(
        f.ingest(&bearer, "/incidents", incident).await.0,
        StatusCode::NO_CONTENT
    );
    bearer
}

#[tokio::test]
async fn gdpr_export_of_a_manager_holds_their_token_labels_and_dates() {
    with_fixture(|f| async move {
        let bearer = seed(&f, &f.owner, &f.team).await;
        seed(&f, &f.other, &f.other_team).await;
        let uri = format!("/api/people/{}/export", f.owner_id);
        let (status, exported) = call(&f.app, Method::GET, &uri, &f.owner, None).await;
        assert_eq!(status, StatusCode::OK, "export: {exported}");
        let tokens = exported["modules"]["dora"]["tokens"].as_array().unwrap();
        assert_eq!(tokens.len(), 1, "the owner's token only: {exported}");
        assert_eq!(tokens[0]["teamId"], json!(f.team), "its team");
        assert_eq!(tokens[0]["label"], json!("GitHub Actions"), "its label");
        assert!(tokens[0]["createdAt"].is_string(), "created");
        assert!(tokens[0]["lastUsedAt"].is_string(), "last used");
        assert!(!exported.to_string().contains(&bearer), "never the token");
        let uri = format!("/api/people/{}/export", f.other_id);
        let (_, exported) = call(&f.app, Method::GET, &uri, &f.other, None).await;
        let theirs = exported["modules"]["dora"]["tokens"].as_array().unwrap();
        assert_eq!(theirs[0]["teamId"], json!(f.other_team), "each their own");
    })
    .await;
}

#[tokio::test]
async fn gdpr_erase_manager_deletes_every_row_of_their_teams_only() {
    with_fixture(|f| async move {
        let bearer = seed(&f, &f.owner, &f.team).await;
        seed(&f, &f.other, &f.other_team).await;
        assert_eq!(
            f.stored().await,
            8,
            "a token, a deployment, a change, an incident each"
        );
        let me = format!("/api/people/{}", f.owner_id);
        let (status, body) = call(&f.app, Method::DELETE, &me, &f.owner, None).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "owner erased: {body}");
        assert_eq!(f.stored().await, 4, "the other manager's rows stay");
        let body = deployment("run-2", "2026-03-02T10:00:00Z", "success");
        let (status, _) = f.ingest(&bearer, "/deployments", body).await;
        assert_eq!(
            status,
            StatusCode::UNAUTHORIZED,
            "the erased manager's token is gone"
        );
        let uri = format!(
            "/deployments?team={}&from=2026-03-01&to=2026-03-31",
            f.other_team
        );
        let (status, listed) = f.get(&f.other, &uri).await;
        assert_eq!(status, StatusCode::OK, "other's rows: {listed}");
        assert_eq!(listed["deployments"].as_array().unwrap().len(), 1, "intact");
    })
    .await;
}
