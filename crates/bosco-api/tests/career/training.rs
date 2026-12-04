//! The career training plan routes (the training item and team pool scenarios of
//! `apps/api/test/modules/career-training-plan.integration.test.ts`): training items follow the
//! person, team pools are their team manager's only, totals are computed from confirmed items
//! in the install's currency; stable codes and class-validator messages.

use axum::Router;
use axum::http::{Method, StatusCode};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::fixture::{Fixture, call, hand_over, with_fixture};
use crate::growth::about_pat;

pub const YEAR: i64 = 2026;

/// A planned course of 1 200.00 in 2026, with `fields` over it.
pub fn item(fields: Value) -> Value {
    let mut item = json!({
        "year": YEAR,
        "title": "Distributed systems course",
        "type": "course",
        "status": "planned",
        "costCents": 120_000,
    });
    for (name, value) in fields.as_object().unwrap() {
        item[name] = value.clone();
    }
    item
}

/// A team `token` owns, through the core route.
pub async fn team(app: &Router, token: &str, name: &str) -> String {
    let body = Some(json!({ "name": name }));
    let (status, team) = call(app, Method::POST, "/api/teams", token, body).await;
    assert_eq!(status, StatusCode::CREATED, "team {name}: {team}");
    team["id"].as_str().unwrap().to_owned()
}

/// Adds `person` to `team`, as its owner `token`.
pub async fn join(app: &Router, token: &str, team: &str, person: &str) {
    let uri = format!("/api/teams/{team}/members");
    let body = Some(json!({ "personId": person }));
    let (status, member) = call(app, Method::POST, &uri, token, body).await;
    assert_eq!(status, StatusCode::CREATED, "member: {member}");
}

pub fn items() -> &'static str {
    "/training-items"
}

pub fn budget(team: &str, year: i64) -> String {
    format!("/teams/{team}/budgets/{year}")
}

/// What [`train`] seeded: current's team Pat is in, and Pat's planned item charged to it.
pub struct Trained {
    pub team: String,
    pub item: String,
}

/// Current puts Pat in their team Platform, sets its 2026 pool to 5 000.00 and adds [`item`].
pub async fn train(f: &Fixture, app: &Router) -> Trained {
    let team = team(app, &f.current, "Platform").await;
    join(app, &f.current, &team, &f.pat).await;
    let pool = Some(json!({ "allocatedCents": 500_000 }));
    let (status, set) = f
        .career(app, &f.current, Method::PUT, &budget(&team, YEAR), pool)
        .await;
    assert_eq!(status, StatusCode::OK, "budget: {set}");
    let (status, created) = add(f, app, &f.current, item(json!({}))).await;
    assert_eq!(status, StatusCode::CREATED, "item: {created}");
    let item = created["id"].as_str().unwrap().to_owned();
    Trained { team, item }
}

/// POSTs a training item about Pat as `token`.
pub async fn add(f: &Fixture, app: &Router, token: &str, body: Value) -> (StatusCode, Value) {
    let route = about_pat(f, items());
    f.career(app, token, Method::POST, &route, Some(body)).await
}

/// PUTs Pat's item `id` as `token`.
pub async fn replace(f: &Fixture, token: &str, id: &str, body: Value) -> (StatusCode, Value) {
    let route = about_pat(f, &format!("{}/{id}", items()));
    f.career(&f.off, token, Method::PUT, &route, Some(body))
        .await
}

pub async fn read_budget(f: &Fixture, token: &str, team: &str, year: i64) -> (StatusCode, Value) {
    f.career(&f.off, token, Method::GET, &budget(team, year), None)
        .await
}

fn code(answer: &(StatusCode, Value)) -> (StatusCode, &Value) {
    (answer.0, &answer.1["code"])
}

#[tokio::test]
async fn training_reads_back_what_was_written() {
    with_fixture(|f| async move {
        let trained = train(&f, &f.off).await;
        let listed = f
            .career(
                &f.off,
                &f.current,
                Method::GET,
                &about_pat(&f, items()),
                None,
            )
            .await;
        // Pat is in exactly one of current's teams: the cost is charged to it by default.
        assert_eq!(
            listed,
            (
                StatusCode::OK,
                json!([{
                    "id": trained.item,
                    "year": YEAR,
                    "title": "Distributed systems course",
                    "type": "course",
                    "competencyId": null,
                    "whenText": "",
                    "costCents": 120_000,
                    "budgetTeamId": trained.team,
                    "status": "planned",
                    "draft": false,
                }])
            )
        );
    })
    .await;
}

#[tokio::test]
async fn training_lists_the_latest_year_first_then_in_creation_order() {
    with_fixture(|f| async move {
        for (year, title) in [(2025, "Older"), (2027, "First"), (2027, "Second")] {
            let body = item(json!({ "year": year, "title": title, "costCents": null }));
            assert_eq!(
                add(&f, &f.off, &f.current, body).await.0,
                StatusCode::CREATED
            );
        }
        let (_, listed) = f
            .career(
                &f.off,
                &f.current,
                Method::GET,
                &about_pat(&f, items()),
                None,
            )
            .await;
        let titles: Vec<&str> = listed
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["title"].as_str().unwrap())
            .collect();
        assert_eq!(titles, ["First", "Second", "Older"], "order");
    })
    .await;
}

#[tokio::test]
async fn training_totals_count_confirmed_items_of_the_year_in_the_install_currency() {
    with_fixture(|f| async move {
        let trained = train(&f, &f.off).await;
        let more = [
            json!({ "status": "done", "costCents": 1_000 }),
            json!({ "status": "in_progress", "costCents": 500 }),
            json!({ "status": "done", "costCents": 9_999, "draft": true }),
            json!({ "status": "done", "costCents": 7_777, "year": YEAR - 1 }),
            json!({ "status": "done", "costCents": null }),
        ];
        for fields in more {
            let (status, body) = add(&f, &f.off, &f.current, item(fields)).await;
            assert_eq!(status, StatusCode::CREATED, "{body}");
        }
        assert_eq!(
            read_budget(&f, &f.current, &trained.team, YEAR).await,
            (
                StatusCode::OK,
                json!({
                    "teamId": trained.team,
                    "year": YEAR,
                    "currency": "EUR",
                    "allocatedCents": 500_000,
                    "spentCents": 1_500,
                    "plannedCents": 120_000,
                })
            )
        );
        let (status, unset) = read_budget(&f, &f.current, &trained.team, YEAR + 1).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            (
                &unset["allocatedCents"],
                &unset["spentCents"],
                &unset["plannedCents"]
            ),
            (&json!(null), &json!(0), &json!(0)),
            "an unset pool"
        );
    })
    .await;
}

#[tokio::test]
async fn training_cost_asks_for_a_team_pool_when_none_defaults() {
    with_fixture(|f| async move {
        train(&f, &f.off).await;
        let second = team(&f.off, &f.current, "Product").await;
        join(&f.off, &f.current, &second, &f.pat).await;
        let ambiguous = add(&f, &f.off, &f.current, item(json!({}))).await;
        let required = (StatusCode::BAD_REQUEST, &json!("budget_team_required"));
        assert_eq!(code(&ambiguous), required, "two teams");
        assert_eq!(
            ambiguous.1["message"],
            "A cost needs the team pool it is charged to: name one of your teams."
        );
        let none = add(
            &f,
            &f.off,
            &f.current,
            item(json!({ "budgetTeamId": null })),
        )
        .await;
        assert_eq!(code(&none), required, "null team");
        let picked = add(
            &f,
            &f.off,
            &f.current,
            item(json!({ "budgetTeamId": second })),
        )
        .await;
        assert_eq!(picked.0, StatusCode::CREATED);
        assert_eq!(picked.1["budgetTeamId"], json!(second));
        let free = add(&f, &f.off, &f.current, item(json!({ "costCents": null }))).await;
        assert_eq!(
            (&free.1["costCents"], &free.1["budgetTeamId"]),
            (&json!(null), &json!(null)),
            "no cost, no charge"
        );
    })
    .await;
}

#[tokio::test]
async fn training_plan_caps_at_500_items() {
    with_fixture(|f| async move {
        sqlx::query(
            "insert into training_item (id, person_id, year, title, type, status) \
             select gen_random_uuid(), $1, 2026, 'Filler', 'course', 'planned' \
             from generate_series(1, 499)",
        )
        .bind(Uuid::parse_str(&f.pat).unwrap())
        .execute(f.module_pool())
        .await
        .unwrap();
        let free = item(json!({ "costCents": null }));
        assert_eq!(
            add(&f, &f.off, &f.current, free.clone()).await.0,
            StatusCode::CREATED
        );
        let full = add(&f, &f.off, &f.current, free).await;
        assert_eq!(
            code(&full),
            (StatusCode::CONFLICT, &json!("too_many_training_items"))
        );
        assert_eq!(
            full.1["message"],
            "This person's training plan holds the most items."
        );
    })
    .await;
}

#[tokio::test]
async fn training_charge_moves_only_to_a_team_of_yours() {
    with_fixture(|f| async move {
        let trained = train(&f, &f.off).await;
        let theirs = team(&f.off, &f.other, "Data").await;
        let refused = replace(
            &f,
            &f.current,
            &trained.item,
            item(json!({ "budgetTeamId": theirs })),
        );
        let refused = refused.await;
        assert_eq!(
            code(&refused),
            (StatusCode::NOT_FOUND, &json!("team_not_found"))
        );
        assert_eq!(refused.1["message"], "No such team of yours.");
        let mine = team(&f.off, &f.current, "Product").await;
        let moved = replace(
            &f,
            &f.current,
            &trained.item,
            item(json!({ "budgetTeamId": mine })),
        );
        let moved = moved.await;
        assert_eq!(moved.0, StatusCode::OK, "{}", moved.1);
        assert_eq!(moved.1["budgetTeamId"], json!(mine));
    })
    .await;
}

#[tokio::test]
async fn training_refuses_to_charge_another_managers_team() {
    with_fixture(|f| async move {
        let theirs = team(&f.off, &f.other, "Data").await;
        let refused = add(
            &f,
            &f.off,
            &f.current,
            item(json!({ "budgetTeamId": theirs })),
        )
        .await;
        assert_eq!(
            code(&refused),
            (StatusCode::NOT_FOUND, &json!("team_not_found"))
        );
    })
    .await;
}

#[tokio::test]
async fn training_refuses_an_unknown_skill_a_missing_item_and_a_year_out_of_range() {
    with_fixture(|f| async move {
        let trained = train(&f, &f.off).await;
        let unknown = json!({ "competencyId": Uuid::new_v4() });
        let skill = add(&f, &f.off, &f.current, item(unknown)).await;
        assert_eq!(
            code(&skill),
            (StatusCode::NOT_FOUND, &json!("competency_not_found"))
        );
        let unknown = Uuid::new_v4().to_string();
        let missing = replace(&f, &f.current, &unknown, item(json!({}))).await;
        assert_eq!(
            code(&missing),
            (StatusCode::NOT_FOUND, &json!("training_item_not_found"))
        );
        let year = read_budget(&f, &f.current, &trained.team, 1999).await;
        assert_eq!(
            code(&year),
            (StatusCode::BAD_REQUEST, &json!("invalid_year"))
        );
        assert_eq!(year.1["message"], "The year is out of range.");
        let route = format!("/teams/{}/budgets/soon", trained.team);
        let (status, body) = f
            .career(&f.off, &f.current, Method::GET, &route, None)
            .await;
        assert_eq!(
            (status, &body["message"]),
            (
                StatusCode::BAD_REQUEST,
                &json!("Validation failed (numeric string is expected)")
            ),
            "ParseIntPipe"
        );
        let pool = Some(json!({ "allocatedCents": -1 }));
        let route = budget(&trained.team, 2101);
        let (status, body) = f
            .career(&f.off, &f.current, Method::PUT, &route, pool)
            .await;
        assert_eq!(
            (status, &body["message"]),
            (
                StatusCode::BAD_REQUEST,
                &json!(["allocatedCents must not be less than 0"])
            ),
            "the body is checked before the year's range"
        );
    })
    .await;
}

#[tokio::test]
async fn training_body_answers_class_validator_messages() {
    with_fixture(|f| async move {
        let body = json!({
            "year": 1999,
            "title": "   ",
            "type": "talk",
            "whenText": null,
            "costCents": 1.5,
            "budgetTeamId": "nope",
            "status": "planned",
            "draft": null,
            "extra": 1,
        });
        let (status, answer) = add(&f, &f.off, &f.current, body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(
            answer["message"],
            json!([
                "property extra should not exist",
                "year must not be less than 2000",
                "title should not be empty",
                "type must be one of the following values: course, conference, mentoring, \
                 on_the_job",
                "whenText must be shorter than or equal to 100 characters",
                "whenText must be a string",
                "costCents must be an integer number",
                "budgetTeamId must be a UUID",
                "draft must be a boolean value",
            ])
        );
    })
    .await;
}

#[tokio::test]
async fn training_item_removal_answers_204_then_404() {
    with_fixture(|f| async move {
        let trained = train(&f, &f.off).await;
        let route = about_pat(&f, &format!("{}/{}", items(), trained.item));
        let removed = f
            .career(&f.off, &f.current, Method::DELETE, &route, None)
            .await;
        assert_eq!(removed.0, StatusCode::NO_CONTENT);
        let again = f
            .career(&f.off, &f.current, Method::DELETE, &route, None)
            .await;
        assert_eq!(
            code(&again),
            (StatusCode::NOT_FOUND, &json!("training_item_not_found"))
        );
    })
    .await;
}

#[tokio::test]
async fn training_items_follow_the_person_and_pools_stay_with_their_team() {
    with_fixture(|f| async move {
        let trained = train(&f, &f.off).await;
        hand_over(&f.off, &f.current, &f.pat, "other").await;
        let gone = f
            .career(
                &f.off,
                &f.current,
                Method::GET,
                &about_pat(&f, items()),
                None,
            )
            .await;
        assert_eq!(
            code(&gone),
            (StatusCode::NOT_FOUND, &json!("person_not_managed"))
        );
        // The item stays charged to the previous team; its wording is the new manager's to edit.
        let renamed = replace(
            &f,
            &f.other,
            &trained.item,
            item(json!({ "title": "Renamed" })),
        );
        let renamed = renamed.await;
        assert_eq!(renamed.0, StatusCode::OK, "{}", renamed.1);
        assert_eq!(
            (&renamed.1["budgetTeamId"], &renamed.1["title"]),
            (&json!(trained.team), &json!("Renamed"))
        );
        // The pool stays the team's: still current's to read, never the new manager's.
        let (_, totals) = read_budget(&f, &f.current, &trained.team, YEAR).await;
        assert_eq!(
            (&totals["spentCents"], &totals["plannedCents"]),
            (&json!(0), &json!(120_000))
        );
        let theirs = read_budget(&f, &f.other, &trained.team, YEAR).await;
        assert_eq!(
            code(&theirs),
            (StatusCode::NOT_FOUND, &json!("team_not_found"))
        );
    })
    .await;
}
