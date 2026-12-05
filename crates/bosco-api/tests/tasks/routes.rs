//! Creating, listing (dated range, undated), changing and deleting tasks, and the body rules.

use axum::http::StatusCode;
use serde_json::json;

use crate::fixture::with_fixture;

#[tokio::test]
async fn tasks_lists_a_dated_range_and_the_undated_ones_apart() {
    with_fixture(|f| async move {
        let slot = f
            .create(
                &f.author,
                json!({"title": "Prepare review", "dueDate": "2026-03-03", "startTime": "09:30",
                    "durationMinutes": 45, "notes": "agenda"}),
            )
            .await;
        assert_eq!(
            (
                &slot["title"],
                &slot["dueDate"],
                &slot["startTime"],
                &slot["durationMinutes"],
                &slot["doneAt"],
                &slot["personId"],
            ),
            (
                &json!("Prepare review"),
                &json!("2026-03-03"),
                &json!("09:30"),
                &json!(45),
                &json!(null),
                &json!(null),
            ),
            "created view"
        );
        let all_day = f
            .create(
                &f.author,
                json!({"title": "Send report", "dueDate": "2026-03-02"}),
            )
            .await;
        let later = f
            .create(
                &f.author,
                json!({"title": "Next week", "dueDate": "2026-03-10"}),
            )
            .await;
        let undated = f.create(&f.author, json!({"title": "Someday"})).await;

        let (status, week) = f.range(&f.author, "2026-03-02", "2026-03-08").await;
        assert_eq!(status, StatusCode::OK, "range");
        assert_eq!(week, json!([all_day, slot]), "the week, by day then time");
        let (_, day) = f.range(&f.author, "2026-03-10", "2026-03-10").await;
        assert_eq!(day, json!([later]), "a single day, both ends included");
        let (status, list) = f.undated(&f.author).await;
        assert_eq!(
            (status, list),
            (StatusCode::OK, json!([undated])),
            "undated"
        );

        for uri_query in [
            "",
            "?from=2026-03-08&to=2026-03-02",
            "?from=2026-03-02",
            "?undated=yes",
        ] {
            let uri = format!("{}{uri_query}", crate::fixture::TASKS_PATH);
            let (status, _) =
                crate::fixture::call(&f.app, axum::http::Method::GET, &uri, &f.author, None).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "query {uri_query:?}");
        }
    })
    .await;
}

#[tokio::test]
async fn tasks_change_done_schedule_and_delete() {
    with_fixture(|f| async move {
        let task = f
            .create(
                &f.author,
                json!({"title": "Book room", "dueDate": "2026-03-04", "startTime": "14:00"}),
            )
            .await;
        let id = &task["id"];
        // Done, then moved by the edit form: the done time stays while it stays done.
        let (status, done) = f.patch(&f.author, id, json!({"done": true})).await;
        assert_eq!(status, StatusCode::OK, "done: {done}");
        assert!(done["doneAt"].is_string(), "doneAt set");
        let (status, moved) = f
            .patch(
                &f.author,
                id,
                json!({"dueDate": "2026-03-05", "startTime": "08:15", "durationMinutes": 15}),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "moved: {moved}");
        assert_eq!(
            (
                &moved["dueDate"],
                &moved["startTime"],
                &moved["doneAt"],
                &moved["title"]
            ),
            (
                &json!("2026-03-05"),
                &json!("08:15"),
                &done["doneAt"],
                &json!("Book room")
            ),
            "moved, still done"
        );
        // Clearing the date alone leaves a time without a date: refused, nothing changed.
        let (status, body) = f.patch(&f.author, id, json!({"dueDate": null})).await;
        assert_eq!(
            (status, &body["message"]),
            (
                StatusCode::BAD_REQUEST,
                &json!(["startTime needs a dueDate"])
            ),
            "time without date"
        );
        let (status, undated) = f
            .patch(
                &f.author,
                id,
                json!({"dueDate": null, "startTime": null, "durationMinutes": null, "done": false}),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "undated: {undated}");
        assert_eq!(
            (&undated["dueDate"], &undated["doneAt"]),
            (&json!(null), &json!(null)),
            "cleared"
        );
        let (_, list) = f.undated(&f.author).await;
        assert_eq!(list, json!([undated]), "now undated");

        let (status, _) = f.delete(&f.author, id).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "deleted");
        let (status, body) = f.delete(&f.author, id).await;
        assert_eq!(
            (status, &body["code"]),
            (StatusCode::NOT_FOUND, &json!("task_not_found")),
            "gone"
        );
        assert_eq!(f.stored().await, 0, "no row left");
    })
    .await;
}

#[tokio::test]
async fn tasks_refuse_broken_bodies() {
    with_fixture(|f| async move {
        let cases = [
            (json!({}), "title must be a string"),
            (
                json!({"title": "x".repeat(201)}),
                "title must be shorter than or equal to 200 characters",
            ),
            (
                json!({"title": "t", "notes": "x".repeat(4001)}),
                "notes must be shorter than or equal to 4000 characters",
            ),
            (
                json!({"title": "t", "startTime": "10:00"}),
                "startTime needs a dueDate",
            ),
            (
                json!({"title": "t", "dueDate": "2026-03-02", "startTime": "10:05"}),
                "startTime must be a time, HH:MM on a 15-minute step",
            ),
            (
                json!({"title": "t", "authorManagerId": f.other_id}),
                "property authorManagerId should not exist",
            ),
        ];
        for (body, message) in cases {
            let (status, answer) = crate::fixture::call(
                &f.app,
                axum::http::Method::POST,
                crate::fixture::TASKS_PATH,
                &f.author,
                Some(body),
            )
            .await;
            assert_eq!(
                (status, answer["message"].clone()),
                (StatusCode::BAD_REQUEST, json!([message])),
                "{message}"
            );
        }
        assert_eq!(f.stored().await, 0, "nothing stored");
    })
    .await;
}

#[tokio::test]
async fn tasks_table_refuses_rows_that_break_the_body_rules() {
    with_fixture(|f| async move {
        let author = f.author_id.parse::<uuid::Uuid>().unwrap();
        for (case, title, start, minutes) in [
            ("empty title", "", None, None),
            ("off-step start time", "Task", Some("09:10"), None),
            ("off-step duration", "Task", Some("09:00"), Some(20)),
            ("duration over a day", "Task", Some("09:00"), Some(1455)),
        ] {
            let inserted = sqlx::query(
                "insert into task (id, author_manager_id, title, due_date, start_time, \
                 duration_minutes) values ($1, $2, $3, date '2026-03-03', $4::time, $5)",
            )
            .bind(uuid::Uuid::new_v4())
            .bind(author)
            .bind(title)
            .bind(start)
            .bind(minutes)
            .execute(f.module.pool())
            .await;
            assert!(inserted.is_err(), "the table accepted a row with {case}");
        }
    })
    .await;
}
