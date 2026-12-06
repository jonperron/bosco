//! Every budget route on the owner's team: allocations, positions, licences, expenses, and the
//! overview that sums them.

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};

use crate::fixture::{Fixture, with_fixture};

fn line(overview: &Value, index: usize) -> (&Value, i64, i64, i64) {
    let line = &overview["lines"][index];
    (
        &line["line"],
        line["allocatedCents"].as_i64().unwrap(),
        line["usedCents"].as_i64().unwrap(),
        line["leftCents"].as_i64().unwrap(),
    )
}

async fn overview(f: &Fixture, year: i32) -> Value {
    let (status, overview) = f
        .get(&f.owner, &format!("/overview?team={}&year={year}", f.team))
        .await;
    assert_eq!(status, StatusCode::OK, "overview: {overview}");
    overview
}

#[tokio::test]
async fn an_empty_overview_lists_three_lines_at_zero_and_the_team_headcount() {
    with_fixture(|f| async move {
        let kim = f.person(&f.owner, "Kim").await;
        let sam = f.person(&f.owner, "Sam").await;
        f.join(&f.owner, &f.team, &kim).await;
        f.join(&f.owner, &f.team, &sam).await;
        let empty = overview(&f, 2027).await;
        assert_eq!(
            empty,
            json!({
                "teamId": f.team,
                "teamName": "Platform",
                "year": 2027,
                "currency": "EUR",
                "members": 2,
                "openPositions": 0,
                "lines": [
                    {"line": "headcount", "allocatedCents": 0, "usedCents": 0, "leftCents": 0},
                    {"line": "licences", "allocatedCents": 0, "usedCents": 0, "leftCents": 0},
                    {"line": "expenses", "allocatedCents": 0, "usedCents": 0, "leftCents": 0},
                ],
                "total": {"allocatedCents": 0, "usedCents": 0, "leftCents": 0},
                "expenseCategories": [],
            }),
            "empty overview"
        );
        // Handed over: Sam no longer counts.
        let handover = format!("/api/people/{sam}/handover");
        let body = Some(json!({"toManagerEmail": "other@example.test"}));
        let (status, _) =
            crate::fixture::call(&f.app, Method::POST, &handover, &f.owner, body).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "handover");
        assert_eq!(overview(&f, 2027).await["members"], json!(1), "Kim only");
    })
    .await;
}

#[tokio::test]
async fn allocations_upsert_and_the_overview_sums_each_line_for_the_year() {
    with_fixture(|f| async move {
        let put = |line: &str, cents: i64| {
            json!({"teamId": f.team, "year": 2027, "line": line, "allocatedCents": cents})
        };
        let (status, saved) = f
            .send(Method::PUT, &f.owner, "/allocations", put("headcount", 100))
            .await;
        assert_eq!(
            (status, saved),
            (StatusCode::OK, put("headcount", 100)),
            "allocation set"
        );
        let (status, saved) = f
            .send(Method::PUT, &f.owner, "/allocations", put("headcount", 20_000_000))
            .await;
        assert_eq!(
            (status, saved),
            (StatusCode::OK, put("headcount", 20_000_000)),
            "allocation replaced"
        );
        for broken in [
            put("training", 1),
            put("licences", -1),
            put("licences", 1_000_000_000_000),
            json!({"teamId": f.team, "year": 1999, "line": "licences", "allocatedCents": 1}),
            json!({"teamId": f.team, "year": 2027, "line": "licences"}),
            json!({"teamId": f.team, "year": 2027, "line": "licences", "allocatedCents": 1,
                "extra": true}),
        ] {
            let (status, _) = f
                .send(Method::PUT, &f.owner, "/allocations", broken.clone())
                .await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{broken}");
        }
        f.send(Method::PUT, &f.owner, "/allocations", put("licences", 500_000))
            .await;
        f.send(Method::PUT, &f.owner, "/allocations", put("expenses", 1_000))
            .await;
        let position = |starts: &str, cost: i64, state: &str| {
            json!({"teamId": f.team, "title": "Backend engineer", "startsOn": starts,
                "yearlyCostCents": cost, "state": state})
        };
        f.create(&f.owner, "positions", position("2027-03", 6_000_000, "open"))
            .await;
        f.create(&f.owner, "positions", position("2027-09", 5_000_000, "filled"))
            .await;
        f.create(&f.owner, "positions", position("2027-05", 9_000_000, "cancelled"))
            .await;
        f.create(&f.owner, "positions", position("2028-01", 7_000_000, "open"))
            .await;
        let licence = |year: i32, seats: i32, unit: i64, billing: &str| {
            json!({"teamId": f.team, "year": year, "name": "Editor", "seats": seats,
                "unitCostCents": unit, "billing": billing})
        };
        f.create(&f.owner, "licences", licence(2027, 10, 1_500, "monthly"))
            .await;
        f.create(&f.owner, "licences", licence(2027, 2, 20_000, "yearly"))
            .await;
        f.create(&f.owner, "licences", licence(2026, 99, 99, "yearly"))
            .await;
        let expense = |spent: &str, cents: i64, category: &str| {
            json!({"teamId": f.team, "spentOn": spent, "label": "Offsite",
                "category": category, "amountCents": cents})
        };
        f.create(&f.owner, "expenses", expense("2027-02-10", 700, "Travel"))
            .await;
        f.create(&f.owner, "expenses", expense("2027-12-31", 800, ""))
            .await;
        f.create(&f.owner, "expenses", expense("2026-06-01", 50, "Books"))
            .await;
        let overview = overview(&f, 2027).await;
        assert_eq!(overview["openPositions"], json!(1), "open positions of 2027");
        assert_eq!(
            line(&overview, 0),
            (&json!("headcount"), 20_000_000, 11_000_000, 9_000_000),
            "open and filled positions starting in 2027"
        );
        assert_eq!(
            line(&overview, 1),
            (&json!("licences"), 500_000, 10 * 1_500 * 12 + 2 * 20_000, 280_000),
            "monthly times 12, yearly times 1"
        );
        assert_eq!(
            line(&overview, 2),
            (&json!("expenses"), 1_000, 1_500, -500),
            "left may be negative"
        );
        assert_eq!(
            overview["total"],
            json!({"allocatedCents": 20_501_000, "usedCents": 11_221_500,
                "leftCents": 9_279_500}),
            "total"
        );
        assert_eq!(
            overview["expenseCategories"],
            json!(["Books", "Travel"]),
            "distinct non-empty categories, every year"
        );
    })
    .await;
}

#[tokio::test]
async fn positions_crud() {
    with_fixture(|f| async move {
        let created = f
            .create(
                &f.owner,
                "positions",
                json!({"teamId": f.team, "title": " Data engineer ", "startsOn": "2027-04",
                    "yearlyCostCents": 7_000_000}),
            )
            .await;
        let id = created["id"].clone();
        assert_eq!(
            created,
            json!({"id": id, "teamId": f.team, "title": "Data engineer", "startsOn": "2027-04",
                "yearlyCostCents": 7_000_000, "state": "open"}),
            "created, open by default"
        );
        let (status, body) = f
            .send(
                Method::POST,
                &f.owner,
                "/positions",
                json!({"teamId": f.team, "title": "x", "startsOn": "2027-04",
                    "yearlyCostCents": 1, "managerId": f.owner_id}),
            )
            .await;
        assert_eq!(
            (status, &body["message"]),
            (
                StatusCode::BAD_REQUEST,
                &json!(["property managerId should not exist"])
            ),
            "unknown field on create"
        );
        let item = format!("/positions/{}", id.as_str().unwrap());
        let (status, changed) = f
            .send(Method::PATCH, &f.owner, &item, json!({"state": "filled"}))
            .await;
        assert_eq!(status, StatusCode::OK, "changed: {changed}");
        assert_eq!(
            (&changed["state"], &changed["title"]),
            (&json!("filled"), &json!("Data engineer")),
            "only the state changes"
        );
        let (status, _) = f
            .send(
                Method::PATCH,
                &f.owner,
                &item,
                json!({"teamId": f.other_team}),
            )
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "team not changeable");
        let (status, _) = f
            .send(
                Method::PATCH,
                &f.owner,
                &item,
                json!({"startsOn": "2027-13"}),
            )
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "bad month");
        let (status, listed) = f
            .get(&f.owner, &format!("/positions?team={}&year=2027", f.team))
            .await;
        assert_eq!(
            (status, listed),
            (StatusCode::OK, json!([changed])),
            "listed"
        );
        let (status, listed) = f
            .get(&f.owner, &format!("/positions?team={}&year=2028", f.team))
            .await;
        assert_eq!((status, listed), (StatusCode::OK, json!([])), "other year");
        let (status, _) = f.delete(&f.owner, "positions", &id).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "deleted");
        let (status, _) = f.delete(&f.owner, "positions", &id).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "gone");
    })
    .await;
}

#[tokio::test]
async fn licences_crud_and_the_renewal_window_across_teams() {
    with_fixture(|f| async move {
        let second = {
            let body = Some(json!({"name": "Mobile"}));
            let (_, team) =
                crate::fixture::call(&f.app, Method::POST, "/api/teams", &f.owner, body).await;
            team["id"].as_str().unwrap().to_owned()
        };
        let licence = |team: &str, name: &str, renews: Value| {
            json!({"teamId": team, "year": 2027, "name": name, "vendor": "Acme", "seats": 3,
                "unitCostCents": 1_000, "billing": "monthly", "renewsOn": renews})
        };
        let late = f
            .create(
                &f.owner,
                "licences",
                licence(&f.team, "Zed", json!("2027-01-20")),
            )
            .await;
        assert_eq!(late["yearlyCostCents"], json!(36_000), "3 x 1000 x 12");
        let early = f
            .create(
                &f.owner,
                "licences",
                licence(&second, "Atlas", json!("2027-01-05")),
            )
            .await;
        let undated = f
            .create(&f.owner, "licences", licence(&f.team, "Bolt", Value::Null))
            .await;
        f.create(
            &f.other,
            "licences",
            licence(&f.other_team, "Theirs", json!("2027-01-06")),
        )
        .await;
        let (status, renewing) = f
            .get(
                &f.owner,
                "/licences?renewingFrom=2027-01-01&renewingTo=2027-01-31",
            )
            .await;
        assert_eq!(
            (status, renewing),
            (StatusCode::OK, json!([early, late])),
            "every team of the owner, by renewal date"
        );
        let (status, listed) = f
            .get(&f.owner, &format!("/licences?team={}&year=2027", f.team))
            .await;
        assert_eq!(
            (status, listed),
            (StatusCode::OK, json!([late, undated])),
            "the team's licences, renewal date first, undated last"
        );
        for query in [
            "renewingFrom=2027-01-01&renewingTo=2028-01-03",
            "renewingFrom=2027-02-01&renewingTo=2027-01-01",
            "renewingFrom=2027-01-01",
            "year=2027",
        ] {
            let (status, _) = f.get(&f.owner, &format!("/licences?{query}")).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{query}");
        }
        let item = format!("/licences/{}", late["id"].as_str().unwrap());
        let (status, changed) = f
            .send(
                Method::PATCH,
                &f.owner,
                &item,
                json!({"billing": "yearly", "renewsOn": null}),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "changed: {changed}");
        assert_eq!(
            (
                &changed["yearlyCostCents"],
                &changed["renewsOn"],
                &changed["name"]
            ),
            (&json!(3_000), &Value::Null, &json!("Zed")),
            "yearly billing, renewal cleared"
        );
        let (status, _) = f
            .send(Method::PATCH, &f.owner, &item, json!({"seats": 0}))
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "seats from 1");
        let (status, _) = f.delete(&f.owner, "licences", &late["id"]).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "deleted");
    })
    .await;
}

#[tokio::test]
async fn expenses_crud() {
    with_fixture(|f| async move {
        let expense = |spent: &str, label: &str| {
            json!({"teamId": f.team, "spentOn": spent, "label": label, "amountCents": 1_250})
        };
        let first = f
            .create(&f.owner, "expenses", expense("2027-03-01", "Books"))
            .await;
        assert_eq!(
            first,
            json!({"id": first["id"], "teamId": f.team, "spentOn": "2027-03-01",
                "label": "Books", "category": "", "amountCents": 1_250}),
            "created"
        );
        let second = f
            .create(&f.owner, "expenses", expense("2027-05-01", "Offsite"))
            .await;
        let (status, listed) = f
            .get(&f.owner, &format!("/expenses?team={}&year=2027", f.team))
            .await;
        assert_eq!(
            (status, listed),
            (StatusCode::OK, json!([second, first])),
            "latest first"
        );
        let item = format!("/expenses/{}", first["id"].as_str().unwrap());
        let (status, changed) = f
            .send(
                Method::PATCH,
                &f.owner,
                &item,
                json!({"category": "Training", "amountCents": 999_999_999_999_i64}),
            )
            .await;
        assert_eq!(
            (status, &changed["category"], &changed["amountCents"]),
            (StatusCode::OK, &json!("Training"), &json!(999_999_999_999_i64)),
            "changed: {changed}"
        );
        for broken in [
            json!({"amountCents": 1_000_000_000_000_i64}),
            json!({"amountCents": -1}),
            json!({"spentOn": "1999-12-31"}),
            json!({"label": ""}),
            json!({"category": "x".repeat(61)}),
            json!({"unknown": 1}),
        ] {
            let (status, _) = f.send(Method::PATCH, &f.owner, &item, broken.clone()).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{broken}");
            let (_, listed) = f
                .get(&f.owner, &format!("/expenses?team={}&year=2027", f.team))
                .await;
            assert!(
                listed.as_array().unwrap().contains(&changed),
                "{broken} left the expense as it was: {listed}"
            );
        }
        let (status, _) = f.delete(&f.owner, "expenses", &first["id"]).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "deleted");
    })
    .await;
}
