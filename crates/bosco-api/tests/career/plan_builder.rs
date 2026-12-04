//! The career plan builder (`apps/api/test/modules/career-plan-builder.integration.test.ts`):
//! the gap is computed server-side from the assessments and the path's expectations; a save
//! writes the placement, draft skills and training items and one encrypted agenda item to the
//! person's current or next 1:1, in one transaction: a refused save writes nothing.

use axum::Router;
use axum::http::{Method, StatusCode};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::fixture::{Fixture, hand_over, with_fixture};
use crate::growth::about_pat;
use crate::training::team;

pub const AGENDA: &str = "Agree the growth plan";
const TARGET_DATE: &str = "2027-06-30";

/// A path with two levels and three competencies: A and B assessed, C not.
pub struct PlanPath {
    pub path: String,
    pub levels: [String; 2],
    pub a: String,
    pub b: String,
    pub c: String,
}

async fn created(f: &Fixture, route: &str, body: Value) -> String {
    let (status, answer) = f
        .career(&f.off, &f.current, Method::POST, route, Some(body))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{route}: {answer}");
    answer["id"].as_str().unwrap().to_owned()
}

pub async fn put_ok(f: &Fixture, route: &str, body: Value) {
    let (status, answer) = f
        .career(&f.off, &f.current, Method::PUT, route, Some(body))
        .await;
    assert_eq!(status, StatusCode::OK, "{route}: {answer}");
}

/// The path, its expectations at the target level, and Pat's assessments of A and B, by current.
pub async fn create_path(f: &Fixture) -> PlanPath {
    let path = created(f, "/career-paths", json!({ "name": "Engineering" })).await;
    let levels_route = format!("/career-paths/{path}/levels");
    let junior = created(f, &levels_route, json!({ "name": "Jr" })).await;
    let senior = created(f, &levels_route, json!({ "name": "Sr" })).await;
    let mut ids = Vec::new();
    for name in ["System design", "Testing", "Mentoring"] {
        let route = format!("/career-paths/{path}/competencies");
        ids.push(created(f, &route, json!({ "name": name })).await);
    }
    for (competency, expected) in ids.iter().zip([4, 3, 4]) {
        let cell = format!("/career-paths/{path}/cells/{senior}/{competency}");
        put_ok(
            f,
            &cell,
            json!({ "expectedLevel": expected, "description": "" }),
        )
        .await;
    }
    for (competency, own, theirs) in [(&ids[0], 2, 3), (&ids[1], 3, 3)] {
        let route = about_pat(f, &format!("/assessments/{competency}"));
        let body = json!({ "selfLevel": own, "managerLevel": theirs, "assessedOn": "2026-11-30" });
        put_ok(f, &route, body).await;
    }
    PlanPath {
        path,
        levels: [junior, senior],
        a: ids[0].clone(),
        b: ids[1].clone(),
        c: ids[2].clone(),
    }
}

pub fn gap_route(f: &Fixture, career: &PlanPath, path: &str) -> String {
    let query = format!(
        "pathId={path}&currentLevelId={}&targetLevelId={}",
        career.levels[0], career.levels[1]
    );
    about_pat(f, &format!("/plan-builder/gap?{query}"))
}

/// The Nest test's plan, with `fields` over it (null removes a field).
pub fn plan(career: &PlanPath, fields: Value) -> Value {
    let mut plan = json!({
        "pathId": career.path,
        "currentLevelId": career.levels[0],
        "targetLevelId": career.levels[1],
        "targetDate": TARGET_DATE,
        "competencyIds": [career.a],
        "trainingItems": [
            { "year": 2026, "title": "Architecture course", "type": "course", "status": "planned" }
        ],
        "agendaText": AGENDA,
    });
    for (name, value) in fields.as_object().unwrap() {
        plan[name] = value.clone();
    }
    plan
}

pub async fn save(f: &Fixture, app: &Router, token: &str, body: Value) -> (StatusCode, Value) {
    let route = about_pat(f, "/plan-builder");
    f.career(app, token, Method::POST, &route, Some(body)).await
}

async fn get(f: &Fixture, route: &str) -> Value {
    f.career(&f.off, &f.current, Method::GET, route, None)
        .await
        .1
}

async fn agenda_of(f: &Fixture, id: &str) -> Value {
    let (status, read) = f
        .career(
            &f.off,
            &f.current,
            Method::GET,
            &format!("/one-on-ones/{id}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "read: {read}");
    read["agenda"].clone()
}

/// No placement, skill, training item or 1:1 about Pat.
pub async fn nothing_written(f: &Fixture) {
    assert_eq!(
        get(f, &about_pat(f, "/placement")).await["code"],
        "placement_not_found",
        "no placement"
    );
    for route in ["/skills", "/training-items", "/one-on-ones"] {
        assert_eq!(
            get(f, &about_pat(f, route)).await,
            json!([]),
            "nothing in {route}"
        );
    }
}

pub fn code(answer: &(StatusCode, Value)) -> (StatusCode, &Value) {
    (answer.0, &answer.1["code"])
}

#[tokio::test]
async fn plan_builder_computes_the_gap_from_the_assessments_and_the_target() {
    with_fixture(|f| async move {
        let career = create_path(&f).await;
        let (status, gap) = f
            .career(
                &f.off,
                &f.current,
                Method::GET,
                &gap_route(&f, &career, &career.path),
                None,
            )
            .await;
        assert_eq!(status, StatusCode::OK, "gap: {gap}");
        let row = |id: &str, name: &str, own: Value, theirs: Value, on: Value, gap: Value| {
            json!({
                "competencyId": id, "name": name, "selfLevel": own, "managerLevel": theirs,
                "assessedOn": on, "expectedLevel": 4 - i64::from(name == "Testing"), "gap": gap,
                "talkItThrough": name == "System design",
            })
        };
        let day = json!("2026-11-30");
        assert_eq!(
            gap,
            json!({
                "pathId": career.path,
                "currentLevelId": career.levels[0],
                "targetLevelId": career.levels[1],
                "rows": [
                    row(&career.a, "System design", json!(2), json!(3), day.clone(), json!(2)),
                    row(&career.b, "Testing", json!(3), json!(3), day, json!(0)),
                    // Not assessed: no gap, so it cannot be picked until it is.
                    row(&career.c, "Mentoring", Value::Null, Value::Null, Value::Null, Value::Null),
                ],
            }),
            "gap rows"
        );
    })
    .await;
}

#[tokio::test]
async fn plan_builder_refuses_levels_of_another_path() {
    with_fixture(|f| async move {
        let career = create_path(&f).await;
        let other = created(&f, "/career-paths", json!({ "name": "Design" })).await;
        let route = gap_route(&f, &career, &other);
        let answer = f
            .career(&f.off, &f.current, Method::GET, &route, None)
            .await;
        assert_eq!(
            code(&answer),
            (StatusCode::NOT_FOUND, &json!("level_not_found")),
            "{}",
            answer.1
        );
    })
    .await;
}

#[tokio::test]
async fn plan_builder_saves_drafts_and_one_agenda_item_to_a_new_one_on_one() {
    with_fixture(|f| async move {
        let career = create_path(&f).await;
        let (status, saved) = save(&f, &f.off, &f.current, plan(&career, json!({}))).await;
        assert_eq!(status, StatusCode::CREATED, "saved: {saved}");
        let skills =
            json!([{ "competencyId": career.a, "nowLevel": 2, "targetLevel": 4, "draft": true }]);
        assert_eq!(saved["skills"], skills, "answered skills");
        assert_eq!(
            get(&f, &about_pat(&f, "/skills")).await,
            skills,
            "stored skills"
        );
        let items = get(&f, &about_pat(&f, "/training-items")).await;
        assert_eq!(items.as_array().unwrap().len(), 1, "one item: {items}");
        assert_eq!(
            (&items[0]["title"], &items[0]["draft"], &items[0]["status"]),
            (
                &json!("Architecture course"),
                &json!(true),
                &json!("planned")
            ),
            "draft item"
        );
        let one = saved["oneOnOneId"].as_str().unwrap();
        // The agenda text decrypts through the 1:1 read route.
        assert_eq!(
            agenda_of(&f, one).await,
            json!([{ "id": saved["agendaItemId"], "text": AGENDA, "source": "plan_builder" }]),
            "agenda"
        );
        assert_eq!(
            get(&f, &about_pat(&f, "/placement")).await,
            json!({
                "pathId": career.path,
                "currentLevelId": career.levels[0],
                "targetLevelId": career.levels[1],
                "targetDate": TARGET_DATE,
            }),
            "placement"
        );
        // A second save the same day goes to the same 1:1 (today's counts as the next one).
        let again = plan(&career, json!({ "trainingItems": [] }));
        let (status, again) = save(&f, &f.off, &f.current, again).await;
        assert_eq!(status, StatusCode::CREATED, "again: {again}");
        assert_eq!(again["oneOnOneId"], json!(one), "same 1:1");
        assert_eq!(
            agenda_of(&f, one).await.as_array().unwrap().len(),
            2,
            "two items"
        );
        let ones = get(&f, &about_pat(&f, "/one-on-ones")).await;
        assert_eq!(ones.as_array().unwrap().len(), 1, "one 1:1");
    })
    .await;
}

#[tokio::test]
async fn plan_builder_replaces_the_placement_with_the_one_submitted() {
    with_fixture(|f| async move {
        let career = create_path(&f).await;
        let placed = json!({
            "pathId": career.path, "currentLevelId": career.levels[1],
            "targetLevelId": null, "targetDate": "2030-01-01",
        });
        put_ok(&f, &about_pat(&f, "/placement"), placed).await;
        let body = plan(&career, json!({ "targetDate": null }));
        let (status, saved) = save(&f, &f.off, &f.current, body).await;
        assert_eq!(status, StatusCode::CREATED, "saved: {saved}");
        assert_eq!(
            get(&f, &about_pat(&f, "/placement")).await,
            json!({
                "pathId": career.path,
                "currentLevelId": career.levels[0],
                "targetLevelId": career.levels[1],
                "targetDate": null,
            }),
            "placement replaced"
        );
    })
    .await;
}

#[tokio::test]
async fn plan_builder_refuses_a_plan_without_a_target_date_and_writes_nothing() {
    with_fixture(|f| async move {
        let career = create_path(&f).await;
        let mut body = plan(&career, json!({}));
        body.as_object_mut().unwrap().remove("targetDate");
        let (status, answer) = save(&f, &f.off, &f.current, body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "refused: {answer}");
        nothing_written(&f).await;
    })
    .await;
}

#[tokio::test]
async fn plan_builder_refuses_a_target_date_that_is_not_a_day_and_writes_nothing() {
    with_fixture(|f| async move {
        let career = create_path(&f).await;
        let body = plan(&career, json!({ "targetDate": "2027-06-30T00:00:00Z" }));
        let (status, answer) = save(&f, &f.off, &f.current, body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "refused: {answer}");
        nothing_written(&f).await;
    })
    .await;
}

#[tokio::test]
async fn plan_builder_adds_the_agenda_item_to_the_next_scheduled_one_on_one() {
    with_fixture(|f| async move {
        let career = create_path(&f).await;
        let mut ids = Vec::new();
        for at in ["2099-03-01T09:00:00.000Z", "2099-01-01T09:00:00.000Z"] {
            let route = about_pat(&f, "/one-on-ones");
            ids.push(created(&f, &route, json!({ "scheduledAt": at })).await);
        }
        let (status, saved) = save(&f, &f.off, &f.current, plan(&career, json!({}))).await;
        assert_eq!(status, StatusCode::CREATED, "saved: {saved}");
        assert_eq!(saved["oneOnOneId"], json!(ids[1]), "the earliest one");
        assert_eq!(
            agenda_of(&f, &ids[0]).await,
            json!([]),
            "later 1:1 untouched"
        );
        assert_eq!(
            agenda_of(&f, &ids[1]).await,
            json!([{ "id": saved["agendaItemId"], "text": AGENDA, "source": "plan_builder" }]),
            "next 1:1"
        );
    })
    .await;
}

#[tokio::test]
async fn plan_builder_takes_uppercase_ids_and_counts_a_cased_repeat_as_a_duplicate() {
    with_fixture(|f| async move {
        let career = create_path(&f).await;
        let upper = career.a.to_uppercase();
        let body = plan(&career, json!({ "competencyIds": [upper] }));
        let (status, saved) = save(&f, &f.off, &f.current, body).await;
        assert_eq!(status, StatusCode::CREATED, "saved: {saved}");
        let skills = get(&f, &about_pat(&f, "/skills")).await;
        assert_eq!(skills.as_array().unwrap().len(), 1, "one skill: {skills}");
        let body = plan(&career, json!({ "competencyIds": [career.a, upper] }));
        let (status, answer) = save(&f, &f.off, &f.current, body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "duplicate: {answer}");
    })
    .await;
}

#[tokio::test]
async fn plan_builder_reports_an_unpickable_competency_before_a_missing_key() {
    with_fixture(|f| async move {
        let career = create_path(&f).await;
        hand_over(&f.off, &f.current, &f.pat, "keyless").await;
        let body = plan(&career, json!({ "competencyIds": [career.b] }));
        let answer = save(&f, &f.off, &f.keyless, body).await;
        assert_eq!(
            code(&answer),
            (StatusCode::CONFLICT, &json!("skill_not_pickable")),
            "{}",
            answer.1
        );
    })
    .await;
}

async fn refuses_the_pick(pick: fn(&PlanPath) -> String) {
    with_fixture(move |f| async move {
        let career = create_path(&f).await;
        let body = plan(&career, json!({ "competencyIds": [pick(&career)] }));
        let answer = save(&f, &f.off, &f.current, body).await;
        assert_eq!(
            code(&answer),
            (StatusCode::CONFLICT, &json!("skill_not_pickable")),
            "{}",
            answer.1
        );
        nothing_written(&f).await;
    })
    .await;
}

#[tokio::test]
async fn plan_builder_refuses_a_row_with_no_gap_and_writes_nothing() {
    refuses_the_pick(|career| career.b.clone()).await;
}

#[tokio::test]
async fn plan_builder_refuses_a_row_with_no_assessment_and_writes_nothing() {
    refuses_the_pick(|career| career.c.clone()).await;
}

#[tokio::test]
async fn plan_builder_refuses_a_competency_of_no_path_and_writes_nothing() {
    refuses_the_pick(|_| Uuid::new_v4().to_string()).await;
}

#[tokio::test]
async fn plan_builder_refuses_an_item_charged_to_another_managers_team() {
    with_fixture(|f| async move {
        let career = create_path(&f).await;
        let elsewhere = team(&f.off, &f.other, "Elsewhere").await;
        let charged = json!({
            "year": 2026, "title": "Conference", "type": "conference", "status": "planned",
            "costCents": 50_000, "budgetTeamId": elsewhere,
        });
        let body = plan(&career, json!({ "trainingItems": [charged] }));
        let answer = save(&f, &f.off, &f.current, body).await;
        assert_eq!(
            code(&answer),
            (StatusCode::NOT_FOUND, &json!("team_not_found")),
            "{}",
            answer.1
        );
        nothing_written(&f).await;
    })
    .await;
}

#[tokio::test]
async fn plan_builder_saves_a_confirmed_skill_picked_again_as_a_draft() {
    with_fixture(|f| async move {
        let career = create_path(&f).await;
        let skill = about_pat(&f, &format!("/skills/{}", career.a));
        put_ok(
            &f,
            &skill,
            json!({ "nowLevel": 1, "targetLevel": 2, "draft": false }),
        )
        .await;
        let (status, saved) = save(&f, &f.off, &f.current, plan(&career, json!({}))).await;
        assert_eq!(status, StatusCode::CREATED, "saved: {saved}");
        assert_eq!(
            get(&f, &about_pat(&f, "/skills")).await,
            json!([{ "competencyId": career.a, "nowLevel": 2, "targetLevel": 4, "draft": true }]),
            "draft with the plan's levels"
        );
    })
    .await;
}

#[tokio::test]
async fn plan_builder_refuses_more_than_four_picks() {
    with_fixture(|f| async move {
        let career = create_path(&f).await;
        let (one, two) = (Uuid::new_v4().to_string(), Uuid::new_v4().to_string());
        let ids = json!([career.a, career.b, career.c, one, two]);
        let body = plan(&career, json!({ "competencyIds": ids }));
        let (status, answer) = save(&f, &f.off, &f.current, body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "refused: {answer}");
        nothing_written(&f).await;
    })
    .await;
}

#[tokio::test]
async fn plan_builder_refuses_without_an_encryption_key_and_writes_nothing() {
    with_fixture(|f| async move {
        let career = create_path(&f).await;
        hand_over(&f.off, &f.current, &f.pat, "keyless").await;
        let answer = save(&f, &f.off, &f.keyless, plan(&career, json!({}))).await;
        assert_eq!(
            code(&answer),
            (StatusCode::CONFLICT, &json!("no_manager_key")),
            "{}",
            answer.1
        );
        // Read as the module role: current no longer manages Pat.
        let written: i64 = sqlx::query_scalar(
            "select (select count(*) from module_career.career_placement where person_id = $1) \
             + (select count(*) from module_career.skill_to_grow where person_id = $1) \
             + (select count(*) from module_career.training_item where person_id = $1) \
             + (select count(*) from module_career.one_on_one where person_id = $1)",
        )
        .bind(Uuid::parse_str(&f.pat).unwrap())
        .fetch_one(&f.pool)
        .await
        .unwrap();
        assert_eq!(written, 0, "nothing written");
    })
    .await;
}

#[tokio::test]
async fn plan_builder_writes_nothing_when_the_agenda_of_the_next_one_on_one_is_full() {
    with_fixture(|f| async move {
        let career = create_path(&f).await;
        let route = about_pat(&f, "/one-on-ones");
        let one = created(
            &f,
            &route,
            json!({ "scheduledAt": "2099-01-01T09:00:00.000Z" }),
        )
        .await;
        // Filled past the write limit's reach: the rows need not open, only count.
        sqlx::query(
            "insert into module_career.one_on_one_agenda_item (id, one_on_one_id, position, text) \
             select gen_random_uuid(), $1::uuid, g, '\\x00' from generate_series(0, 99) as g",
        )
        .bind(&one)
        .execute(&f.pool)
        .await
        .unwrap();
        let answer = save(&f, &f.off, &f.current, plan(&career, json!({}))).await;
        assert_eq!(
            code(&answer),
            (StatusCode::CONFLICT, &json!("too_many_items")),
            "{}",
            answer.1
        );
        let rows: i64 = sqlx::query_scalar(
            "select count(*) from module_career.one_on_one_agenda_item \
             where one_on_one_id = $1::uuid",
        )
        .bind(&one)
        .fetch_one(&f.pool)
        .await
        .unwrap();
        assert_eq!(rows, 100, "agenda unchanged");
        assert_eq!(
            get(&f, &about_pat(&f, "/placement")).await["code"],
            "placement_not_found",
            "no placement"
        );
        for route in ["/skills", "/training-items"] {
            assert_eq!(
                get(&f, &about_pat(&f, route)).await,
                json!([]),
                "nothing in {route}"
            );
        }
    })
    .await;
}
