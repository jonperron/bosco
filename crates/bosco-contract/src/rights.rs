//! The rights service (port of `apps/api/src/rights/`): the only way to a
//! [`ManagerContext`] or a proof. Every decision reads the attachments through `bosco-db`.

use std::sync::{Arc, OnceLock};

use bosco_db::access::{self, AccessError};
use bosco_db::accounts::{self, AccountError, CoreGrant, OidcIdentity};
use bosco_db::sessions::{self, SessionError};
use sqlx::PgPool;

use crate::proofs::{ArchivedOneOnOneRead, Managed, ManagerContext, ManagerOf, PersonId, TeamId};

/// Sessions older than this are expired whatever their stored expiry (Nest's
/// `SESSION_LIFETIME_SECONDS`, also the age limit of `AuthService.findAccount`).
pub const SESSION_LIFETIME_SECONDS: u32 = 60 * 60;

/// Why a right was refused. Statuses are Nest's: `NoSession` is a 401, `Unlinked` a 403,
/// `NotFound` a 404 (a person, team or note the manager does not reach is never revealed to
/// exist).
#[derive(Debug, thiserror::Error)]
pub enum RightsError {
    /// No session for this token: unknown, expired or older than
    /// [`SESSION_LIFETIME_SECONDS`].
    #[error("no valid session")]
    NoSession,
    /// The account is linked to no person (created before the link existed), so it reaches
    /// no person or team until its next sign-in links it.
    #[error("this account is linked to no person")]
    Unlinked,
    /// The manager does not manage the person now, does not own the team, or may not read
    /// the archived 1:1 notes; whether it exists is not said.
    #[error("not found")]
    NotFound,
    #[error(transparent)]
    Query(#[from] AccessError),
    #[error(transparent)]
    Session(#[from] SessionError),
    /// Local mode could not create or update its manager's account.
    #[error(transparent)]
    Account(#[from] AccountError),
}

/// The only manager of local mode (Nest's `LOCAL_MANAGER`), fixed on purpose. The subject cannot
/// be a Google one (those are numeric) and the email cannot pass the company-domain check, so
/// Google sign-in never reaches this account.
pub fn local_manager_identity() -> OidcIdentity {
    OidcIdentity {
        subject: "local".to_owned(),
        email: "manager@localhost".to_owned(),
        display_name: "Local manager".to_owned(),
    }
}

/// An archived 1:1 note (written before the person changed manager), as stored. Both ids come
/// from the stored note, never from the request: it is built from the note's row
/// ([`ArchivedOneOnOne::from_stored`]); the reader is the [`ManagerContext`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArchivedOneOnOne {
    /// The manager who wrote the note.
    author: PersonId,
    /// The person the note is about.
    person: PersonId,
}

impl ArchivedOneOnOne {
    pub(crate) fn new(author: PersonId, person: PersonId) -> Self {
        Self { author, person }
    }

    /// The note as its module stored it.
    pub fn from_stored(note: &crate::OneOnOneNote) -> Self {
        Self::new(note.author, note.person)
    }
}

/// Decides the rights for the features and modules to ask.
#[derive(Debug, Clone)]
pub struct RightsService {
    pool: PgPool,
    one_on_one_sharing: bool,
    /// Local mode only: the local manager's person, once known (Nest caches `localAccount`).
    local: Option<Arc<OnceLock<PersonId>>>,
}

impl RightsService {
    /// `one_on_one_sharing` is the install's `ONE_ON_ONE_SHARING` setting.
    pub fn new(pool: PgPool, one_on_one_sharing: bool) -> Self {
        Self {
            pool,
            one_on_one_sharing,
            local: None,
        }
    }

    /// The rights of a local-mode install (`GOOGLE_AUTH_ENABLED` off): the same decisions, plus
    /// [`RightsService::local_manager`]. Build it only behind the local-mode check. The grant
    /// keeps it core-only: module crates cannot depend on `bosco-db`, so cannot build one
    /// (`bosco_core::local_rights` is the way in).
    pub fn local(pool: PgPool, one_on_one_sharing: bool, _grant: CoreGrant) -> Self {
        Self {
            local: Some(Arc::default()),
            ..Self::new(pool, one_on_one_sharing)
        }
    }

    /// Local mode's one implicit manager (Nest's `localAccount`, then `ManagerGuard`): created if
    /// missing (idempotent), then cached. The caller has already checked that the request comes
    /// from the app's own loopback origin. A service built with [`RightsService::new`] (Google
    /// mode) has no local manager: [`RightsError::NoSession`].
    pub async fn local_manager(&self) -> Result<ManagerContext, RightsError> {
        let cache = self.local.as_ref().ok_or(RightsError::NoSession)?;
        if let Some(person) = cache.get() {
            return Ok(ManagerContext::new(*person));
        }
        let account =
            accounts::upsert_account_from_oidc(&self.pool, &local_manager_identity()).await?;
        let person = account
            .person_id
            .map(PersonId)
            .ok_or(RightsError::Unlinked)?;
        Ok(ManagerContext::new(*cache.get_or_init(|| person)))
    }

    /// Local mode's manager, `None` for a Google-mode service (the GDPR erasure's guard).
    pub(crate) async fn local_person(&self) -> Result<Option<PersonId>, RightsError> {
        if self.local.is_none() {
            return Ok(None);
        }
        Ok(Some(self.local_manager().await?.person_id()))
    }

    /// The manager signed in with this session token (the `__Host-bosco_session` cookie):
    /// Nest's `findAccount` then `ManagerGuard`. The session row is the proof of sign-in, so
    /// no caller can name the manager. The account must be linked to a person.
    pub async fn manager_for_session(&self, token: &str) -> Result<ManagerContext, RightsError> {
        let session = sessions::find_session(&self.pool, token, Some(SESSION_LIFETIME_SECONDS))
            .await?
            .ok_or(RightsError::NoSession)?;
        session
            .account
            .person_id
            .map(|id| ManagerContext::new(PersonId(id)))
            .ok_or(RightsError::Unlinked)
    }

    /// The manager a queued job runs for, by the id the core stored with the job when it was
    /// queued (never one a module or a request names): crate-only, for the job runner. The
    /// account is read again when the job runs; `None` once the person is no longer a manager
    /// (erased), and the job fails.
    pub(crate) async fn background_manager(
        &self,
        stored_manager_id: uuid::Uuid,
    ) -> Result<Option<ManagerContext>, RightsError> {
        Ok(accounts::is_manager(&self.pool, stored_manager_id)
            .await?
            .then(|| ManagerContext::new(PersonId(stored_manager_id))))
    }

    /// Proof that the manager manages the person now. A past manager, the manager's own
    /// manager (N+2) and anyone else get [`RightsError::NotFound`].
    pub async fn managed(
        &self,
        manager: &ManagerContext,
        person: PersonId,
    ) -> Result<Managed<PersonId>, RightsError> {
        if access::is_managed_by(&self.pool, person.0, manager.person_id().0).await? {
            Ok(Managed::new(manager.person_id(), person))
        } else {
            Err(RightsError::NotFound)
        }
    }

    /// Proof that the team belongs to the manager. A team with no owner belongs to no one.
    pub async fn manager_of(
        &self,
        manager: &ManagerContext,
        team: TeamId,
    ) -> Result<ManagerOf<TeamId>, RightsError> {
        if access::is_team_owner(&self.pool, team.0, manager.person_id().0).await? {
            Ok(ManagerOf::new(manager.person_id(), team))
        } else {
            Err(RightsError::NotFound)
        }
    }

    /// Who reads an archived 1:1 note: its author, always. With sharing on, also the
    /// person's current manager, for notes a previous manager of the person wrote. No one
    /// else: not the N+2, not another manager. The setting applies to every archived note,
    /// whenever written. Refused as [`RightsError::NotFound`], so a probe cannot tell a note
    /// it may not read from no note.
    pub async fn archived_one_on_one(
        &self,
        reader: &ManagerContext,
        note: ArchivedOneOnOne,
    ) -> Result<ArchivedOneOnOneRead, RightsError> {
        let reader_id = reader.person_id();
        let readable = reader_id == note.author
            || (self.one_on_one_sharing
                && access::is_managed_by(&self.pool, note.person.0, reader_id.0).await?
                && access::was_manager_of(&self.pool, note.person.0, note.author.0).await?);
        if readable {
            Ok(ArchivedOneOnOneRead::new(
                reader_id,
                note.author,
                note.person,
            ))
        } else {
            Err(RightsError::NotFound)
        }
    }
}
