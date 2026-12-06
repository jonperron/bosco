//! The GDPR hooks through the core routes: a manager's export of themselves holds the budget
//! rows they wrote, a report's export no budget section (no row names a person), and erasing a
//! manager deletes the budget rows they wrote, other managers' staying.

use axum::http::{Method, StatusCode};
use serde_json::json;

use crate::fixture::{Fixture, call, with_fixture};

/// One row of each kind on the team, written by the token's manager.
async fn seed(f: &Fixture, token: &str, team: &str) {
    let (status, _) = f
        .send(
            Method::PUT,
            token,
            "/allocations",
            json!({"teamId": team, "year": 2027, "line": "licences", "allocatedCents": 10}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "allocation");
    f.create(
        token,
        "positions",
        json!({"teamId": team, "title": "SRE", "startsOn": "2027-01", "yearlyCostCents": 1}),
    )
    .await;
    f.create(
        token,
        "licences",
        json!({"teamId": team, "year": 2027, "name": "CI", "seats": 1, "unitCostCents": 1,
            "billing": "yearly"}),
    )
    .await;
    f.create(
        token,
        "expenses",
        json!({"teamId": team, "spentOn": "2027-01-02", "label": "Cables", "amountCents": 1}),
    )
    .await;
}

#[tokio::test]
async fn gdpr_export_of_a_manager_holds_their_budget_rows_only() {
    with_fixture(|f| async move {
        seed(&f, &f.owner, &f.team).await;
        seed(&f, &f.other, &f.other_team).await;
        let uri = format!("/api/people/{}/export", f.owner_id);
        let (status, exported) = call(&f.app, Method::GET, &uri, &f.owner, None).await;
        assert_eq!(status, StatusCode::OK, "export: {exported}");
        let budget = &exported["modules"]["budget"];
        for kind in ["allocations", "positions", "licences", "expenses"] {
            let rows = budget[kind]
                .as_array()
                .unwrap_or_else(|| panic!("{kind}: {budget}"));
            assert_eq!(rows.len(), 1, "{kind}: the owner's row only");
            assert_eq!(rows[0]["teamId"], json!(f.team), "{kind}: the owner's team");
        }
        assert_eq!(
            budget["allocations"][0],
            json!({"teamId": f.team, "year": 2027, "line": "licences", "allocatedCents": 10}),
            "allocation exported"
        );
        assert_eq!(budget["positions"][0]["title"], json!("SRE"), "position");
        assert_eq!(budget["licences"][0]["name"], json!("CI"), "licence");
        assert_eq!(budget["expenses"][0]["label"], json!("Cables"), "expense");
    })
    .await;
}

#[tokio::test]
async fn gdpr_export_of_a_report_has_no_budget_section() {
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
async fn gdpr_export_of_another_manager_has_no_budget_section() {
    with_fixture(|f| async move {
        seed(&f, &f.other, &f.other_team).await;
        sqlx::query(
            "insert into core.manager_attachment (person_id, manager_id) \
             values ($1::uuid, $2::uuid)",
        )
        .bind(&f.other_id)
        .bind(&f.owner_id)
        .execute(&f.pool)
        .await
        .unwrap();
        let uri = format!("/api/people/{}/export", f.other_id);
        let (status, exported) = call(&f.app, Method::GET, &uri, &f.owner, None).await;
        assert_eq!(
            status,
            StatusCode::OK,
            "export of a managed manager: {exported}"
        );
        assert_eq!(
            exported["modules"].get("budget"),
            None,
            "their rows stay theirs"
        );
    })
    .await;
}

#[tokio::test]
async fn gdpr_erase_manager_deletes_their_budget_rows_only() {
    with_fixture(|f| async move {
        seed(&f, &f.owner, &f.team).await;
        seed(&f, &f.other, &f.other_team).await;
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
