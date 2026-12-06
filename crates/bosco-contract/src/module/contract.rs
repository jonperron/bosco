//! The core contract a module gets for one manager
//! (port of `apps/api/src/modules/core-contract.ts`).
//! Rights are the core's: people come from the same access functions as the core's own routes,
//! scoped to the contract's manager, and a call the manifest did not declare fails.
//!
//! Purposes are bound exactly as Nest binds them (`module:<name>:<purpose>`, 1:1 notes under
//! [`one_on_one_purpose`]), byte for byte, or stored notes would no longer open.

use std::sync::Arc;
use std::time::Duration;

use axum::extract::FromRequestParts;
use axum::http::StatusCode;
use axum::http::request::Parts;
use bosco_crypto::{ErrorKind, Plaintext};
use bosco_db::access::{self, AccessError};
use bosco_db::audit_log::{AuditAction, AuditEntry, append_audit_entry};
use bosco_db::jobs::{self, JobError, JobKind, NewJob};
use bosco_db::people_lock::PeopleLockError;
use bosco_db::teams::{self, TeamError};
use serde_json::{Map, Value};
use sqlx::{PgPool, Postgres, Transaction};
use time::OffsetDateTime;

use super::{ModuleManifest, ModuleRight};
use crate::Mailer;
use crate::fetch::{FeedFetcher, FetchError};
use crate::module_jobs::{MODULE_MAX_ATTEMPTS, module_queue};
use crate::rights::ArchivedOneOnOne;
use crate::{KeyError, ManagerContext, ManagerKeys, PersonId, RightsError, RightsService, TeamId};

mod fetch;
mod job_data;
mod mail;
pub use mail::{MAIL_LIMIT_PER_HOUR, MAX_MAIL_BODY_BYTES, MAX_MAIL_SUBJECT_LENGTH};

/// Longest purpose `encrypt` and `decrypt` accept, in UTF-16 code units as in Nest (the audit
/// log keeps it past a person's erasure, so it stays short; `note:<uuid>` fits).
pub const MAX_PURPOSE_LENGTH: usize = 200;

/// Largest job data, as JSON bytes (Nest's `MAX_JOB_DATA_BYTES`).
pub const MAX_JOB_DATA_BYTES: usize = 64 * 1024;

/// The purpose prefix of 1:1 notes, which only the 1:1 calls may use.
const ONE_ON_ONE: &str = "one-on-one:";

/// The purpose a module's 1:1 field is sealed under (Nest's `oneOnOnePurpose`), also what the
/// erasure's re-encryption uses.
pub fn one_on_one_purpose(module: &str, person: PersonId, purpose: &str) -> String {
    format!("module:{module}:{ONE_ON_ONE}{}:{purpose}", person.0)
}

/// Why a contract call failed. Nest's typed errors keep their names; the module picks its HTTP
/// answer for them.
#[derive(Debug, thiserror::Error)]
pub enum ContractError {
    /// The manifest did not declare the right (a module bug: Nest throws a plain error).
    #[error("Module \"{module}\" did not declare the right \"{}\".", right.as_str())]
    MissingRight {
        module: &'static str,
        right: ModuleRight,
    },
    #[error("An encryption purpose is required.")]
    PurposeRequired,
    #[error("\"{ONE_ON_ONE}\" purposes are reserved.")]
    PurposeReserved,
    /// Nest's `PurposeTooLongError`: nothing was encrypted.
    #[error("The encryption purpose is longer than {MAX_PURPOSE_LENGTH} characters.")]
    PurposeTooLong,
    /// Nest's `EncryptionNotConfiguredError`: no master key file.
    #[error("Encryption is not configured on this install.")]
    EncryptionNotConfigured,
    /// Nest's `NoManagerKeyError`.
    #[error("The manager has not created their encryption key yet.")]
    NoManagerKey,
    /// Nest's `NotDecryptableError`: another manager's, another purpose, or tampered. A GDPR
    /// export leaves such a record out.
    #[error("The data cannot be decrypted with this manager's key.")]
    NotDecryptable,
    /// The decrypt's audit entry could not be stored: no plaintext without a trace (Nest's 503).
    #[error("Private data cannot be opened: the audit log is unavailable.")]
    AuditUnavailable,
    #[error("Module \"{module}\" declares no job \"{name}\".")]
    UnknownJob { module: &'static str, name: String },
    #[error("Job data is larger than {MAX_JOB_DATA_BYTES} bytes.")]
    JobDataTooLarge,
    /// Job data holds something other than ids: only numbers, booleans, null and person ids (hyphenated UUID
    /// strings), under short ASCII identifier keys, so a person's erasure finds every trace.
    #[error("Job data may hold only numbers, booleans, null and UUIDs, under identifier keys.")]
    JobDataNotIds,
    /// Nothing queued: the contract's manager was erased while the request was in flight.
    #[error("The manager no longer exists.")]
    ManagerGone,
    /// Nothing queued: the job data names a person whose erasure has committed.
    #[error("The job names an erased person.")]
    PersonErased,
    /// Nothing queued: a people write (an erasure, for example) held the people-writes lock
    /// past 5 s. Retry later.
    #[error("Another people write is in progress; try again shortly.")]
    PeopleWritesBusy,
    /// The job could not be queued (the database).
    #[error(transparent)]
    Job(#[from] JobError),
    /// Master key busy or mismatched, or the key query failed.
    #[error(transparent)]
    Key(KeyError),
    #[error(transparent)]
    Rights(#[from] RightsError),
    #[error(transparent)]
    Access(#[from] AccessError),
    #[error(transparent)]
    Team(#[from] TeamError),
    /// The module declares `mail` but the install has no `SMTP_URL` (startup refuses such a
    /// module; a contract built without a mailer still fails loudly).
    #[error("Mail is not configured on this install.")]
    MailNotConfigured,
    /// Nothing sent: the subject must be one non-blank line of at most
    /// [`MAX_MAIL_SUBJECT_LENGTH`] characters, the body at most [`MAX_MAIL_BODY_BYTES`].
    #[error("The mail's subject or body is invalid.")]
    MailInvalid,
    /// The mail server refused the mail for good (SMTP 5xx, also a bad login or a refused
    /// greeting, which are install faults): do not retry.
    #[error("The mail server refused the mail.")]
    MailRejected,
    /// The mail server could not be reached or deferred the mail; a job retry may succeed.
    #[error("The mail could not be sent.")]
    MailFailed,
    /// Nothing sent or audited: the manager made [`MAIL_LIMIT_PER_HOUR`] mail attempts in the
    /// last hour. HTTP 429 with `Retry-After`; a job returning it runs again once a slot frees,
    /// without spending an attempt.
    #[error("Too many mails were sent in the last hour; try again later.")]
    MailRateLimited { retry_after_seconds: u64 },
    /// The feed fetch failed; the inner error is a fixed text a module may show.
    #[error(transparent)]
    Fetch(#[from] FetchError),
}

impl From<KeyError> for ContractError {
    fn from(error: KeyError) -> Self {
        match error {
            KeyError::NoMasterKey => Self::EncryptionNotConfigured,
            KeyError::NoManagerKey => Self::NoManagerKey,
            KeyError::Crypto(crypto) if crypto.kind() == ErrorKind::CiphertextNotOpened => {
                Self::NotDecryptable
            }
            other => Self::Key(other),
        }
    }
}

/// A person as the core shows them to a module: no email, no attachment history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContractPerson {
    pub id: PersonId,
    pub display_name: String,
}

/// A person the manager manages now, with the start of the current attachment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManagedContractPerson {
    pub id: PersonId,
    pub display_name: String,
    pub managed_since: OffsetDateTime,
}

/// A team as the core shows it to a module: the manager's own, by name, no members.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContractTeam {
    pub id: TeamId,
    pub name: String,
}

/// A stored 1:1 note, read from the module's row as [`CoreContract::one_on_one_encrypt`]
/// sealed it. The ids come from that row, never from a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OneOnOneNote {
    pub person: PersonId,
    pub author: PersonId,
    pub ciphertext: Vec<u8>,
    pub purpose: String,
}

/// What [`CoreContract::hold_manager`] found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ManagerHold {
    /// The manager exists; their erasure waits for the transaction to end.
    Held,
    /// The manager was erased while the request was in flight: record nothing of theirs.
    Gone,
    /// A people write held the lock past the transaction's `lock_timeout`: retry later.
    Busy,
}

/// What the core lends the modules, built once at startup; it hands each request a
/// [`CoreContract`] and never gives itself to a module.
pub struct ModuleServices {
    pool: PgPool,
    keys: Arc<ManagerKeys>,
    rights: RightsService,
    currency: String,
    mailer: Option<Mailer>,
    public_url: String,
    fetcher: FeedFetcher,
}

impl ModuleServices {
    /// `pool` is the core pool; `currency` is `BOSCO_CURRENCY` as the core validated it.
    pub fn new(
        pool: PgPool,
        keys: Arc<ManagerKeys>,
        rights: RightsService,
        currency: String,
    ) -> Self {
        Self {
            pool,
            keys,
            rights,
            currency,
            mailer: None,
            // Local mode's default address; the core always sets its own.
            public_url: "http://localhost:3000".to_owned(),
            fetcher: FeedFetcher::new(),
        }
    }

    /// The install's address, no trailing slash: `PUBLIC_URL` in Google mode, the loopback
    /// address the server listens on in local mode.
    pub fn with_public_url(self, public_url: String) -> Self {
        Self { public_url, ..self }
    }

    /// The install's outbound mail (`SMTP_URL`, `SMTP_FROM`); `None` leaves `mail` failing.
    pub fn with_mailer(self, mailer: Option<Mailer>) -> Self {
        Self { mailer, ..self }
    }

    /// Another fetcher for `fetch`: only tests build one other than the default (the
    /// loopback-allowing [`FeedFetcher::allowing_loopback_for_tests`], `test-support` only).
    pub fn with_fetcher(self, fetcher: FeedFetcher) -> Self {
        Self { fetcher, ..self }
    }

    /// The contract of `module` for `manager`.
    pub fn contract(
        self: &Arc<Self>,
        module: &'static ModuleManifest,
        manager: ManagerContext,
    ) -> CoreContract {
        CoreContract {
            services: Arc::clone(self),
            module,
            manager,
        }
    }

    /// The contract of `module` for a queued job's stored manager (crate-only: the job runner
    /// is the only caller), or `None` when that person is no longer a manager.
    pub(crate) async fn background_contract(
        self: &Arc<Self>,
        module: &'static ModuleManifest,
        stored_manager_id: uuid::Uuid,
    ) -> Result<Option<CoreContract>, RightsError> {
        let manager = self.rights.background_manager(stored_manager_id).await?;
        Ok(manager.map(|manager| self.contract(module, manager)))
    }

    /// The core pool, for the job runner's queue.
    pub(crate) fn pool(&self) -> &PgPool {
        &self.pool
    }
}

/// The only way a module reaches core data, always for one manager. A route handler takes it
/// as an extractor; the core puts it on every request it lets through to the module.
#[derive(Clone)]
pub struct CoreContract {
    services: Arc<ModuleServices>,
    module: &'static ModuleManifest,
    manager: ManagerContext,
}

impl std::fmt::Debug for CoreContract {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CoreContract")
            .field("module", &self.module.name)
            .field("manager", &self.manager)
            .finish_non_exhaustive()
    }
}

/// Nest's `bind`: prefixed by the core, so a module cannot pick another module's purpose.
fn bind(module: &str, purpose: &str) -> Result<String, ContractError> {
    if is_blank(purpose) {
        return Err(ContractError::PurposeRequired);
    }
    // Checked before any key call: the module cannot reach the keys another way.
    if purpose.encode_utf16().count() > MAX_PURPOSE_LENGTH {
        return Err(ContractError::PurposeTooLong);
    }
    Ok(format!("module:{module}:{purpose}"))
}

/// Nest's `purposeOf`: plain encrypt cannot forge a 1:1 note.
fn purpose_of(module: &str, purpose: &str) -> Result<String, ContractError> {
    if purpose.starts_with(ONE_ON_ONE) {
        return Err(ContractError::PurposeReserved);
    }
    bind(module, purpose)
}

/// Nest's `noteOf`: the person id is bound into the ciphertext.
fn note_of(module: &str, person: PersonId, purpose: &str) -> Result<String, ContractError> {
    if is_blank(purpose) {
        return Err(ContractError::PurposeRequired);
    }
    bind(module, &format!("{ONE_ON_ONE}{}:{purpose}", person.0))
}

/// Trims as JavaScript's `String.prototype.trim` does: Unicode white space and the BOM.
fn is_blank(text: &str) -> bool {
    text.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
        .is_empty()
}

impl CoreContract {
    /// The manager this contract answers for, to record who wrote what. No right.
    pub fn manager_id(&self) -> PersonId {
        self.manager.person_id()
    }

    /// For a write that records [`Self::manager_id`] in the module's `transaction`: holds off
    /// the manager's erasure until that transaction ends, then checks they still exist, so the
    /// id cannot land after their erasure cleared it. Bounded by the transaction's
    /// `lock_timeout`. No right.
    pub async fn hold_manager(
        &self,
        transaction: &mut Transaction<'_, Postgres>,
    ) -> Result<ManagerHold, ContractError> {
        let manager = self.manager_id().0;
        match access::hold_person(transaction, &self.services.pool, manager).await {
            Ok(true) => Ok(ManagerHold::Held),
            Ok(false) => Ok(ManagerHold::Gone),
            Err(AccessError::PeopleLock(PeopleLockError::Busy)) => Ok(ManagerHold::Busy),
            Err(other) => Err(other.into()),
        }
    }

    /// The install's one currency, an ISO 4217 code (`BOSCO_CURRENCY`). No right.
    pub fn currency(&self) -> &str {
        &self.services.currency
    }

    /// The install's address for links in mail, no trailing slash: `PUBLIC_URL` in Google mode,
    /// the loopback address the server listens on in local mode. Never a request header. No
    /// right.
    pub fn public_url(&self) -> &str {
        &self.services.public_url
    }

    fn needs(&self, right: ModuleRight) -> Result<(), ContractError> {
        if self.module.rights.contains(&right) {
            Ok(())
        } else {
            Err(ContractError::MissingRight {
                module: self.module.name,
                right,
            })
        }
    }

    fn purpose_of(&self, purpose: &str) -> Result<String, ContractError> {
        purpose_of(self.module.name, purpose)
    }

    fn note_of(&self, person: PersonId, purpose: &str) -> Result<String, ContractError> {
        note_of(self.module.name, person, purpose)
    }

    /// No access without a trace: the plaintext reaches the module only once the entry is
    /// stored. On failure it is dropped (zeroed) and only the driver code is logged.
    async fn audited(
        &self,
        plaintext: Plaintext,
        subject: Option<PersonId>,
        purpose: String,
    ) -> Result<Plaintext, ContractError> {
        let entry = AuditEntry {
            actor_person_id: Some(self.manager.person_id().0),
            action: AuditAction::Decrypt,
            subject_person_id: subject.map(|person| person.0),
            module: Some(self.module.name.to_owned()),
            purpose: Some(purpose),
        };
        match append_audit_entry(&self.services.pool, &entry).await {
            Ok(()) => Ok(plaintext),
            Err(error) => {
                let code = error.code().unwrap_or_else(|| "unknown".to_owned());
                tracing::error!("Audit write failed: {code}");
                Err(ContractError::AuditUnavailable)
            }
        }
    }

    /// The people the manager manages directly, by name. Needs `people:read`.
    pub async fn people(&self) -> Result<Vec<ContractPerson>, ContractError> {
        self.needs(ModuleRight::PeopleRead)?;
        let people = access::list_managed_persons(&self.services.pool, self.manager_id().0).await?;
        Ok(people
            .into_iter()
            .map(|person| ContractPerson {
                id: PersonId(person.id),
                display_name: person.display_name,
            })
            .collect())
    }

    /// The person if the manager manages them now, else `None` (whether or not they exist),
    /// with the start of the current attachment. Needs `people:read`.
    pub async fn find_person(
        &self,
        person: PersonId,
    ) -> Result<Option<ManagedContractPerson>, ContractError> {
        self.needs(ModuleRight::PeopleRead)?;
        let (pool, manager) = (&self.services.pool, self.manager_id().0);
        let Some(found) = access::find_managed_person(pool, manager, person.0).await? else {
            return Ok(None);
        };
        // Handed over between the two reads: not managed any more.
        let since = access::managed_since(pool, manager, person.0).await?;
        Ok(since.map(|managed_since| ManagedContractPerson {
            id: person,
            display_name: found.display_name,
            managed_since,
        }))
    }

    /// The teams the manager owns, by name. Needs `people:read`.
    pub async fn teams(&self) -> Result<Vec<ContractTeam>, ContractError> {
        self.needs(ModuleRight::PeopleRead)?;
        let owned = teams::list_owned_teams(&self.services.pool, self.manager_id().0).await?;
        Ok(owned
            .into_iter()
            .map(|team| ContractTeam {
                id: TeamId(team.id),
                name: team.name,
            })
            .collect())
    }

    /// How many open members of the team the manager manages now (the people the team page
    /// lists); `None` when the manager does not own the team, whether or not it exists. Needs
    /// `people:read`.
    pub async fn team_headcount(&self, team: TeamId) -> Result<Option<i64>, ContractError> {
        self.needs(ModuleRight::PeopleRead)?;
        let (pool, manager) = (&self.services.pool, self.manager_id().0);
        if teams::find_owned_team(pool, manager, team.0)
            .await?
            .is_none()
        {
            return Ok(None);
        }
        let members = teams::list_visible_members(pool, manager, team.0).await?;
        Ok(Some(i64::try_from(members.len()).unwrap_or(i64::MAX)))
    }

    /// The manager's teams the person is an open member of; empty when the manager does not
    /// manage the person now. Needs `people:read`.
    pub async fn teams_of(&self, person: PersonId) -> Result<Vec<ContractTeam>, ContractError> {
        self.needs(ModuleRight::PeopleRead)?;
        let pool = &self.services.pool;
        let member = teams::list_member_teams(pool, self.manager_id().0, person.0).await?;
        Ok(member
            .into_iter()
            .map(|team| ContractTeam {
                id: TeamId(team.id),
                name: team.name,
            })
            .collect())
    }

    /// Encrypts with the manager's key; `purpose` names the record (`note:<id>`), bound to the
    /// module. Needs `crypto`.
    pub async fn encrypt(&self, plaintext: &[u8], purpose: &str) -> Result<Vec<u8>, ContractError> {
        self.needs(ModuleRight::Crypto)?;
        let bound = self.purpose_of(purpose)?;
        Ok(self
            .services
            .keys
            .seal(&self.manager, plaintext, &bound)
            .await?)
    }

    /// Opens what [`encrypt`](Self::encrypt) made, once the audit entry is stored. Needs
    /// `crypto`.
    pub async fn decrypt(
        &self,
        ciphertext: &[u8],
        purpose: &str,
    ) -> Result<Plaintext, ContractError> {
        self.needs(ModuleRight::Crypto)?;
        let bound = self.purpose_of(purpose)?;
        let plaintext = self
            .services
            .keys
            .open(&self.manager, ciphertext, &bound)
            .await?;
        self.audited(plaintext, None, purpose.to_owned()).await
    }

    /// Encrypts a note on a person this manager manages now, for this manager; `None` when they
    /// do not manage the person. Needs `crypto`. The 1:1 prefix counts toward
    /// [`MAX_PURPOSE_LENGTH`]: 152 characters remain.
    pub async fn one_on_one_encrypt(
        &self,
        person: PersonId,
        plaintext: &[u8],
        purpose: &str,
    ) -> Result<Option<Vec<u8>>, ContractError> {
        self.needs(ModuleRight::Crypto)?;
        let pool = &self.services.pool;
        if access::find_managed_person(pool, self.manager_id().0, person.0)
            .await?
            .is_none()
        {
            return Ok(None);
        }
        let bound = self.note_of(person, purpose)?;
        Ok(Some(
            self.services
                .keys
                .seal(&self.manager, plaintext, &bound)
                .await?,
        ))
    }

    /// Opens a stored note when the rights let this manager read it (its author always; with
    /// `ONE_ON_ONE_SHARING`, the person's current manager too); `None` when refused. The core
    /// picks the key: the author's. Needs `crypto`.
    pub async fn one_on_one_decrypt(
        &self,
        note: &OneOnOneNote,
    ) -> Result<Option<Plaintext>, ContractError> {
        self.needs(ModuleRight::Crypto)?;
        let rights = &self.services.rights;
        let read = match rights
            .archived_one_on_one(&self.manager, ArchivedOneOnOne::from_stored(note))
            .await
        {
            Ok(read) => read,
            Err(RightsError::NotFound) => return Ok(None),
            Err(other) => return Err(other.into()),
        };
        let bound = self.note_of(read.person(), &note.purpose)?;
        let author = ManagerContext::new(read.author());
        let plaintext = self
            .services
            .keys
            .open(&author, &note.ciphertext, &bound)
            .await?;
        // Who read (actor), which person (subject), whose note (the author, in the purpose).
        let purpose = format!("{ONE_ON_ONE}author:{}:{}", read.author().0, note.purpose);
        self.audited(plaintext, Some(read.person()), purpose)
            .await
            .map(Some)
    }

    /// Whether [`one_on_one_decrypt`](Self::one_on_one_decrypt) would let this manager read the
    /// notes `author` wrote on `person`, without opening one. Needs `crypto`.
    pub async fn one_on_one_can_read(
        &self,
        person: PersonId,
        author: PersonId,
    ) -> Result<bool, ContractError> {
        self.needs(ModuleRight::Crypto)?;
        let note = ArchivedOneOnOne::new(author, person);
        match self
            .services
            .rights
            .archived_one_on_one(&self.manager, note)
            .await
        {
            Ok(_) => Ok(true),
            Err(RightsError::NotFound) => Ok(false),
            Err(other) => Err(other.into()),
        }
    }

    /// Queues one of the module's declared jobs for this manager, in its own core transaction
    /// (the queue is a core table the module's role cannot write, so not in the module's
    /// transaction, as in Nest): its handler gets this manager's contract, whatever `data`
    /// says. Store a person's id as a bare, lowercase string value (`"personId": "<uuid>"`):
    /// that is how their erasure finds and deletes the job. `data` is at most
    /// [`MAX_JOB_DATA_BYTES`] of JSON and holds no text: numbers, booleans, null and hyphenated
    /// UUID strings only, under short ASCII identifier keys (no personal text can outlive an
    /// erasure there; keep text in the module's tables). Numbers are not checked: never store
    /// personal values (a phone number, a birth date) as numbers either. Needs `jobs`.
    ///
    /// The transaction holds the people-writes lock shared, as [`Self::hold_manager`] does, so
    /// the job either commits before an erasure deletes job rows, or is checked after that
    /// erasure commits: [`ContractError::ManagerGone`] if it erased the manager,
    /// [`ContractError::PersonErased`] if `data` names the erased person. A people write
    /// holding the lock past 5 s answers [`ContractError::PeopleWritesBusy`]. An erased person
    /// is known by their `erase` audit entry, so only while the audit retention keeps it
    /// (`AUDIT_LOG_RETENTION_DAYS`). A module whose own transaction already holds the lock
    /// (after [`Self::hold_manager`]) queues with [`Self::enqueue_in`] instead: this call would
    /// wait for the lock behind a queued people write that waits for that transaction.
    pub async fn enqueue(&self, name: &str, data: Map<String, Value>) -> Result<(), ContractError> {
        let data = self.job_data(name, data)?;
        let mut transaction = self.job_transaction().await?;
        match access::hold_person_in_core(&mut transaction, self.manager_id().0).await {
            Ok(true) => {}
            Ok(false) => return Err(ContractError::ManagerGone),
            Err(AccessError::PeopleLock(PeopleLockError::Busy)) => {
                return Err(ContractError::PeopleWritesBusy);
            }
            Err(other) => return Err(other.into()),
        }
        self.insert_job(transaction, name, &data, Duration::ZERO)
            .await
    }

    /// [`Self::enqueue`] for a write whose module `transaction` holds the people-writes lock
    /// shared ([`Self::hold_manager`]); pass the transaction that carries the write, with its
    /// `lock_timeout` set. Not held yet, it is taken here, bounded by that `lock_timeout`
    /// ([`ContractError::PeopleWritesBusy`]). The job is queued in its own core
    /// transaction, which takes no lock, so it cannot wait behind a people write queued for
    /// that `transaction`. While `transaction` is open no erasure commits, so the job commits
    /// before an erasure deletes job rows, or is checked after it, as with `enqueue`. The job
    /// commits before `transaction` does: if `transaction` rolls back, its handler finds the
    /// module's rows as they were. Needs `jobs`.
    pub async fn enqueue_in(
        &self,
        transaction: &mut Transaction<'_, Postgres>,
        name: &str,
        data: Map<String, Value>,
    ) -> Result<(), ContractError> {
        self.enqueue_in_after(transaction, name, data, Duration::ZERO)
            .await
    }

    /// [`Self::enqueue_in`], the job due `delay` after it is queued (by the database clock),
    /// for work that recurs (for example an hourly refresh that queues its next run). Needs
    /// `jobs`.
    pub async fn enqueue_in_after(
        &self,
        transaction: &mut Transaction<'_, Postgres>,
        name: &str,
        data: Map<String, Value>,
        delay: Duration,
    ) -> Result<(), ContractError> {
        let data = self.job_data(name, data)?;
        // The core connection first: a lock this call takes is not held through a pool wait,
        // and the manager is read on it, so the call needs one core connection only.
        let mut core = self.job_transaction().await?;
        // Granted at once when `transaction` holds the lock already: advisory locks re-enter.
        match access::hold_person(transaction, &mut *core, self.manager_id().0).await {
            Ok(true) => {}
            Ok(false) => return Err(ContractError::ManagerGone),
            Err(AccessError::PeopleLock(PeopleLockError::Busy)) => {
                return Err(ContractError::PeopleWritesBusy);
            }
            Err(other) => return Err(other.into()),
        }
        self.insert_job(core, name, &data, delay).await
    }

    /// The checks every queued job passes: the right, a declared name, bounded id-only data.
    fn job_data(&self, name: &str, data: Map<String, Value>) -> Result<Value, ContractError> {
        self.needs(ModuleRight::Jobs)?;
        if !self.module.jobs.contains(&name) {
            return Err(ContractError::UnknownJob {
                module: self.module.name,
                name: name.to_owned(),
            });
        }
        let data = Value::Object(data);
        if data.to_string().len() > MAX_JOB_DATA_BYTES {
            return Err(ContractError::JobDataTooLarge);
        }
        if !job_data::holds_ids_only(&data) {
            return Err(ContractError::JobDataNotIds);
        }
        Ok(data)
    }

    /// A core transaction for a job insert, its lock and statement waits bounded.
    async fn job_transaction(&self) -> Result<Transaction<'static, Postgres>, ContractError> {
        let mut transaction = self.services.pool.begin().await.map_err(JobError::from)?;
        // The statement bound sits above the lock wait, so a lock wait still answers busy.
        for bound in [
            "set local lock_timeout = '5s'",
            "set local statement_timeout = '10s'",
        ] {
            sqlx::query(bound)
                .execute(&mut *transaction)
                .await
                .map_err(JobError::from)?;
        }
        Ok(transaction)
    }

    /// Queues the checked job on `transaction` and commits, once the people lock is held for it.
    async fn insert_job(
        &self,
        mut transaction: Transaction<'static, Postgres>,
        name: &str,
        data: &Value,
        delay: Duration,
    ) -> Result<(), ContractError> {
        if jobs::names_erased_person(&mut *transaction, data).await? {
            return Err(ContractError::PersonErased);
        }
        let queue = module_queue(self.module.name);
        let job = NewJob {
            queue: &queue,
            kind: JobKind::Job,
            name,
            manager_id: Some(self.manager_id().0),
            data,
            max_attempts: MODULE_MAX_ATTEMPTS,
            delay,
        };
        jobs::enqueue(&mut transaction, &job).await?;
        transaction.commit().await.map_err(JobError::from)?;
        Ok(())
    }
}

impl<S: Send + Sync> FromRequestParts<S> for CoreContract {
    type Rejection = StatusCode;

    /// The contract the core put on the request; missing only on a route the core did not
    /// mount as a module route, a plain 500.
    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        parts
            .extensions
            .get::<Self>()
            .cloned()
            .ok_or(StatusCode::INTERNAL_SERVER_ERROR)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binds_the_one_on_one_purpose_as_nest() {
        let person = PersonId(uuid::Uuid::from_u128(1));
        assert_eq!(
            one_on_one_purpose("career", person, "note:7"),
            "module:career:one-on-one:00000000-0000-0000-0000-000000000001:note:7"
        );
    }

    #[test]
    fn binds_purposes_as_nest_with_its_checks() {
        let person = PersonId(uuid::Uuid::from_u128(1));
        assert_eq!(
            purpose_of("notes", "note:1").unwrap(),
            "module:notes:note:1"
        );
        assert_eq!(
            note_of("notes", person, "note:1").unwrap(),
            one_on_one_purpose("notes", person, "note:1")
        );
        let reserved = purpose_of("notes", "one-on-one:x");
        assert!(
            matches!(reserved, Err(ContractError::PurposeReserved)),
            "reserved"
        );
        let blank = purpose_of("notes", " \t");
        assert!(
            matches!(blank, Err(ContractError::PurposeRequired)),
            "blank"
        );
        let blank_note = note_of("notes", person, " ");
        assert!(
            matches!(blank_note, Err(ContractError::PurposeRequired)),
            "blank 1:1"
        );
        // UTF-16 code units, as JavaScript's length: 200 fits, 201 does not; "é" is one unit.
        assert!(
            purpose_of("notes", &"é".repeat(200)).is_ok(),
            "200 units fit"
        );
        let long = purpose_of("notes", &"a".repeat(201));
        assert!(
            matches!(long, Err(ContractError::PurposeTooLong)),
            "201 units"
        );
        // An astral character is two units.
        let astral = purpose_of("notes", &"\u{1F600}".repeat(101));
        assert!(
            matches!(astral, Err(ContractError::PurposeTooLong)),
            "astral"
        );
        // The 1:1 prefix (48 units with the uuid) counts: 152 remain.
        assert!(
            note_of("notes", person, &"a".repeat(152)).is_ok(),
            "152 fit"
        );
        let long_note = note_of("notes", person, &"a".repeat(153));
        assert!(
            matches!(long_note, Err(ContractError::PurposeTooLong)),
            "153"
        );
    }

    #[test]
    fn blank_is_javascript_trim() {
        assert!(is_blank(" \t\n\u{feff}\u{a0}"));
        assert!(!is_blank(" a "));
    }
}
