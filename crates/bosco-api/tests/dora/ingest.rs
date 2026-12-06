//! CI pushes on the ingest routes: the bearer token names the team; unknown and revoked tokens
//! answer the same 401; both writes are upserts on (team, external id); a body with a field the
//! DTO does not declare (an author) or breaking a rule is refused and nothing is stored.

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};

use crate::fixture::{BASE, call, with_fixture};

pub fn deployment(external_id: &str, deployed_at: &str, outcome: &str) -> Value {
    json!({
        "externalId": external_id,
        "service": "api",
        "deployedAt": deployed_at,
        "outcome": outcome,
        "rework": false,
        "url": "https://ci.example.test/runs/1",
        "changes": [{"sha": "abcdef1", "committedAt": "2026-03-01T10:00:00Z"}],
    })
}

#[tokio::test]
async fn a_valid_token_stores_the_deployment_on_its_team() {
    with_fixture(|f| async move {
        let (_, bearer) = f.token(&f.owner, &f.team).await;
        let body = deployment("run-1", "2026-03-02T10:00:00Z", "success");
        let (status, answer) = f.ingest(&bearer, "/deployments", body).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "stored: {answer}");
        let (team, manager): (String, String) =
            sqlx::query_as("select team_id::text, manager_id::text from module_dora.deployment")
                .fetch_one(&f.pool)
                .await
                .unwrap();
        assert_eq!(
            (team, manager),
            (f.team.clone(), f.owner_id.clone()),
            "the token's team"
        );
        let (_, listed) = f.get(&f.owner, &format!("/tokens?team={}", f.team)).await;
        assert!(
            listed[0]["lastUsedAt"].is_string(),
            "last use recorded: {listed}"
        );
    })
    .await;
}

#[tokio::test]
async fn unknown_and_revoked_tokens_answer_the_same_401() {
    with_fixture(|f| async move {
        let (id, bearer) = f.token(&f.owner, &f.team).await;
        let body = deployment("run-1", "2026-03-02T10:00:00Z", "success");
        let unknown = "A".repeat(42) + "E";
        let (status, unknown_body) = f.ingest(&unknown, "/deployments", body.clone()).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "unknown token");
        let uri = format!("{BASE}/tokens/{id}");
        let (status, _) = call(&f.app, Method::DELETE, &uri, &f.owner, None).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "revoked");
        for path in ["/deployments", "/incidents"] {
            let (status, revoked_body) = f.ingest(&bearer, path, body.clone()).await;
            assert_eq!(status, StatusCode::UNAUTHORIZED, "revoked token on {path}");
            assert_eq!(revoked_body, unknown_body, "same answer on {path}");
        }
        assert_eq!(f.stored().await, 0, "nothing stored");
    })
    .await;
}

#[tokio::test]
async fn a_second_push_updates_the_same_rows() {
    with_fixture(|f| async move {
        let (_, bearer) = f.token(&f.owner, &f.team).await;
        let first = deployment("run-1", "2026-03-02T10:00:00Z", "success");
        assert_eq!(
            f.ingest(&bearer, "/deployments", first).await.0,
            StatusCode::NO_CONTENT
        );
        let mut again = deployment("run-1", "2026-03-02T10:00:00Z", "failure");
        again["changes"] = json!([
            {"sha": "ABCDEF2", "committedAt": "2026-03-01T11:00:00Z"},
            {"sha": "abcdef3", "committedAt": "2026-03-01T12:00:00Z"},
        ]);
        assert_eq!(
            f.ingest(&bearer, "/deployments", again).await.0,
            StatusCode::NO_CONTENT
        );
        let incident = json!({"externalId": "inc-1", "service": "api",
            "startedAt": "2026-03-03T10:00:00Z"});
        assert_eq!(
            f.ingest(&bearer, "/incidents", incident).await.0,
            StatusCode::NO_CONTENT
        );
        let resolved = json!({"externalId": "inc-1", "service": "api",
            "startedAt": "2026-03-03T10:00:00Z", "resolvedAt": "2026-03-03T12:00:00Z",
            "url": "https://tracker.example.test/1"});
        assert_eq!(
            f.ingest(&bearer, "/incidents", resolved).await.0,
            StatusCode::NO_CONTENT
        );
        let period = format!("team={}&from=2026-03-01&to=2026-03-31", f.team);
        let (status, deployments) = f.get(&f.owner, &format!("/deployments?{period}")).await;
        assert_eq!(status, StatusCode::OK, "deployments: {deployments}");
        let rows = deployments["deployments"].as_array().unwrap();
        assert_eq!(rows.len(), 1, "one deployment: {deployments}");
        assert_eq!(rows[0]["outcome"], json!("failure"), "outcome updated");
        let shas: Vec<&str> = rows[0]["changes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|change| change["sha"].as_str().unwrap())
            .collect();
        assert_eq!(shas, ["abcdef2", "abcdef3"], "changes replaced, lowercased");
        let (_, incidents) = f.get(&f.owner, &format!("/incidents?{period}")).await;
        let rows = incidents["incidents"].as_array().unwrap();
        assert_eq!(rows.len(), 1, "one incident: {incidents}");
        assert_eq!(
            rows[0]["resolvedAt"],
            json!("2026-03-03T12:00:00Z"),
            "resolved"
        );
        assert_eq!(
            rows[0]["url"],
            json!("https://tracker.example.test/1"),
            "its link"
        );
    })
    .await;
}

#[tokio::test]
async fn an_author_field_or_a_broken_rule_is_refused_and_nothing_stored() {
    with_fixture(|f| async move {
        let (_, bearer) = f.token(&f.owner, &f.team).await;
        let valid = deployment("run-1", "2026-03-02T10:00:00Z", "success");
        let with = |field: &str, value: Value| {
            let mut body = valid.clone();
            body[field] = value;
            body
        };
        let cases = [
            ("author", with("author", json!("kim"))),
            (
                "author in a change",
                with(
                    "changes",
                    json!([{"sha": "abcdef1", "committedAt": "2026-03-01T10:00:00Z",
                        "author": "kim"}]),
                ),
            ),
            (
                "committed after deployed",
                with(
                    "changes",
                    json!([{"sha": "abcdef1", "committedAt": "2026-03-02T10:00:01Z"}]),
                ),
            ),
            (
                "short sha",
                with(
                    "changes",
                    json!([{"sha": "abc12", "committedAt":
                "2026-03-01T10:00:00Z"}]),
                ),
            ),
            (
                "not hex",
                with(
                    "changes",
                    json!([{"sha": "abcdefg", "committedAt":
                "2026-03-01T10:00:00Z"}]),
                ),
            ),
            (
                "too many changes",
                with(
                    "changes",
                    json!(vec![
                        json!({"sha": "abcdef1", "committedAt": "2026-03-01T10:00:00Z"});
                        1001
                    ]),
                ),
            ),
            ("http url", with("url", json!("http://ci.example.test"))),
            ("javascript url", with("url", json!("javascript:alert(1)"))),
            (
                "userinfo url",
                with("url", json!("https://ci.example@evil.example/")),
            ),
            ("no host url", with("url", json!("https:///runs/1"))),
            (
                "bad port url",
                with("url", json!("https://ci.example:abc/1")),
            ),
            (
                "huge port url",
                with("url", json!("https://ci.example:999999/1")),
            ),
            ("bad host url", with("url", json!("https://ci<.example/1"))),
            ("port only url", with("url", json!("https://:443/runs/1"))),
            (
                "backslash url",
                with("url", json!("https://evil.example\\@ci.example/")),
            ),
            ("line separator", with("service", json!("a\u{2028}pi"))),
            (
                "bidi url",
                with("url", json!("https://ci.example/\u{202e}1")),
            ),
            ("nul in external id", with("externalId", json!("run\u{0}1"))),
            ("bidi in service", with("service", json!("a\u{2066}pi"))),
            (
                "long url",
                with("url", json!(format!("https://{}", "a".repeat(1993)))),
            ),
            ("empty external id", with("externalId", json!(""))),
            (
                "long external id",
                with("externalId", json!("x".repeat(201))),
            ),
            ("long service", with("service", json!("x".repeat(101)))),
            ("other outcome", with("outcome", json!("rolled back"))),
            ("no rework", {
                let mut body = valid.clone();
                body.as_object_mut().unwrap().remove("rework");
                body
            }),
            ("bad date", with("deployedAt", json!("yesterday"))),
        ];
        for (case, body) in cases {
            let (status, answer) = f.ingest(&bearer, "/deployments", body).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{case}: {answer}");
        }
        for (case, body) in [
            (
                "author",
                json!({"externalId": "i", "service": "api",
                "startedAt": "2026-03-03T10:00:00Z", "author": "kim"}),
            ),
            (
                "title",
                json!({"externalId": "i", "service": "api",
                "startedAt": "2026-03-03T10:00:00Z", "title": "Kim broke it"}),
            ),
            (
                "resolved before started",
                json!({"externalId": "i", "service": "api",
                "startedAt": "2026-03-03T10:00:00Z", "resolvedAt": "2026-03-03T09:59:59Z"}),
            ),
        ] {
            let (status, answer) = f.ingest(&bearer, "/incidents", body).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "incident {case}: {answer}");
        }
        assert_eq!(f.stored().await, 1, "only the token is stored");
    })
    .await;
}

#[tokio::test]
async fn the_drill_down_lists_the_first_100_changes_of_a_deployment_and_counts_them_all() {
    with_fixture(|f| async move {
        let (_, bearer) = f.token(&f.owner, &f.team).await;
        let mut body = deployment("run-1", "2026-03-02T10:00:00Z", "success");
        body["changes"] = (0..150)
            .map(|n| json!({"sha": format!("{n:07x}"), "committedAt": "2026-03-01T10:00:00Z"}))
            .collect();
        let (status, answer) = f.ingest(&bearer, "/deployments", body).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "stored: {answer}");
        let uri = format!("/deployments?team={}&from=2026-03-01&to=2026-03-31", f.team);
        let (_, listed) = f.get(&f.owner, &uri).await;
        let row = &listed["deployments"][0];
        assert_eq!(
            row["changes"].as_array().unwrap().len(),
            100,
            "first 100 changes"
        );
        assert_eq!(row["changeCount"], json!(150), "all counted");
    })
    .await;
}
