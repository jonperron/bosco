//! The daily retention purge (port of `apps/api/src/gdpr/retention.service.ts`): the logic only.
//! Core-only: it erases across every manager with no rights proof, so module crates must not
//! reach it.
//! Nest schedules it as a pg-boss daily job (`ModuleJobs.daily('retention-purge')`); the Rust
//! schedule comes with the job queue (lot R6), which calls [`RetentionService::purge`].
//!
//! Module seam (R5): Nest also runs each module's purge hook per `MODULE_RETENTION_DAYS`, one
//! `module` category per module; that category comes with R5's `Module` trait. The departed
//! people's module erasures go through the `erase_modules` closure, as in
//! [`erase_person`](crate::erase_person).

use std::future::Future;

use bosco_contract::{ErasureStep, GdprError, GdprService, PersonId};
use bosco_db::accounts::CoreGrant;
use bosco_db::audit_log::{
    AuditAction, AuditEntry, append_audit_entry, delete_audit_entries_before,
};
use bosco_db::person_erase::find_departed_people;
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};

/// The install's retention settings (`.env`); `None` turns a category off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RetentionSettings {
    /// `AUDIT_LOG_RETENTION_DAYS`.
    pub audit_log_days: Option<u32>,
    /// `DEPARTED_PEOPLE_RETENTION_DAYS`.
    pub departed_people_days: Option<u32>,
}

/// At least one category failed; each one's code is in its `purge` audit entry and the log.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the retention purge failed in at least one category")]
pub struct RetentionFailed;

/// The retention purge: audit entries past their days, people departed for theirs (erased whole
/// through the GDPR erasure). Each category that is on appends one `purge` audit entry with no
/// actor and counts only, even when it deleted nothing: the trace that the run happened.
#[derive(Debug, Clone)]
pub struct RetentionService {
    pool: PgPool,
    gdpr: GdprService,
}

/// What one category answers: its counts, and whether a skip it met should fail the run.
struct Outcome {
    summary: String,
    failed: bool,
}

impl RetentionService {
    pub fn new(pool: PgPool) -> Self {
        let gdpr = GdprService::new(pool.clone());
        Self { pool, gdpr }
    }

    /// One run; idempotent, so a second run deletes nothing more. Each category runs on its
    /// own: a failure is recorded and the others go on; the run then fails, so the job shows it.
    pub async fn purge<F, Fut>(
        &self,
        now: OffsetDateTime,
        settings: RetentionSettings,
        mut erase_modules: F,
    ) -> Result<(), RetentionFailed>
    where
        F: FnMut(ErasureStep) -> Fut,
        Fut: Future<Output = Result<(), GdprError>>,
    {
        let mut failed = false;
        if let Some(days) = settings.audit_log_days {
            let deleted = delete_audit_entries_before(&self.pool, days_before(now, days))
                .await
                .map(|deleted| Outcome {
                    summary: format!("deleted={deleted}"),
                    failed: false,
                })
                .map_err(GdprError::from);
            failed |= self.record_category("audit-log", deleted).await;
        }
        if let Some(days) = settings.departed_people_days {
            let outcome = self
                .purge_departed(days_before(now, days), &mut erase_modules)
                .await;
            failed |= self.record_category("departed-people", outcome).await;
        }
        if failed { Err(RetentionFailed) } else { Ok(()) }
    }

    /// Erases each departed person; a refused or failed one is skipped and counted by its code.
    /// Only `not_departed` (attached again meanwhile) is an expected skip; any other fails the run.
    async fn purge_departed<F, Fut>(
        &self,
        before: OffsetDateTime,
        erase_modules: &mut F,
    ) -> Result<Outcome, GdprError>
    where
        F: FnMut(ErasureStep) -> Fut,
        Fut: Future<Output = Result<(), GdprError>>,
    {
        let mut erased = 0_u64;
        // In first-seen order, as Nest's Map.
        let mut skipped: Vec<(String, u64)> = Vec::new();
        for person in find_departed_people(&self.pool, before).await? {
            let erasure = self
                .gdpr
                .erase_departed(
                    PersonId(person),
                    before,
                    &mut *erase_modules,
                    CoreGrant::issue(),
                )
                .await;
            let Err(error) = erasure else {
                erased += 1;
                continue;
            };
            let code = error.code();
            tracing::warn!(code, "retention purge: a departed person was not erased");
            match skipped.iter_mut().find(|(seen, _)| *seen == code) {
                Some((_, count)) => *count += 1,
                None => skipped.push((code, 1)),
            }
        }
        let tally: String = skipped
            .iter()
            .map(|(code, count)| format!(" {code}={count}"))
            .collect();
        Ok(Outcome {
            summary: format!("erased={erased}{tally}"),
            failed: skipped.iter().any(|(code, _)| code != "not_departed"),
        })
    }

    /// Records a category's `purge` entry (`<label> <counts>` or `<label> failed=<code>`) and
    /// answers whether it failed.
    async fn record_category(&self, label: &str, outcome: Result<Outcome, GdprError>) -> bool {
        let (purpose, failed) = match outcome {
            Ok(Outcome { summary, failed }) => (format!("{label} {summary}"), failed),
            Err(error) => {
                let code = error.code();
                // A message may carry personal data: the category and the code only.
                tracing::error!(code, "retention purge of {label} failed");
                (format!("{label} failed={code}"), true)
            }
        };
        let entry = AuditEntry {
            actor_person_id: None,
            action: AuditAction::Purge,
            subject_person_id: None,
            module: None,
            purpose: Some(purpose),
        };
        // The audit write may fail for the same reason (database down): the others still run.
        if let Err(error) = append_audit_entry(&self.pool, &entry).await {
            let code = GdprError::from(error).code();
            tracing::error!(code, "could not record the retention purge of {label}");
            return true;
        }
        failed
    }
}

/// `days` before `now`. A count past the calendar's range means "nothing is that old": the
/// epoch, which Postgres stores (`time`'s minimum year, -9999, it does not) and no row predates.
/// The `.env` caps a count at 9999 days, so the fallback only guards a caller past that cap.
fn days_before(now: OffsetDateTime, days: u32) -> OffsetDateTime {
    now.checked_sub(Duration::days(i64::from(days)))
        .unwrap_or(OffsetDateTime::UNIX_EPOCH)
}
