//! The runner's daily tasks (lot R6, Nest's `ModuleJobs.daily`): two instances on one database
//! share one schedule and run a due daily job exactly once; a run missed while every instance
//! was down runs once at the next start; the retention purge task purges, then prunes finished
//! jobs and keeps pending ones; stopping waits for the running daily job.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use bosco_contract::PgPool;
use bosco_contract::jobs::{DailyTask, JobRunner, RunnerConfig, next_daily_run};
use bosco_core::{MasterKey, RetentionPurgeTask, RetentionService, RetentionSettings};
use time::OffsetDateTime;
use time::macros::time;

use crate::jobs::services;
use crate::{MASTER_KEY, with_install};

const NAME: &str = "test-daily";

/// Fast polling and ticking for the tests; the production lease and grace.
fn config() -> RunnerConfig {
    RunnerConfig {
        poll_interval: Duration::from_millis(50),
        tick_interval: Duration::from_millis(50),
        ..RunnerConfig::default()
    }
}

/// A daily task at 03:00 UTC that counts its runs, each taking `takes`.
fn counting(runs: &Arc<AtomicU32>, takes: Duration) -> DailyTask {
    let runs = Arc::clone(runs);
    DailyTask {
        name: NAME,
        at_utc: time!(3:00),
        run: Arc::new(move || {
            let runs = Arc::clone(&runs);
            Box::pin(async move {
                tokio::time::sleep(takes).await;
                runs.fetch_add(1, Ordering::SeqCst);
                Ok(())
            })
        }),
    }
}

fn start(pool: &PgPool, task: DailyTask) -> JobRunner {
    JobRunner::start_with_daily(services(pool), &[], vec![task], config())
}

async fn schedules(pool: &PgPool) -> Vec<(String, OffsetDateTime)> {
    sqlx::query_as("select name, next_run from bosco_jobs.schedule order by name")
        .fetch_all(pool)
        .await
        .unwrap()
}

/// The daily jobs of `name`, as (state, attempts).
async fn daily_jobs(pool: &PgPool, name: &str) -> Vec<(String, i32)> {
    sqlx::query_as("select state, attempts from bosco_jobs.job where kind = 'daily' and name = $1")
        .bind(name)
        .fetch_all(pool)
        .await
        .unwrap()
}

/// Waits until `name` has a finished daily job.
async fn finished(pool: &PgPool, name: &str) {
    let started = Instant::now();
    loop {
        let jobs = daily_jobs(pool, name).await;
        if jobs
            .iter()
            .any(|(state, _)| state == "done" || state == "failed")
        {
            return;
        }
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "{name} finished"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn wait_for_schedule(pool: &PgPool) {
    let started = Instant::now();
    while schedules(pool).await.is_empty() {
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "schedule seeded"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Moves the schedule `name` a minute into the past: due.
async fn make_due(pool: &PgPool, name: &str) {
    sqlx::query(
        "update bosco_jobs.schedule set next_run = now() - interval '1 minute' where name = $1",
    )
    .bind(name)
    .execute(pool)
    .await
    .unwrap();
}

#[tokio::test]
async fn two_runners_share_one_schedule_and_run_a_due_daily_job_exactly_once() {
    with_install(|install| async move {
        let pool = &install.pool;
        let runs = Arc::new(AtomicU32::new(0));
        let first = start(pool, counting(&runs, Duration::ZERO));
        let second = start(pool, counting(&runs, Duration::ZERO));
        wait_for_schedule(pool).await;
        // Both seeded: still one row, first due at the next 03:00 UTC, so nothing ran.
        tokio::time::sleep(Duration::from_millis(300)).await;
        let seeded = schedules(pool).await;
        assert_eq!(seeded.len(), 1, "one schedule whatever the instance count");
        assert_eq!(
            seeded[0].1,
            next_daily_run(OffsetDateTime::now_utc(), time!(3:00)),
            "first due at the next 03:00 UTC"
        );
        assert_eq!(daily_jobs(pool, NAME).await, [], "not due yet");

        make_due(pool, NAME).await;
        finished(pool, NAME).await;
        // Many more ticks of both runners: none queues it again.
        tokio::time::sleep(Duration::from_millis(500)).await;
        first.stop().await;
        second.stop().await;
        assert_eq!(runs.load(Ordering::SeqCst), 1, "the daily task ran once");
        assert_eq!(
            daily_jobs(pool, NAME).await,
            [("done".to_owned(), 1)],
            "one tick queued exactly one daily job, done in one attempt"
        );
        let after = schedules(pool).await;
        assert!(
            after[0].1 > OffsetDateTime::now_utc(),
            "moved to the next 03:00"
        );
    })
    .await;
}

#[tokio::test]
async fn a_backlog_of_module_work_does_not_hold_up_a_due_daily_schedule() {
    with_install(|install| async move {
        let pool = &install.pool;
        let runs = Arc::new(AtomicU32::new(0));
        let hosted = install.enabled().hosted.clone();
        let runner = JobRunner::start_with_daily(
            services(pool),
            &hosted,
            vec![counting(&runs, Duration::ZERO)],
            config(),
        );
        wait_for_schedule(pool).await;
        // Work the runner keeps claiming for seconds (each attempt fails: no such manager).
        sqlx::query(
            "insert into bosco_jobs.job (queue, kind, name, manager_id, max_attempts) \
             select 'bosco-module.fixture', 'job', 'record', gen_random_uuid(), 1 \
             from generate_series(1, 10000)",
        )
        .execute(pool)
        .await
        .unwrap();
        tokio::time::sleep(Duration::from_millis(200)).await;
        make_due(pool, NAME).await;
        let started = Instant::now();
        while daily_jobs(pool, NAME).await.is_empty() {
            assert!(
                started.elapsed() < Duration::from_secs(30),
                "daily job queued"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let backlog: i64 = sqlx::query_scalar(
            "select count(*) from bosco_jobs.job where kind = 'job' and state = 'pending'",
        )
        .fetch_one(pool)
        .await
        .unwrap();
        runner.stop().await;
        assert!(backlog > 0, "queued while the backlog was still draining");
    })
    .await;
}

#[tokio::test]
async fn a_daily_run_missed_while_every_instance_was_down_runs_once_at_start() {
    with_install(|install| async move {
        let pool = &install.pool;
        let runs = Arc::new(AtomicU32::new(0));
        // Seeded by an earlier start, then every instance was down for two 03:00s.
        sqlx::query(
            "insert into bosco_jobs.schedule (name, next_run) values ($1, now() - interval '2 days')",
        )
        .bind(NAME)
        .execute(pool)
        .await
        .unwrap();
        let runner = start(pool, counting(&runs, Duration::ZERO));
        finished(pool, NAME).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        runner.stop().await;
        assert_eq!(runs.load(Ordering::SeqCst), 1, "caught up once, not per missed day");
        assert_eq!(
            schedules(pool).await[0].1,
            next_daily_run(OffsetDateTime::now_utc(), time!(3:00)),
            "then at the next 03:00 UTC"
        );
    })
    .await;
}

#[tokio::test]
async fn the_retention_purge_task_purges_then_prunes_finished_jobs_and_keeps_pending_ones() {
    with_install(|install| async move {
        let pool = &install.pool;
        for (state, finished_at) in [
            ("done", Some("3 days")),
            ("failed", Some("3 days")),
            ("done", Some("0 days")),
            ("pending", None),
        ] {
            sqlx::query(
                "insert into bosco_jobs.job (queue, kind, name, manager_id, state, max_attempts, \
                 created_at, finished_at) values ('bosco-module.fixture', 'job', 'record', \
                 gen_random_uuid(), $1, 4, now() - interval '30 days', now() - $2::interval)",
            )
            .bind(state)
            .bind(finished_at)
            .execute(pool)
            .await
            .unwrap();
        }
        let keys = bosco_core::manager_keys(
            pool.clone(),
            Some(MasterKey::from_bytes(&MASTER_KEY).unwrap()),
        );
        let task = RetentionPurgeTask {
            retention: RetentionService::new(pool.clone()),
            settings: RetentionSettings {
                audit_log_days: Some(365),
                departed_people_days: Some(30),
            },
            erasure: install.enabled().erasure.clone().unwrap(),
            keys: Arc::new(keys),
            job_retention_days: 2,
        };
        let runner = JobRunner::start_with_daily(services(pool), &[], vec![task.daily()], config());
        wait_for_schedule(pool).await;
        make_due(pool, "retention-purge").await;
        finished(pool, "retention-purge").await;
        runner.stop().await;
        assert_eq!(
            daily_jobs(pool, "retention-purge").await,
            [("done".to_owned(), 1)],
            "the purge ran and succeeded"
        );
        let left: Vec<(String,)> =
            sqlx::query_as("select state from bosco_jobs.job where kind = 'job' order by state")
                .fetch_all(pool)
                .await
                .unwrap();
        assert_eq!(
            left,
            [("done".to_owned(),), ("pending".to_owned(),)],
            "finished jobs past JOB_RETENTION_DAYS pruned, recent and pending kept"
        );
        let mut purposes: Vec<String> = sqlx::query_scalar(
            "select purpose from core.audit_log where action = 'purge' and actor_person_id is null",
        )
        .fetch_all(pool)
        .await
        .unwrap();
        purposes.sort();
        assert_eq!(
            purposes,
            ["audit-log deleted=0", "departed-people erased=0"],
            "the purge traced each category"
        );
    })
    .await;
}

#[tokio::test]
async fn stopping_waits_for_the_running_daily_job_and_claims_nothing_after() {
    with_install(|install| async move {
        let pool = &install.pool;
        let runs = Arc::new(AtomicU32::new(0));
        let runner = start(pool, counting(&runs, Duration::from_millis(500)));
        wait_for_schedule(pool).await;
        make_due(pool, NAME).await;
        let started = Instant::now();
        while daily_jobs(pool, NAME).await != [("active".to_owned(), 1)] {
            assert!(
                started.elapsed() < Duration::from_secs(30),
                "daily job claimed"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let stopping = Instant::now();
        runner.stop().await;
        assert!(
            stopping.elapsed() < RunnerConfig::default().stop_grace,
            "stopped within the grace"
        );
        assert_eq!(runs.load(Ordering::SeqCst), 1, "the running job finished");
        assert_eq!(
            daily_jobs(pool, NAME).await,
            [("done".to_owned(), 1)],
            "and was recorded before the stop returned"
        );
        // Due again: no runner claims it any more.
        make_due(pool, NAME).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(
            daily_jobs(pool, NAME).await.len(),
            1,
            "nothing queued after the stop"
        );
    })
    .await;
}
