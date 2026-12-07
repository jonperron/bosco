//! GDPR export and erasure of one person, core side (port of `apps/api/src/gdpr/`, lot R4
//! step 6). Statuses and codes the routes must answer are in [`GdprError`].
//!
//! Export is open to any holder of a [`GdprSubject`]. Erasure is core-only: [`GdprService::erase`]
//! and [`GdprService::erase_departed`] take a `bosco-db` [`CoreGrant`], which module crates
//! cannot build; `bosco_core::erase_person` and `bosco_core::RetentionService` are the way in.
//!
//! Module seam: each service takes the module step as a closure, called at the point Nest runs
//! its module hooks. The erase route passes [`ErasureModules::erase`] (lot R5 step 3).
//!
//! - Export: the closure returns the `modules` section (by module name); it runs after the core
//!   snapshot and before the `export` audit entry, so no export leaves without its trace.
//! - Erase: the closure gets an [`ErasureStep`] and runs after the checks, under the people
//!   lock, before the core rows go (Nest's `beforeCore`: the 1:1 note handover, then every
//!   module's erase). Its error rolls the core back and comes out unchanged: a module
//!   failure is [`GdprError::ErasureIncomplete`]; [`ErasureStep::note_owners`] refuses with
//!   [`GdprError::SubjectUnmanaged`].
//!
//! The whole step is bounded by [`MODULE_ERASE_TIMEOUT`], since the people lock is held meanwhile
//! (each module statement is bounded too: [`MODULE_STATEMENT_TIMEOUT`]). What the erase step must
//! keep (as Nest's did): every module erase idempotent, since the modules run on their own
//! connections: a core failure (or the timeout) after them leaves them erased, and the retry runs
//! them again. Erasing a manager also drops their key: [`ErasureModules`] hands their 1:1
//! notes over first.

mod export;
mod modules;

use std::collections::HashMap;
use std::future::Future;
use std::time::Duration;

use bosco_db::DriverError;
use bosco_db::access::{self, AccessError};
use bosco_db::accounts::{AccountError, CoreGrant};
use bosco_db::audit_log::{AuditAction, AuditEntry, append_audit_entry};
use bosco_db::people_lock::PeopleLockError;
use bosco_db::person_erase::{self, Eraser, ErasureError, ErasureRefusal};
use bosco_db::person_export::read_person_core_export;
use serde_json::{Map, Value};
use sqlx::PgPool;
use time::OffsetDateTime;
use tokio::sync::Semaphore;

use crate::keys::KeyError;
use crate::proofs::{Managed, ManagerContext, PersonId};
use crate::rights::{RightsError, RightsService};

pub use export::{
    ExportedAccount, ExportedAttachment, ExportedAuditEntry, ExportedMembership, ExportedPerson,
    ExportedTeam, JsTime, PersonExport,
};
pub use modules::{ErasureModules, MODULE_STATEMENT_TIMEOUT};

/// Whom a GDPR export or erasure is about, with the proof the manager may ask: themselves, or a
/// person they manage now (Nest: "the person's current manager, or the person themselves").
#[derive(Debug)]
pub enum GdprSubject {
    Myself(ManagerContext),
    Managed(Managed<PersonId>),
}

impl GdprSubject {
    /// The subject for a request naming `person`. [`RightsError::NotFound`] is Nest's 404
    /// `NOT_MANAGED` ("No such person among the people you manage.").
    pub async fn resolve(
        rights: &RightsService,
        manager: &ManagerContext,
        person: PersonId,
    ) -> Result<Self, RightsError> {
        if manager.person_id() == person {
            return Ok(Self::Myself(manager.clone()));
        }
        Ok(Self::Managed(rights.managed(manager, person).await?))
    }

    /// The manager asking, then the person the request is about.
    fn ids(&self) -> (PersonId, PersonId) {
        match self {
            Self::Myself(manager) => (manager.person_id(), manager.person_id()),
            Self::Managed(proof) => (proof.manager(), proof.subject()),
        }
    }
}

/// What the module step of an export or erasure is called with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GdprCall {
    /// The manager acting; `None` for the retention purge (system).
    pub actor: Option<PersonId>,
    /// The person exported or erased.
    pub person: PersonId,
}

/// The module step of an erasure: who erases whom, and the core checks the step may need.
/// Built only by the erasure, once its rights checks passed.
#[derive(Debug)]
pub struct ErasureStep {
    call: GdprCall,
    pool: PgPool,
}

impl ErasureStep {
    pub fn call(&self) -> GdprCall {
        self.call
    }

    /// For the 1:1 note handover: the current manager of each person the erased manager's
    /// notes are about, or [`GdprError::SubjectUnmanaged`] if one has none, before anything
    /// moves. Whether each owner has a key is the key service's check (Nest's
    /// `notes_owner_no_key`), not done here. Reads on the pool, outside the people lock's
    /// transaction: the lock still serialises every people write, so the answer holds.
    pub async fn note_owners(
        &self,
        subjects: &[PersonId],
    ) -> Result<HashMap<PersonId, PersonId>, GdprError> {
        let mut owners = HashMap::new();
        for &subject in subjects {
            if owners.contains_key(&subject) {
                continue;
            }
            let owner = access::current_manager_of(&self.pool, subject.0)
                .await?
                .ok_or(GdprError::SubjectUnmanaged)?;
            owners.insert(subject, PersonId(owner));
        }
        Ok(owners)
    }
}

/// Why a GDPR export or erasure failed. The route maps each variant to Nest's status and body
/// `{ statusCode, code, message }` (table in `openwiki/architecture/rust-contract-gdpr.md`).
#[derive(Debug, thiserror::Error)]
pub enum GdprError {
    /// 404 `NOT_MANAGED`, no code: the manager is not the person and does not manage them now
    /// (re-checked under the lock, so a handover since the proof lands here).
    #[error("not managed")]
    NotManaged,
    /// 409 `still_manages`.
    #[error("this person still manages someone")]
    StillManages,
    /// 409 `local_self_erasure`: local mode's one manager cannot be erased.
    #[error("the local manager cannot be erased")]
    LocalSelfErasure,
    /// 409 `notes_subject_unmanaged`.
    #[error("a person the 1:1 notes are about has no manager")]
    SubjectUnmanaged,
    /// 409 `notes_owner_no_key`: a manager who would receive the 1:1 notes has no key.
    #[error("a manager who would receive the 1:1 notes has no key")]
    OwnerNoKey,
    /// 501 `NO_MASTER_KEY`: 1:1 notes to hand over, and the install has no master key.
    #[error("encryption is not configured")]
    NoMasterKey,
    /// 503 `erasure_incomplete`: a module could not erase; nothing of the core was deleted.
    #[error("a module could not erase its data")]
    ErasureIncomplete,
    /// 503 `people_writes_busy`, `Retry-After: 5`: another people write holds the people-writes
    /// lock, an export showing the person holds their erasure lock (erasure), or an erasure of
    /// someone the export shows is in progress (export).
    #[error("another people write is in progress")]
    PeopleWritesBusy,
    /// Export only, 503 `exports_busy`, `Retry-After: 5`: two exports already run in this
    /// process and none ended within 5 s.
    #[error("too many exports are in progress")]
    ExportsBusy,
    /// Export only: the module step ran past [`MODULE_ERASE_TIMEOUT`], erasure locks held.
    #[error("a module export took too long")]
    ModuleExportTimeout,
    /// Retention purge only: the person was attached or signed up again meanwhile.
    #[error("the person has not departed")]
    NotDeparted,
    /// 500. Log [`GdprError::code`], not the error itself.
    #[error(transparent)]
    Access(AccessError),
    /// 500: a key check of the note handover failed. Log [`GdprError::code`].
    #[error(transparent)]
    Key(KeyError),
    /// 500. Log [`GdprError::code`], not the error itself.
    #[error(transparent)]
    Database(#[from] DriverError),
}

impl GdprError {
    /// The stable code for logs and the purge's audit entry (Nest's `failureCode`); never a
    /// message, which may quote personal data.
    pub fn code(&self) -> String {
        let code = match self {
            Self::NotManaged => "not_managed",
            Self::StillManages => "still_manages",
            Self::LocalSelfErasure => "local_self_erasure",
            Self::SubjectUnmanaged => "notes_subject_unmanaged",
            Self::OwnerNoKey => "notes_owner_no_key",
            Self::NoMasterKey => "no_master_key",
            Self::ErasureIncomplete => "erasure_incomplete",
            Self::PeopleWritesBusy => "people_writes_busy",
            Self::ExportsBusy => "exports_busy",
            Self::ModuleExportTimeout => "module_export_timeout",
            Self::NotDeparted => "not_departed",
            Self::Access(AccessError::Query(error)) | Self::Database(error) => {
                return error.code().unwrap_or_else(|| "error".to_owned());
            }
            Self::Access(_) => "error",
            Self::Key(error) => error.code().unwrap_or("error"),
        };
        code.to_owned()
    }
}

// Not `#[from]`: the lock and query cases have their own variants.
impl From<AccessError> for GdprError {
    fn from(error: AccessError) -> Self {
        match error {
            AccessError::PeopleLock(lock) => lock.into(),
            AccessError::Query(error) => Self::Database(error),
            other => Self::Access(other),
        }
    }
}

impl From<PeopleLockError> for GdprError {
    fn from(error: PeopleLockError) -> Self {
        match error {
            PeopleLockError::Busy => Self::PeopleWritesBusy,
            PeopleLockError::Query(error) => Self::Database(error),
        }
    }
}

impl From<ErasureError> for GdprError {
    fn from(error: ErasureError) -> Self {
        match error {
            ErasureError::Refused(ErasureRefusal::NotManaged) => Self::NotManaged,
            ErasureError::Refused(ErasureRefusal::StillManages) => Self::StillManages,
            ErasureError::Refused(ErasureRefusal::NotDeparted) => Self::NotDeparted,
            ErasureError::PeopleLock(lock) => lock.into(),
            ErasureError::Access(access) => access.into(),
            ErasureError::Query(error) => Self::Database(error),
        }
    }
}

impl From<sqlx::Error> for GdprError {
    fn from(error: sqlx::Error) -> Self {
        Self::Database(error.into())
    }
}

/// Why local mode's manager could not be read, as an erasure error. The lock and query cases
/// keep their variants; any other (the local account conflicts, or is unlinked) refuses the
/// erasure as [`GdprError::LocalSelfErasure`]: without the local manager, the guard fails closed.
/// Every variant is named, so a new one needs a decision here.
fn local_manager_error(error: RightsError) -> GdprError {
    match error {
        RightsError::Query(access) => access.into(),
        RightsError::Account(AccountError::PeopleLock(lock)) => lock.into(),
        RightsError::Account(AccountError::Query(error)) => GdprError::Database(error),
        RightsError::Account(AccountError::EmailConflict | AccountError::PersonLinked)
        | RightsError::Unlinked
        | RightsError::NoSession
        | RightsError::NotFound
        | RightsError::Session(_) => GdprError::LocalSelfErasure,
    }
}

/// The bound on an erasure's whole module step: the people lock is held meanwhile, so a hung
/// module must not block every people write. Past it the erasure is
/// [`GdprError::ErasureIncomplete`] and the core rolls back. An export's module step, which
/// holds erasure locks shared, has the same bound ([`GdprError::ModuleExportTimeout`]).
pub const MODULE_ERASE_TIMEOUT: Duration = Duration::from_secs(30);

/// Exports running at once, per API process (several instances each run two): each holds a
/// core connection while it takes others (the core read, its modules' contract reads), so
/// they leave most of the pool's default ten.
static EXPORTS: Semaphore = Semaphore::const_new(2);

/// GDPR export and erasure of one person.
#[derive(Debug, Clone)]
pub struct GdprService {
    pool: PgPool,
    module_erase_timeout: Duration,
}

impl GdprService {
    pub fn new(pool: PgPool) -> Self {
        Self {
            pool,
            module_erase_timeout: MODULE_ERASE_TIMEOUT,
        }
    }

    /// Test-only: a shorter [`MODULE_ERASE_TIMEOUT`], so the timeout test is fast.
    #[cfg(feature = "test-support")]
    #[must_use]
    pub fn with_module_erase_timeout(self, module_erase_timeout: Duration) -> Self {
        Self {
            module_erase_timeout,
            ..self
        }
    }

    /// The export of the subject: the core rows in one snapshot, then `modules`' section, then
    /// an `export` audit entry; the document is answered only once that entry is stored.
    ///
    /// The whole export holds the erasure locks of the people it shows, shared
    /// ([`access::hold_export_people`]: the person, the exporter, the person's managers past
    /// and present), so it never sees an erasure half done (core rows still there, module
    /// sections already gone): it waits for a running erasure of one of them, and their erasure
    /// waits for it. Exports do not wait for each other, and no other people write waits for an
    /// export. An erasure holding a lock past 5 s answers [`GdprError::PeopleWritesBusy`]. The
    /// module step is bounded by [`MODULE_ERASE_TIMEOUT`] and reads only. At most two exports
    /// run at once; another waits up to 5 s for one to end, then answers
    /// [`GdprError::ExportsBusy`].
    pub async fn export<F, Fut>(
        &self,
        subject: &GdprSubject,
        modules: F,
    ) -> Result<PersonExport, GdprError>
    where
        F: FnOnce(GdprCall) -> Fut,
        Fut: Future<Output = Result<Map<String, Value>, GdprError>>,
    {
        let (manager, person) = subject.ids();
        // Each export holds a core connection while it takes others (the core read, the
        // module step's contract reads): capped so exports alone cannot drain the pool.
        // Same 5 s bound as the people lock's wait; `EXPORTS` is never closed.
        let _permit = tokio::time::timeout(Duration::from_secs(5), EXPORTS.acquire())
            .await
            .ok()
            .and_then(Result::ok)
            .ok_or(GdprError::ExportsBusy)?;
        // Its own transaction: the core snapshot must start after the lock is granted, not
        // before the wait. On error it drops, which rolls back and releases the lock.
        let mut hold = self.pool.begin().await?;
        sqlx::query("set local lock_timeout = '5s'")
            .execute(&mut *hold)
            .await?;
        if !access::hold_export_people(&mut hold, manager.0, person.0).await? {
            return Err(GdprError::NotManaged);
        }
        let core = read_person_core_export(&self.pool, manager.0, person.0)
            .await?
            .ok_or(GdprError::NotManaged)?;
        let call = GdprCall {
            actor: Some(manager),
            person,
        };
        let modules = tokio::time::timeout(self.module_erase_timeout, modules(call))
            .await
            .map_err(|_elapsed| GdprError::ModuleExportTimeout)??;
        append_audit_entry(
            &self.pool,
            &AuditEntry {
                actor_person_id: Some(manager.0),
                action: AuditAction::Export,
                subject_person_id: Some(person.0),
                module: None,
                purpose: None,
            },
        )
        .await?;
        hold.rollback().await?;
        Ok(PersonExport::new(OffsetDateTime::now_utc(), core, modules))
    }

    /// Erases the subject: every core row about them (the audit log keeps an `erase` entry),
    /// after `before_core` (the module step). In local mode (`rights` built by
    /// `bosco_core::local_rights`) the local manager is never erased, since the install would
    /// lose its manager; it comes from `rights`, never from the caller (on a cold cache, read by
    /// the idempotent local account upsert, before the people lock). The subject is consumed:
    /// the proof answers for this erasure only. Core-only: the grant comes from `bosco-core`.
    pub async fn erase<F, Fut>(
        &self,
        subject: GdprSubject,
        rights: &RightsService,
        before_core: F,
        _grant: CoreGrant,
    ) -> Result<(), GdprError>
    where
        F: FnOnce(ErasureStep) -> Fut,
        Fut: Future<Output = Result<(), GdprError>>,
    {
        let (manager, person) = subject.ids();
        let local_manager = rights.local_person().await.map_err(local_manager_error)?;
        if local_manager == Some(person) {
            return Err(GdprError::LocalSelfErasure);
        }
        self.erase_as(
            person,
            Eraser::Manager(manager.0),
            Some(manager),
            before_core,
        )
        .await
    }

    /// The retention purge's erasure, with no actor: only a person departed before the date,
    /// checked again under the people lock ([`GdprError::NotDeparted`] otherwise). Core-only:
    /// `bosco_core::RetentionService` calls it.
    pub async fn erase_departed<F, Fut>(
        &self,
        person: PersonId,
        departed_before: OffsetDateTime,
        before_core: F,
        _grant: CoreGrant,
    ) -> Result<(), GdprError>
    where
        F: FnOnce(ErasureStep) -> Fut,
        Fut: Future<Output = Result<(), GdprError>>,
    {
        let eraser = Eraser::RetentionPurge { departed_before };
        self.erase_as(person, eraser, None, before_core).await
    }

    async fn erase_as<F, Fut>(
        &self,
        person: PersonId,
        eraser: Eraser,
        actor: Option<PersonId>,
        before_core: F,
    ) -> Result<(), GdprError>
    where
        F: FnOnce(ErasureStep) -> Fut,
        Fut: Future<Output = Result<(), GdprError>>,
    {
        let checked = person_erase::begin_person_erasure(&self.pool, person.0, eraser).await?;
        // On error the checked erasure drops: its transaction rolls back, the lock goes.
        let call = GdprCall { actor, person };
        let pool = self.pool.clone();
        tokio::time::timeout(
            self.module_erase_timeout,
            before_core(ErasureStep { call, pool }),
        )
        .await
        .map_err(|_elapsed| GdprError::ErasureIncomplete)??;
        checked.erase_core().await?.commit().await?;
        Ok(())
    }
}
