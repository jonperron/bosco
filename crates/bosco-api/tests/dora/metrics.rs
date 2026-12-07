//! The five metrics on a known fixture: two weeks with three deployments (four changes) and
//! three incidents resolved in the period, rows outside the period or of another team left out;
//! an empty period gives every value null on zero rows, never 0.

use axum::http::StatusCode;
use serde_json::{Value, json};

use crate::fixture::{Fixture, with_fixture};

fn deployment(id: &str, at: &str, outcome: &str, rework: bool, commits: &[&str]) -> Value {
    let changes: Vec<Value> = commits
        .iter()
        .enumerate()
        .map(|(n, at)| json!({"sha": format!("abcdef{n}"), "committedAt": at}))
        .collect();
    json!({"externalId": id, "service": "api", "deployedAt": at, "outcome": outcome,
        "rework": rework, "changes": changes})
}

fn incident(id: &str, started: &str, resolved: Option<&str>) -> Value {
    json!({"externalId": id, "service": "api", "startedAt": started, "resolvedAt": resolved})
}

async fn push(f: &Fixture, bearer: &str, path: &str, body: Value) {
    let (status, answer) = f.ingest(bearer, path, body).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{path}: {answer}");
}

async fn seed(f: &Fixture) {
    let (_, mine) = f.token(&f.owner, &f.team).await;
    let (_, theirs) = f.token(&f.other, &f.other_team).await;
    for body in [
        // Lead times 2 h and 4 h.
        deployment(
            "d1",
            "2026-03-02T10:00:00Z",
            "success",
            false,
            &["2026-03-02T08:00:00Z", "2026-03-02T06:00:00Z"],
        ),
        // 24 h.
        deployment(
            "d2",
            "2026-03-05T10:00:00Z",
            "failure",
            false,
            &["2026-03-04T10:00:00Z"],
        ),
        // 1 h.
        deployment(
            "d3",
            "2026-03-10T10:00:00Z",
            "success",
            true,
            &["2026-03-10T09:00:00Z"],
        ),
        // After the period.
        deployment(
            "d4",
            "2026-03-15T00:00:00Z",
            "failure",
            true,
            &["2026-03-10T00:00:00Z"],
        ),
    ] {
        push(f, &mine, "/deployments", body).await;
    }
    push(
        f,
        &theirs,
        "/deployments",
        deployment(
            "x1",
            "2026-03-03T10:00:00Z",
            "failure",
            true,
            &["2026-03-01T10:00:00Z"],
        ),
    )
    .await;
    for body in [
        incident("i1", "2026-03-03T10:00:00Z", Some("2026-03-03T11:00:00Z")),
        incident("i2", "2026-03-06T10:00:00Z", Some("2026-03-06T13:00:00Z")),
        // Started before the period, resolved in it: 4 h.
        incident("i3", "2026-02-28T22:00:00Z", Some("2026-03-01T02:00:00Z")),
        incident("i4", "2026-03-12T10:00:00Z", None),
        incident("i5", "2026-03-14T10:00:00Z", Some("2026-03-15T10:00:00Z")),
    ] {
        push(f, &mine, "/incidents", body).await;
    }
    push(
        f,
        &theirs,
        "/incidents",
        incident("y1", "2026-03-03T10:00:00Z", Some("2026-03-05T10:00:00Z")),
    )
    .await;
}

fn assert_metric(overview: &Value, name: &str, value: f64, rows: i64) {
    let metric = &overview[name];
    let got = metric["value"]
        .as_f64()
        .unwrap_or_else(|| panic!("{name}: {metric}"));
    assert!(
        (got - value).abs() < 1e-9,
        "{name}: {got} instead of {value}"
    );
    assert_eq!(metric["rows"], json!(rows), "{name} rows");
}

#[tokio::test]
async fn the_overview_computes_the_five_metrics_on_a_known_fixture() {
    with_fixture(|f| async move {
        seed(&f).await;
        let uri = format!("/overview?team={}&from=2026-03-01&to=2026-03-14", f.team);
        let (status, overview) = f.get(&f.owner, &uri).await;
        assert_eq!(status, StatusCode::OK, "overview: {overview}");
        assert_eq!(
            (
                &overview["teamId"],
                &overview["from"],
                &overview["to"],
                &overview["days"]
            ),
            (
                &json!(f.team),
                &json!("2026-03-01"),
                &json!("2026-03-14"),
                &json!(14)
            ),
            "the period"
        );
        assert_metric(&overview, "deploymentFrequency", 1.5, 3);
        assert_metric(&overview, "leadTime", 3.0 * 3600.0, 4);
        assert_metric(&overview, "changeFailureRate", 1.0 / 3.0, 3);
        assert_metric(&overview, "reworkRate", 1.0 / 3.0, 3);
        assert_metric(&overview, "timeToRestore", 3.0 * 3600.0, 3);
        let period = format!("team={}&from=2026-03-01&to=2026-03-14", f.team);
        let (_, deployments) = f.get(&f.owner, &format!("/deployments?{period}")).await;
        let ids: Vec<&str> = deployments["deployments"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["externalId"].as_str().unwrap())
            .collect();
        assert_eq!(
            ids,
            ["d3", "d2", "d1"],
            "the period's deployments, newest first"
        );
        assert_eq!(deployments["truncated"], json!(false), "all of them");
        // Resolved exactly when the period starts: counted by the figure, as `resolved_at >= from`.
        let (_, mine) = f.token(&f.owner, &f.team).await;
        let closed = incident("i6", "2026-02-20T00:00:00Z", Some("2026-03-01T00:00:00Z"));
        push(&f, &mine, "/incidents", closed).await;
        // Resolved exactly when the period ends: not counted, so open at its end.
        let at_end = incident("i7", "2026-03-13T00:00:00Z", Some("2026-03-15T00:00:00Z"));
        push(&f, &mine, "/incidents", at_end).await;
        let (_, overview) = f.get(&f.owner, &uri).await;
        let (_, incidents) = f.get(&f.owner, &format!("/incidents?{period}")).await;
        let ids = |list: &str| -> Vec<String> {
            incidents[list]
                .as_array()
                .unwrap_or_else(|| panic!("{list}: {incidents}"))
                .iter()
                .map(|row| row["externalId"].as_str().unwrap().to_owned())
                .collect()
        };
        assert_eq!(
            ids("resolved"),
            ["i2", "i1", "i3", "i6"],
            "incidents resolved in the period, newest resolution first"
        );
        assert_eq!(
            overview["timeToRestore"]["rows"],
            json!(ids("resolved").len()),
            "the figure rests on exactly the resolved list"
        );
        assert_eq!(
            ids("open"),
            ["i5", "i7", "i4"],
            "incidents still open at the end of the period, newest first"
        );
        assert_eq!(
            (&incidents["resolvedTruncated"], &incidents["openTruncated"]),
            (&json!(false), &json!(false)),
            "all of them"
        );
    })
    .await;
}

#[tokio::test]
async fn an_empty_period_gives_null_values_on_zero_rows() {
    with_fixture(|f| async move {
        seed(&f).await;
        let uri = format!("/overview?team={}&from=2025-01-01&to=2025-01-31", f.team);
        let (status, overview) = f.get(&f.owner, &uri).await;
        assert_eq!(status, StatusCode::OK, "overview: {overview}");
        for name in [
            "deploymentFrequency",
            "leadTime",
            "changeFailureRate",
            "reworkRate",
            "timeToRestore",
        ] {
            assert_eq!(overview[name], json!({"value": null, "rows": 0}), "{name}");
        }
        let (status, overview) = f.get(&f.owner, &format!("/overview?team={}", f.team)).await;
        assert_eq!(status, StatusCode::OK, "default period: {overview}");
        assert_eq!(overview["days"], json!(28), "the last 28 days");
    })
    .await;
}
