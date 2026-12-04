//! The GDPR slices of the career paths and the training plan through the core routes, with
//! career mounted in the test app: a manager's edit traces and a person's growth records in the
//! export; erasure removes the growth records and only the manager's name from the paths.

use std::collections::BTreeSet;

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::fixture::{Fixture, call, hand_over, person_of, with_fixture};
use crate::paths::{id_of, seed};

async fn export(f: &Fixture, person: &str) -> Value {
    let uri = format!("/api/people/{person}/export");
    let (status, exported) = call(&f.off, Method::GET, &uri, &f.current, None).await;
    assert_eq!(status, StatusCode::OK, "export: {exported}");
    exported["modules"]["career"].clone()
}

fn ids(rows: &Value) -> Vec<&str> {
    rows.as_array()
        .unwrap()
        .iter()
        .map(|row| row["id"].as_str().unwrap())
        .collect()
}

/// A placement, an assessment, a skill to grow and a training item for `person` on `seeded`'s
/// path.
async fn seed_growth(f: &Fixture, person: &str, path: &str, level: &str, competency: &str) {
    let pat = Uuid::parse_str(person).unwrap();
    let (path, level, competency) = (
        Uuid::parse_str(path).unwrap(),
        Uuid::parse_str(level).unwrap(),
        Uuid::parse_str(competency).unwrap(),
    );
    let db = f.module_pool();
    sqlx::query(
        "insert into career_placement (id, person_id, path_id, current_level_id, target_date) \
         values ($1, $2, $3, $4, '2027-06-30')",
    )
    .bind(Uuid::new_v4())
    .bind(pat)
    .bind(path)
    .bind(level)
    .execute(db)
    .await
    .unwrap();
    sqlx::query(
        "insert into assessment (id, person_id, competency_id, self_level, manager_level, \
         assessed_on) values ($1, $2, $3, 2, 3, '2026-11-02')",
    )
    .bind(Uuid::new_v4())
    .bind(pat)
    .bind(competency)
    .execute(db)
    .await
    .unwrap();
    sqlx::query(
        "insert into skill_to_grow (id, person_id, competency_id, now_level, target_level) \
         values ($1, $2, $3, 2, 4)",
    )
    .bind(Uuid::new_v4())
    .bind(pat)
    .bind(competency)
    .execute(db)
    .await
    .unwrap();
    sqlx::query(
        "insert into training_item (id, person_id, year, title, type, competency_id, \
         cost_cents, budget_team_id, status) values ($1, $2, 2026, 'Rust course', 'course', $3, \
         120000, $4, 'planned')",
    )
    .bind(Uuid::new_v4())
    .bind(pat)
    .bind(competency)
    // A team id with no foreign key: team budgets are not the person's, only the item is.
    .bind(Uuid::new_v4())
    .execute(db)
    .await
    .unwrap();
}

#[tokio::test]
async fn gdpr_export_lists_the_rows_a_manager_changed_last() {
    with_fixture(|f| async move {
        let seeded = seed(&f, &f.current_id).await;
        let [level, next_level] = &seeded.levels;
        let route = format!("/career-paths/{}/levels/{next_level}", seeded.path);
        let body = Some(json!({ "name": "Lead" }));
        let (status, _) = f
            .career(&f.off, &f.other, Method::PATCH, &route, body)
            .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "other renamed a level");
        let traces = export(&f, &f.current_id).await;
        assert_eq!(
            ids(&traces["levels"]),
            [level.as_str()],
            "levels: theirs only"
        );
        assert_eq!(ids(&traces["competencies"]).len(), 2, "both competencies");
        assert_eq!(
            (
                &traces["cells"][0]["levelId"],
                &traces["cells"][0]["description"]
            ),
            (&json!(level), &json!("Learns the codebase.")),
            "the cell"
        );
        // other's rename recorded other on the path itself.
        assert_eq!(traces["paths"], json!([]), "path last edited by other");
    })
    .await;
}

#[tokio::test]
async fn gdpr_export_lists_the_persons_growth_records() {
    with_fixture(|f| async move {
        let seeded = seed(&f, &f.current_id).await;
        let (level, competency) = (&seeded.levels[0], &seeded.competencies[0]);
        seed_growth(&f, &f.pat, &seeded.path, level, competency).await;
        let career = export(&f, &f.pat).await;
        assert_eq!(
            career["placement"],
            json!({
                "pathId": seeded.path,
                "currentLevelId": level,
                "targetLevelId": null,
                "targetDate": "2027-06-30",
            }),
            "placement"
        );
        assert_eq!(
            career["assessments"],
            json!([{ "competencyId": competency, "selfLevel": 2, "managerLevel": 3,
                     "assessedOn": "2026-11-02" }]),
            "assessments"
        );
        assert_eq!(
            career["skillsToGrow"],
            json!([{ "competencyId": competency, "nowLevel": 2, "targetLevel": 4,
                     "draft": false }]),
            "skills to grow"
        );
        let item = &career["trainingItems"][0];
        assert_eq!(
            (
                &item["title"],
                &item["costCents"],
                &item["whenText"],
                &item["status"]
            ),
            (
                &json!("Rust course"),
                &json!(120_000),
                &json!(""),
                &json!("planned")
            ),
            "training item"
        );
        let keys: BTreeSet<&str> = career
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        let expected = BTreeSet::from([
            "assessments",
            "cells",
            "competencies",
            "levels",
            "objectives",
            "oneOnOnes",
            "paths",
            "placement",
            "skillsToGrow",
            "trainingItems",
        ]);
        assert_eq!(keys, expected, "Nest's section keys");
    })
    .await;
}

#[tokio::test]
async fn gdpr_export_person_without_growth_records_has_empty_sections() {
    with_fixture(|f| async move {
        let career = export(&f, &f.pat).await;
        assert_eq!(
            (
                &career["placement"],
                &career["assessments"],
                &career["trainingItems"]
            ),
            (&Value::Null, &json!([]), &json!([])),
            "empty"
        );
    })
    .await;
}

#[tokio::test]
async fn gdpr_erase_person_removes_their_growth_records() {
    with_fixture(|f| async move {
        let seeded = seed(&f, &f.current_id).await;
        seed_growth(
            &f,
            &f.pat,
            &seeded.path,
            &seeded.levels[0],
            &seeded.competencies[0],
        )
        .await;
        // Sam's records, on another path, are not Pat's: they stay.
        let sam = person_of(&f.off, &f.current, "Sam").await;
        let kept = seed(&f, &f.current_id).await;
        seed_growth(&f, &sam, &kept.path, &kept.levels[0], &kept.competencies[0]).await;
        let app = f.erasing_app();
        let uri = format!("/api/people/{}", f.pat);
        let (status, body) = call(&app, Method::DELETE, &uri, &f.current, None).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "erased: {body}");
        let left = async |person: &str| -> i64 {
            sqlx::query_scalar(
                "select (select count(*) from module_career.career_placement where person_id = $1) \
                 + (select count(*) from module_career.assessment where person_id = $1) \
                 + (select count(*) from module_career.skill_to_grow where person_id = $1) \
                 + (select count(*) from module_career.training_item where person_id = $1)",
            )
            .bind(Uuid::parse_str(person).unwrap())
            .fetch_one(&f.pool)
            .await
            .unwrap()
        };
        assert_eq!(
            (left(&f.pat).await, left(&sam).await),
            (0, 4),
            "Pat's gone, Sam's kept"
        );
        // The path stays: it is no longer in use, so it can go now.
        let route = format!("/career-paths/{}", seeded.path);
        let (status, _) = f
            .career(&f.off, &f.current, Method::DELETE, &route, None)
            .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "path no longer in use");
    })
    .await;
}

#[tokio::test]
async fn gdpr_erase_manager_clears_their_name_and_keeps_the_paths() {
    with_fixture(|f| async move {
        let seeded = seed(&f, &f.current_id).await;
        // Rows other changed last keep their name.
        let other = id_of(&f, "other").await;
        seed(&f, &other).await;
        // A manager is erased once they manage no one.
        hand_over(&f.off, &f.current, &f.pat, "other").await;
        let app = f.erasing_app();
        let uri = format!("/api/people/{}", f.current_id);
        let (status, body) = call(&app, Method::DELETE, &uri, &f.current, None).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "manager erased: {body}");
        let (current, others, rows): (i64, i64, i64) = sqlx::query_as(
            "select count(*) filter (where edited_by = $1), count(*) filter (where edited_by = $2), \
             count(*) from ( \
             select edited_by from module_career.career_path \
             union all select edited_by from module_career.career_level \
             union all select edited_by from module_career.career_competency \
             union all select edited_by from module_career.career_expectation) traced",
        )
        .bind(Uuid::parse_str(&f.current_id).unwrap())
        .bind(Uuid::parse_str(&other).unwrap())
        .fetch_one(&f.pool)
        .await
        .unwrap();
        assert_eq!((current, others, rows), (0, 6, 12), "rows kept, only current's name gone");
        let route = format!("/career-paths/{}", seeded.path);
        let (status, read) = f.career(&app, &f.other, Method::GET, &route, None).await;
        assert_eq!(
            (status, &read["editedBy"]),
            (StatusCode::OK, &Value::Null),
            "still shared"
        );
    })
    .await;
}
