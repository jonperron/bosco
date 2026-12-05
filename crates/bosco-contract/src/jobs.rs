//! The job runner (lot R6; replaces Nest's pg-boss workers, `ModuleJobs.run`): one tokio task
//! that takes the enabled modules' events and jobs from `bosco_jobs` one at a time and hands
//! each to its module with the contract of the manager the core stored with it.
//!
//! Delivery is at least once, as with pg-boss: a job whose handler crashed or outran its lease
//! goes back to the queue and runs again, on this instance or another. Two runners never hold
//! the same job (`bosco_db::jobs::claim`).
//!
//! It also runs the core's daily tasks ([`DailyTask`], Nest's `ModuleJobs.daily`): about once a
//! minute it seeds and ticks each one's schedule, and runs its job like any other. A run missed
//! while every instance was down is queued at the next start.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use bosco_db::jobs::{self, ClaimedJob, FailOutcome, JobError, JobKind};
use serde_json::{Map, Value};
use time::{OffsetDateTime, Time, UtcOffset};
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tracing::instrument::WithSubscriber;

use crate::module::{Module, ModuleDatabase, ModuleError, ModuleEvent, ModuleServices};
use crate::module_jobs::{PERSON_HANDED_OVER, module_queue, parse_person_handed_over};
use crate::{ContractError, RightsError};

/// How the runner paces itself; [`Default`] is the production setting.
#[derive(Debug, Clone, Copy)]
pub struct RunnerConfig {
    /// The wait between two looks at an empty queue (pg-boss's default, 2 s).
    pub poll_interval: Duration,
    /// How long a run holds its job before another runner may take it back (pg-boss's
    /// `expireInSeconds` default, 15 minutes).
    pub lease: Duration,
    /// How long [`JobRunner::stop`] waits for the running handler (Nest's 10 s).
    pub stop_grace: Duration,
    /// The wait between two ticks of the daily schedules (about a minute).
    pub tick_interval: Duration,
}

/// Why a daily task's run failed; stored with its job as `DailyTaskFailed: <text>`, so the text
/// carries no row values.
pub type DailyError = Box<dyn std::error::Error + Send + Sync>;

/// One run of a daily task.
pub type DailyFuture = Pin<Box<dyn Future<Output = Result<(), DailyError>> + Send>>;

/// A core task run once a day at `at_utc` (Nest's `ModuleJobs.daily`), whatever the number of
/// instances: one schedule row named `name`, its jobs on the queue [`daily_queue`], one attempt.
#[derive(Clone)]
pub struct DailyTask {
    pub name: &'static str,
    pub at_utc: Time,
    pub run: Arc<dyn Fn() -> DailyFuture + Send + Sync>,
}

/// The queue of the daily task `name`.
pub fn daily_queue(name: &str) -> String {
    format!("bosco-core.{name}")
}

/// The first `at_utc` (UTC) strictly after `now`.
pub fn next_daily_run(now: OffsetDateTime, at_utc: Time) -> OffsetDateTime {
    let today = now.to_offset(UtcOffset::UTC).replace_time(at_utc);
    if today > now {
        return today;
    }
    // Past the calendar's end there is no next run: `today` is not in the future, so a tick
    // queues nothing.
    today.checked_add(time::Duration::DAY).unwrap_or(today)
}

impl Default for RunnerConfig {
    fn default() -> Self {
        Self {
            poll_interval: Duration::from_secs(2),
            lease: Duration::from_secs(15 * 60),
            stop_grace: Duration::from_secs(10),
            tick_interval: Duration::from_secs(60),
        }
    }
}

/// A running job runner. Dropping it without [`JobRunner::stop`] stops it after the running
/// job, without waiting for it.
pub struct JobRunner {
    stop: watch::Sender<bool>,
    task: JoinHandle<()>,
    stop_grace: Duration,
}

struct Runner {
    services: Arc<ModuleServices>,
    /// Queue name to its module: only enabled modules that declare events or jobs, so a
    /// disabled module's work waits in the queue.
    modules: HashMap<String, (&'static dyn Module, ModuleDatabase)>,
    /// Queue name to its daily task.
    daily: HashMap<String, DailyTask>,
    config: RunnerConfig,
}

/// Why a run failed. Stored with the job and logged as `name: message`, never with row values
/// or driver detail.
#[derive(Debug)]
enum RunFailure {
    Malformed,
    ManagerGone,
    Panicked,
    TimedOut,
    Rights(RightsError),
    Module(ModuleError),
    Daily(DailyError),
}

impl RunFailure {
    /// A retry cannot help: the manager or person is gone for good, or the handler queued job
    /// data the contract refuses (the same data is refused on every run).
    fn is_final(&self) -> bool {
        matches!(
            self,
            Self::ManagerGone
                | Self::Module(ModuleError::Contract(
                    ContractError::JobDataNotIds
                        | ContractError::ManagerGone
                        | ContractError::PersonErased
                ))
        )
    }

    /// The manager's mail cap is reached: the run waits until a slot frees, its attempt given
    /// back, rather than spending retries that would all land inside the hour and then drop it.
    /// The wait is kept within the cap's hour and never zero, whatever the handler returned.
    fn mail_cap_wait(&self) -> Option<Duration> {
        match self {
            Self::Module(ModuleError::Contract(ContractError::MailRateLimited {
                retry_after_seconds,
            })) => Some(Duration::from_secs((*retry_after_seconds).clamp(1, 3600))),
            _ => None,
        }
    }

    fn describe(&self) -> String {
        match self {
            Self::Malformed => "MalformedJob: Malformed job data.".to_owned(),
            Self::ManagerGone => {
                "ManagerGone: The manager the job was queued for is no longer a manager.".to_owned()
            }
            Self::Panicked => "HandlerPanicked: The handler panicked.".to_owned(),
            Self::TimedOut => "HandlerTimedOut: The handler ran past its lease.".to_owned(),
            Self::Rights(error) => format!("RightsError: {error}"),
            Self::Daily(error) => format!("DailyTaskFailed: {error}"),
            Self::Module(ModuleError::Database(error)) => {
                // sqlx's text can carry values; the code is enough to diagnose.
                let code = error
                    .as_database_error()
                    .and_then(|db| db.code())
                    .map_or_else(|| "unknown".to_owned(), |code| code.into_owned());
                format!("DatabaseError: module database query failed, SQLSTATE {code}")
            }
            // The job name may derive from job input: name the module only.
            Self::Module(ModuleError::Contract(ContractError::UnknownJob { module, .. })) => {
                format!("ContractError: Module \"{module}\" declares an unknown job.")
            }
            Self::Module(ModuleError::Contract(error)) => format!("ContractError: {error}"),
            Self::Module(ModuleError::Reseal(error)) => format!("ResealError: {error}"),
            Self::Module(error @ ModuleError::NoHandler) => format!("NoHandler: {error}"),
            // The kind only, as everywhere in the core: the module's own text may carry
            // personal data (`ModuleError`).
            Self::Module(ModuleError::Other(_)) => {
                "ModuleError: The module's handler failed.".to_owned()
            }
        }
    }
}

impl JobRunner {
    /// Starts the runner on the core pool of `services` for the enabled `modules`, each with its
    /// own database. It logs through the subscriber current here.
    pub fn start(
        services: Arc<ModuleServices>,
        modules: &[(&'static dyn Module, ModuleDatabase)],
        config: RunnerConfig,
    ) -> Self {
        Self::start_with_daily(services, modules, Vec::new(), config)
    }

    /// [`JobRunner::start`], also running the core's `daily` tasks.
    pub fn start_with_daily(
        services: Arc<ModuleServices>,
        modules: &[(&'static dyn Module, ModuleDatabase)],
        daily: Vec<DailyTask>,
        config: RunnerConfig,
    ) -> Self {
        let modules = modules
            .iter()
            .filter(|(module, _)| {
                let manifest = module.manifest();
                !manifest.events.is_empty() || !manifest.jobs.is_empty()
            })
            .map(|(module, db)| (module_queue(module.manifest().name), (*module, db.clone())))
            .collect();
        let daily = daily
            .into_iter()
            .map(|task| (daily_queue(task.name), task))
            .collect();
        let runner = Runner {
            services,
            modules,
            daily,
            config,
        };
        let (stop, stopped) = watch::channel(false);
        let task = tokio::spawn(Arc::new(runner).run(stopped).with_current_subscriber());
        Self {
            stop,
            task,
            stop_grace: config.stop_grace,
        }
    }

    /// Stops claiming and waits up to the grace period for the running handler. A handler still
    /// running then is dropped; its lease runs out and a runner takes the job over.
    pub async fn stop(self) {
        let Self {
            stop,
            mut task,
            stop_grace,
        } = self;
        stop.send_replace(true);
        match tokio::time::timeout(stop_grace, &mut task).await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => tracing::error!("The job runner ended abnormally: {error}"),
            Err(_) => {
                tracing::warn!(
                    "The running job did not finish within {} s; its lease will hand it over.",
                    stop_grace.as_secs()
                );
                task.abort();
            }
        }
    }
}

impl Runner {
    async fn run(self: Arc<Self>, mut stopped: watch::Receiver<bool>) {
        let queues: Vec<String> = self
            .modules
            .keys()
            .chain(self.daily.keys())
            .cloned()
            .collect();
        // Stopped: told so, or the handle is gone (the sender dropped).
        let halted =
            |stopped: &watch::Receiver<bool>| *stopped.borrow() || stopped.has_changed().is_err();
        let mut next_tick = tokio::time::Instant::now();
        while !halted(&stopped) {
            match jobs::expire_leases(self.services.pool()).await {
                Ok(0) => {}
                Ok(taken_back) => tracing::warn!(
                    "{taken_back} job(s) taken back after their lease ran out; those with no \
                     attempt left are given up."
                ),
                Err(error) => tracing::error!("Job lease expiry failed: {error}"),
            }
            while !halted(&stopped) && !queues.is_empty() {
                // Here, not before the drain: a backlog of module work must not hold up a
                // daily schedule.
                if !self.daily.is_empty() && tokio::time::Instant::now() >= next_tick {
                    self.tick().await;
                    next_tick = tokio::time::Instant::now() + self.config.tick_interval;
                }
                match jobs::claim(self.services.pool(), &queues, self.config.lease).await {
                    Ok(Some(job)) => self.run_one(job).await,
                    Ok(None) => break,
                    Err(error) => {
                        tracing::error!("Job claim failed: {error}");
                        break;
                    }
                }
            }
            tokio::select! {
                () = tokio::time::sleep(self.config.poll_interval) => {}
                // An error means the runner handle was dropped: stop as well.
                changed = stopped.changed() => if changed.is_err() {
                    return;
                }
            }
        }
    }

    /// Seeds each daily schedule (a no-op once it exists, so a seed that failed at start is
    /// retried) and queues its job when due. Of several instances only one moves a schedule.
    async fn tick(&self) {
        for (queue, task) in &self.daily {
            let next_run = next_daily_run(OffsetDateTime::now_utc(), task.at_utc);
            let ticked = match jobs::seed_schedule(self.services.pool(), task.name, next_run).await
            {
                Ok(()) => {
                    jobs::tick_schedule(self.services.pool(), task.name, queue, next_run).await
                }
                Err(error) => Err(error),
            };
            match ticked {
                Ok(true) => tracing::info!("Daily task {} queued", task.name),
                Ok(false) => {}
                Err(error) => tracing::error!("Daily schedule {} failed: {error}", task.name),
            }
        }
    }

    async fn run_one(self: &Arc<Self>, job: ClaimedJob) {
        let owner = match self.modules.get(&job.queue) {
            Some((module, _)) => format!("module {}", module.manifest().name),
            None => "core".to_owned(),
        };
        let label = format!("{owner} {} {} ({})", job.kind.as_str(), job.name, job.id);
        let recorded = match self.guarded_dispatch(&job).await {
            Ok(()) => jobs::complete(self.services.pool(), &job).await,
            Err(failure) => {
                let described = failure.describe();
                if let Some(wait) = failure.mail_cap_wait() {
                    let deferred = jobs::defer(self.services.pool(), &job, wait, &described).await;
                    if let Ok(run_after) = deferred {
                        tracing::info!("{label}: mail cap reached; deferred until {run_after}");
                    }
                    deferred.map(|_| ())
                } else {
                    let recorded = if failure.is_final() {
                        jobs::fail_for_good(self.services.pool(), &job, &described).await
                    } else {
                        jobs::fail(self.services.pool(), &job, &described).await
                    };
                    let attempt = job.attempt;
                    match recorded {
                        Ok(FailOutcome::Retry { .. }) => tracing::warn!(
                            "{label} failed on attempt {attempt}: {described}; will retry"
                        ),
                        Ok(FailOutcome::Failed) => tracing::error!(
                            "{label} failed on attempt {attempt}: {described}; giving up"
                        ),
                        Err(_) => {
                            tracing::warn!("{label} failed on attempt {attempt}: {described}")
                        }
                    }
                    recorded.map(|_| ())
                }
            }
        };
        match recorded {
            Ok(()) => {}
            Err(JobError::LeaseLost) => {
                tracing::warn!("{label}: its lease ran out first; another run owns the job now");
            }
            Err(error) => tracing::error!("{label}: could not record the run: {error}"),
        }
    }

    /// The handler on its own task, bounded by the lease: a panic or a handler that never
    /// returns fails the job instead of stopping this runner. Dropped (stop past its grace),
    /// the handler is aborted with it.
    async fn guarded_dispatch(self: &Arc<Self>, job: &ClaimedJob) -> Result<(), RunFailure> {
        let runner = Arc::clone(self);
        let owned = job.clone();
        let mut handler = AbortOnDrop(tokio::spawn(
            async move { runner.dispatch(&owned).await }.with_current_subscriber(),
        ));
        // A margin below the lease: the lease started at the claim, before this task did.
        let budget = self.config.lease - self.config.lease / 10;
        match tokio::time::timeout(budget, &mut handler.0).await {
            Ok(Ok(outcome)) => outcome,
            Ok(Err(_)) => Err(RunFailure::Panicked),
            Err(_) => Err(RunFailure::TimedOut),
        }
    }

    async fn dispatch(&self, job: &ClaimedJob) -> Result<(), RunFailure> {
        if job.kind == JobKind::Daily {
            let task = self
                .daily
                .get(&job.queue)
                .filter(|task| task.name == job.name)
                .ok_or(RunFailure::Malformed)?;
            return (task.run)().await.map_err(RunFailure::Daily);
        }
        let (module, db) = self.modules.get(&job.queue).ok_or(RunFailure::Malformed)?;
        let manifest = module.manifest();
        let work = match job.kind {
            JobKind::Event => {
                let event = match job.name.as_str() {
                    PERSON_HANDED_OVER => parse_person_handed_over(&job.data)
                        .map(ModuleEvent::PersonHandedOver)
                        .ok_or(RunFailure::Malformed)?,
                    _ => return Err(RunFailure::Module(ModuleError::NoHandler)),
                };
                if !manifest.events.contains(&event.kind()) {
                    return Err(RunFailure::Module(ModuleError::NoHandler));
                }
                Work::Event(event)
            }
            JobKind::Job => {
                let data = job.data.as_object().ok_or(RunFailure::Malformed)?;
                if !manifest.jobs.contains(&job.name.as_str()) {
                    return Err(RunFailure::Module(ModuleError::NoHandler));
                }
                Work::Job(data)
            }
            JobKind::Daily => return Err(RunFailure::Malformed),
        };
        // The manager the core stored with the job; nothing in its data counts.
        let manager = job.manager_id.ok_or(RunFailure::Malformed)?;
        if let Work::Event(ModuleEvent::PersonHandedOver(event)) = &work
            && event.previous_manager_id != manager
        {
            return Err(RunFailure::Malformed);
        }
        let core = self
            .services
            .background_contract(manifest, manager)
            .await
            .map_err(RunFailure::Rights)?
            .ok_or(RunFailure::ManagerGone)?;
        match work {
            Work::Event(event) => module.handle_event(&event, &core, db).await,
            Work::Job(data) => module.run_job(&job.name, data, &core, db).await,
        }
        .map_err(RunFailure::Module)
    }
}

/// Aborts the task when dropped.
struct AbortOnDrop<T>(JoinHandle<T>);

impl<T> Drop for AbortOnDrop<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// A claimed job, checked against its module's manifest.
enum Work<'a> {
    Event(ModuleEvent),
    Job(&'a Map<String, Value>),
}

#[cfg(test)]
mod tests {
    use time::macros::{datetime, time};

    use super::{ContractError, RunFailure, next_daily_run};

    #[test]
    fn a_gone_manager_and_refused_data_fail_for_good_a_mail_cap_waits_others_retry() {
        let limited = |retry_after_seconds| {
            RunFailure::Module(
                ContractError::MailRateLimited {
                    retry_after_seconds,
                }
                .into(),
            )
        };
        let seconds = |seconds| Some(std::time::Duration::from_secs(seconds));
        for (failure, final_, waits, case) in [
            (RunFailure::ManagerGone, true, None, "manager gone"),
            (limited(60), false, seconds(60), "mail cap"),
            (limited(0), false, seconds(1), "mail cap, no wait given"),
            (
                limited(u64::MAX),
                false,
                seconds(3600),
                "mail cap, wait past the hour",
            ),
            (
                RunFailure::Module(ContractError::JobDataNotIds.into()),
                true,
                None,
                "job data with text",
            ),
            (
                RunFailure::Module(ContractError::PersonErased.into()),
                true,
                None,
                "enqueue naming an erased person",
            ),
            (
                RunFailure::Module(ContractError::ManagerGone.into()),
                true,
                None,
                "enqueue for an erased manager",
            ),
            (
                RunFailure::Module(ContractError::PeopleWritesBusy.into()),
                false,
                None,
                "people lock busy",
            ),
            (
                RunFailure::Module(ContractError::MailFailed.into()),
                false,
                None,
                "mail failed",
            ),
            (RunFailure::TimedOut, false, None, "timed out"),
        ] {
            assert_eq!(failure.is_final(), final_, "{case}: final");
            assert_eq!(failure.mail_cap_wait(), waits, "{case}: wait");
        }
    }

    #[test]
    fn the_next_daily_run_is_the_first_one_strictly_after_now_in_utc() {
        let at = time!(3:00);
        for (now, expected, case) in [
            (
                datetime!(2026-12-05 02:59 UTC),
                datetime!(2026-12-05 03:00 UTC),
                "before",
            ),
            (
                datetime!(2026-12-05 03:00 UTC),
                datetime!(2026-12-06 03:00 UTC),
                "at",
            ),
            (
                datetime!(2026-12-31 18:00 UTC),
                datetime!(2027-01-01 03:00 UTC),
                "year end",
            ),
            // 01:00 at +02:00 is 23:00 UTC the day before.
            (
                datetime!(2026-12-05 01:00 +2),
                datetime!(2026-12-05 03:00 UTC),
                "offset",
            ),
        ] {
            assert_eq!(next_daily_run(now, at), expected, "{case}");
        }
    }
}
