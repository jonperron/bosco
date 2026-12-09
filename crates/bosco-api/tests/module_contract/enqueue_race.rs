//! A module job queued while its person or its manager is being erased: once the erasure
//! commits, no job names them. Each erasure is held after its job delete (on the person row its
//! core step deletes next, by a test-owned row lock), so the enqueue comes in the window where
//! the jobs are already deleted but the erasure has not committed. No sleeps decide the order:
//! the test waits until each request waits on a lock. The `enqueue_in` tests queue from a module
//! write that holds the people lock: an erasure waits for that write, and the same refusals hold.

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Router;
use axum::http::{Method, StatusCode};
use bosco_contract::{ContractError, CoreContract, ManagerHold, ModuleServices, RightsService};
use bosco_module_fixture::MANIFEST;
use serde_json::{Map, Value};
use sqlx::{PgPool, Postgres, Transaction};
use tokio::task::JoinHandle;
use uuid::Uuid;

use crate::{BASE, Install, call, with_install};

/// The erasure waiting on the test-owned row lock.
const ON_ROW: &[&str] = &["transactionid", "tuple"];
/// The enqueue waiting on the people-writes lock (the only advisory lock this test contends).
const ON_PEOPLE_LOCK: &[&str] = &["advisory"];

/// Backends of this test's throwaway database waiting on a lock of one of `events`.
async fn lock_waits(pool: &PgPool, events: &[&str]) -> i64 {
    sqlx::query_scalar(
        "select count(*) from pg_stat_activity \
         where datname = current_database() and wait_event_type = 'Lock' \
         and wait_event = any($1)",
    )
    .bind(events)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// Until a backend waits on a lock of one of `events`, or `task` is done (it did not wait).
async fn until_waiting<T>(pool: &PgPool, events: &[&str], task: &JoinHandle<T>) {
    for _ in 0..1000 {
        if task.is_finished() || lock_waits(pool, events).await >= 1 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("no lock wait on {events:?}");
}

/// Job rows queued for `id` or whose data holds it as a string value, as the erasure finds them.
async fn jobs_naming(pool: &PgPool, id: &str) -> i64 {
    sqlx::query_scalar(
        r#"select count(*) from bosco_jobs.job
           where manager_id = $1::uuid
              or exists (
                select 1 from jsonb_path_query(data, 'strict $.** ? (@.type() == "string")') v
                where lower(v #>> '{}') = $1)"#,
    )
    .bind(id)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// Locks `person`'s row, which the erasure deletes right after the job rows.
async fn hold_person_row(pool: &PgPool, person: &str) -> Transaction<'static, Postgres> {
    let mut held = pool.begin().await.unwrap();
    sqlx::query("select id from core.person where id = $1 for update")
        .bind(Uuid::parse_str(person).unwrap())
        .execute(&mut *held)
        .await
        .unwrap();
    held
}

fn spawn_call(
    app: &Router,
    method: Method,
    path: String,
    token: &str,
) -> JoinHandle<(StatusCode, Value)> {
    let (app, token) = (app.clone(), token.to_owned());
    tokio::spawn(async move { call(&app, method, &path, &token, None).await })
}

/// Erases `person` as `eraser` and, while that erasure is held after its job delete, queues a
/// `record` job naming Target as `queuer`. Answers the enqueue's status.
async fn enqueue_during_erasure(
    install: &Install,
    eraser: &str,
    person: &str,
    queuer: &str,
) -> StatusCode {
    let app = install.app(true);
    let held = hold_person_row(&install.pool, person).await;
    let erasure = spawn_call(
        &app,
        Method::DELETE,
        format!("/api/people/{person}"),
        eraser,
    );
    until_waiting(&install.pool, ON_ROW, &erasure).await;
    let path = format!("{BASE}/jobs/{}", install.target);
    let enqueue = spawn_call(&app, Method::POST, path, queuer);
    until_waiting(&install.pool, ON_PEOPLE_LOCK, &enqueue).await;
    held.rollback().await.unwrap();
    let (erased, body) = erasure.await.unwrap();
    assert_eq!(erased, StatusCode::NO_CONTENT, "erased: {body}");
    let (queued, body) = enqueue.await.unwrap();
    assert_ne!(
        queued,
        StatusCode::CREATED,
        "queued after the erasure: {body}"
    );
    queued
}

#[tokio::test]
async fn a_job_queued_during_its_persons_erasure_does_not_survive_it() {
    with_install(|install| async move {
        let (eraser, target) = (install.current.clone(), install.target.clone());
        let status = enqueue_during_erasure(&install, &eraser, &target, &eraser).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "the person was erased");
        assert_eq!(
            jobs_naming(&install.pool, &target).await,
            0,
            "no job names Target"
        );
    })
    .await;
}

#[tokio::test]
async fn a_job_queued_during_its_managers_erasure_does_not_survive_it() {
    with_install(|install| async move {
        // n+2 erases Current, which needs Current to manage no one: hand Target back first.
        let app = install.app(true);
        let handover = format!("/api/people/{}/handover", install.target);
        let body = serde_json::json!({ "toManagerEmail": "previous@example.test" });
        let (status, _) = call(&app, Method::POST, &handover, &install.current, Some(body)).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "handed back to previous");
        let (eraser, current) = (install.n_plus_2.clone(), install.current_id.clone());
        let status = enqueue_during_erasure(&install, &eraser, &current, &install.current).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "the manager was erased");
        assert_eq!(
            jobs_naming(&install.pool, &current).await,
            0,
            "no job names Current"
        );
    })
    .await;
}

#[tokio::test]
async fn a_job_naming_a_person_erased_before_is_refused() {
    with_install(|install| async move {
        let app = install.app(true);
        let target = install.target.clone();
        let erase = format!("/api/people/{target}");
        let (status, _) = call(&app, Method::DELETE, &erase, &install.current, None).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "Target erased");
        // Upper case too: the erasure matches ids case-insensitively.
        let upper = target.to_uppercase();
        for id in [&target, &upper] {
            let path = format!("{BASE}/jobs/{id}");
            let (status, _) = call(&app, Method::POST, &path, &install.current, None).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "names erased Target: {id}");
        }
        assert_eq!(
            jobs_naming(&install.pool, &target).await,
            0,
            "no job names Target"
        );
        // A job naming no erased person still queues.
        let path = format!("{BASE}/jobs/{}", Uuid::new_v4());
        let (status, _) = call(&app, Method::POST, &path, &install.current, None).await;
        assert_eq!(status, StatusCode::CREATED, "unrelated id queues");
    })
    .await;
}

#[tokio::test]
async fn a_job_queued_while_a_people_write_holds_the_lock_past_its_bound_is_busy() {
    with_install(|install| async move {
        let app = install.app(true);
        let mut held = install.pool.begin().await.unwrap();
        sqlx::query("select pg_advisory_xact_lock(hashtext('bosco.people_import'))")
            .execute(&mut *held)
            .await
            .unwrap();
        let path = format!("{BASE}/jobs/{}", install.target);
        let (status, body) = call(&app, Method::POST, &path, &install.current, None).await;
        held.rollback().await.unwrap();
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "busy: {body}");
        assert_eq!(body["code"], "people_writes_busy", "busy code");
        let naming = jobs_naming(&install.pool, &install.target).await;
        assert_eq!(naming, 1, "only the handover event names Target");
    })
    .await;
}

/// The fixture's contract for `token`'s manager, as the core hands it to a route.
async fn contract_for(install: &Install, token: &str) -> CoreContract {
    let rights = RightsService::new(install.pool.clone(), false);
    let manager = rights.manager_for_session(token).await.unwrap();
    let keys = Arc::new(bosco_core::manager_keys(install.pool.clone(), None));
    let services = ModuleServices::new(install.pool.clone(), keys, rights, "EUR".into());
    Arc::new(services).contract(&MANIFEST, manager)
}

/// A module transaction with its lock wait bounded, as a module write opens it.
async fn module_write(install: &Install) -> Transaction<'static, Postgres> {
    let mut write = install.module_pool().begin().await.unwrap();
    sqlx::query("set local lock_timeout = '5s'")
        .execute(&mut *write)
        .await
        .unwrap();
    write
}

/// Job data naming `person`, as the fixture's `record` job stores it.
fn naming(person: &str) -> Map<String, Value> {
    let mut data = Map::new();
    data.insert("personId".into(), Value::String(person.to_owned()));
    data
}

#[tokio::test]
async fn a_job_queued_in_a_write_holding_the_lock_does_not_wait_behind_a_people_write() {
    with_install(|install| async move {
        let core = contract_for(&install, &install.current).await;
        // A module write, as a surveys `open`: the people lock held shared on its transaction.
        let mut write = module_write(&install).await;
        let held = core.hold_manager(&mut write).await.unwrap();
        assert!(matches!(held, ManagerHold::Held), "lock held");
        // A people write queues for the lock in exclusive mode behind that write.
        let pool = install.pool.clone();
        let people_write = tokio::spawn(async move {
            let mut tx = pool.begin().await.unwrap();
            sqlx::query("select pg_advisory_xact_lock(hashtext('bosco.people_import'))")
                .execute(&mut *tx)
                .await
                .unwrap();
            tx.commit().await.unwrap();
        });
        for _ in 0..1000 {
            if lock_waits(&install.pool, ON_PEOPLE_LOCK).await >= 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(
            lock_waits(&install.pool, ON_PEOPLE_LOCK).await,
            1,
            "the people write waits on the lock"
        );
        let undeclared = core.enqueue_in(&mut write, "pong", Map::new()).await;
        assert!(
            matches!(undeclared, Err(ContractError::UnknownJob { .. })),
            "declared jobs only"
        );
        let started = Instant::now();
        let queued = core
            .enqueue_in(&mut write, "record", naming(&install.target))
            .await;
        assert!(queued.is_ok(), "queued: {queued:?}");
        assert!(
            // Under the 5 s lock bound with margin for a loaded runner.
            started.elapsed() < Duration::from_secs(4),
            "queued without waiting for the lock bound"
        );
        write.commit().await.unwrap();
        people_write.await.unwrap();
        assert_eq!(
            jobs_naming(&install.pool, &install.target).await,
            2,
            "the handover event and the job name Target"
        );
    })
    .await;
}

#[tokio::test]
async fn an_erasure_waits_for_the_write_that_queued_a_job_and_then_deletes_it() {
    with_install(|install| async move {
        let core = contract_for(&install, &install.current).await;
        // The lock is taken by `enqueue_in` itself: no `hold_manager` before it.
        let mut write = module_write(&install).await;
        let queued = core
            .enqueue_in(&mut write, "record", naming(&install.target))
            .await;
        assert!(queued.is_ok(), "queued: {queued:?}");
        let app = install.app(true);
        let erase = format!("/api/people/{}", install.target);
        let erasure = spawn_call(&app, Method::DELETE, erase, &install.current);
        until_waiting(&install.pool, ON_PEOPLE_LOCK, &erasure).await;
        assert!(
            !erasure.is_finished(),
            "the erasure waits for the open write"
        );
        assert_eq!(
            jobs_naming(&install.pool, &install.target).await,
            2,
            "the handover event and the job still name Target"
        );
        write.commit().await.unwrap();
        let (erased, body) = erasure.await.unwrap();
        assert_eq!(
            erased,
            StatusCode::NO_CONTENT,
            "erased after the write: {body}"
        );
        assert_eq!(
            jobs_naming(&install.pool, &install.target).await,
            0,
            "the erasure deleted the job"
        );
    })
    .await;
}

#[tokio::test]
async fn a_job_queued_in_a_write_naming_a_person_erased_before_is_refused() {
    with_install(|install| async move {
        let core = contract_for(&install, &install.current).await;
        let app = install.app(true);
        let erase = format!("/api/people/{}", install.target);
        let (status, _) = call(&app, Method::DELETE, &erase, &install.current, None).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "Target erased");
        let mut write = module_write(&install).await;
        let queued = core
            .enqueue_in(&mut write, "record", naming(&install.target))
            .await;
        write.rollback().await.unwrap();
        assert!(
            matches!(queued, Err(ContractError::PersonErased)),
            "names erased Target: {queued:?}"
        );
        assert_eq!(
            jobs_naming(&install.pool, &install.target).await,
            0,
            "no job names Target"
        );
    })
    .await;
}

#[tokio::test]
async fn a_job_queued_in_a_write_for_an_erased_manager_is_refused() {
    with_install(|install| async move {
        // Built while Current is a manager, as for a request routed before the erasure.
        let core = contract_for(&install, &install.current).await;
        // n+2 erases Current, which needs Current to manage no one: hand Target back first.
        let app = install.app(true);
        let handover = format!("/api/people/{}/handover", install.target);
        let body = serde_json::json!({ "toManagerEmail": "previous@example.test" });
        let (status, _) = call(&app, Method::POST, &handover, &install.current, Some(body)).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "handed back to previous");
        let erase = format!("/api/people/{}", install.current_id);
        let (status, _) = call(&app, Method::DELETE, &erase, &install.n_plus_2, None).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "Current erased");
        let mut write = module_write(&install).await;
        let queued = core
            .enqueue_in(&mut write, "record", naming(&install.target))
            .await;
        write.rollback().await.unwrap();
        assert!(
            matches!(queued, Err(ContractError::ManagerGone)),
            "Current is gone: {queued:?}"
        );
        assert_eq!(
            jobs_naming(&install.pool, &install.current_id).await,
            0,
            "no job queued for Current"
        );
    })
    .await;
}

#[tokio::test]
async fn a_job_queued_in_a_write_during_its_persons_erasure_is_checked_after_it() {
    with_install(|install| async move {
        let core = contract_for(&install, &install.current).await;
        let app = install.app(true);
        // The erasure is held after its job delete, holding the people lock exclusive.
        let held = hold_person_row(&install.pool, &install.target).await;
        let erase = format!("/api/people/{}", install.target);
        let erasure = spawn_call(&app, Method::DELETE, erase, &install.current);
        until_waiting(&install.pool, ON_ROW, &erasure).await;
        let mut write = module_write(&install).await;
        let target = install.target.clone();
        let enqueue = tokio::spawn(async move {
            let queued = core.enqueue_in(&mut write, "record", naming(&target)).await;
            write.rollback().await.unwrap();
            queued
        });
        until_waiting(&install.pool, ON_PEOPLE_LOCK, &enqueue).await;
        // Released before asserting, so a failure does not leave the erasure blocked.
        let waited = !enqueue.is_finished();
        held.rollback().await.unwrap();
        assert!(waited, "enqueue_in waits for the erasure");
        let (erased, body) = erasure.await.unwrap();
        assert_eq!(erased, StatusCode::NO_CONTENT, "erased: {body}");
        let queued = enqueue.await.unwrap();
        assert!(
            matches!(queued, Err(ContractError::PersonErased)),
            "checked after the erasure: {queued:?}"
        );
        // A queued job commits in its own core transaction: the write's rollback keeps it.
        assert_eq!(
            jobs_naming(&install.pool, &install.target).await,
            0,
            "no job names Target"
        );
    })
    .await;
}

#[tokio::test]
async fn a_managers_erasure_waits_for_the_write_that_queued_their_job_and_then_deletes_it() {
    with_install(|install| async move {
        let core = contract_for(&install, &install.current).await;
        // n+2 erases Current, which needs Current to manage no one: hand Target back first.
        let app = install.app(true);
        let handover = format!("/api/people/{}/handover", install.target);
        let body = serde_json::json!({ "toManagerEmail": "previous@example.test" });
        let (status, _) = call(&app, Method::POST, &handover, &install.current, Some(body)).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "handed back to previous");
        let before = jobs_naming(&install.pool, &install.current_id).await;
        // The lock is taken by `enqueue_in` itself, on the module write's transaction.
        let mut write = module_write(&install).await;
        let queued = core
            .enqueue_in(&mut write, "record", naming(&install.target))
            .await;
        assert!(queued.is_ok(), "queued: {queued:?}");
        let erase = format!("/api/people/{}", install.current_id);
        let erasure = spawn_call(&app, Method::DELETE, erase, &install.n_plus_2);
        until_waiting(&install.pool, ON_PEOPLE_LOCK, &erasure).await;
        // Read before committing, so a failure does not leave the write open.
        let waited = !erasure.is_finished();
        let pending = jobs_naming(&install.pool, &install.current_id).await;
        write.commit().await.unwrap();
        assert!(waited, "the manager's erasure waits for the open write");
        assert_eq!(pending, before + 1, "the job is queued for Current");
        let (erased, body) = erasure.await.unwrap();
        assert_eq!(
            erased,
            StatusCode::NO_CONTENT,
            "Current erased after the write: {body}"
        );
        assert_eq!(
            jobs_naming(&install.pool, &install.current_id).await,
            0,
            "the erasure deleted the job queued for Current"
        );
    })
    .await;
}

#[tokio::test]
async fn a_job_queued_in_a_write_while_an_erasure_holds_the_lock_past_its_bound_is_busy() {
    with_install(|install| async move {
        let core = contract_for(&install, &install.current).await;
        let app = install.app(true);
        // The erasure is held after its job delete, holding the people lock exclusive.
        let held = hold_person_row(&install.pool, &install.target).await;
        let erase = format!("/api/people/{}", install.target);
        let erasure = spawn_call(&app, Method::DELETE, erase, &install.current);
        until_waiting(&install.pool, ON_ROW, &erasure).await;
        let mut write = module_write(&install).await;
        // The module write's own bound governs the wait: lowered so the test stays fast.
        sqlx::query("set local lock_timeout = '200ms'")
            .execute(&mut *write)
            .await
            .unwrap();
        // Names an id the erasure does not touch, so a queued job would survive it.
        let unrelated = Uuid::new_v4().to_string();
        let erasure_held = !erasure.is_finished();
        let started = Instant::now();
        let queued = core
            .enqueue_in(&mut write, "record", naming(&unrelated))
            .await;
        let waited = started.elapsed();
        write.rollback().await.unwrap();
        held.rollback().await.unwrap();
        assert!(erasure_held, "the erasure holds the people lock");
        // Under the core's 5 s bound, with margin for a loaded runner as above: the write's
        // own 200 ms bound answered, not the core's.
        assert!(waited < Duration::from_secs(4), "busy after {waited:?}");
        assert!(
            matches!(queued, Err(ContractError::PeopleWritesBusy)),
            "busy behind the erasure: {queued:?}"
        );
        let (erased, body) = erasure.await.unwrap();
        assert_eq!(erased, StatusCode::NO_CONTENT, "erased: {body}");
        assert_eq!(
            jobs_naming(&install.pool, &unrelated).await,
            0,
            "no job queued"
        );
    })
    .await;
}

#[tokio::test]
async fn a_job_queued_in_a_write_during_its_managers_erasure_is_checked_after_it() {
    with_install(|install| async move {
        // Built while Current is a manager, as for a request routed before the erasure.
        let core = contract_for(&install, &install.current).await;
        // n+2 erases Current, which needs Current to manage no one: hand Target back first.
        let app = install.app(true);
        let handover = format!("/api/people/{}/handover", install.target);
        let body = serde_json::json!({ "toManagerEmail": "previous@example.test" });
        let (status, _) = call(&app, Method::POST, &handover, &install.current, Some(body)).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "handed back to previous");
        // The erasure is held after its job delete, holding the people lock exclusive.
        let held = hold_person_row(&install.pool, &install.current_id).await;
        let erase = format!("/api/people/{}", install.current_id);
        let erasure = spawn_call(&app, Method::DELETE, erase, &install.n_plus_2);
        until_waiting(&install.pool, ON_ROW, &erasure).await;
        let mut write = module_write(&install).await;
        let target = install.target.clone();
        let enqueue = tokio::spawn(async move {
            let queued = core.enqueue_in(&mut write, "record", naming(&target)).await;
            write.rollback().await.unwrap();
            queued
        });
        until_waiting(&install.pool, ON_PEOPLE_LOCK, &enqueue).await;
        // Released before asserting, so a failure does not leave the erasure blocked.
        let waited = !enqueue.is_finished();
        held.rollback().await.unwrap();
        assert!(waited, "enqueue_in waits for the manager's erasure");
        let (erased, body) = erasure.await.unwrap();
        assert_eq!(erased, StatusCode::NO_CONTENT, "Current erased: {body}");
        let queued = enqueue.await.unwrap();
        assert!(
            matches!(queued, Err(ContractError::ManagerGone)),
            "checked after the erasure: {queued:?}"
        );
        assert_eq!(
            jobs_naming(&install.pool, &install.current_id).await,
            0,
            "no job queued for Current"
        );
    })
    .await;
}
