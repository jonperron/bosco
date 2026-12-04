//! The career growth routes (the placement, assessment and skill scenarios of
//! `apps/api/test/modules/career-training-plan.integration.test.ts`): a person's place on a
//! path, assessed levels and skills to grow, read and written by their current manager only,
//! following the person through a handover; stable codes and class-validator messages.

use axum::Router;
use axum::http::{Method, StatusCode};
use serde_json::{Value, json};

use crate::fixture::{Fixture, hand_over, with_fixture};
use crate::paths::{Seeded, seed};

/// `/people/{pat}{route}`.
pub fn about_pat(f: &Fixture, route: &str) -> String {
    format!("/people/{}{route}", f.pat)
}

/// `token` writes Pat's placement (second level), an assessment and a skill of the first
/// competency, through `app`.
pub async fn grow(f: &Fixture, app: &Router, token: &str, path: &Seeded) {
    let competency = &path.competencies[0];
    let writes = [
        (
            "/placement".to_owned(),
            json!({ "pathId": path.path, "currentLevelId": path.levels[1] }),
        ),
        (
            format!("/assessments/{competency}"),
            json!({ "selfLevel": 4, "managerLevel": 3, "assessedOn": "2026-11-30" }),
        ),
        (
            format!("/skills/{competency}"),
            json!({ "nowLevel": 3, "targetLevel": 4 }),
        ),
    ];
    for (route, body) in writes {
        let (status, answer) = f
            .career(app, token, Method::PUT, &about_pat(f, &route), Some(body))
            .await;
        assert_eq!(status, StatusCode::OK, "{route}: {answer}");
    }
}

async fn get(f: &Fixture, token: &str, route: &str) -> (StatusCode, Value) {
    f.career(&f.off, token, Method::GET, &about_pat(f, route), None)
        .await
}

async fn put(f: &Fixture, route: &str, body: Value) -> (StatusCode, Value) {
    let route = about_pat(f, route);
    f.career(&f.off, &f.current, Method::PUT, &route, Some(body))
        .await
}

async fn delete(f: &Fixture, route: &str) -> (StatusCode, Value) {
    let route = about_pat(f, route);
    f.career(&f.off, &f.current, Method::DELETE, &route, None)
        .await
}

fn code(answer: &(StatusCode, Value)) -> (StatusCode, &Value) {
    (answer.0, &answer.1["code"])
}

#[tokio::test]
async fn growth_reads_back_what_was_written() {
    with_fixture(|f| async move {
        let path = seed(&f, &f.current_id).await;
        grow(&f, &f.off, &f.current, &path).await;
        let competency = &path.competencies[0];
        assert_eq!(
            get(&f, &f.current, "/placement").await,
            (
                StatusCode::OK,
                json!({
                    "pathId": path.path,
                    "currentLevelId": path.levels[1],
                    "targetLevelId": null,
                    "targetDate": null,
                })
            ),
            "placement"
        );
        assert_eq!(
            get(&f, &f.current, "/assessments").await,
            (
                StatusCode::OK,
                json!([{
                    "competencyId": competency,
                    "selfLevel": 4,
                    "managerLevel": 3,
                    "assessedOn": "2026-11-30",
                }])
            ),
            "assessments"
        );
        assert_eq!(
            get(&f, &f.current, "/skills").await,
            (
                StatusCode::OK,
                json!([{ "competencyId": competency, "nowLevel": 3, "targetLevel": 4, "draft": false }])
            ),
            "skills"
        );
    })
    .await;
}

#[tokio::test]
async fn growth_lists_are_empty_and_placement_missing_before_any_write() {
    with_fixture(|f| async move {
        assert_eq!(
            get(&f, &f.current, "/assessments").await,
            (StatusCode::OK, json!([]))
        );
        assert_eq!(
            get(&f, &f.current, "/skills").await,
            (StatusCode::OK, json!([]))
        );
        let placement = get(&f, &f.current, "/placement").await;
        assert_eq!(
            placement.1,
            json!({
                "statusCode": 404,
                "code": "placement_not_found",
                "message": "This person is not on a career path yet.",
            }),
            "no placement"
        );
    })
    .await;
}

#[tokio::test]
async fn growth_put_replaces_the_row_and_echoes_it() {
    with_fixture(|f| async move {
        let path = seed(&f, &f.current_id).await;
        grow(&f, &f.off, &f.current, &path).await;
        let goal = json!({
            "pathId": path.path,
            "currentLevelId": path.levels[0],
            "targetLevelId": path.levels[1],
            "targetDate": "2027-06-30",
        });
        assert_eq!(
            put(&f, "/placement", goal.clone()).await,
            (StatusCode::OK, goal.clone())
        );
        assert_eq!(get(&f, &f.current, "/placement").await.1, goal, "replaced");
        let competency = &path.competencies[0];
        let assessed = json!({ "selfLevel": 2, "managerLevel": 5, "assessedOn": "2026-12-01" });
        let (status, answer) = put(&f, &format!("/assessments/{competency}"), assessed).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        assert_eq!(answer["managerLevel"], json!(5), "echoed");
        let skill = json!({ "nowLevel": 1, "targetLevel": 2, "draft": true });
        let (status, answer) = put(&f, &format!("/skills/{competency}"), skill).await;
        assert_eq!(
            (status, answer),
            (
                StatusCode::OK,
                json!({ "competencyId": competency, "nowLevel": 1, "targetLevel": 2, "draft": true })
            )
        );
        let (_, assessments) = get(&f, &f.current, "/assessments").await;
        let (_, skills) = get(&f, &f.current, "/skills").await;
        assert_eq!(assessments.as_array().unwrap().len(), 1, "one per competency");
        assert_eq!(assessments[0]["assessedOn"], json!("2026-12-01"), "replaced");
        assert_eq!(skills.as_array().unwrap().len(), 1, "one per competency");
    })
    .await;
}

#[tokio::test]
async fn growth_lists_order_by_competency_id() {
    with_fixture(|f| async move {
        let path = seed(&f, &f.current_id).await;
        let mut sorted = path.competencies.clone();
        sorted.sort();
        for competency in sorted.iter().rev() {
            let body = json!({ "nowLevel": 2, "targetLevel": 3 });
            assert_eq!(
                put(&f, &format!("/skills/{competency}"), body).await.0,
                StatusCode::OK
            );
            let body = json!({ "selfLevel": 2, "managerLevel": 2, "assessedOn": "2026-11-30" });
            let route = format!("/assessments/{competency}");
            assert_eq!(put(&f, &route, body).await.0, StatusCode::OK);
        }
        for route in ["/skills", "/assessments"] {
            let (_, rows) = get(&f, &f.current, route).await;
            let ids: Vec<&str> = rows
                .as_array()
                .unwrap()
                .iter()
                .map(|row| row["competencyId"].as_str().unwrap())
                .collect();
            assert_eq!(ids, sorted, "{route} by competency id");
        }
    })
    .await;
}

#[tokio::test]
async fn growth_placement_refuses_a_level_of_another_path_or_an_unknown_path() {
    with_fixture(|f| async move {
        let (path, elsewhere) = (seed(&f, &f.current_id).await, seed(&f, &f.current_id).await);
        let foreign_target = json!({
            "pathId": path.path,
            "currentLevelId": path.levels[0],
            "targetLevelId": elsewhere.levels[1],
        });
        let foreign_current = json!({ "pathId": path.path, "currentLevelId": elsewhere.levels[0] });
        let unknown_path =
            json!({ "pathId": uuid::Uuid::new_v4(), "currentLevelId": path.levels[0] });
        for (name, body, expected) in [
            ("foreign target", foreign_target, "level_not_found"),
            ("foreign current", foreign_current, "level_not_found"),
            ("unknown path", unknown_path, "path_not_found"),
        ] {
            let answer = put(&f, "/placement", body).await;
            assert_eq!(
                code(&answer),
                (StatusCode::NOT_FOUND, &json!(expected)),
                "{name}"
            );
        }
        assert_eq!(
            get(&f, &f.current, "/placement").await.0,
            StatusCode::NOT_FOUND,
            "none"
        );
    })
    .await;
}

#[tokio::test]
async fn growth_unknown_competency_answers_competency_not_found() {
    with_fixture(|f| async move {
        let unknown = uuid::Uuid::new_v4();
        let assessed = json!({ "selfLevel": 2, "managerLevel": 2, "assessedOn": "2026-11-30" });
        let skill = json!({ "nowLevel": 1, "targetLevel": 2 });
        for (route, body) in [("assessments", assessed), ("skills", skill)] {
            let answer = put(&f, &format!("/{route}/{unknown}"), body).await;
            assert_eq!(
                code(&answer),
                (StatusCode::NOT_FOUND, &json!("competency_not_found")),
                "{route}"
            );
        }
    })
    .await;
}

#[tokio::test]
async fn growth_deletes_remove_the_row_then_answer_not_found() {
    with_fixture(|f| async move {
        let path = seed(&f, &f.current_id).await;
        grow(&f, &f.off, &f.current, &path).await;
        let competency = &path.competencies[0];
        for (route, missing) in [
            ("/placement".to_owned(), "placement_not_found"),
            (format!("/assessments/{competency}"), "assessment_not_found"),
            (format!("/skills/{competency}"), "skill_not_found"),
        ] {
            assert_eq!(
                delete(&f, &route).await.0,
                StatusCode::NO_CONTENT,
                "{route}"
            );
            let again = delete(&f, &route).await;
            assert_eq!(
                code(&again),
                (StatusCode::NOT_FOUND, &json!(missing)),
                "{route}"
            );
        }
        assert_eq!(get(&f, &f.current, "/assessments").await.1, json!([]));
        assert_eq!(get(&f, &f.current, "/skills").await.1, json!([]));
        // Nobody uses the path any more: it goes.
        let route = format!("/career-paths/{}", path.path);
        let (status, _) = f
            .career(&f.off, &f.current, Method::DELETE, &route, None)
            .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "path removed");
    })
    .await;
}

#[tokio::test]
async fn growth_rows_keep_their_path_level_and_competency_in_use() {
    with_fixture(|f| async move {
        let path = seed(&f, &f.current_id).await;
        grow(&f, &f.off, &f.current, &path).await;
        let base = format!("/career-paths/{}", path.path);
        for (route, expected) in [
            (format!("{base}/levels/{}", path.levels[1]), "level_in_use"),
            (
                format!("{base}/competencies/{}", path.competencies[0]),
                "competency_in_use",
            ),
            (base.clone(), "path_in_use"),
        ] {
            let answer = f
                .career(&f.off, &f.current, Method::DELETE, &route, None)
                .await;
            assert_eq!(
                code(&answer),
                (StatusCode::CONFLICT, &json!(expected)),
                "{route}"
            );
        }
    })
    .await;
}

#[tokio::test]
async fn growth_records_follow_the_person_to_their_new_manager() {
    with_fixture(|f| async move {
        let path = seed(&f, &f.current_id).await;
        grow(&f, &f.off, &f.current, &path).await;
        hand_over(&f.off, &f.current, &f.pat, "other").await;
        assert_eq!(
            get(&f, &f.other, "/placement").await.0,
            StatusCode::OK,
            "placement"
        );
        assert_eq!(
            get(&f, &f.other, "/assessments")
                .await
                .1
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            get(&f, &f.other, "/skills")
                .await
                .1
                .as_array()
                .unwrap()
                .len(),
            1
        );
        let gone = get(&f, &f.current, "/placement").await;
        assert_eq!(
            code(&gone),
            (StatusCode::NOT_FOUND, &json!("person_not_managed"))
        );
    })
    .await;
}

fn messages(answer: &(StatusCode, Value)) -> (StatusCode, Value) {
    (answer.0, answer.1["message"].clone())
}

#[tokio::test]
async fn growth_invalid_bodies_answer_class_validator_messages() {
    with_fixture(|f| async move {
        let path = seed(&f, &f.current_id).await;
        let competency = &path.competencies[0];
        let assessment = format!("/assessments/{competency}");
        let skill = format!("/skills/{competency}");
        let cases = [
            (
                "/placement",
                json!({}),
                json!(["pathId must be a UUID", "currentLevelId must be a UUID"]),
            ),
            (
                // validator.js' `all` form: version 1 to 8 only.
                "/placement",
                json!({
                    "pathId": path.path,
                    "currentLevelId": "00000000-0000-0000-0000-000000000001",
                    "targetLevelId": "nope",
                    "targetDate": "2027-02-30",
                }),
                json!([
                    "currentLevelId must be a UUID",
                    "targetLevelId must be a UUID",
                    "targetDate must be a valid ISO 8601 date string",
                ]),
            ),
            (
                assessment.as_str(),
                json!({ "selfLevel": 6, "managerLevel": 0, "assessedOn": "30/11/2026" }),
                json!([
                    "selfLevel must not be greater than 5",
                    "managerLevel must not be less than 1",
                    "assessedOn must be a valid ISO 8601 date string",
                    "assessedOn must match /^\\d{4}-\\d{2}-\\d{2}$/ regular expression",
                ]),
            ),
            (
                skill.as_str(),
                json!({ "nowLevel": 2.5, "targetLevel": 3, "draft": null, "extra": 1 }),
                json!([
                    "property extra should not exist",
                    "nowLevel must be an integer number",
                    "draft must be a boolean value",
                ]),
            ),
        ];
        for (route, body, expected) in cases {
            let answer = put(&f, route, body).await;
            assert_eq!(
                messages(&answer),
                (StatusCode::BAD_REQUEST, expected),
                "{route}"
            );
        }
        let bad_id = put(
            &f,
            "/skills/not-a-uuid",
            json!({ "nowLevel": 1, "targetLevel": 2 }),
        )
        .await;
        assert_eq!(
            messages(&bad_id),
            (
                StatusCode::BAD_REQUEST,
                json!("Validation failed (uuid is expected)")
            )
        );
        assert_eq!(
            get(&f, &f.current, "/skills").await.1,
            json!([]),
            "nothing written"
        );
    })
    .await;
}
