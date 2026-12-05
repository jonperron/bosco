//! Rights rows: only the author ever sees or changes a task (another manager gets 404, like a
//! missing task), no session gets 401, a task links only a person the author manages, and a
//! handed-over person shows as a former report, the task staying with its author.

use axum::http::{Method, StatusCode};
use serde_json::json;

use crate::fixture::{TASKS_PATH, call, with_fixture};

#[tokio::test]
async fn tasks_rights_rows_author_other_manager_anonymous() {
    with_fixture(|f| async move {
        let task = f
            .create(
                &f.author,
                json!({"title": "Private", "dueDate": "2026-03-02"}),
            )
            .await;
        let undated = f.create(&f.author, json!({"title": "Private too"})).await;
        let id = task["id"].as_str().unwrap().to_owned();
        let item = format!("{TASKS_PATH}/{id}");
        let range = format!("{TASKS_PATH}?from=2026-03-01&to=2026-03-31");
        let undated_uri = format!("{TASKS_PATH}?undated=true");
        let change = Some(json!({"title": "hijacked"}));
        // (who, token, list range, list undated, patch, delete)
        let rows = [
            (
                "author",
                f.author.clone(),
                (200, json!([task])),
                (200, json!([undated])),
                200,
                204,
            ),
            (
                "other manager",
                f.other.clone(),
                (200, json!([])),
                (200, json!([])),
                404,
                404,
            ),
            (
                "anonymous",
                String::new(),
                (401, json!(null)),
                (401, json!(null)),
                401,
                401,
            ),
        ];
        // The author's delete runs last: the other rows see the task still there.
        for (who, token, listed, listed_undated, patched, deleted) in rows.into_iter().rev() {
            let (status, body) = call(&f.app, Method::GET, &range, &token, None).await;
            let body = if status == StatusCode::OK {
                body
            } else {
                json!(null)
            };
            assert_eq!((status.as_u16(), body), listed, "{who} lists the range");
            let (status, body) = call(&f.app, Method::GET, &undated_uri, &token, None).await;
            let body = if status == StatusCode::OK {
                body
            } else {
                json!(null)
            };
            assert_eq!(
                (status.as_u16(), body),
                listed_undated,
                "{who} lists undated"
            );
            if who != "author" {
                let (status, _) = call(&f.app, Method::PATCH, &item, &token, change.clone()).await;
                assert_eq!(status.as_u16(), patched, "{who} changes");
                let (status, _) = call(&f.app, Method::DELETE, &item, &token, None).await;
                assert_eq!(status.as_u16(), deleted, "{who} deletes");
                let body = Some(json!({"title": "x"}));
                let (status, _) = call(&f.app, Method::POST, TASKS_PATH, &token, body).await;
                let created = if token.is_empty() { 401 } else { 201 };
                assert_eq!(status.as_u16(), created, "{who} creates their own");
            } else {
                let (status, _) = call(&f.app, Method::PATCH, &item, &token, change.clone()).await;
                assert_eq!(status.as_u16(), patched, "{who} changes");
                let (status, _) = call(&f.app, Method::DELETE, &item, &token, None).await;
                assert_eq!(status.as_u16(), deleted, "{who} deletes");
            }
        }
    })
    .await;
}

#[tokio::test]
async fn tasks_link_only_a_managed_person_and_show_a_former_report_after_handover() {
    with_fixture(|f| async move {
        let kim = f.person(&f.author, "Kim").await;
        let theirs = f.person(&f.other, "Lou").await;
        // Another manager's report, or a made-up id: 404, nothing stored.
        for person in [
            theirs.clone(),
            "00000000-0000-4000-8000-000000000000".to_owned(),
        ] {
            let body = Some(json!({"title": "1:1 prep", "personId": person}));
            let (status, answer) = call(&f.app, Method::POST, TASKS_PATH, &f.author, body).await;
            assert_eq!(
                (status, &answer["code"]),
                (StatusCode::NOT_FOUND, &json!("person_not_managed")),
                "link {person}"
            );
        }
        assert_eq!(f.stored().await, 0, "nothing stored");
        let task = f
            .create(&f.author, json!({"title": "1:1 prep", "personId": kim}))
            .await;
        assert_eq!(
            (&task["personId"], &task["personName"]),
            (&json!(kim), &json!("Kim")),
            "linked, named"
        );
        let (status, _) = f
            .patch(&f.author, &task["id"], json!({"personId": theirs}))
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "relink to another's report");

        // Handover: the task stays with its author, the link shows no name any more.
        let uri = format!("/api/people/{kim}/handover");
        let body = Some(json!({"toManagerEmail": "other@example.test"}));
        let (status, answer) = call(&f.app, Method::POST, &uri, &f.author, body).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "handover: {answer}");
        let (_, list) = f.undated(&f.author).await;
        assert_eq!(
            (&list[0]["personId"], &list[0]["personName"]),
            (&json!(kim), &json!(null)),
            "former report"
        );
        let (_, theirs_list) = f.undated(&f.other).await;
        assert_eq!(theirs_list, json!([]), "the new manager sees nothing");
        // Its other fields still change; the former link stays as it is.
        // A form sending the former link back unchanged is not a new link.
        let body = json!({"done": true, "personId": kim});
        let (status, done) = f.patch(&f.author, &task["id"], body).await;
        assert_eq!(
            (status, &done["personId"]),
            (StatusCode::OK, &json!(kim)),
            "still editable"
        );
    })
    .await;
}
