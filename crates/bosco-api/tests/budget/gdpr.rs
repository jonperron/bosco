//! The GDPR hooks through the core routes: the export holds no budget section (no personal
//! data), and erasing a manager deletes the budget rows they wrote, other managers' staying.

use axum::http::{Method, StatusCode};
use serde_json::json;

use crate::fixture::{call, with_fixture};

#[tokio::test]
async fn gdpr_export_has_no_budget_section() {
    with_fixture(|f| async move {
        let kim = f.person(&f.owner, "Kim").await;
        f.join(&f.owner, &f.team, &kim).await;
        f.create(
            &f.owner,
            "expenses",
            json!({"teamId": f.team, "spentOn": "2027-01-01", "label": "Kim's laptop",
                "amountCents": 1}),
        )
        .await;
        let uri = format!("/api/people/{kim}/export");
        let (status, exported) = call(&f.app, Method::GET, &uri, &f.owner, None).await;
        assert_eq!(status, StatusCode::OK, "export: {exported}");
        assert_eq!(exported["modules"].get("budget"), None, "no budget section");
    })
    .await;
}

#[tokio::test]
async fn gdpr_erase_manager_deletes_their_budget_rows_only() {
    with_fixture(|f| async move {
        for (token, team) in [(&f.owner, &f.team), (&f.other, &f.other_team)] {
            let (status, _) = f
                .send(
                    Method::PUT,
                    token,
                    "/allocations",
                    json!({"teamId": team, "year": 2027, "line": "licences",
                        "allocatedCents": 10}),
                )
                .await;
            assert_eq!(status, StatusCode::OK, "allocation");
            f.create(
                token,
                "positions",
                json!({"teamId": team, "title": "SRE", "startsOn": "2027-01",
                    "yearlyCostCents": 1}),
            )
            .await;
            f.create(
                token,
                "licences",
                json!({"teamId": team, "year": 2027, "name": "CI", "seats": 1,
                    "unitCostCents": 1, "billing": "yearly"}),
            )
            .await;
            f.create(
                token,
                "expenses",
                json!({"teamId": team, "spentOn": "2027-01-02", "label": "Cables",
                    "amountCents": 1}),
            )
            .await;
        }
        assert_eq!(f.stored().await, 8, "four rows each");
        let me = format!("/api/people/{}", f.owner_id);
        let (status, body) = call(&f.app, Method::DELETE, &me, &f.owner, None).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "owner erased: {body}");
        assert_eq!(f.stored().await, 4, "the other manager's rows stay");
        let (status, overview) = f
            .get(
                &f.other,
                &format!("/overview?team={}&year=2027", f.other_team),
            )
            .await;
        assert_eq!(
            (status, &overview["total"]["usedCents"]),
            (StatusCode::OK, &json!(3)),
            "other's overview intact"
        );
    })
    .await;
}
