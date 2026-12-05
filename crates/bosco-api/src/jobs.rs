//! This instance's job runner (lot R6, replaces Nest's pg-boss workers): the enabled modules'
//! events and jobs, and the core's daily `retention-purge` at 03:00 UTC.

use std::sync::Arc;

use bosco_contract::jobs::{DailyTask, JobRunner, RunnerConfig};
use bosco_contract::{ErasureModules, Module};
use bosco_core::{ModuleRetention, RetentionPurgeTask, RetentionService, RetentionSettings};
use tokio::sync::watch;

use crate::app::CoreServices;
use crate::config::Env;
use crate::modules::EnabledModules;

/// Starts the runner for the enabled modules, with the retention purge of every `registered`
/// module (Nest's `ALL_MODULES`).
pub fn start_job_runner(
    env: &Env,
    core: CoreServices,
    modules: &EnabledModules,
    registered: &[&'static dyn Module],
) -> JobRunner {
    let daily = match &modules.erasure {
        Some(erasure) => vec![retention_purge(env, &core, Arc::clone(erasure), registered)],
        // No database URL, so no module erasure: a departed person cannot be erased whole.
        None => {
            tracing::warn!("No module erasure: the daily retention purge is not scheduled.");
            Vec::new()
        }
    };
    JobRunner::start_with_daily(
        core.modules,
        &modules.hosted,
        daily,
        RunnerConfig::default(),
    )
}

/// The daily retention purge, per the `.env` retentions.
fn retention_purge(
    env: &Env,
    core: &CoreServices,
    erasure: Arc<ErasureModules>,
    registered: &[&'static dyn Module],
) -> DailyTask {
    let retentions = registered
        .iter()
        .filter_map(|module| {
            let days = *env.module_retention_days.get(module.manifest().name)?;
            Some(ModuleRetention {
                module: *module,
                days,
            })
        })
        .collect();
    RetentionPurgeTask {
        retention: RetentionService::new(core.pool.clone())
            .with_module_purges(env.database_url.clone(), retentions),
        settings: RetentionSettings {
            audit_log_days: env.audit_log_retention_days,
            departed_people_days: env.departed_people_retention_days,
        },
        erasure,
        keys: Arc::clone(&core.keys),
        job_retention_days: env.job_retention_days,
    }
    .daily()
}

/// Stops `runner` once `stopping` turns true (or its sender is gone): no new claim, and up to
/// the runner's grace for the running job. Run it next to the HTTP drain, before the pools
/// close.
pub async fn stop_on(mut stopping: watch::Receiver<bool>, runner: JobRunner) {
    // An error means the sender is gone: the server ended, stop as well.
    if stopping.wait_for(|stop| *stop).await.is_err() {
        tracing::debug!("Shutdown signal dropped; stopping the job runner.");
    }
    runner.stop().await;
}
