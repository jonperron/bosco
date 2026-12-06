//! The job queue's storage (lot R6, replaces pg-boss): rows in `bosco_jobs.job`, claimed with
//! `FOR UPDATE SKIP LOCKED` under a lease, and the daily schedules in `bosco_jobs.schedule`.
//! Delivery is at least once: a job whose lease runs out is taken back and run again.

use std::time::Duration;

use sqlx::{PgConnection, PgExecutor, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::DriverError;

/// What can go wrong on the job queue.
#[derive(Debug, thiserror::Error)]
pub enum JobError {
    /// The job is no longer this attempt's: its lease ran out and it went back to the queue (or
    /// another worker holds it now). The worker drops its result.
    #[error("the job's lease was lost; another attempt owns it")]
    LeaseLost,
    /// A stored kind outside the `job_kind_known` check: the schema and this build disagree.
    #[error("unknown job kind {0:?}")]
    UnknownKind(String),
    #[error("database query failed: {0}")]
    Query(#[from] DriverError),
}

impl From<sqlx::Error> for JobError {
    fn from(error: sqlx::Error) -> Self {
        Self::Query(error.into())
    }
}

/// The closed set of job kinds, the `job_kind_known` check of the schema.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobKind {
    /// A core event delivered to a module (`person.handed-over`).
    Event,
    /// Work a module queued for itself.
    Job,
    /// A core daily task, queued by its schedule.
    Daily,
}

impl JobKind {
    /// The value stored in `bosco_jobs.job.kind`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Event => "event",
            Self::Job => "job",
            Self::Daily => "daily",
        }
    }

    fn parse(value: &str) -> Result<Self, JobError> {
        match value {
            "event" => Ok(Self::Event),
            "job" => Ok(Self::Job),
            "daily" => Ok(Self::Daily),
            other => Err(JobError::UnknownKind(other.to_owned())),
        }
    }
}

/// A job to queue. Checking the data (size, shape, declared name) is the caller's job.
#[derive(Debug, Clone, PartialEq)]
pub struct NewJob<'a> {
    /// `bosco-module.<name>` or `bosco-core.<task>`.
    pub queue: &'a str,
    pub kind: JobKind,
    pub name: &'a str,
    /// The core's manager for the job; `None` for a daily task.
    pub manager_id: Option<Uuid>,
    pub data: &'a serde_json::Value,
    /// Runs allowed in all, the first included (4 for module work, 1 for a daily task).
    pub max_attempts: i32,
    /// How long after the insert the job becomes due; zero runs it as soon as a worker is free.
    pub delay: Duration,
}

/// A job a worker holds until its lease runs out.
#[derive(Debug, Clone, PartialEq)]
pub struct ClaimedJob {
    pub id: Uuid,
    pub queue: String,
    pub kind: JobKind,
    pub name: String,
    pub manager_id: Option<Uuid>,
    pub data: serde_json::Value,
    /// This attempt's number, from 1: it ties [`complete`] and [`fail`] to this attempt.
    pub attempt: i32,
    pub max_attempts: i32,
}

/// What [`fail`] did with the job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailOutcome {
    /// Back in the queue, not before `run_after`.
    Retry { run_after: OffsetDateTime },
    /// Every attempt is spent: the job stays `failed` until pruned.
    Failed,
}

/// Whether `data` holds, as any string value matched as the erasure matches job rows, the id
/// of a person whose erasure committed (their `erase` audit entry, which outlives them).
// shortcut: scans the audit log (no index on the subject); add a partial index
// `(subject_person_id) where action = 'erase'` if enqueue latency shows it.
pub async fn names_erased_person(
    executor: impl PgExecutor<'_>,
    data: &serde_json::Value,
) -> Result<bool, JobError> {
    // Only the canonical lowercase form can equal a uuid's text, as in the erasure's match.
    let erased: bool = sqlx::query_scalar(
        r#"select exists (
             select 1 from core.audit_log a
             where a.action = 'erase' and a.subject_person_id in (
               select case
                 when lower(value #>> '{}')
                   ~ '^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$'
                 then lower(value #>> '{}')::uuid end
               from jsonb_path_query($1, 'strict $.** ? (@.type() == "string")') as value))"#,
    )
    .bind(data)
    .fetch_one(executor)
    .await?;
    Ok(erased)
}

/// Queues a job on the caller's connection, so it commits or rolls back with the caller's
/// transaction. Answers the job's id.
pub async fn enqueue(conn: &mut PgConnection, job: &NewJob<'_>) -> Result<Uuid, JobError> {
    let id = sqlx::query_scalar!(
        "insert into bosco_jobs.job (queue, kind, name, manager_id, data, max_attempts, run_after)
         values ($1, $2, $3, $4, $5, $6, now() + make_interval(secs => $7)) returning id",
        job.queue,
        job.kind.as_str(),
        job.name,
        job.manager_id,
        job.data,
        job.max_attempts,
        job.delay.as_secs_f64(),
    )
    .fetch_one(conn)
    .await?;
    Ok(id)
}

/// Takes the oldest due pending job of `queues`, if any, and holds it for `lease`. Two callers
/// never get the same row: a row another transaction is claiming is skipped, not waited for.
/// A kind this build does not know (a newer schema) is left in the queue, attempts untouched.
pub async fn claim(
    executor: impl PgExecutor<'_>,
    queues: &[String],
    lease: Duration,
) -> Result<Option<ClaimedJob>, JobError> {
    let row = sqlx::query!(
        "update bosco_jobs.job
         set state = 'active', attempts = attempts + 1, locked_until = clock_timestamp() + make_interval(secs => $2)
         where id = (
           select id from bosco_jobs.job
           where state = 'pending' and run_after <= clock_timestamp() and queue = any($1)
             and kind in ('event', 'job', 'daily')
           order by run_after, created_at
           for update skip locked
           limit 1
         )
         returning id, queue, kind, name, manager_id, data, attempts, max_attempts",
        queues,
        lease.as_secs_f64(),
    )
    .fetch_optional(executor)
    .await?;
    row.map(|row| {
        Ok(ClaimedJob {
            id: row.id,
            queue: row.queue,
            kind: JobKind::parse(&row.kind)?,
            name: row.name,
            manager_id: row.manager_id,
            data: row.data,
            attempt: row.attempts,
            max_attempts: row.max_attempts,
        })
    })
    .transpose()
}

/// Marks the claimed attempt done. [`JobError::LeaseLost`] once the job was taken back by
/// [`expire_leases`]; a lease past its end but not yet taken back still completes.
pub async fn complete(executor: impl PgExecutor<'_>, job: &ClaimedJob) -> Result<(), JobError> {
    let done = sqlx::query!(
        "update bosco_jobs.job
         set state = 'done', locked_until = null, finished_at = clock_timestamp()
         where id = $1 and state = 'active' and attempts = $2",
        job.id,
        job.attempt,
    )
    .execute(executor)
    .await?;
    match done.rows_affected() {
        0 => Err(JobError::LeaseLost),
        _ => Ok(()),
    }
}

/// Records the claimed attempt's failure. While attempts are left the job waits
/// `min(5 s * 2^(attempt - 1), 300 s)` in the queue; after the last one it is `failed`.
/// `error` is stored as given, cut to 1000 characters: pass the error's name and message, never
/// row values or driver detail.
pub async fn fail(
    executor: impl PgExecutor<'_>,
    job: &ClaimedJob,
    error: &str,
) -> Result<FailOutcome, JobError> {
    record_failure(executor, job, error, true).await
}

/// Like [`fail`], but the job is `failed` at once whatever attempts are left: for a failure a
/// retry cannot cure.
pub async fn fail_for_good(
    executor: impl PgExecutor<'_>,
    job: &ClaimedJob,
    error: &str,
) -> Result<FailOutcome, JobError> {
    record_failure(executor, job, error, false).await
}

/// Puts the claimed job back in the queue for `wait` and gives its attempt back: for a run
/// refused before it could do its work (the manager's mail cap), which must neither spend the
/// job's retries nor drop it. Answers when it runs again. The next claim reuses this attempt's
/// number, so the caller must not settle `job` afterwards. `error` is stored as in [`fail`].
pub async fn defer(
    executor: impl PgExecutor<'_>,
    job: &ClaimedJob,
    wait: Duration,
    error: &str,
) -> Result<OffsetDateTime, JobError> {
    let run_after = sqlx::query_scalar!(
        "update bosco_jobs.job
         set state = 'pending', attempts = attempts - 1, locked_until = null,
             run_after = clock_timestamp() + make_interval(secs => $3),
             last_error = left($4, 1000)
         where id = $1 and state = 'active' and attempts = $2
         returning run_after",
        job.id,
        job.attempt,
        wait.as_secs_f64(),
        error,
    )
    .fetch_optional(executor)
    .await?
    .ok_or(JobError::LeaseLost)?;
    Ok(run_after)
}

async fn record_failure(
    executor: impl PgExecutor<'_>,
    job: &ClaimedJob,
    error: &str,
    may_retry: bool,
) -> Result<FailOutcome, JobError> {
    // The exponent stops at 6 (320 s, past the cap) so a large attempt count cannot overflow.
    let row = sqlx::query!(
        r#"update bosco_jobs.job
           set state = case when ($4 and attempts < max_attempts) then 'pending' else 'failed' end,
               run_after = case when ($4 and attempts < max_attempts)
                 then clock_timestamp() + least(
                   interval '5 seconds' * power(2, least(attempts - 1, 6)),
                   interval '300 seconds')
                 else run_after end,
               finished_at = case when ($4 and attempts < max_attempts) then null else clock_timestamp() end,
               locked_until = null,
               last_error = left($3, 1000)
           where id = $1 and state = 'active' and attempts = $2
           returning state, run_after"#,
        job.id,
        job.attempt,
        error,
        may_retry,
    )
    .fetch_optional(executor)
    .await?
    .ok_or(JobError::LeaseLost)?;
    Ok(match row.state.as_str() {
        "pending" => FailOutcome::Retry {
            run_after: row.run_after,
        },
        _ => FailOutcome::Failed,
    })
}

/// Takes back the jobs whose lease ran out (a crashed or stuck worker): to the queue while
/// attempts are left, otherwise `failed`. Answers how many were taken back.
pub async fn expire_leases(executor: impl PgExecutor<'_>) -> Result<u64, JobError> {
    let expired = sqlx::query!(
        "update bosco_jobs.job
         set state = case when attempts < max_attempts then 'pending' else 'failed' end,
             finished_at = case when attempts < max_attempts then null else clock_timestamp() end,
             locked_until = null,
             last_error = 'lease expired'
         where state = 'active' and locked_until < clock_timestamp()"
    )
    .execute(executor)
    .await?;
    Ok(expired.rows_affected())
}

/// Deletes the `done` and `failed` jobs finished before `before`. Pending and active jobs are
/// never pruned: a disabled module's work waits for it. Answers how many went.
pub async fn prune(executor: impl PgExecutor<'_>, before: OffsetDateTime) -> Result<u64, JobError> {
    let pruned = sqlx::query!(
        "delete from bosco_jobs.job
         where state in ('done', 'failed') and finished_at < $1",
        before,
    )
    .execute(executor)
    .await?;
    Ok(pruned.rows_affected())
}

/// Creates the schedule `name`, first due at `next_run`, unless it exists: every instance seeds
/// at startup and there is still one schedule. A writer stalled on the row fails it after 5 s,
/// as [`tick_schedule`], rather than holding up the runner.
pub async fn seed_schedule(
    pool: &PgPool,
    name: &str,
    next_run: OffsetDateTime,
) -> Result<(), JobError> {
    let mut tx = pool.begin().await?;
    sqlx::query!("set local lock_timeout = '5s'")
        .execute(&mut *tx)
        .await?;
    sqlx::query!(
        "insert into bosco_jobs.schedule (name, next_run) values ($1, $2)
         on conflict (name) do nothing",
        name,
        next_run,
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// If the schedule `name` is due, moves it to `next_run` and queues its daily job on `queue`,
/// in one transaction. Of several instances ticking at once only one finds it due: the others
/// wait on the row and then see the new `next_run`. A `next_run` not in the future queues
/// nothing, so a caller's clock running behind cannot queue the job on every tick. Answers
/// whether a job was queued.
pub async fn tick_schedule(
    pool: &PgPool,
    name: &str,
    queue: &str,
    next_run: OffsetDateTime,
) -> Result<bool, JobError> {
    let mut tx = pool.begin().await?;
    // A stalled holder of the row fails this tick (a query error) instead of pinning a connection.
    sqlx::query!("set local lock_timeout = '5s'")
        .execute(&mut *tx)
        .await?;
    let advanced = sqlx::query_scalar!(
        "update bosco_jobs.schedule set next_run = $2
         where name = $1 and next_run <= clock_timestamp() and $2 > clock_timestamp()
         returning name",
        name,
        next_run,
    )
    .fetch_optional(&mut *tx)
    .await?;
    if advanced.is_none() {
        tx.rollback().await?;
        return Ok(false);
    }
    let job = NewJob {
        queue,
        kind: JobKind::Daily,
        name,
        manager_id: None,
        data: &serde_json::json!({}),
        max_attempts: 1,
        delay: Duration::ZERO,
    };
    enqueue(&mut tx, &job).await?;
    tx.commit().await?;
    Ok(true)
}
