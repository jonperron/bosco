//! The GDPR hooks through the core routes (export section, person and manager erasure) and the
//! retention purge of done tasks.

use axum::http::{Method, StatusCode};
use bosco_contract::Module;
use bosco_module_tasks::TASKS;
use serde_json::json;
use time::{Duration, OffsetDateTime};

use crate::fixture::{call, with_fixture};

#[tokio::test]
async fn gdpr_export_lists_only_the_exporting_managers_tasks_on_the_person() {
    with_fixture(|f| async move {
        let kim = f.person(&f.author, "Kim").await;
        let task = f
            .create(
                &f.author,
                json!({"title": "Ask Kim about goals", "personId": kim, "dueDate": "2026-03-02"}),
            )
            .await;
        f.create(&f.author, json!({"title": "Unlinked"})).await;
        let uri = format!("/api/people/{kim}/export");
        let (status, exported) = call(&f.app, Method::GET, &uri, &f.author, None).await;
        assert_eq!(status, StatusCode::OK, "export: {exported}");
        let tasks = &exported["modules"]["tasks"]["tasks"];
        assert_eq!(
            (
                tasks.as_array().map(Vec::len),
                &tasks[0]["id"],
                &tasks[0]["title"],
                &tasks[0]["dueDate"]
            ),
            (
                Some(1),
                &task["id"],
                &json!("Ask Kim about goals"),
                &json!("2026-03-02")
            ),
            "the linked task only"
        );
        // Once handed over, the new manager's export holds none of the author's tasks.
        let handover = format!("/api/people/{kim}/handover");
        let body = Some(json!({"toManagerEmail": "other@example.test"}));
        let (status, _) = call(&f.app, Method::POST, &handover, &f.author, body).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "handover");
        let (status, exported) = call(&f.app, Method::GET, &uri, &f.other, None).await;
        assert_eq!(status, StatusCode::OK, "new manager's export");
        assert_eq!(
            exported["modules"]["tasks"],
            json!({"tasks": []}),
            "none of the author's"
        );
    })
    .await;
}

#[tokio::test]
async fn gdpr_erase_person_deletes_their_linked_tasks_and_a_manager_their_own() {
    with_fixture(|f| async move {
        let kim = f.person(&f.author, "Kim").await;
        let sam = f.person(&f.author, "Sam").await;
        f.create(&f.author, json!({"title": "About Kim", "personId": kim}))
            .await;
        let kept = f
            .create(&f.author, json!({"title": "About Sam", "personId": sam}))
            .await;
        f.create(&f.other, json!({"title": "Other's own"})).await;
        let (status, body) = call(
            &f.app,
            Method::DELETE,
            &format!("/api/people/{kim}"),
            &f.author,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "Kim erased: {body}");
        let (_, left) = f.undated(&f.author).await;
        assert_eq!(left, json!([kept]), "only Sam's task left");
        assert_eq!(f.stored().await, 2, "Sam's and other's");
        // The author hands Sam over, then erases themselves: every task they wrote goes, Sam's
        // linked one included; other's stays.
        let handover = format!("/api/people/{sam}/handover");
        let body = Some(json!({"toManagerEmail": "other@example.test"}));
        let (status, _) = call(&f.app, Method::POST, &handover, &f.author, body).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "Sam handed over");
        let me = format!("/api/people/{}", f.author_id);
        let (status, body) = call(&f.app, Method::DELETE, &me, &f.author, None).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "author erased: {body}");
        assert_eq!(f.stored().await, 1, "other's own task only");
        let (_, theirs) = f.undated(&f.other).await;
        assert_eq!(
            theirs[0]["title"],
            json!("Other's own"),
            "other's task kept"
        );
    })
    .await;
}

#[tokio::test]
async fn purge_deletes_done_tasks_older_than_the_retention_only() {
    with_fixture(|f| async move {
        let old = f
            .create(&f.author, json!({"title": "Old done", "done": true}))
            .await;
        f.create(&f.author, json!({"title": "Recent done", "done": true}))
            .await;
        f.create(&f.author, json!({"title": "Open"})).await;
        sqlx::query(
            "update module_tasks.task set done_at = now() - interval '40 days' where id = $1::uuid",
        )
        .bind(old["id"].as_str().unwrap())
        .execute(&f.pool)
        .await
        .unwrap();
        let older_than = OffsetDateTime::now_utc() - Duration::days(30);
        let purged = TASKS.purge(older_than, &f.module).await.unwrap();
        assert_eq!(purged, 1, "the old done task");
        let (_, left) = f.undated(&f.author).await;
        let titles: Vec<&str> = left
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["title"].as_str().unwrap())
            .collect();
        assert_eq!(
            titles,
            ["Open", "Recent done"],
            "open first, then the recent done one"
        );
        assert_eq!(
            TASKS.purge(older_than, &f.module).await.unwrap(),
            0,
            "idempotent"
        );
    })
    .await;
}
