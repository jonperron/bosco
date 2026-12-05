//! The daily `retention-purge` task (Nest's `ModuleJobs.daily('retention-purge')`, 03:00 UTC):
//! the retention purge, then the finished job rows past `JOB_RETENTION_DAYS`. The job runner
//! (`bosco_contract::jobs`) schedules and runs it; the core owns it, as it erases across every
//! manager with no rights proof.

use std::sync::Arc;

use bosco_contract::jobs::DailyTask;
use bosco_contract::{ErasureModules, ManagerKeys};
use bosco_db::jobs;
use time::OffsetDateTime;
use time::macros::time;

use crate::retention::{RetentionFailed, RetentionService, RetentionSettings, days_before};

/// The schedule's name; its jobs go on `bosco-core.retention-purge`.
pub const RETENTION_PURGE: &str = "retention-purge";

/// Why a daily run failed: never row values or driver text.
#[derive(Debug, thiserror::Error)]
pub enum RetentionPurgeError {
    #[error(transparent)]
    Purge(#[from] RetentionFailed),
    #[error("pruning the finished jobs failed (SQLSTATE {0})")]
    Prune(String),
}

/// What the daily run needs: the purge with its module purges, the erasure of every module
/// compiled in, and `JOB_RETENTION_DAYS`.
pub struct RetentionPurgeTask {
    pub retention: RetentionService,
    pub settings: RetentionSettings,
    pub erasure: Arc<ErasureModules>,
    pub keys: Arc<ManagerKeys>,
    pub job_retention_days: u32,
}

impl RetentionPurgeTask {
    /// One run at `now`. The prune runs whatever the purge's outcome; a failure of either fails
    /// the run, so the job shows it.
    pub async fn run(&self, now: OffsetDateTime) -> Result<(), RetentionPurgeError> {
        let purged = self
            .retention
            .purge(now, self.settings, |step| {
                self.erasure.erase(step, &self.keys)
            })
            .await;
        let before = days_before(now, self.job_retention_days);
        let pruned = match jobs::prune(self.retention.pool(), before).await {
            Ok(pruned) => {
                tracing::info!("Pruned {pruned} finished job(s)");
                Ok(())
            }
            Err(error) => {
                let code = match &error {
                    jobs::JobError::Query(driver) => driver.code(),
                    _ => None,
                }
                .unwrap_or_else(|| "unknown".to_owned());
                tracing::error!(code, "pruning the finished jobs failed");
                Err(RetentionPurgeError::Prune(code))
            }
        };
        // The purge's failure first: it is the one the job should show.
        purged?;
        pruned
    }

    /// The task the job runner schedules, daily at 03:00 UTC.
    pub fn daily(self) -> DailyTask {
        let task = Arc::new(self);
        DailyTask {
            name: RETENTION_PURGE,
            at_utc: time!(3:00),
            run: Arc::new(move || {
                let task = Arc::clone(&task);
                Box::pin(async move {
                    task.run(OffsetDateTime::now_utc())
                        .await
                        .map_err(Into::into)
                })
            }),
        }
    }
}
