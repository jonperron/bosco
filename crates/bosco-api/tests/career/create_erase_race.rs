//! A 1:1, objective, growth, training or plan builder write about a person racing that
//! person's erasure: once the erasure commits, no row is about them. The erasure is held after
//! its career step (on the person row its core step deletes), so the create comes in the window
//! where the career rows are already erased but the person still exists.

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};
use sqlx::PgPool;
use tokio::task::JoinHandle;
use uuid::Uuid;

use crate::fixture::{BASE, Fixture, with_fixture};
use crate::paths::{Seeded, seed};
use crate::paths_erase_race::{spawn_call, until_waiting};

/// Career rows about `person` that a create writes.
async fn about(pool: &PgPool, person: &str) -> i64 {
    sqlx::query_scalar(
        "select (select count(*) from module_career.one_on_one where person_id = $1::uuid) \
         + (select count(*) from module_career.objective where person_id = $1::uuid) \
         + (select count(*) from module_career.career_placement where person_id = $1::uuid) \
         + (select count(*) from module_career.assessment where person_id = $1::uuid) \
         + (select count(*) from module_career.skill_to_grow where person_id = $1::uuid) \
         + (select count(*) from module_career.training_item where person_id = $1::uuid)",
    )
    .bind(person)
    .fetch_one(pool)
    .await
    .unwrap()
}

fn create(f: &Fixture, route: &str, body: Value) -> JoinHandle<(StatusCode, Value)> {
    write(f, Method::POST, route, body)
}

fn write(f: &Fixture, method: Method, route: &str, body: Value) -> JoinHandle<(StatusCode, Value)> {
    let uri = format!("{BASE}/people/{}/{route}", f.pat);
    spawn_call(&f.off, method, uri, &f.current, Some(body))
}

/// Erases Pat while `create` comes in after the career step: the create must wait for the
/// erasure, then find Pat gone.
async fn create_during_the_erasure(route: &'static str, body: Value) {
    write_during_the_erasure(Method::POST, move |_| (route.to_owned(), body)).await;
}

/// [`create_during_the_erasure`] for any write, its route and body built from a seeded path.
async fn write_during_the_erasure(
    method: Method,
    request: impl FnOnce(&Seeded) -> (String, Value) + Send + 'static,
) {
    with_fixture(move |f| async move {
        let (route, body) = request(&seed(&f, &f.current_id).await);
        let erasing = f.erasing_app();
        let mut held = f.pool.begin().await.unwrap();
        sqlx::query("select id from core.person where id = $1 for update")
            .bind(Uuid::parse_str(&f.pat).unwrap())
            .execute(&mut *held)
            .await
            .unwrap();
        let uri = format!("/api/people/{}", f.pat);
        let erasure = spawn_call(&erasing, Method::DELETE, uri, &f.current, None);
        until_waiting(&f.pool, 1, &erasure).await;
        let write = write(&f, method, &route, body);
        until_waiting(&f.pool, 2, &write).await;
        held.rollback().await.unwrap();
        let (erased, body) = erasure.await.unwrap();
        assert_eq!(erased, StatusCode::NO_CONTENT, "erased: {body}");
        let (written, body) = write.await.unwrap();
        assert_eq!(
            (written, &body["code"]),
            (StatusCode::NOT_FOUND, &json!("person_not_managed")),
            "{route}: the create came after the erasure: {body}"
        );
        assert_eq!(about(&f.pool, &f.pat).await, 0, "{route}: no row about Pat");
    })
    .await;
}

#[tokio::test]
async fn one_on_one_create_during_the_erasure_of_its_person_is_refused() {
    let at = json!({ "scheduledAt": "2026-11-30T09:00:00.000Z" });
    create_during_the_erasure("one-on-ones", at).await;
}

#[tokio::test]
async fn objective_create_during_the_erasure_of_its_person_is_refused() {
    let objective = json!({ "year": 2026, "title": "Ship v1" });
    create_during_the_erasure("objectives", objective).await;
}

#[tokio::test]
async fn placement_put_during_the_erasure_of_its_person_is_refused() {
    write_during_the_erasure(Method::PUT, |path| {
        let body = json!({ "pathId": path.path, "currentLevelId": path.levels[0] });
        ("placement".to_owned(), body)
    })
    .await;
}

#[tokio::test]
async fn assessment_put_during_the_erasure_of_its_person_is_refused() {
    write_during_the_erasure(Method::PUT, |path| {
        let body = json!({ "selfLevel": 4, "managerLevel": 3, "assessedOn": "2026-11-30" });
        (format!("assessments/{}", path.competencies[0]), body)
    })
    .await;
}

#[tokio::test]
async fn skill_put_during_the_erasure_of_its_person_is_refused() {
    write_during_the_erasure(Method::PUT, |path| {
        let body = json!({ "nowLevel": 3, "targetLevel": 4 });
        (format!("skills/{}", path.competencies[0]), body)
    })
    .await;
}

#[tokio::test]
async fn training_item_create_during_the_erasure_of_its_person_is_refused() {
    let item = json!({ "year": 2026, "title": "Course", "type": "course", "status": "planned" });
    create_during_the_erasure("training-items", item).await;
}

#[tokio::test]
async fn training_item_put_during_the_erasure_of_its_person_is_refused() {
    write_during_the_erasure(Method::PUT, |_| {
        let item = json!({ "year": 2026, "title": "Course", "type": "course", "status": "done" });
        (format!("training-items/{}", Uuid::new_v4()), item)
    })
    .await;
}

#[tokio::test]
async fn plan_builder_save_during_the_erasure_of_its_person_is_refused() {
    // No picks: the career step already erased Pat's assessments, so a pick would be refused
    // (skill_not_pickable) before the save reaches the people lock.
    write_during_the_erasure(Method::POST, |path| {
        let item =
            json!({ "year": 2026, "title": "Course", "type": "course", "status": "planned" });
        let body = json!({
            "pathId": path.path, "currentLevelId": path.levels[0],
            "targetLevelId": path.levels[1], "targetDate": null, "competencyIds": [],
            "trainingItems": [item], "agendaText": "Agree the growth plan",
        });
        ("plan-builder".to_owned(), body)
    })
    .await;
}

#[tokio::test]
async fn create_waiting_on_a_people_write_too_long_answers_people_writes_busy() {
    with_fixture(|f| async move {
        let mut held = f.pool.begin().await.unwrap();
        sqlx::query("select pg_advisory_xact_lock(hashtext('bosco.people_import'))")
            .execute(&mut *held)
            .await
            .unwrap();
        let at = json!({ "scheduledAt": "2026-11-30T09:00:00.000Z" });
        let (status, body) = create(&f, "one-on-ones", at).await.unwrap();
        held.rollback().await.unwrap();
        assert_eq!(
            (status, &body["code"]),
            (
                StatusCode::SERVICE_UNAVAILABLE,
                &json!("people_writes_busy")
            ),
            "busy: {body}"
        );
        assert_eq!(about(&f.pool, &f.pat).await, 0, "nothing written");
    })
    .await;
}
