//! The job runner through the fixture's handlers (Nest's `module-jobs` integration test, lot
//! R6): events and jobs run with the manager the core stored, retries and give-up are logged,
//! a disabled module's work waits, a job whose manager is gone fails, and two runners on one
//! database run each job and event exactly once, a crashed run's job taken over once its lease
//! ran out.
//!
//! The fixture records its runs in a process-wide list and reads a process-wide failure
//! counter, so these tests take [`SERIAL`] and pick their runs by the install's ids.

use std::collections::HashMap;
use std::io::Write;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::http::{Method, StatusCode};
use bosco_contract::jobs::{JobRunner, RunnerConfig};
use bosco_contract::module_jobs::publish_person_handed_over;
use bosco_contract::people::PersonHandedOver;
use bosco_contract::{
    ContractError, CoreContract, Module, ModuleDatabase, ModuleError, ModuleFuture, ModuleManifest,
    ModuleRight, ModuleServices, PgPool, RightsService,
};
use bosco_core::MasterKey;
use bosco_module_fixture::{FIXTURE_FAILURES, FIXTURE_RUNS, FixtureRun};
use serde_json::{Map, Value, json};
use tokio::sync::Mutex as AsyncMutex;
use uuid::Uuid;

use crate::{BASE, Install, MASTER_KEY, call, with_install};

static SERIAL: AsyncMutex<()> = AsyncMutex::const_new(());

const QUEUE: &str = "bosco-module.fixture";

/// A claim that names no one: job data holds ids only, never text.
const NO_CLAIM: &str = "00000000-0000-0000-0000-000000000000";

/// The claim that tells job `n` apart from the others.
fn nth_claim(n: usize) -> String {
    Uuid::from_u128(n as u128).to_string()
}

/// Fast polling for the tests; the production lease and grace.
fn config() -> RunnerConfig {
    RunnerConfig {
        poll_interval: Duration::from_millis(50),
        ..RunnerConfig::default()
    }
}

pub fn services(pool: &PgPool) -> Arc<ModuleServices> {
    let keys = bosco_core::manager_keys(
        pool.clone(),
        Some(MasterKey::from_bytes(&MASTER_KEY).unwrap()),
    );
    Arc::new(ModuleServices::new(
        pool.clone(),
        Arc::new(keys),
        RightsService::new(pool.clone(), false),
        "EUR".into(),
    ))
}

/// Log lines, written by the runner's tracing subscriber.
#[derive(Clone, Default)]
struct Logs(Arc<Mutex<Vec<u8>>>);

impl Write for Logs {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Logs {
    fn lines(&self) -> Vec<String> {
        let text = String::from_utf8(self.0.lock().unwrap().clone()).unwrap();
        text.lines().map(str::to_owned).collect()
    }
}

/// A runner on `pool` with the fixture enabled or not, logging into `logs`.
fn start(install: &Install, pool: &PgPool, enabled: bool, logs: &Logs) -> JobRunner {
    let modules = if enabled {
        install.enabled().hosted.clone()
    } else {
        Vec::new()
    };
    start_with(pool, &modules, config(), logs)
}

fn start_with(
    pool: &PgPool,
    modules: &[(&'static dyn Module, ModuleDatabase)],
    config: RunnerConfig,
    logs: &Logs,
) -> JobRunner {
    let writer = logs.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::with_default(subscriber, || {
        JobRunner::start(services(pool), modules, config)
    })
}

/// Waits until no fixture work is pending or active.
async fn drained(pool: &PgPool) {
    let started = Instant::now();
    loop {
        let open: i64 = sqlx::query_scalar(
            "select count(*) from bosco_jobs.job where queue = $1 \
             and state in ('pending', 'active')",
        )
        .bind(QUEUE)
        .fetch_one(pool)
        .await
        .unwrap();
        if open == 0 {
            return;
        }
        assert!(started.elapsed() < Duration::from_secs(60), "queue drained");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// The fixture runs whose input names `person`.
fn runs_naming(person: &str) -> Vec<FixtureRun> {
    FIXTURE_RUNS
        .lock()
        .unwrap()
        .iter()
        .filter(|run| run.input["personId"] == person)
        .cloned()
        .collect()
}

/// `token` queues `record` for Target, its data claiming `claim` as the manager.
async fn queue_record(install: &Install, token: &str, claim: &str) {
    let app = install.app(true);
    let path = format!("{BASE}/jobs/{}?claim={claim}", install.target);
    let (status, _) = call(&app, Method::POST, &path, token, None).await;
    assert_eq!(status, StatusCode::CREATED, "queued");
}

/// (state, attempts, last_error) of the one job of `kind`.
async fn job_state(pool: &PgPool, kind: &str) -> (String, i32, Option<String>) {
    sqlx::query_as(
        "select state, attempts, last_error from bosco_jobs.job \
         where queue = 'bosco-module.fixture' and kind = $1",
    )
    .bind(kind)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn drop_events(pool: &PgPool) {
    sqlx::query("delete from bosco_jobs.job where kind = 'event'")
        .execute(pool)
        .await
        .unwrap();
}

#[tokio::test]
async fn an_event_runs_once_committed_and_never_for_a_rolled_back_handover() {
    let _serial = SERIAL.lock().await;
    with_install(|install| async move {
        // The install's handover (previous to current) queued the event in its transaction.
        let rolled_back = Uuid::new_v4();
        let mut tx = install.pool.begin().await.unwrap();
        let event = PersonHandedOver {
            person_id: rolled_back,
            previous_manager_id: Uuid::parse_str(&install.previous_id).unwrap(),
            new_manager_id: Uuid::parse_str(&install.current_id).unwrap(),
        };
        publish_person_handed_over(&mut tx, &[QUEUE.to_owned()], &event)
            .await
            .unwrap();
        tx.rollback().await.unwrap();

        let logs = Logs::default();
        let runner = start(&install, &install.pool, true, &logs);
        drained(&install.pool).await;
        runner.stop().await;

        assert_eq!(
            runs_naming(&install.target),
            [FixtureRun {
                kind: "event",
                input: json!({
                    "personId": install.target,
                    "previousManagerId": install.previous_id,
                    "newManagerId": install.current_id,
                }),
                // The previous manager's contract: Target is no longer theirs.
                listed: Vec::new(),
                found: None,
            }],
            "delivered once, with the previous manager's contract"
        );
        assert!(
            runs_naming(&rolled_back.to_string()).is_empty(),
            "rolled back"
        );
        assert_eq!(job_state(&install.pool, "event").await.0, "done");
    })
    .await;
}

#[tokio::test]
async fn a_job_runs_with_the_queuing_managers_contract_whatever_its_data_claims() {
    let _serial = SERIAL.lock().await;
    with_install(|install| async move {
        drop_events(&install.pool).await;
        queue_record(&install, &install.current, &install.previous_id).await;
        let logs = Logs::default();
        let runner = start(&install, &install.pool, true, &logs);
        drained(&install.pool).await;
        queue_record(&install, &install.previous, &install.current_id).await;
        drained(&install.pool).await;
        runner.stop().await;

        let runs = runs_naming(&install.target);
        let claims: Vec<(Value, Option<String>, bool)> = runs
            .iter()
            .map(|run| {
                let listed = run.listed.contains(&install.target);
                (run.input["managerId"].clone(), run.found.clone(), listed)
            })
            .collect();
        assert_eq!(
            claims,
            [
                // Current queued it: Target is theirs, whatever the data claims.
                (
                    json!(install.previous_id),
                    Some(install.target.clone()),
                    true
                ),
                // Previous queued it: claiming current reaches nothing.
                (json!(install.current_id), None, false),
            ],
            "each job ran with its queuing manager's contract"
        );
    })
    .await;
}

#[tokio::test]
async fn a_failing_job_is_retried_then_given_up_with_warn_then_error_logs() {
    let _serial = SERIAL.lock().await;
    with_install(|install| async move {
        drop_events(&install.pool).await;
        queue_record(&install, &install.current, NO_CLAIM).await;
        let id: Uuid = sqlx::query_scalar("select id from bosco_jobs.job where kind = 'job'")
            .fetch_one(&install.pool)
            .await
            .unwrap();
        FIXTURE_FAILURES.store(4, Ordering::SeqCst);
        let logs = Logs::default();
        let runner = start(&install, &install.pool, true, &logs);
        let started = Instant::now();
        loop {
            let (state, _, _) = job_state(&install.pool, "job").await;
            if state == "failed" {
                break;
            }
            assert!(started.elapsed() < Duration::from_secs(60), "gave up");
            // Skip the backoff (5 s, 10 s, 20 s) instead of waiting it out.
            sqlx::query("update bosco_jobs.job set run_after = now() where state = 'pending'")
                .execute(&install.pool)
                .await
                .unwrap();
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        runner.stop().await;

        let message = "ModuleError: The module's handler failed.";
        assert_eq!(
            job_state(&install.pool, "job").await,
            ("failed".to_owned(), 4, Some(message.to_owned())),
            "four runs, the kind stored, never the module's text"
        );
        assert_eq!(
            FIXTURE_FAILURES.load(Ordering::SeqCst),
            0,
            "every run failed"
        );
        assert!(runs_naming(&install.target).is_empty(), "no run recorded");
        let label = format!("module fixture job record ({id}) failed on attempt");
        let failures: Vec<String> = logs
            .lines()
            .into_iter()
            .filter(|line| line.contains(&label))
            .collect();
        assert_eq!(failures.len(), 4, "one line per attempt: {failures:#?}");
        for (index, line) in failures.iter().enumerate() {
            let attempt = index + 1;
            let (level, outcome) = if attempt < 4 {
                ("WARN", "will retry")
            } else {
                ("ERROR", "giving up")
            };
            assert!(
                line.contains(level)
                    && line.ends_with(&format!("attempt {attempt}: {message}; {outcome}")),
                "attempt {attempt}: {line}"
            );
            assert!(!line.contains("planned failure"), "no module text: {line}");
        }
    })
    .await;
}

#[tokio::test]
async fn a_disabled_modules_work_waits_and_runs_once_it_is_enabled() {
    let _serial = SERIAL.lock().await;
    with_install(|install| async move {
        drop_events(&install.pool).await;
        queue_record(&install, &install.current, NO_CLAIM).await;
        let logs = Logs::default();
        let disabled = start(&install, &install.pool, false, &logs);
        tokio::time::sleep(Duration::from_millis(500)).await;
        disabled.stop().await;
        assert_eq!(
            job_state(&install.pool, "job").await,
            ("pending".to_owned(), 0, None),
            "untouched while disabled"
        );
        assert!(runs_naming(&install.target).is_empty(), "not run");

        let enabled = start(&install, &install.pool, true, &logs);
        drained(&install.pool).await;
        enabled.stop().await;
        assert_eq!(job_state(&install.pool, "job").await.0, "done");
        assert_eq!(runs_naming(&install.target).len(), 1, "ran once enabled");
    })
    .await;
}

#[tokio::test]
async fn a_job_whose_manager_is_no_longer_a_manager_fails() {
    let _serial = SERIAL.lock().await;
    with_install(|install| async move {
        drop_events(&install.pool).await;
        queue_record(&install, &install.current, NO_CLAIM).await;
        // As after their erasure: no account names the person any more.
        sqlx::query("delete from core.account where person_id = $1::uuid")
            .bind(&install.current_id)
            .execute(&install.pool)
            .await
            .unwrap();
        let logs = Logs::default();
        let runner = start(&install, &install.pool, true, &logs);
        let started = Instant::now();
        while job_state(&install.pool, "job").await.1 == 0 {
            assert!(started.elapsed() < Duration::from_secs(30), "ran");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        runner.stop().await;

        let message = "ManagerGone: The manager the job was queued for is no longer a manager.";
        assert_eq!(
            job_state(&install.pool, "job").await,
            ("failed".to_owned(), 1, Some(message.to_owned())),
            "failed on the first attempt, never retried"
        );
        assert!(
            runs_naming(&install.target).is_empty(),
            "the handler never ran"
        );
        assert!(
            logs.lines()
                .iter()
                .any(|line| line.contains("ERROR") && line.contains(message)),
            "the reason is logged"
        );
    })
    .await;
}

#[tokio::test]
async fn a_handover_event_naming_another_previous_manager_than_the_stored_one_fails() {
    let _serial = SERIAL.lock().await;
    with_install(|install| async move {
        drop_events(&install.pool).await;
        let person = Uuid::new_v4();
        let mut tx = install.pool.begin().await.unwrap();
        let event = PersonHandedOver {
            person_id: person,
            previous_manager_id: Uuid::parse_str(&install.previous_id).unwrap(),
            new_manager_id: Uuid::parse_str(&install.current_id).unwrap(),
        };
        publish_person_handed_over(&mut tx, &[QUEUE.to_owned()], &event)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        // The stored manager is no longer the one the data names.
        sqlx::query("update bosco_jobs.job set manager_id = $1::uuid where kind = 'event'")
            .bind(&install.current_id)
            .execute(&install.pool)
            .await
            .unwrap();
        let logs = Logs::default();
        let runner = start(&install, &install.pool, true, &logs);
        let started = Instant::now();
        while job_state(&install.pool, "event").await.1 == 0 {
            assert!(started.elapsed() < Duration::from_secs(30), "ran");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        runner.stop().await;

        let message = "MalformedJob: Malformed job data.";
        assert_eq!(
            job_state(&install.pool, "event").await,
            ("pending".to_owned(), 1, Some(message.to_owned())),
        );
        assert!(
            runs_naming(&person.to_string()).is_empty(),
            "the handler never ran"
        );
    })
    .await;
}

/// The R6 done-criterion: two runners on one database, each with its own pool, share many
/// jobs and events; each runs exactly once. One job was held by a third runner that crashed:
/// once its lease runs out, one of the two takes it over, and it still runs once.
#[tokio::test]
async fn two_runners_run_each_job_and_event_exactly_once() {
    const JOBS: usize = 60;
    const EVENTS: usize = 30;
    let _serial = SERIAL.lock().await;
    with_install(|install| async move {
        let previous = Uuid::parse_str(&install.previous_id).unwrap();
        let current = Uuid::parse_str(&install.current_id).unwrap();
        // Distinct people for the events, so each run names its event.
        let event_people: Vec<String> = (0..EVENTS).map(|_| Uuid::new_v4().to_string()).collect();
        let mut tx = install.pool.begin().await.unwrap();
        for person in &event_people {
            let event = PersonHandedOver {
                person_id: Uuid::parse_str(person).unwrap(),
                previous_manager_id: previous,
                new_manager_id: current,
            };
            publish_person_handed_over(&mut tx, &[QUEUE.to_owned()], &event)
                .await
                .unwrap();
        }
        tx.commit().await.unwrap();
        for n in 0..JOBS {
            queue_record(&install, &install.current, &nth_claim(n)).await;
        }
        // The crashed run: it took one job, its lease ends in 1 s, and it never reports back.
        let crashed: Uuid = sqlx::query_scalar(
            "update bosco_jobs.job set state = 'active', attempts = 1, \
             locked_until = clock_timestamp() + interval '1 second' \
             where id = (select id from bosco_jobs.job where kind = 'job' limit 1) returning id",
        )
        .fetch_one(&install.pool)
        .await
        .unwrap();

        let second_pool = PgPool::connect(&install.url).await.unwrap();
        let logs = Logs::default();
        let first = start(&install, &install.pool, true, &logs);
        let second = start(&install, &second_pool, true, &logs);
        drained(&install.pool).await;
        first.stop().await;
        second.stop().await;
        second_pool.close().await;

        let rows: Vec<(Uuid, String, i32)> =
            sqlx::query_as("select id, state, attempts from bosco_jobs.job")
                .fetch_all(&install.pool)
                .await
                .unwrap();
        assert_eq!(rows.len(), JOBS + EVENTS + 1, "every job and event queued");
        for (id, state, attempts) in &rows {
            let expected = if *id == crashed { 2 } else { 1 };
            assert_eq!(
                (state.as_str(), *attempts),
                ("done", expected),
                "job {id}: done on its first run (the crashed one on its second)"
            );
        }
        let runs = runs_naming(&install.target);
        let mut per_job: HashMap<String, usize> = HashMap::new();
        // The install's own handover event names Target too.
        for run in runs.iter().filter(|run| run.kind == "job") {
            let claim = run.input["managerId"].as_str().unwrap().to_owned();
            *per_job.entry(claim).or_default() += 1;
        }
        assert_eq!(per_job.len(), JOBS, "every job ran");
        assert!(
            per_job.values().all(|&times| times == 1),
            "each job ran once: {per_job:?}"
        );
        for person in &event_people {
            assert_eq!(runs_naming(person).len(), 1, "event for {person} ran once");
        }
        assert!(
            logs.lines().iter().all(|line| !line.contains("failed")),
            "no run failed"
        );
    })
    .await;
}

/// A module on the fixture's queue whose `record` panics, or never returns.
struct Misbehaving {
    panics: bool,
}

static MISBEHAVING: ModuleManifest = ModuleManifest {
    name: "fixture",
    version: "0.0.1",
    rights: &[ModuleRight::Jobs],
    migrations: bosco_module_fixture::MIGRATIONS,
    events: &[],
    jobs: &["record"],
    purge: false,
};

impl Module for Misbehaving {
    fn manifest(&self) -> &'static ModuleManifest {
        &MISBEHAVING
    }

    fn run_job<'a>(
        &'a self,
        _name: &'a str,
        _data: &'a Map<String, Value>,
        _core: &'a CoreContract,
        _db: &'a ModuleDatabase,
    ) -> ModuleFuture<'a, Result<(), ModuleError>> {
        Box::pin(async move {
            if self.panics {
                panic!("the handler panicked on purpose");
            }
            std::future::pending().await
        })
    }
}

static PANICS: Misbehaving = Misbehaving { panics: true };
static HANGS: Misbehaving = Misbehaving { panics: false };

async fn count_failed_runs(pool: &PgPool) -> i64 {
    sqlx::query_scalar("select count(*) from bosco_jobs.job where last_error is not null")
        .fetch_one(pool)
        .await
        .unwrap()
}

/// Runs two `record` jobs on `module` with `lease`; answers the job's state and the logs.
async fn run_misbehaving(
    install: &Install,
    module: &'static Misbehaving,
    lease: Duration,
) -> ((String, i32, Option<String>), Vec<String>) {
    drop_events(&install.pool).await;
    // Two jobs: the runner must survive the first to reach the second.
    queue_record(install, &install.current, NO_CLAIM).await;
    queue_record(install, &install.current, NO_CLAIM).await;
    let db = install.enabled().hosted[0].1.clone();
    let logs = Logs::default();
    let config = RunnerConfig { lease, ..config() };
    let runner = start_with(&install.pool, &[(module, db)], config, &logs);
    let started = Instant::now();
    while count_failed_runs(&install.pool).await < 2 {
        assert!(started.elapsed() < Duration::from_secs(30), "failed");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    runner.stop().await;
    (job_state(&install.pool, "job").await, logs.lines())
}

#[tokio::test]
async fn a_panicking_handler_fails_its_job_and_the_runner_goes_on() {
    let _serial = SERIAL.lock().await;
    with_install(|install| async move {
        let (state, logs) = run_misbehaving(&install, &PANICS, Duration::from_secs(900)).await;
        let message = "HandlerPanicked: The handler panicked.";
        assert_eq!(state, ("pending".to_owned(), 1, Some(message.to_owned())));
        // The same runner went on to the second job queued behind the first.
        let attempts: Vec<i32> =
            sqlx::query_scalar("select attempts from bosco_jobs.job where kind = 'job'")
                .fetch_all(&install.pool)
                .await
                .unwrap();
        assert_eq!(attempts, [1, 1], "both jobs ran and panicked");
        assert!(
            logs.iter()
                .any(|line| line.contains("WARN") && line.contains(message)),
            "logged: {logs:#?}"
        );
        assert!(
            !logs.iter().any(|line| line.contains("ended abnormally")),
            "the runner survived: {logs:#?}"
        );
    })
    .await;
}

#[tokio::test]
async fn a_handler_past_its_lease_fails_its_job() {
    let _serial = SERIAL.lock().await;
    with_install(|install| async move {
        let (state, logs) = run_misbehaving(&install, &HANGS, Duration::from_secs(1)).await;
        let message = "HandlerTimedOut: The handler ran past its lease.";
        assert_eq!(state, ("pending".to_owned(), 1, Some(message.to_owned())));
        assert!(
            logs.iter()
                .any(|line| line.contains("WARN") && line.contains(message)),
            "logged: {logs:#?}"
        );
    })
    .await;
}

/// A module whose `record` takes 400 ms and counts its runs.
struct Slow;

static SLOW_RUNS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

impl Module for Slow {
    fn manifest(&self) -> &'static ModuleManifest {
        &MISBEHAVING
    }

    fn run_job<'a>(
        &'a self,
        _name: &'a str,
        _data: &'a Map<String, Value>,
        _core: &'a CoreContract,
        _db: &'a ModuleDatabase,
    ) -> ModuleFuture<'a, Result<(), ModuleError>> {
        Box::pin(async move {
            SLOW_RUNS.fetch_add(1, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(400)).await;
            Ok(())
        })
    }
}

static SLOW: Slow = Slow;

#[tokio::test]
async fn a_dropped_runner_finishes_the_running_job_and_leaves_the_rest_pending() {
    let _serial = SERIAL.lock().await;
    with_install(|install| async move {
        drop_events(&install.pool).await;
        for n in 0..4 {
            queue_record(&install, &install.current, &nth_claim(n)).await;
        }
        SLOW_RUNS.store(0, Ordering::SeqCst);
        let db = install.enabled().hosted[0].1.clone();
        let runner = start_with(&install.pool, &[(&SLOW, db)], config(), &Logs::default());
        while SLOW_RUNS.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        drop(runner);
        tokio::time::sleep(Duration::from_secs(2)).await;
        let states: Vec<(String, i64)> = sqlx::query_as(
            "select state, count(*) from bosco_jobs.job where kind = 'job' \
             group by state order by state",
        )
        .fetch_all(&install.pool)
        .await
        .unwrap();
        assert_eq!(
            states,
            [("done".to_owned(), 1), ("pending".to_owned(), 3)],
            "the running job finished, the rest wait for another runner"
        );
    })
    .await;
}

#[tokio::test]
async fn a_dropped_runner_stops_instead_of_spinning() {
    let _serial = SERIAL.lock().await;
    with_install(|install| async move {
        drop_events(&install.pool).await;
        let logs = Logs::default();
        drop(start(&install, &install.pool, true, &logs));
        tokio::time::sleep(Duration::from_millis(200)).await;
        queue_record(&install, &install.current, NO_CLAIM).await;
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(
            job_state(&install.pool, "job").await,
            ("pending".to_owned(), 0, None),
            "nothing runs once the handle is gone"
        );
    })
    .await;
}

/// A module whose `record` hits the mail cap on its first [`CAPPED_RUNS_LIMITED`] runs, a slot
/// freeing a second later each time, then succeeds; it notes when each run started.
struct Capped;

const CAPPED_RUNS_LIMITED: usize = 5;

static CAPPED_STARTS: Mutex<Vec<Instant>> = Mutex::new(Vec::new());

impl Module for Capped {
    fn manifest(&self) -> &'static ModuleManifest {
        &MISBEHAVING
    }

    fn run_job<'a>(
        &'a self,
        _name: &'a str,
        _data: &'a Map<String, Value>,
        _core: &'a CoreContract,
        _db: &'a ModuleDatabase,
    ) -> ModuleFuture<'a, Result<(), ModuleError>> {
        Box::pin(async move {
            let run = {
                let mut starts = CAPPED_STARTS.lock().unwrap();
                starts.push(Instant::now());
                starts.len()
            };
            if run <= CAPPED_RUNS_LIMITED {
                // What `send_mail` answers past the cap, propagated as a module would.
                Err(ContractError::MailRateLimited {
                    retry_after_seconds: 1,
                })?;
            }
            Ok(())
        })
    }
}

static CAPPED: Capped = Capped;

#[tokio::test]
async fn a_job_past_the_mail_cap_waits_for_a_free_slot_without_spending_attempts() {
    let _serial = SERIAL.lock().await;
    with_install(|install| async move {
        drop_events(&install.pool).await;
        queue_record(&install, &install.current, NO_CLAIM).await;
        CAPPED_STARTS.lock().unwrap().clear();
        let db = install.enabled().hosted[0].1.clone();
        let logs = Logs::default();
        let runner = start_with(&install.pool, &[(&CAPPED, db)], config(), &logs);
        drained(&install.pool).await;
        runner.stop().await;

        // Five capped runs, more than the four attempts a job has: none of them spent one.
        let (state, attempts, _) = job_state(&install.pool, "job").await;
        assert_eq!(
            (state.as_str(), attempts),
            ("done", 1),
            "ran once a slot freed"
        );
        let starts = CAPPED_STARTS.lock().unwrap().clone();
        assert_eq!(starts.len(), CAPPED_RUNS_LIMITED + 1, "runs");
        for (index, pair) in starts.windows(2).enumerate() {
            let waited = pair[1] - pair[0];
            assert!(
                waited >= Duration::from_millis(900),
                "run {} waited for the slot: {waited:?}",
                index + 2
            );
        }
        let lines = logs.lines();
        let deferred = lines
            .iter()
            .filter(|line| line.contains("INFO") && line.contains("mail cap reached; deferred"))
            .count();
        assert_eq!(
            deferred, CAPPED_RUNS_LIMITED,
            "one line per capped run: {lines:#?}"
        );
        assert!(
            lines.iter().all(|line| !line.contains("failed")),
            "no capped run counted as a failure: {lines:#?}"
        );
    })
    .await;
}
