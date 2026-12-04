//! A training charge to a team pool the caller does not manage (the `training charge to a team
//! that is not yours` matrices of the Nest training plan test): after a handover, the previous
//! manager's team totals cannot change through the new manager. A planned item can move to one
//! of the new manager's teams, or go; money spent stays on the team that spent it. Each row
//! writes its own item of Pat's, so the rows share one install: the pool's totals before and
//! after a refused row must agree.

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::fixture::{Fixture, hand_over, with_fixture};
use crate::growth::about_pat;
use crate::training::{YEAR, item, items, read_budget, team, train};

const CHANGES: [&str; 8] = [
    "title", "sameTeam", "status", "cost", "noCost", "year", "draft", "recharge",
];
const LOCKED: [&str; 5] = ["status", "cost", "noCost", "year", "draft"];

/// A confirmed 1 200.00 item of Pat's, charged to `team`, as the module role writes it.
async fn charged(f: &Fixture, team: &str, status: &str) -> String {
    let id = Uuid::new_v4();
    sqlx::query(
        "insert into training_item (id, person_id, year, title, type, cost_cents, \
         budget_team_id, status) \
         values ($1, $2, $3, 'Distributed systems course', 'course', 120000, $4, $5)",
    )
    .bind(id)
    .bind(Uuid::parse_str(&f.pat).unwrap())
    .bind(i32::try_from(YEAR).unwrap())
    .bind(Uuid::parse_str(team).unwrap())
    .bind(status)
    .execute(f.module_pool())
    .await
    .unwrap();
    id.to_string()
}

fn change(name: &str, team: &str, own: &str) -> Value {
    match name {
        "title" => item(json!({ "title": "Renamed", "whenText": "Spring" })),
        "sameTeam" => item(json!({ "title": "Renamed", "budgetTeamId": team })),
        "status" => item(json!({ "status": "done" })),
        "cost" => item(json!({ "costCents": 90_000 })),
        "noCost" => item(json!({ "costCents": null })),
        "year" => item(json!({ "year": YEAR + 1 })),
        "draft" => item(json!({ "draft": true })),
        _ => item(json!({ "status": "done", "budgetTeamId": own })),
    }
}

/// `method` on Pat's item `id` as `token` through a fresh app; a refusal must be
/// training_charge_locked and leave `team`'s totals as they were. A failure is its row's line.
async fn row(
    f: &Fixture,
    name: String,
    (token, method, id, body): (&str, Method, &str, Option<Value>),
    team: &str,
    expected: StatusCode,
) -> Option<String> {
    let before = read_budget(f, &f.current, team, YEAR).await.1;
    let route = about_pat(f, &format!("{}/{id}", items()));
    let app = f.app(true, false);
    let (status, answer) = f.career(&app, token, method, &route, body).await;
    let after = read_budget(f, &f.current, team, YEAR).await.1;
    let locked = status != StatusCode::CONFLICT
        || (answer["code"] == json!("training_charge_locked") && before == after);
    (status != expected || !locked).then(|| format!("{name}: {status}, want {expected} {answer}"))
}

#[tokio::test]
async fn training_charge_of_a_planned_item_per_owner_and_change() {
    with_fixture(|f| async move {
        let trained = train(&f, &f.off).await;
        let mut failures = Vec::new();
        for (owner, token) in [("current", f.current.clone()), ("next", f.other.clone())] {
            let mut planned = Vec::new();
            for _ in CHANGES {
                planned.push(charged(&f, &trained.team, "planned").await);
            }
            if owner == "next" {
                hand_over(&f.off, &f.current, &f.pat, "other").await;
            }
            let own = team(&f.off, &token, &format!("Own {owner}")).await;
            for (name, id) in CHANGES.into_iter().zip(&planned) {
                let expected = if owner == "next" && LOCKED.contains(&name) {
                    StatusCode::CONFLICT
                } else {
                    StatusCode::OK
                };
                let body = Some(change(name, &trained.team, &own));
                let label = format!("{owner} x planned item x {name}");
                let call = (token.as_str(), Method::PUT, id.as_str(), body);
                failures.extend(row(&f, label, call, &trained.team, expected).await);
            }
        }
        assert!(failures.is_empty(), "rows failed:\n{}", failures.join("\n"));
    })
    .await;
}

#[tokio::test]
async fn training_charge_of_a_spent_item_per_owner_and_operation() {
    with_fixture(|f| async move {
        let trained = train(&f, &f.off).await;
        let mut failures = Vec::new();
        for (owner, token) in [("current", f.current.clone()), ("next", f.other.clone())] {
            let recharged = charged(&f, &trained.team, "done").await;
            let removed = charged(&f, &trained.team, "done").await;
            if owner == "next" {
                hand_over(&f.off, &f.current, &f.pat, "other").await;
            }
            let own = team(&f.off, &token, &format!("Own {owner}")).await;
            let (recharge, delete) = if owner == "next" {
                (StatusCode::CONFLICT, StatusCode::CONFLICT)
            } else {
                (StatusCode::OK, StatusCode::NO_CONTENT)
            };
            let body = Some(item(json!({ "status": "done", "budgetTeamId": own })));
            let label = format!("{owner} x spent item x recharge");
            let call = (token.as_str(), Method::PUT, recharged.as_str(), body);
            failures.extend(row(&f, label, call, &trained.team, recharge).await);
            let label = format!("{owner} x spent item x delete");
            let call = (token.as_str(), Method::DELETE, removed.as_str(), None);
            failures.extend(row(&f, label, call, &trained.team, delete).await);
        }
        assert!(failures.is_empty(), "rows failed:\n{}", failures.join("\n"));
    })
    .await;
}

#[tokio::test]
async fn training_charge_lets_the_new_manager_delete_a_planned_item_of_the_previous_team() {
    with_fixture(|f| async move {
        let trained = train(&f, &f.off).await;
        hand_over(&f.off, &f.current, &f.pat, "other").await;
        let route = about_pat(&f, &format!("{}/{}", items(), trained.item));
        let (status, body) = f
            .career(&f.off, &f.other, Method::DELETE, &route, None)
            .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    })
    .await;
}
