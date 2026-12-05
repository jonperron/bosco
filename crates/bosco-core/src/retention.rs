//! The daily retention purge (port of `apps/api/src/gdpr/retention.service.ts`): the logic only.
//! Core-only: it erases across every manager with no rights proof, so module crates must not
//! reach it.
//! Nest schedules it as a pg-boss daily job (`ModuleJobs.daily('retention-purge')`); the Rust
//! schedule comes with the job queue (lot R6), which calls [`RetentionService::purge`].
//!
//! Modules: each module's purge hook runs per `MODULE_RETENTION_DAYS`, one `module` category per
//! module ([`RetentionService::with_module_purges`]). The departed people's module erasures go
//! through the `erase_modules` closure, as in [`erase_person`](crate::erase_person).

use std::future::Future;

use bosco_contract::{
    ErasureStep, GdprError, GdprService, Module, ModuleDatabase, ModuleError, PersonId,
};
use bosco_db::accounts::CoreGrant;
use bosco_db::audit_log::{
    AuditAction, AuditEntry, append_audit_entry, append_pending_purge, complete_pending_purge,
    delete_audit_entries_before,
};
use bosco_db::modules::{is_module_set_up, module_role};
use bosco_db::person_erase::find_departed_people;
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

/// The install's retention settings (`.env`); `None` turns a category off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RetentionSettings {
    /// `AUDIT_LOG_RETENTION_DAYS`.
    pub audit_log_days: Option<u32>,
    /// `DEPARTED_PEOPLE_RETENTION_DAYS`.
    pub departed_people_days: Option<u32>,
}

/// Bound on each statement of a module's purge hook (Nest's `MODULE_PURGE_TIMEOUT_MS`); no core
/// lock is held meanwhile.
const MODULE_PURGE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

/// A module's retention (`MODULE_RETENTION_DAYS`): its purge hook gets the rows older than `days`.
#[derive(Clone, Copy)]
pub struct ModuleRetention {
    pub module: &'static dyn Module,
    pub days: u32,
}

/// At least one category failed; each one's code is in its `purge` audit entry and the log.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the retention purge failed in at least one category")]
pub struct RetentionFailed;

/// The retention purge: audit entries past their days, people departed for theirs (erased whole
/// through the GDPR erasure). Each category that is on appends one `purge` audit entry with no
/// actor and counts only, even when it deleted nothing: the trace that the run happened. A module
/// category writes its entry as `module pending` before its hook deletes, then completes it, so
/// a run that dies midway is still traced (Nest writes it after).
#[derive(Clone)]
pub struct RetentionService {
    pool: PgPool,
    gdpr: GdprService,
    /// The app's connection string (module roles derive from it) and the module retentions.
    modules: Option<(String, Vec<ModuleRetention>)>,
}

/// What one category answers: its counts, and whether a skip it met should fail the run.
struct Outcome {
    summary: String,
    failed: bool,
}

impl RetentionService {
    /// The core pool the purge runs on.
    pub(crate) fn pool(&self) -> &PgPool {
        &self.pool
    }

    pub fn new(pool: PgPool) -> Self {
        let gdpr = GdprService::new(pool.clone());
        Self {
            pool,
            gdpr,
            modules: None,
        }
    }

    /// Also runs each module's purge hook in `modules` whose manifest declares one, as its own
    /// role derived from `app_connection_string`; a module never set up holds no rows.
    #[must_use]
    pub fn with_module_purges(
        self,
        app_connection_string: impl Into<String>,
        modules: Vec<ModuleRetention>,
    ) -> Self {
        Self {
            modules: Some((app_connection_string.into(), modules)),
            ..self
        }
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
            failed |= self
                .record_category(None, "audit-log", deleted.map_err(|error| error.code()))
                .await;
        }
        if let Some(days) = settings.departed_people_days {
            let outcome = self
                .purge_departed(days_before(now, days), &mut erase_modules)
                .await;
            failed |= self
                .record_category(
                    None,
                    "departed-people",
                    outcome.map_err(|error| error.code()),
                )
                .await;
        }
        let (url, modules) = self
            .modules
            .as_ref()
            .map_or(("", &[][..]), |(url, modules)| {
                (url.as_str(), modules.as_slice())
            });
        for retention in modules.iter().filter(|r| r.module.manifest().purge) {
            let name = retention.module.manifest().name;
            // The trace first: a purge that dies midway still shows it ran. No trace, no delete.
            let pending = match append_pending_purge(&self.pool, name, "module").await {
                Ok(id) => id,
                Err(error) => {
                    let code = GdprError::from(error).code();
                    tracing::error!(code, "could not record the retention purge of {name}");
                    failed = true;
                    continue;
                }
            };
            let outcome = self
                .purge_module(url, retention.module, days_before(now, retention.days))
                .await;
            failed |= self
                .complete_category(pending, name, "module", outcome)
                .await;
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

    /// One module's purge hook, as its own role, each statement bounded.
    async fn purge_module(
        &self,
        url: &str,
        module: &'static dyn Module,
        before: OffsetDateTime,
    ) -> Result<Outcome, String> {
        let name = module.manifest().name;
        let role = module_role(url, name).map_err(|error| setup_code(&error))?;
        // Never set up (never enabled on this install): it holds no rows.
        let set_up = is_module_set_up(&self.pool, &role)
            .await
            .map_err(|error| error.code().unwrap_or_else(|| "error".to_owned()))?;
        if !set_up {
            return Ok(Outcome {
                summary: "deleted=0".to_owned(),
                failed: false,
            });
        }
        let db = ModuleDatabase::connect_lazy_bounded(
            url,
            name,
            MODULE_PURGE_TIMEOUT,
            CoreGrant::issue(),
        )
        .map_err(|error| setup_code(&error))?;
        let purged = module.purge(before, &db).await;
        db.pool().close().await;
        purged
            .map(|deleted| Outcome {
                summary: format!("deleted={deleted}"),
                failed: false,
            })
            .map_err(|error| module_code(&error))
    }

    /// Records a category's `purge` entry (`<label> <counts>` or `<label> failed=<code>`), with
    /// the module's name for a module category, and answers whether it failed.
    async fn record_category(
        &self,
        module: Option<&str>,
        label: &str,
        outcome: Result<Outcome, String>,
    ) -> bool {
        let (purpose, failed) = summarise(module.unwrap_or(label), label, outcome);
        let entry = AuditEntry {
            actor_person_id: None,
            action: AuditAction::Purge,
            subject_person_id: None,
            module: module.map(str::to_owned),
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

    /// Completes a module category's pending entry with its counts or code, and answers whether
    /// it failed.
    async fn complete_category(
        &self,
        pending: Uuid,
        module: &str,
        label: &str,
        outcome: Result<Outcome, String>,
    ) -> bool {
        let (purpose, failed) = summarise(module, label, outcome);
        // The pending entry stays: the trace that the run happened, without its counts.
        match complete_pending_purge(&self.pool, pending, &purpose).await {
            Ok(true) => failed,
            Ok(false) => {
                tracing::error!(
                    "the pending purge entry of {module} was gone: counts not recorded"
                );
                true
            }
            Err(error) => {
                let code = GdprError::from(error).code();
                tracing::error!(code, "could not record the retention purge of {module}");
                true
            }
        }
    }
}

/// A category's purpose (`<label> <counts>` or `<label> failed=<code>`) and whether it failed.
fn summarise(category: &str, label: &str, outcome: Result<Outcome, String>) -> (String, bool) {
    match outcome {
        Ok(Outcome { summary, failed }) => (format!("{label} {summary}"), failed),
        Err(code) => {
            // A message may carry personal data: the category and the code only.
            tracing::error!(code, "retention purge of {category} failed");
            (format!("{label} failed={code}"), true)
        }
    }
}

/// A module hook's failure code (Nest's `failureCode`): the Postgres code, else `error`; never
/// its message, which may carry personal data.
fn module_code(error: &ModuleError) -> String {
    match error {
        ModuleError::Database(error) => error
            .as_database_error()
            .and_then(|database| database.code())
            .map_or_else(|| "error".to_owned(), |code| code.into_owned()),
        _ => "error".to_owned(),
    }
}

/// A module role or pool that could not be derived: the Postgres code, else `error`.
fn setup_code(error: &bosco_db::modules::ModuleError) -> String {
    match error {
        bosco_db::modules::ModuleError::Query(error) => {
            error.code().unwrap_or_else(|| "error".to_owned())
        }
        _ => "error".to_owned(),
    }
}

/// `days` before `now`. A count past the calendar's range means "nothing is that old": the
/// epoch, which Postgres stores (`time`'s minimum year, -9999, it does not) and no row predates.
/// The `.env` caps a count at 9999 days, so the fallback only guards a caller past that cap.
pub(crate) fn days_before(now: OffsetDateTime, days: u32) -> OffsetDateTime {
    now.checked_sub(Duration::days(i64::from(days)))
        .unwrap_or(OffsetDateTime::UNIX_EPOCH)
}
