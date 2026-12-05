//! Rights rows: only the team's owner reads or writes its budget. Another manager gets 404, as
//! for a missing team or row; no session gets 401.

use axum::http::{Method, StatusCode};
use serde_json::json;

use crate::fixture::with_fixture;

#[tokio::test]
async fn budget_rights_rows_owner_other_manager_anonymous() {
    with_fixture(|f| async move {
        let team = f.team.clone();
        let position = f
            .create(
                &f.owner,
                "positions",
                json!({"teamId": team, "title": "SRE", "startsOn": "2027-01",
                    "yearlyCostCents": 1}),
            )
            .await;
        let licence = f
            .create(
                &f.owner,
                "licences",
                json!({"teamId": team, "year": 2027, "name": "CI", "seats": 1,
                    "unitCostCents": 1, "billing": "yearly", "renewsOn": "2027-02-01"}),
            )
            .await;
        let expense = f
            .create(
                &f.owner,
                "expenses",
                json!({"teamId": team, "spentOn": "2027-01-02", "label": "Cables",
                    "amountCents": 1}),
            )
            .await;
        let rows: [(&str, String, u16, u16); 3] = [
            ("anonymous", String::new(), 401, 401),
            ("other manager", f.other.clone(), 404, 404),
            ("owner", f.owner.clone(), 200, 204),
        ];
        let reads = [
            format!("/overview?team={team}&year=2027"),
            format!("/positions?team={team}&year=2027"),
            format!("/licences?team={team}&year=2027"),
            format!("/expenses?team={team}&year=2027"),
        ];
        let allocation = json!({"teamId": team, "year": 2027, "line": "expenses",
            "allocatedCents": 5});
        let creates = [
            (
                "positions",
                json!({"teamId": team, "title": "x", "startsOn": "2027-01",
                "yearlyCostCents": 1}),
            ),
            (
                "licences",
                json!({"teamId": team, "year": 2027, "name": "x", "seats": 1,
                "unitCostCents": 1, "billing": "yearly"}),
            ),
            (
                "expenses",
                json!({"teamId": team, "spentOn": "2027-01-01", "label": "x",
                "amountCents": 1}),
            ),
        ];
        let items = [
            ("positions", &position, json!({"title": "hijacked"})),
            ("licences", &licence, json!({"name": "hijacked"})),
            ("expenses", &expense, json!({"label": "hijacked"})),
        ];
        let snapshot = || async {
            let mut seen = Vec::new();
            for path in &reads {
                seen.push(f.get(&f.owner, path).await);
            }
            seen
        };
        let before = snapshot().await;
        // The owner runs last: their deletes leave nothing for the other rows.
        for (who, token, read, deleted) in rows {
            for path in &reads {
                let (status, _) = f.get(&token, path).await;
                assert_eq!(status.as_u16(), read, "{who} GET {path}");
            }
            let (status, _) = f
                .send(Method::PUT, &token, "/allocations", allocation.clone())
                .await;
            assert_eq!(status.as_u16(), read, "{who} PUT allocations");
            for (kind, body) in &creates {
                let (status, _) = f
                    .send(Method::POST, &token, &format!("/{kind}"), body.clone())
                    .await;
                let created = if read == 200 { 201 } else { read };
                assert_eq!(status.as_u16(), created, "{who} POST {kind}");
            }
            for (kind, row, change) in &items {
                let path = format!("/{kind}/{}", row["id"].as_str().unwrap());
                let (status, _) = f.send(Method::PATCH, &token, &path, change.clone()).await;
                assert_eq!(status.as_u16(), read, "{who} PATCH {kind}");
                let (status, _) = f.delete(&token, kind, &row["id"]).await;
                assert_eq!(status.as_u16(), deleted, "{who} DELETE {kind}");
            }
            if read != 200 {
                assert_eq!(snapshot().await, before, "{who} changed nothing");
            }
        }
        // The other manager's renewal window never shows the owner's licences.
        let (status, renewing) = f
            .get(
                &f.other,
                "/licences?renewingFrom=2027-01-01&renewingTo=2027-12-31",
            )
            .await;
        assert_eq!(
            (status, renewing),
            (StatusCode::OK, json!([])),
            "none of theirs"
        );
    })
    .await;
}

#[tokio::test]
async fn a_team_the_manager_does_not_own_answers_team_not_found() {
    with_fixture(|f| async move {
        let missing = "00000000-0000-4000-8000-000000000000";
        for team in [f.other_team.as_str(), missing] {
            let (status, body) = f
                .get(&f.owner, &format!("/overview?team={team}&year=2027"))
                .await;
            assert_eq!(
                (status, &body["code"]),
                (StatusCode::NOT_FOUND, &json!("team_not_found")),
                "overview of {team}"
            );
            let (status, body) = f
                .send(
                    Method::POST,
                    &f.owner,
                    "/expenses",
                    json!({"teamId": team, "spentOn": "2027-01-01", "label": "x",
                        "amountCents": 1}),
                )
                .await;
            assert_eq!(
                (status, &body["code"]),
                (StatusCode::NOT_FOUND, &json!("team_not_found")),
                "expense on {team}"
            );
        }
        for query in ["team=nope&year=2027", "year=2027", "team=&year=1999"] {
            let (status, _) = f.get(&f.owner, &format!("/positions?{query}")).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{query}");
        }
        let (status, _) = f.delete(&f.owner, "positions", &json!("nope")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "not a uuid");
    })
    .await;
}
