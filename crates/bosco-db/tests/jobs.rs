//! The job queue storage (lot R6): claims, retries, leases, pruning and the daily schedule,
//! against the compose Postgres.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::collections::HashSet;
use std::time::Duration;

use bosco_db::jobs::{
    ClaimedJob, FailOutcome, JobError, JobKind, NewJob, claim, complete, defer, enqueue,
    expire_leases, fail, fail_for_good, prune, seed_schedule, tick_schedule,
};
use common::with_migrated_pool;
use serde_json::json;
use sqlx::{Acquire, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

const QUEUE: &str = "bosco-module.fixture";
const LEASE: Duration = Duration::from_secs(900);

fn queues() -> Vec<String> {
    vec![QUEUE.to_owned()]
}

async fn enqueue_on(pool: &PgPool, queue: &str, max_attempts: i32) -> Uuid {
    let data = json!({ "n": 1 });
    let job = NewJob {
        queue,
        kind: JobKind::Job,
        name: "record",
        manager_id: Some(Uuid::from_u128(1)),
        data: &data,
        max_attempts,
        delay: Duration::ZERO,
    };
    let mut conn = pool.acquire().await.unwrap();
    enqueue(&mut conn, &job).await.unwrap()
}

async fn claim_one(pool: &PgPool) -> ClaimedJob {
    claim(pool, &queues(), LEASE)
        .await
        .unwrap()
        .expect("a due job to claim")
}

async fn state_of(pool: &PgPool, id: Uuid) -> (String, Option<String>, bool) {
    sqlx::query_as(
        "select state, last_error, finished_at is not null from bosco_jobs.job where id = $1",
    )
    .bind(id)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn make_due(pool: &PgPool, id: Uuid) {
    sqlx::query("update bosco_jobs.job set run_after = now() where id = $1")
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
}

async fn db_now(pool: &PgPool) -> OffsetDateTime {
    sqlx::query_scalar("select now()")
        .fetch_one(pool)
        .await
        .unwrap()
}

/// The delay is the documented one, never shorter (`before` was read first), and at most a few
/// seconds longer for the time the call took.
fn assert_backoff(delay: time::Duration, seconds: i64, case: &str) {
    let expected = time::Duration::seconds(seconds);
    assert!(
        delay >= expected && delay < expected + time::Duration::seconds(5),
        "{case}: {delay}"
    );
}

async fn job_count(pool: &PgPool) -> i64 {
    sqlx::query_scalar("select count(*) from bosco_jobs.job")
        .fetch_one(pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_delayed_job_waits_for_its_delay() {
    with_migrated_pool(|pool, _| async move {
        let data = json!({ "n": 1 });
        let job = NewJob {
            queue: QUEUE,
            kind: JobKind::Job,
            name: "record",
            manager_id: Some(Uuid::from_u128(1)),
            data: &data,
            max_attempts: 4,
            delay: Duration::from_secs(3600),
        };
        let before = db_now(&pool).await;
        let mut conn = pool.acquire().await.unwrap();
        let id = enqueue(&mut conn, &job).await.unwrap();
        drop(conn);
        let run_after: OffsetDateTime =
            sqlx::query_scalar("select run_after from bosco_jobs.job where id = $1")
                .bind(id)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_backoff(run_after - before, 3600, "due an hour later");
        assert!(
            claim(&pool, &queues(), LEASE).await.unwrap().is_none(),
            "not claimed before it is due"
        );
        make_due(&pool, id).await;
        assert_eq!(claim_one(&pool).await.id, id, "claimed once due");
    })
    .await;
}

#[tokio::test]
async fn a_claim_skips_the_row_another_transaction_is_holding() {
    with_migrated_pool(|pool, _| async move {
        let first = enqueue_on(&pool, QUEUE, 4).await;
        let second = enqueue_on(&pool, QUEUE, 4).await;
        let mut holder = pool.acquire().await.unwrap();
        let mut tx = holder.begin().await.unwrap();
        let held = claim(&mut *tx, &queues(), LEASE).await.unwrap().unwrap();
        // The other connection neither waits for the held row nor gets it.
        let other = claim_one(&pool).await;
        assert_ne!(held.id, other.id);
        assert_eq!(
            HashSet::from([held.id, other.id]),
            HashSet::from([first, second])
        );
        assert!(claim(&pool, &queues(), LEASE).await.unwrap().is_none());
        tx.commit().await.unwrap();
    })
    .await;
}

#[tokio::test]
async fn two_connections_claiming_concurrently_never_get_the_same_row() {
    with_migrated_pool(|pool, _| async move {
        let mut queued = HashSet::new();
        for _ in 0..40 {
            queued.insert(enqueue_on(&pool, QUEUE, 4).await);
        }
        let worker = |pool: PgPool| async move {
            let mut conn = pool.acquire().await.unwrap();
            let mut claimed = Vec::new();
            while let Some(job) = claim(&mut *conn, &queues(), LEASE).await.unwrap() {
                claimed.push(job.id);
            }
            claimed
        };
        let (left, right) = tokio::join!(
            tokio::spawn(worker(pool.clone())),
            tokio::spawn(worker(pool.clone()))
        );
        let (left, right) = (left.unwrap(), right.unwrap());
        let mut all: Vec<Uuid> = left.iter().chain(&right).copied().collect();
        all.sort();
        all.dedup();
        assert_eq!(
            all.len(),
            left.len() + right.len(),
            "a row was claimed twice"
        );
        assert_eq!(all.into_iter().collect::<HashSet<_>>(), queued);
    })
    .await;
}

#[tokio::test]
async fn claims_only_due_jobs_of_the_given_queues() {
    with_migrated_pool(|pool, _| async move {
        enqueue_on(&pool, "bosco-module.other", 4).await;
        let later = enqueue_on(&pool, QUEUE, 4).await;
        sqlx::query(
            "update bosco_jobs.job set run_after = now() + interval '1 hour' where id = $1",
        )
        .bind(later)
        .execute(&pool)
        .await
        .unwrap();
        assert!(claim(&pool, &queues(), LEASE).await.unwrap().is_none());
        assert!(claim(&pool, &[], LEASE).await.unwrap().is_none());
        make_due(&pool, later).await;
        let job = claim_one(&pool).await;
        assert_eq!((job.id, job.attempt, job.kind), (later, 1, JobKind::Job));
        assert_eq!(
            (job.name.as_str(), &job.data),
            ("record", &json!({ "n": 1 }))
        );
    })
    .await;
}

#[tokio::test]
async fn a_completed_job_is_done_and_leaves_the_queue() {
    with_migrated_pool(|pool, _| async move {
        let id = enqueue_on(&pool, QUEUE, 4).await;
        let job = claim_one(&pool).await;
        complete(&pool, &job).await.unwrap();
        assert_eq!(state_of(&pool, id).await, ("done".to_owned(), None, true));
        assert!(claim(&pool, &queues(), LEASE).await.unwrap().is_none());
        assert!(matches!(
            complete(&pool, &job).await,
            Err(JobError::LeaseLost)
        ));
    })
    .await;
}

#[tokio::test]
async fn a_failure_for_good_fails_the_job_with_attempts_left() {
    with_migrated_pool(|pool, _| async move {
        let id = enqueue_on(&pool, QUEUE, 4).await;
        let job = claim_one(&pool).await;
        assert_eq!(
            fail_for_good(&pool, &job, "Error: gone").await.unwrap(),
            FailOutcome::Failed
        );
        assert_eq!(
            state_of(&pool, id).await,
            ("failed".to_owned(), Some("Error: gone".to_owned()), true)
        );
        assert!(claim(&pool, &queues(), LEASE).await.unwrap().is_none());
    })
    .await;
}

#[tokio::test]
async fn a_deferred_job_waits_the_given_time_and_keeps_its_attempts() {
    with_migrated_pool(|pool, _| async move {
        let id = enqueue_on(&pool, QUEUE, 1).await;
        // More deferrals than attempts allowed: none of them spends one.
        for round in 1..=3 {
            let job = claim_one(&pool).await;
            assert_eq!(job.attempt, 1, "round {round}: the attempt was given back");
            let before = db_now(&pool).await;
            let wait = Duration::from_secs(1800);
            let run_after = defer(&pool, &job, wait, "Error: capped").await.unwrap();
            assert_backoff(run_after - before, 1800, &format!("round {round}"));
            assert_eq!(
                state_of(&pool, id).await,
                (
                    "pending".to_owned(),
                    Some("Error: capped".to_owned()),
                    false
                ),
                "round {round}"
            );
            assert!(claim(&pool, &queues(), LEASE).await.unwrap().is_none());
            // The deferred attempt no longer holds the job.
            assert!(matches!(
                defer(&pool, &job, wait, "late").await,
                Err(JobError::LeaseLost)
            ));
            make_due(&pool, id).await;
        }
        let job = claim_one(&pool).await;
        complete(&pool, &job).await.unwrap();
        assert_eq!(state_of(&pool, id).await.0, "done");
    })
    .await;
}

#[tokio::test]
async fn a_deferral_after_the_lease_was_taken_back_is_refused() {
    with_migrated_pool(|pool, _| async move {
        let id = enqueue_on(&pool, QUEUE, 2).await;
        let crashed = claim(&pool, &queues(), Duration::ZERO)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(expire_leases(&pool).await.unwrap(), 1);
        let retried = claim_one(&pool).await;
        assert!(matches!(
            defer(&pool, &crashed, Duration::from_secs(60), "late").await,
            Err(JobError::LeaseLost)
        ));
        assert_eq!(
            state_of(&pool, id).await.0,
            "active",
            "the new attempt keeps it"
        );
        complete(&pool, &retried).await.unwrap();
    })
    .await;
}

#[tokio::test]
async fn a_failure_backs_off_then_fails_once_every_attempt_is_spent() {
    with_migrated_pool(|pool, _| async move {
        let id = enqueue_on(&pool, QUEUE, 3).await;
        for (attempt, wait) in [(1, 5), (2, 10)] {
            let job = claim_one(&pool).await;
            assert_eq!(job.attempt, attempt);
            let before = db_now(&pool).await;
            let FailOutcome::Retry { run_after } = fail(&pool, &job, "Error: boom").await.unwrap()
            else {
                panic!("attempt {attempt} of 3 should be retried");
            };
            assert_backoff(run_after - before, wait, &format!("attempt {attempt}"));
            assert_eq!(state_of(&pool, id).await.0, "pending");
            // Not claimable before its backoff ends.
            assert!(claim(&pool, &queues(), LEASE).await.unwrap().is_none());
            make_due(&pool, id).await;
        }
        let job = claim_one(&pool).await;
        assert_eq!(
            fail(&pool, &job, "Error: boom").await.unwrap(),
            FailOutcome::Failed
        );
        assert_eq!(
            state_of(&pool, id).await,
            ("failed".to_owned(), Some("Error: boom".to_owned()), true)
        );
        assert!(claim(&pool, &queues(), LEASE).await.unwrap().is_none());
    })
    .await;
}

#[tokio::test]
async fn the_backoff_stops_at_five_minutes() {
    with_migrated_pool(|pool, _| async move {
        let id = enqueue_on(&pool, QUEUE, 100).await;
        sqlx::query("update bosco_jobs.job set attempts = 60 where id = $1")
            .bind(id)
            .execute(&pool)
            .await
            .unwrap();
        let job = claim_one(&pool).await;
        let before = db_now(&pool).await;
        let FailOutcome::Retry { run_after } = fail(&pool, &job, "Error: boom").await.unwrap()
        else {
            panic!("attempt 61 of 100 should be retried");
        };
        assert_backoff(run_after - before, 300, "attempt 61");
    })
    .await;
}

#[tokio::test]
async fn an_expired_lease_returns_the_job_to_the_queue_and_fences_the_old_attempt() {
    with_migrated_pool(|pool, _| async move {
        let id = enqueue_on(&pool, QUEUE, 2).await;
        let crashed = claim(&pool, &queues(), Duration::ZERO)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(expire_leases(&pool).await.unwrap(), 1);
        assert_eq!(
            state_of(&pool, id).await,
            (
                "pending".to_owned(),
                Some("lease expired".to_owned()),
                false
            )
        );
        let retried = claim(&pool, &queues(), Duration::ZERO)
            .await
            .unwrap()
            .unwrap();
        assert_eq!((retried.id, retried.attempt), (id, 2));
        // The crashed worker coming back cannot settle the attempt it lost.
        assert!(matches!(
            complete(&pool, &crashed).await,
            Err(JobError::LeaseLost)
        ));
        assert!(matches!(
            fail(&pool, &crashed, "late").await,
            Err(JobError::LeaseLost)
        ));
        // Its last attempt expired too: failed.
        assert_eq!(expire_leases(&pool).await.unwrap(), 1);
        assert_eq!(state_of(&pool, id).await.0, "failed");
    })
    .await;
}

#[tokio::test]
async fn a_lease_still_running_is_not_expired() {
    with_migrated_pool(|pool, _| async move {
        let id = enqueue_on(&pool, QUEUE, 4).await;
        claim_one(&pool).await;
        assert_eq!(expire_leases(&pool).await.unwrap(), 0);
        assert_eq!(state_of(&pool, id).await.0, "active");
    })
    .await;
}

#[tokio::test]
async fn prune_deletes_old_finished_jobs_and_keeps_pending_ones() {
    with_migrated_pool(|pool, _| async move {
        let mut ids = Vec::new();
        for _ in 0..5 {
            ids.push(enqueue_on(&pool, QUEUE, 4).await);
        }
        let [old_done, old_failed, recent_done, pending, active] = ids[..] else {
            panic!("five jobs were queued")
        };
        for (id, state, age) in [
            (old_done, "done", "10 days"),
            (old_failed, "failed", "10 days"),
            (recent_done, "done", "1 hour"),
            (active, "active", "10 days"),
        ] {
            sqlx::query(
                "update bosco_jobs.job set state = $2, finished_at = now() - $3::interval
                 where id = $1",
            )
            .bind(id)
            .bind(state)
            .bind(age)
            .execute(&pool)
            .await
            .unwrap();
        }
        // A pending job queued long ago (a disabled module's work) stays.
        sqlx::query(
            "update bosco_jobs.job set created_at = now() - interval '1 year' where id = $1",
        )
        .bind(pending)
        .execute(&pool)
        .await
        .unwrap();
        let cutoff = db_now(&pool).await - time::Duration::days(1);
        assert_eq!(prune(&pool, cutoff).await.unwrap(), 2);
        let left: HashSet<Uuid> = sqlx::query_scalar("select id from bosco_jobs.job")
            .fetch_all(&pool)
            .await
            .unwrap()
            .into_iter()
            .collect();
        assert_eq!(left, HashSet::from([recent_done, pending, active]));
    })
    .await;
}

#[tokio::test]
async fn an_enqueue_in_a_rolled_back_transaction_leaves_nothing() {
    with_migrated_pool(|pool, _| async move {
        let data = json!({ "personId": "00000000-0000-0000-0000-000000000002" });
        let job = NewJob {
            queue: QUEUE,
            kind: JobKind::Event,
            name: "person.handed-over",
            manager_id: Some(Uuid::from_u128(1)),
            data: &data,
            max_attempts: 4,
            delay: Duration::ZERO,
        };
        let mut tx = pool.begin().await.unwrap();
        enqueue(&mut tx, &job).await.unwrap();
        tx.rollback().await.unwrap();
        assert_eq!(job_count(&pool).await, 0);
        let mut tx = pool.begin().await.unwrap();
        let id = enqueue(&mut tx, &job).await.unwrap();
        tx.commit().await.unwrap();
        assert_eq!(claim_one(&pool).await.id, id);
    })
    .await;
}

const SCHEDULE: &str = "retention-purge";
const DAILY_QUEUE: &str = "bosco-core.retention-purge";

#[tokio::test]
async fn seeding_twice_keeps_one_schedule_and_its_first_time() {
    with_migrated_pool(|pool, _| async move {
        let first = OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap();
        seed_schedule(&pool, SCHEDULE, first).await.unwrap();
        seed_schedule(&pool, SCHEDULE, first + time::Duration::days(1))
            .await
            .unwrap();
        let rows: Vec<OffsetDateTime> =
            sqlx::query_scalar("select next_run from bosco_jobs.schedule")
                .fetch_all(&pool)
                .await
                .unwrap();
        assert_eq!(rows, [first]);
    })
    .await;
}

#[tokio::test]
async fn a_schedule_not_yet_due_queues_nothing() {
    with_migrated_pool(|pool, _| async move {
        let future = db_now(&pool).await + time::Duration::hours(1);
        seed_schedule(&pool, SCHEDULE, future).await.unwrap();
        let next = future + time::Duration::days(1);
        assert!(
            !tick_schedule(&pool, SCHEDULE, DAILY_QUEUE, next)
                .await
                .unwrap()
        );
        assert!(
            !tick_schedule(&pool, "unknown", DAILY_QUEUE, next)
                .await
                .unwrap()
        );
        assert_eq!(job_count(&pool).await, 0);
    })
    .await;
}

#[tokio::test]
async fn two_concurrent_ticks_queue_exactly_one_daily_job() {
    with_migrated_pool(|pool, _| async move {
        let now = db_now(&pool).await;
        seed_schedule(&pool, SCHEDULE, now).await.unwrap();
        let next = now + time::Duration::days(1);
        for round in 0..10 {
            sqlx::query("update bosco_jobs.schedule set next_run = now() - interval '1 second'")
                .execute(&pool)
                .await
                .unwrap();
            let (left, right) = tokio::join!(
                tokio::spawn({
                    let pool = pool.clone();
                    async move { tick_schedule(&pool, SCHEDULE, DAILY_QUEUE, next).await }
                }),
                tokio::spawn({
                    let pool = pool.clone();
                    async move { tick_schedule(&pool, SCHEDULE, DAILY_QUEUE, next).await }
                })
            );
            let won = [left.unwrap().unwrap(), right.unwrap().unwrap()];
            assert_eq!(
                won.iter().filter(|won| **won).count(),
                1,
                "round {round}: {won:?}"
            );
        }
        let jobs: Vec<(String, String, String, Option<Uuid>, i32)> = sqlx::query_as(
            "select queue, kind, name, manager_id, max_attempts from bosco_jobs.job",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(jobs.len(), 10);
        assert!(jobs.iter().all(|job| *job
            == (
                DAILY_QUEUE.to_owned(),
                "daily".to_owned(),
                SCHEDULE.to_owned(),
                None,
                1
            )));
        let stored: OffsetDateTime = sqlx::query_scalar("select next_run from bosco_jobs.schedule")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(stored, next);
    })
    .await;
}

#[tokio::test]
async fn a_tick_with_a_next_run_not_in_the_future_queues_nothing() {
    with_migrated_pool(|pool, _| async move {
        let now = db_now(&pool).await;
        let due = now - time::Duration::minutes(1);
        seed_schedule(&pool, SCHEDULE, due).await.unwrap();
        // A caller whose clock runs behind computes a next run already past.
        let past = now - time::Duration::seconds(1);
        assert!(
            !tick_schedule(&pool, SCHEDULE, DAILY_QUEUE, past)
                .await
                .unwrap()
        );
        assert_eq!(job_count(&pool).await, 0);
        let stored: OffsetDateTime = sqlx::query_scalar("select next_run from bosco_jobs.schedule")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(stored, due);
    })
    .await;
}

#[tokio::test]
async fn a_long_error_is_stored_cut_to_a_thousand_characters() {
    with_migrated_pool(|pool, _| async move {
        let id = enqueue_on(&pool, QUEUE, 1).await;
        let job = claim_one(&pool).await;
        fail(&pool, &job, &"e".repeat(5000)).await.unwrap();
        assert_eq!(state_of(&pool, id).await.1.unwrap(), "e".repeat(1000));
    })
    .await;
}

#[tokio::test]
async fn refuses_a_job_with_no_attempt_allowed() {
    with_migrated_pool(|pool, _| async move {
        let data = json!({});
        let job = NewJob {
            queue: QUEUE,
            kind: JobKind::Job,
            name: "record",
            manager_id: None,
            data: &data,
            max_attempts: 0,
            delay: Duration::ZERO,
        };
        let mut conn = pool.acquire().await.unwrap();
        let Err(JobError::Query(error)) = enqueue(&mut conn, &job).await else {
            panic!("max_attempts 0 should be refused");
        };
        assert_eq!(error.constraint(), Some("job_attempts_in_range"));
    })
    .await;
}

#[tokio::test]
async fn a_kind_this_build_does_not_know_is_left_unclaimed_with_its_attempts() {
    with_migrated_pool(|pool, _| async move {
        // A newer schema: the kind check is widened and a newer instance queues a new kind.
        sqlx::query("alter table bosco_jobs.job drop constraint job_kind_known")
            .execute(&pool)
            .await
            .unwrap();
        let id: Uuid = sqlx::query_scalar(
            "insert into bosco_jobs.job (queue, kind, name, max_attempts)
             values ($1, 'future', 'later', 4) returning id",
        )
        .bind(QUEUE)
        .fetch_one(&pool)
        .await
        .unwrap();
        for _ in 0..5 {
            assert!(claim(&pool, &queues(), LEASE).await.unwrap().is_none());
        }
        let (state, attempts): (String, i32) =
            sqlx::query_as("select state, attempts from bosco_jobs.job where id = $1")
                .bind(id)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!((state.as_str(), attempts), ("pending", 0));
    })
    .await;
}

#[tokio::test]
async fn a_tick_waiting_on_a_stalled_schedule_row_fails_instead_of_waiting_forever() {
    with_migrated_pool(|pool, _| async move {
        let now = db_now(&pool).await;
        seed_schedule(&pool, SCHEDULE, now).await.unwrap();
        let mut holder = pool.begin().await.unwrap();
        sqlx::query("select 1 from bosco_jobs.schedule for update")
            .execute(&mut *holder)
            .await
            .unwrap();
        let started = std::time::Instant::now();
        let stalled =
            tick_schedule(&pool, SCHEDULE, DAILY_QUEUE, now + time::Duration::days(1)).await;
        assert!(matches!(stalled, Err(JobError::Query(_))), "{stalled:?}");
        assert!(started.elapsed() < Duration::from_secs(30));
        holder.rollback().await.unwrap();
    })
    .await;
}

#[tokio::test]
async fn a_seed_blocked_by_a_stalled_writer_fails_instead_of_waiting() {
    with_migrated_pool(|pool, _| async move {
        let mut holder = pool.begin().await.unwrap();
        sqlx::query("insert into bosco_jobs.schedule (name, next_run) values ($1, now())")
            .bind(SCHEDULE)
            .execute(&mut *holder)
            .await
            .unwrap();
        let seeded = tokio::time::timeout(
            Duration::from_secs(15),
            seed_schedule(&pool, SCHEDULE, OffsetDateTime::now_utc()),
        )
        .await;
        holder.rollback().await.unwrap();
        let seeded = seeded.expect("the seed gives up within its lock timeout");
        assert!(matches!(seeded, Err(JobError::Query(_))), "{seeded:?}");
    })
    .await;
}
