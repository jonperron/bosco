//! The career path routes (port of `apps/api/test/modules/career-paths.integration.test.ts`):
//! shared paths every manager edits, the trace of who changed what, stable codes, the path lock
//! and the write limit.

use axum::http::{Method, StatusCode};
use bosco_api::session::WRITE_LIMIT;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::fixture::{BASE, Fixture, call_with_headers, with_fixture};

/// A path seeded straight into the module schema: two levels, two competencies, one cell.
pub struct Seeded {
    pub path: String,
    pub levels: [String; 2],
    pub competencies: [String; 2],
}

/// The person id of a fixture manager, by the name `manager` signed in with.
pub async fn id_of(f: &Fixture, name: &str) -> String {
    let id: Uuid = sqlx::query_scalar("select person_id from core.account where email = $1")
        .bind(format!("{name}@example.test"))
        .fetch_one(&f.pool)
        .await
        .unwrap();
    id.to_string()
}

/// Seeds a path edited by `editor` (a person id), as the module role writes it.
pub async fn seed(f: &Fixture, editor: &str) -> Seeded {
    let by = Uuid::parse_str(editor).unwrap();
    let path = Uuid::new_v4();
    let levels = [Uuid::new_v4(), Uuid::new_v4()];
    let competencies = [Uuid::new_v4(), Uuid::new_v4()];
    let db = f.module_pool();
    sqlx::query(
        "insert into career_path (id, name, edited_by, edited_at) \
         values ($1, 'Seeded path', $2, now())",
    )
    .bind(path)
    .bind(by)
    .execute(db)
    .await
    .unwrap();
    for (position, id) in (0_i32..).zip(levels) {
        sqlx::query(
            "insert into career_level (id, path_id, position, name, edited_by, edited_at) \
             values ($1, $2, $3, $4, $5, now())",
        )
        .bind(id)
        .bind(path)
        .bind(position)
        .bind(format!("Level {position}"))
        .bind(by)
        .execute(db)
        .await
        .unwrap();
    }
    for (position, id) in (0_i32..).zip(competencies) {
        sqlx::query(
            "insert into career_competency (id, path_id, position, name, hint, edited_by, \
             edited_at) values ($1, $2, $3, $4, '', $5, now())",
        )
        .bind(id)
        .bind(path)
        .bind(position)
        .bind(format!("Competency {position}"))
        .bind(by)
        .execute(db)
        .await
        .unwrap();
    }
    sqlx::query(
        "insert into career_expectation (id, level_id, competency_id, expected_level, \
         description, edited_by, edited_at) values ($1, $2, $3, 2, 'Learns the codebase.', $4, \
         now())",
    )
    .bind(Uuid::new_v4())
    .bind(levels[0])
    .bind(competencies[0])
    .bind(by)
    .execute(db)
    .await
    .unwrap();
    Seeded {
        path: path.to_string(),
        levels: levels.map(|id| id.to_string()),
        competencies: competencies.map(|id| id.to_string()),
    }
}

async fn detail(f: &Fixture, path: &str) -> Value {
    let route = format!("/career-paths/{path}");
    let (status, read) = f
        .career(&f.off, &f.current, Method::GET, &route, None)
        .await;
    assert_eq!(status, StatusCode::OK, "path read: {read}");
    read
}

fn ids(rows: &Value) -> Vec<&str> {
    rows.as_array()
        .unwrap()
        .iter()
        .map(|row| row["id"].as_str().unwrap())
        .collect()
}

#[tokio::test]
async fn paths_build_reads_the_matrix_back_in_order() {
    with_fixture(|f| async move {
        let post = |route: String, body: Value| {
            let f = &f;
            async move {
                f.career(&f.off, &f.current, Method::POST, &route, Some(body))
                    .await
            }
        };
        let (status, created) = post("/career-paths".into(), json!({ "name": "  Eng  " })).await;
        assert_eq!(status, StatusCode::CREATED, "created: {created}");
        assert_eq!(created["name"], "Eng", "trimmed");
        assert_eq!(created["editedBy"], json!(f.current_id), "traced");
        let path = created["id"].as_str().unwrap().to_owned();
        let mut levels = Vec::new();
        for name in ["Junior", "Senior"] {
            let (status, level) = post(
                format!("/career-paths/{path}/levels"),
                json!({ "name": name }),
            )
            .await;
            assert_eq!(status, StatusCode::CREATED, "level {name}");
            levels.push(level["id"].as_str().unwrap().to_owned());
        }
        let route = format!("/career-paths/{path}/competencies");
        let (status, competency) = post(route, json!({ "name": "Delivery" })).await;
        assert_eq!(status, StatusCode::CREATED, "competency");
        let competency = competency["id"].as_str().unwrap().to_owned();
        let cell = format!("/career-paths/{path}/cells/{}/{competency}", levels[1]);
        let body = json!({ "expectedLevel": 4, "description": "Leads a whole area." });
        let (status, _) = f
            .career(&f.off, &f.current, Method::PUT, &cell, Some(body))
            .await;
        assert_eq!(status, StatusCode::OK, "cell saved");
        let order = format!("/career-paths/{path}/levels/order");
        let body = json!({ "levelIds": [levels[1], levels[0]] });
        let (status, _) = f
            .career(&f.off, &f.current, Method::PUT, &order, Some(body))
            .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "reordered");

        let read = detail(&f, &path).await;
        let names: Vec<&Value> = read["levels"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| &l["name"])
            .collect();
        assert_eq!(names, [&json!("Senior"), &json!("Junior")], "level order");
        assert_eq!(read["competencies"][0]["hint"], "", "default hint");
        assert_eq!(
            (
                &read["cells"][0]["levelId"],
                &read["cells"][0]["expectedLevel"]
            ),
            (&json!(levels[1]), &json!(4)),
            "the cell"
        );
        let (_, listed) = f
            .career(&f.off, &f.current, Method::GET, "/career-paths", None)
            .await;
        let summary = listed
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == json!(path));
        assert_eq!(summary.unwrap()["levelCount"], 2, "summary counts levels");
    })
    .await;
}

#[tokio::test]
async fn paths_write_records_its_author_on_the_row_and_the_path() {
    with_fixture(|f| async move {
        let seeded = seed(&f, &f.current_id).await;
        let (other, n_plus_2) = (id_of(&f, "other").await, id_of(&f, "nplus2").await);
        let before = detail(&f, &seeded.path).await;
        let route = format!("/career-paths/{}/levels/{}", seeded.path, seeded.levels[0]);
        let body = Some(json!({ "name": "Associate" }));
        let (status, _) = f
            .career(&f.off, &f.other, Method::PATCH, &route, body)
            .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "renamed");
        let after = detail(&f, &seeded.path).await;
        assert_eq!(after["levels"][0]["editedBy"], json!(other), "level traced");
        assert_eq!(
            after["levels"][1]["editedBy"],
            json!(f.current_id),
            "sibling untouched"
        );
        assert_eq!(after["editedBy"], json!(other), "path traced");
        assert!(
            after["editedAt"].as_str() > before["editedAt"].as_str(),
            "time moved"
        );

        let cell = format!(
            "/career-paths/{}/cells/{}/{}",
            seeded.path, seeded.levels[0], seeded.competencies[0]
        );
        let body = Some(json!({ "expectedLevel": 5, "description": "Sets the standard." }));
        let (status, saved) = f
            .career(&f.off, &f.n_plus_2, Method::PUT, &cell, body)
            .await;
        assert_eq!(status, StatusCode::OK, "cell: {saved}");
        assert_eq!(saved["editedBy"], json!(n_plus_2), "cell traced");
        let after = detail(&f, &seeded.path).await;
        assert_eq!(after["editedBy"], json!(n_plus_2), "path traced again");
        assert_eq!(
            after["cells"].as_array().unwrap().len(),
            1,
            "upserted, not added"
        );
        assert_eq!(
            after["competencies"][0]["editedBy"],
            json!(f.current_id),
            "untouched"
        );
    })
    .await;
}

#[tokio::test]
async fn paths_remove_level_removes_its_cells() {
    with_fixture(|f| async move {
        let seeded = seed(&f, &f.current_id).await;
        let route = format!("/career-paths/{}/levels/{}", seeded.path, seeded.levels[0]);
        let (status, _) = f
            .career(&f.off, &f.previous, Method::DELETE, &route, None)
            .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "removed");
        let read = detail(&f, &seeded.path).await;
        assert_eq!(
            ids(&read["levels"]),
            [seeded.levels[1].as_str()],
            "level gone"
        );
        assert_eq!(read["cells"], json!([]), "its cell gone");
        assert_eq!(
            read["editedBy"],
            json!(id_of(&f, "previous").await),
            "path traced"
        );
    })
    .await;
}

#[tokio::test]
async fn paths_remove_competency_removes_its_cells() {
    with_fixture(|f| async move {
        let seeded = seed(&f, &f.current_id).await;
        let route = format!(
            "/career-paths/{}/competencies/{}",
            seeded.path, seeded.competencies[0]
        );
        let (status, _) = f
            .career(&f.off, &f.previous, Method::DELETE, &route, None)
            .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "removed");
        let read = detail(&f, &seeded.path).await;
        assert_eq!(
            ids(&read["competencies"]),
            [seeded.competencies[1].as_str()],
            "gone"
        );
        assert_eq!(read["cells"], json!([]), "its cell gone");
    })
    .await;
}

#[tokio::test]
async fn paths_remove_path_removes_everything_in_it() {
    with_fixture(|f| async move {
        let seeded = seed(&f, &f.current_id).await;
        let route = format!("/career-paths/{}", seeded.path);
        let (status, _) = f
            .career(&f.off, &f.other, Method::DELETE, &route, None)
            .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "removed");
        let (status, body) = f
            .career(&f.off, &f.current, Method::GET, &route, None)
            .await;
        assert_eq!(
            (status, &body["code"]),
            (StatusCode::NOT_FOUND, &json!("path_not_found"))
        );
        let left: i64 = sqlx::query_scalar("select count(*) from career_level where path_id = $1")
            .bind(Uuid::parse_str(&seeded.path).unwrap())
            .fetch_one(f.module_pool())
            .await
            .unwrap();
        assert_eq!(left, 0, "levels cascaded");
    })
    .await;
}

#[tokio::test]
async fn paths_remove_used_competency_answers_in_use() {
    with_fixture(|f| async move {
        let seeded = seed(&f, &f.current_id).await;
        sqlx::query(
            "insert into training_item (id, person_id, year, title, type, competency_id, status) \
             values ($1, $2, 2026, 'Course', 'course', $3, 'planned')",
        )
        .bind(Uuid::new_v4())
        .bind(Uuid::parse_str(&f.pat).unwrap())
        .bind(Uuid::parse_str(&seeded.competencies[0]).unwrap())
        .execute(f.module_pool())
        .await
        .unwrap();
        let path = format!("/career-paths/{}", seeded.path);
        let route = format!("{path}/competencies/{}", seeded.competencies[0]);
        let (status, body) = f
            .career(&f.off, &f.current, Method::DELETE, &route, None)
            .await;
        assert_eq!(
            (status, &body["code"]),
            (StatusCode::CONFLICT, &json!("competency_in_use"))
        );
        let (status, body) = f
            .career(&f.off, &f.current, Method::DELETE, &path, None)
            .await;
        assert_eq!(
            (status, &body["code"]),
            (StatusCode::CONFLICT, &json!("path_in_use"))
        );
    })
    .await;
}

#[tokio::test]
async fn paths_missing_or_stale_rows_answer_stable_codes() {
    with_fixture(|f| async move {
        let (seeded, foreign) = (seed(&f, &f.current_id).await, seed(&f, &f.current_id).await);
        let path = format!("/career-paths/{}", seeded.path);
        let ([level, next_level], [competency, next_competency]) =
            (&seeded.levels, &seeded.competencies);
        let foreign_level = &foreign.levels[0];
        let blank_cell = json!({ "expectedLevel": 1, "description": "" });
        let cases = [
            (
                "unknown path",
                Method::GET,
                format!("/career-paths/{}", Uuid::new_v4()),
                None,
                404,
                Some("path_not_found"),
            ),
            (
                "foreign level",
                Method::PATCH,
                format!("{path}/levels/{foreign_level}"),
                Some(json!({ "name": "X" })),
                404,
                Some("level_not_found"),
            ),
            (
                "unknown competency",
                Method::DELETE,
                format!("{path}/competencies/{}", Uuid::new_v4()),
                None,
                404,
                Some("competency_not_found"),
            ),
            (
                "empty cell",
                Method::GET,
                format!("{path}/cells/{next_level}/{competency}"),
                None,
                404,
                Some("cell_not_found"),
            ),
            (
                "cell of a foreign level",
                Method::PUT,
                format!("{path}/cells/{foreign_level}/{competency}"),
                Some(blank_cell),
                404,
                Some("level_not_found"),
            ),
            (
                "partial order",
                Method::PUT,
                format!("{path}/levels/order"),
                Some(json!({ "levelIds": [level] })),
                409,
                Some("order_changed"),
            ),
            (
                "repeated id",
                Method::PUT,
                format!("{path}/competencies/order"),
                Some(json!({ "competencyIds": [next_competency, competency, competency] })),
                400,
                None,
            ),
            (
                "one id in two letter cases",
                Method::PUT,
                format!("{path}/levels/order"),
                Some(json!({ "levelIds": [level, level.to_uppercase()] })),
                409,
                Some("order_changed"),
            ),
        ];
        let mut failures = Vec::new();
        for (case, method, route, body, status, code) in cases {
            let (got, answer) = f.career(&f.off, &f.current, method, &route, body).await;
            if got.as_u16() != status || code.is_some_and(|code| answer["code"] != code) {
                failures.push(format!("{case}: {got} {answer}"));
            }
        }
        assert!(
            failures.is_empty(),
            "cases failed:\n{}",
            failures.join("\n")
        );
    })
    .await;
}

#[tokio::test]
async fn paths_invalid_cell_body_answers_bad_request() {
    with_fixture(|f| async move {
        let seeded = seed(&f, &f.current_id).await;
        let cell = format!(
            "/career-paths/{}/cells/{}/{}",
            seeded.path, seeded.levels[0], seeded.competencies[0]
        );
        let cases = [
            ("level 0", json!({ "expectedLevel": 0, "description": "" })),
            ("level 6", json!({ "expectedLevel": 6, "description": "" })),
            (
                "fractional level",
                json!({ "expectedLevel": 2.5, "description": "" }),
            ),
            ("no description", json!({ "expectedLevel": 2 })),
            (
                "unknown field",
                json!({ "expectedLevel": 2, "description": "", "editedBy": f.current_id }),
            ),
        ];
        let mut failures = Vec::new();
        for (case, body) in cases {
            let (status, _) = f
                .career(&f.off, &f.current, Method::PUT, &cell, Some(body))
                .await;
            if status != StatusCode::BAD_REQUEST {
                failures.push(format!("{case}: {status}"));
            }
        }
        assert!(
            failures.is_empty(),
            "cases failed:\n{}",
            failures.join("\n")
        );
    })
    .await;
}

#[tokio::test]
async fn paths_blank_name_or_bad_id_answers_bad_request() {
    with_fixture(|f| async move {
        let body = Some(json!({ "name": "   " }));
        let (status, _) = f
            .career(&f.off, &f.current, Method::POST, "/career-paths", body)
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "blank name");
        let route = "/career-paths/not-a-uuid";
        let (status, _) = f.career(&f.off, &f.current, Method::GET, route, None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "bad id");
    })
    .await;
}

#[tokio::test]
async fn paths_levels_past_the_cap_answer_too_many_levels() {
    with_fixture(|f| async move {
        let seeded = seed(&f, &f.current_id).await;
        let route = format!("/career-paths/{}/levels", seeded.path);
        let mut last = (StatusCode::CREATED, Value::Null);
        for _ in 0..30 {
            let body = Some(json!({ "name": "L" }));
            last = f
                .career(&f.off, &f.n_plus_2, Method::POST, &route, body)
                .await;
            if last.0 != StatusCode::CREATED {
                break;
            }
        }
        assert_eq!(
            (last.0, &last.1["code"]),
            (StatusCode::CONFLICT, &json!("too_many_levels"))
        );
    })
    .await;
}

#[tokio::test]
async fn paths_write_while_the_path_is_held_answers_busy() {
    with_fixture(|f| async move {
        let mut failures = Vec::new();
        for (case, method, suffix, body) in [
            ("rename", Method::PATCH, "", Some(json!({ "name": "X" }))),
            ("remove", Method::DELETE, "", None),
            (
                "add a level",
                Method::POST,
                "/levels",
                Some(json!({ "name": "X" })),
            ),
        ] {
            let seeded = seed(&f, &f.current_id).await;
            let mut holder = f.module_pool().begin().await.unwrap();
            sqlx::query("select 1 from career_path where id = $1 for update")
                .bind(Uuid::parse_str(&seeded.path).unwrap())
                .execute(&mut *holder)
                .await
                .unwrap();
            let route = format!("/career-paths/{}{suffix}", seeded.path);
            let uri = format!("{BASE}{route}");
            let response = call_with_headers(&f.off, method, &uri, &f.current, body).await;
            holder.rollback().await.unwrap();
            let (status, retry, answer) = response;
            let code = answer["code"].as_str().unwrap_or_default();
            if (status, retry.as_deref(), code)
                != (StatusCode::SERVICE_UNAVAILABLE, Some("5"), "path_busy")
            {
                failures.push(format!("{case}: {status} {retry:?} {code}"));
            }
        }
        assert!(
            failures.is_empty(),
            "cases failed:\n{}",
            failures.join("\n")
        );
    })
    .await;
}

#[tokio::test]
async fn paths_writes_past_the_limit_answer_too_many_requests() {
    with_fixture(|f| async move {
        let seeded = seed(&f, &f.current_id).await;
        let app = f.app(true, false);
        let route = format!("/career-paths/{}", seeded.path);
        let mut last = StatusCode::OK;
        for _ in 0..=WRITE_LIMIT {
            let body = Some(json!({ "name": "Renamed" }));
            last = f
                .career(&app, &f.other, Method::PATCH, &route, body)
                .await
                .0;
            if last == StatusCode::TOO_MANY_REQUESTS {
                break;
            }
        }
        assert_eq!(last, StatusCode::TOO_MANY_REQUESTS, "limited");
    })
    .await;
}

#[tokio::test]
async fn paths_module_disabled_answers_not_found_and_keeps_rows() {
    with_fixture(|f| async move {
        let seeded = seed(&f, &f.current_id).await;
        let disabled = f.app(false, false);
        let route = format!("/career-paths/{}", seeded.path);
        let (status, _) = f
            .career(&disabled, &f.current, Method::GET, &route, None)
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "disabled");
        assert_eq!(
            detail(&f, &seeded.path).await["name"],
            "Seeded path",
            "kept"
        );
    })
    .await;
}
