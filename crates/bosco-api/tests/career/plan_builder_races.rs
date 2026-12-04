//! Plan builder saves racing other writes (the concurrency scenarios of the Nest plan builder
//! test): the picks follow the assessments as they are when the skills are written, and two
//! saves picking the same skills in opposite orders do not deadlock.

use axum::http::{Method, StatusCode};
use serde_json::json;

use crate::fixture::with_fixture;
use crate::growth::about_pat;
use crate::paths_erase_race::{spawn_call, until_waiting};
use crate::plan_builder::{code, create_path, nothing_written, plan, put_ok};

#[tokio::test]
async fn plan_builder_picks_from_the_assessments_as_they_are_when_the_skills_are_written() {
    with_fixture(|f| async move {
        let career = create_path(&f).await;
        let mut locker = f.pool.begin().await.unwrap();
        // Holds the save in its 1:1 lookup, which comes before its transaction.
        sqlx::query("lock table module_career.one_on_one in access exclusive mode")
            .execute(&mut *locker)
            .await
            .unwrap();
        let uri = format!("/api/modules/career{}", about_pat(&f, "/plan-builder"));
        let body = plan(&career, json!({}));
        let saving = spawn_call(&f.off, Method::POST, uri, &f.current, Some(body));
        until_waiting(&f.pool, 1, &saving).await;
        assert!(!saving.is_finished(), "the save waits on the 1:1 lookup");
        sqlx::query(
            "update module_career.assessment set self_level = 4, manager_level = 4 \
             where competency_id = $1::uuid",
        )
        .bind(&career.a)
        .execute(&mut *locker)
        .await
        .unwrap();
        locker.commit().await.unwrap();
        let answer = saving.await.unwrap();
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
async fn plan_builder_saves_two_plans_picking_the_same_skills_in_opposite_orders() {
    with_fixture(|f| async move {
        let career = create_path(&f).await;
        let route = about_pat(&f, &format!("/assessments/{}", career.c));
        let body = json!({ "selfLevel": 1, "managerLevel": 1, "assessedOn": "2026-11-30" });
        put_ok(&f, &route, body).await;
        let uri = format!("/api/modules/career{}", about_pat(&f, "/plan-builder"));
        for round in 0..5 {
            let saves = [[&career.a, &career.c], [&career.c, &career.a]].map(|picks| {
                let body = plan(&career, json!({ "competencyIds": picks }));
                spawn_call(&f.off, Method::POST, uri.clone(), &f.current, Some(body))
            });
            for saving in saves {
                let (status, answer) = saving.await.unwrap();
                assert_eq!(status, StatusCode::CREATED, "round {round}: {answer}");
            }
        }
    })
    .await;
}
